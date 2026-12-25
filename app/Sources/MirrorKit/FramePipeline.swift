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

/// The picture at one moment. A captured buffer is never written again, so it may cross threads.
public struct FrameMoment: @unchecked Sendable {
    public let now: CVPixelBuffer
    /// What `now` or another frame replaced a moment ago.
    let gone: [PictureSample]

    /// Which of these areas looked different a moment ago, although nobody did anything. See `PictureChange`.
    public func moved(in areas: [CGRect]) -> [Bool] {
        guard !gone.isEmpty, let now = PictureSample(now) else { return areas.map { _ in false } }
        let answers = gone.map { PictureChange.between($0, now, in: areas) }
        return areas.indices.map { area in answers.contains { $0[area] } }
    }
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
        var remembers = false
        /// Some of the frames that were replaced, and when.
        var gone: [(picture: PictureSample, at: TimeInterval)] = []
        /// How many there were in all.
        var kept = 0
        /// What was replaced before this was the work of somebody.
        var quietSince: TimeInterval = 0
        var frames = 0
        var stats: DispatchSourceTimer?
        var recorder: ScreenRecorder?
        var encoding: FramePipelineEncoding?

        func keepsReplaced(at now: TimeInterval) -> Bool {
            let last = gone.last?.at ?? 0
            return remembers && (last <= quietSince || now - last >= pauses[kept % pauses.count])
        }
    }

    /// Between the copies that are kept. Together a second, so that a clock is seen to move, and each of another length,
    /// or a movement that repeats just as often would look still.
    private static let pauses = [0.3, 0.45, 0.25]
    private static let memory: TimeInterval = 1.5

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
        let arrived = Self.now
        let (previous, isKept, recorder, encoding) = state.withLockUnchecked { state in
            defer {
                state.latest = buffer
                state.frames += 1
            }
            return (state.latest, state.keepsReplaced(at: arrived), state.recorder, state.encoding)
        }
        display(buffer, at: time)
        if previous == nil { startStats() }
        if previous.map(Size.init) != size { onSize?(size.width, size.height) }
        if recorder?.append(buffer, capture: time.isNumeric ? time.seconds : nil, now: Self.now) == false {
            onRecordingFailed?()
        }
        encoding?.frameArrived()
        if isKept, let previous { keep(previous, goneAt: arrived) }
    }

    /// Forgets the picture, after the capture stopped. A recording or an encoder goes on with the next frame.
    public func reset() {
        let stats = state.withLockUnchecked { state in
            defer {
                state.latest = nil
                state.gone = []
                state.quietSince = Self.now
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

// MARK: - The newest frame

extension FramePipeline {
    /// Whether `moment` can tell what moves. Off unless somebody asks for it, because it takes a few milliseconds each
    /// time that a frame is kept.
    public var remembers: Bool {
        get { state.withLockUnchecked { $0.remembers } }
        set {
            state.withLockUnchecked { state in
                state.remembers = newValue
                if !newValue { state.gone = [] }
            }
        }
    }

    /// Whatever moved until now has a reason: an action that has just ended. `moment` says nothing about it any more.
    public func forgetMovement() { state.withLockUnchecked { $0.quietSince = Self.now } }

    /// Nil without a picture.
    public var moment: FrameMoment? {
        let now = Self.now
        return state.withLockUnchecked { state in
            guard let latest = state.latest else { return nil }
            let start = max(now - Self.memory, state.quietSince)
            return FrameMoment(now: latest, gone: state.gone.filter { $0.at > start }.map(\.picture))
        }
    }

    /// As a small copy. The capture has only so many buffers, and leaves out frames when they are held.
    private func keep(_ frame: CVPixelBuffer, goneAt: TimeInterval) {
        guard let picture = PictureSample(frame) else { return }
        state.withLockUnchecked { state in
            guard state.remembers else { return }
            state.gone = state.gone.suffix(Self.pauses.count) + [(picture, goneAt)]
            state.kept += 1
        }
    }

    /// The newest frame in full resolution.
    public func snapshotPNG() async throws -> Data { try await Self.file(newest(), .png) }

    /// The newest frame, made smaller if its long side has more pixels than that.
    public func snapshotJPEG(longSide: Int, quality: Double) async throws -> Data {
        try await Self.jpeg(of: newest(), longSide: longSide, quality: quality)
    }

    private func newest() throws -> CVPixelBuffer {
        guard let latest = state.withLockUnchecked({ $0.latest }) else { throw FramePipelineError.noFrame }
        return latest
    }

    /// The same for a frame that was kept.
    public static func jpeg(of frame: CVPixelBuffer, longSide: Int, quality: Double) async throws -> Data {
        try await file(frame, .jpeg) { image in
            // ImageIO would also make a small one larger.
            [kCGImageDestinationImageMaxPixelSize: min(longSide, max(image.width, image.height)),
             kCGImageDestinationLossyCompressionQuality: quality]
        }
    }

    private typealias SnapshotOptions = @Sendable (CGImage) -> [CFString: Any]

    private static func file(_ frame: CVPixelBuffer, _ type: UTType,
                             options: @escaping SnapshotOptions = { _ in [:] }) async throws -> Data {
        let moment = FrameMoment(now: frame, gone: [])
        return try await Task.detached(priority: .userInitiated) { try encode(moment.now, type, options) }.value
    }

    private static func encode(_ frame: CVPixelBuffer, _ type: UTType, _ options: SnapshotOptions) throws -> Data {
        var image: CGImage?
        VTCreateCGImageFromCVPixelBuffer(frame, options: nil, imageOut: &image)
        let data = NSMutableData()
        guard let image,
              let target = CGImageDestinationCreateWithData(data, type.identifier as CFString, 1, nil) else {
            throw FramePipelineError.snapshotFailed
        }
        CGImageDestinationAddImage(target, image, options(image) as CFDictionary)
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
