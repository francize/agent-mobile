import AVFoundation
import ImageIO
import UniformTypeIdentifiers
import VideoToolbox
import os

public enum FramePipelineError: Error, Equatable {
    /// Nothing was captured yet.
    case noFrame
    case snapshotFailed
}

/// Takes every captured frame once and serves the display, snapshots, the recorder and the encoder from it.
public final class FramePipeline: @unchecked Sendable {
    public let displayLayer: AVSampleBufferDisplayLayer

    /// Capture queue: first frame and each change. Set before the first `consume`.
    public var onSize: (@Sendable (Int, Int) -> Void)?
    /// Private queue, once per second from the first frame until `reset`. Set before the first `consume`.
    public var onStats: (@Sendable (Double) -> Void)?
    /// Capture queue, once per recording that fails before `stopRecording`, which is then due. Set before the first
    /// `consume`.
    public var onRecordingFailed: (@Sendable () -> Void)?

    private struct State {
        var latest: CVPixelBuffer?
        var frames = 0
        var stats: DispatchSourceTimer?
        var recorder: ScreenRecorder?
        var encoding: FramePipelineEncoding?
    }

    private let state = OSAllocatedUnfairLock(uncheckedState: State())
    private let renderer: AVSampleBufferVideoRenderer
    private let statsQueue = DispatchQueue(label: "mirror.pipeline.stats", qos: .utility)

    public init() {
        displayLayer = AVSampleBufferDisplayLayer()
        displayLayer.videoGravity = .resizeAspect
        renderer = displayLayer.sampleBufferRenderer
    }

    /// Call from one serial queue.
    public func consume(_ buffer: CVPixelBuffer, at time: CMTime) {
        let size = Size(buffer)
        let (previous, recorder, encoding) = state.withLockUnchecked { state in
            defer {
                state.latest = buffer
                state.frames += 1
            }
            return (state.latest.map(Size.init), state.recorder, state.encoding)
        }
        display(buffer, at: time)
        if previous == nil { startStats() }
        if previous != size { onSize?(size.width, size.height) }
        if recorder?.append(buffer, capture: time.isNumeric ? time.seconds : nil, now: Self.now) == false {
            onRecordingFailed?()
        }
        encoding?.frameArrived()
    }

    /// Forgets the picture, after the capture stopped. A recording or an encoder goes on with the next frame.
    public func reset() {
        let stats = state.withLockUnchecked { state in
            defer {
                state.latest = nil
                state.frames = 0
                state.stats = nil
            }
            return state.stats
        }
        stats?.cancel()
        renderer.flush(removingDisplayedImage: true, completionHandler: nil)
    }

    private struct Size: Equatable {
        let width: Int
        let height: Int

        init(_ buffer: CVPixelBuffer) {
            width = CVPixelBufferGetWidth(buffer)
            height = CVPixelBufferGetHeight(buffer)
        }
    }

    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
}

// MARK: - Display

extension FramePipeline {
    private func display(_ buffer: CVPixelBuffer, at time: CMTime) {
        guard let sample = Self.immediateSample(buffer, at: time) else { return }
        if renderer.status == .failed || renderer.requiresFlushToResumeDecoding { renderer.flush() }
        renderer.enqueue(sample)
    }

    /// Shown as soon as it is enqueued. It replaces whatever still waits.
    static func immediateSample(_ buffer: CVPixelBuffer, at time: CMTime) -> CMSampleBuffer? {
        guard let format = try? CMVideoFormatDescription(imageBuffer: buffer),
              let sample = try? CMSampleBuffer(
                imageBuffer: buffer, formatDescription: format,
                sampleTiming: CMSampleTimingInfo(duration: .invalid, presentationTimeStamp: time,
                                                 decodeTimeStamp: .invalid)) else { return nil }
        sample.sampleAttachments[0][.displayImmediately] = true
        return sample
    }
}

// MARK: - Statistics

extension FramePipeline {
    private func startStats() {
        let timer = DispatchSource.makeTimerSource(queue: statsQueue)
        timer.schedule(deadline: .now() + 1, repeating: 1)
        timer.setEventHandler { [weak self] in self?.reportStats() }
        state.withLockUnchecked { state in
            state.stats?.cancel()
            state.stats = timer
        }
        timer.resume()
    }

    private func reportStats() {
        let frames = state.withLockUnchecked { state in
            defer { state.frames = 0 }
            return state.frames
        }
        onStats?(Double(frames))
    }
}

// MARK: - Snapshot

extension FramePipeline {
    /// The newest frame in full resolution.
    public func snapshotPNG() async throws -> Data {
        let latest = state.withLockUnchecked { UncheckedFrame(buffer: $0.latest) }
        guard latest.buffer != nil else { throw FramePipelineError.noFrame }
        return try await Task.detached(priority: .userInitiated) { try Self.png(latest) }.value
    }

    /// A captured buffer is never written again, so it may cross threads.
    private struct UncheckedFrame: @unchecked Sendable {
        let buffer: CVPixelBuffer?
    }

    private static func png(_ frame: UncheckedFrame) throws -> Data {
        guard let buffer = frame.buffer else { throw FramePipelineError.noFrame }
        var image: CGImage?
        VTCreateCGImageFromCVPixelBuffer(buffer, options: nil, imageOut: &image)
        let data = NSMutableData()
        guard let image,
              let target = CGImageDestinationCreateWithData(data, UTType.png.identifier as CFString, 1, nil) else {
            throw FramePipelineError.snapshotFailed
        }
        CGImageDestinationAddImage(target, image, nil)
        guard CGImageDestinationFinalize(target) else { throw FramePipelineError.snapshotFailed }
        return data as Data
    }
}

// MARK: - Recording

extension FramePipeline {
    /// Starts with the picture on screen now. Without one, the first frame starts the file. Never overwrites a file.
    /// Call it and `stopRecording` from one thread.
    public func startRecording(to url: URL) throws {
        let (busy, latest) = state.withLockUnchecked { ($0.recorder != nil, $0.latest) }
        guard !busy else { throw ScreenRecorderError.alreadyRecording }
        let recorder = try ScreenRecorder(url: url, firstFrame: latest, now: Self.now)
        state.withLockUnchecked { $0.recorder = recorder }
    }

    /// Returns the finished file. Throws `noFrames` when nothing was captured in the meantime, and `partial` with a
    /// file that is worth keeping although the recording failed.
    public func stopRecording() async throws -> URL {
        let recorder = state.withLockUnchecked { state in
            defer { state.recorder = nil }
            return state.recorder
        }
        guard let recorder else { throw ScreenRecorderError.notRecording }
        return try await recorder.finish(now: Self.now)
    }
}

// MARK: - Encoding

extension FramePipeline {
    /// H.264 Annex-B, 30 fps, long edge at most 1056, 2.5 Mbps, baseline. The frame on screen is sent at once and
    /// repeated twice per second while nothing changes, because a static phone sends no frames.
    ///
    /// `onConfigured` comes before the first packet of each size. Both callbacks run on private threads, must return
    /// quickly and must not wait for the thread that calls `stopEncoding`.
    public func startEncoding(onConfigured: @escaping @Sendable (Int, Int) -> Void,
                              onPacket: @escaping @Sendable (UInt64, Bool, Data) -> Void) {
        let encoding = FramePipelineEncoding(
            latest: { [weak self] in self?.state.withLockUnchecked { $0.latest } },
            onConfigured: onConfigured, onPacket: onPacket)
        replaceEncoding(with: encoding)
        encoding.start()
    }

    /// No callback runs after this returns.
    public func stopEncoding() { replaceEncoding(with: nil) }

    /// Also call it after a dropped packet: later frames depend on it.
    public func requestKeyframe() {
        state.withLockUnchecked { $0.encoding }?.requestKeyframe()
    }

    private func replaceEncoding(with next: FramePipelineEncoding?) {
        let previous = state.withLockUnchecked { state in
            defer { state.encoding = next }
            return state.encoding
        }
        previous?.stop()
    }
}
