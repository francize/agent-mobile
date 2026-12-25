import AVFoundation
import os

public enum ScreenRecorderError: Error, Equatable {
    case alreadyRecording
    case notRecording
    /// Stopped before a single frame arrived. No file is left behind.
    case noFrames
    /// AVAssetWriter failed, for example because the disk is full. The text is diagnostic, not localised.
    case writer(String)
    /// It ended before `stop`, but the file plays up to that point.
    case partial(URL)
}

/// Places frames on the recording's own time axis, in seconds since its first frame.
///
/// The capture clock gives the smoothest spacing, but it can jump when the phone reconnects, and a repeated static
/// frame has no capture time at all. Then the host clock decides.
struct ScreenRecorderTimeline {
    /// More than this between both clocks is a jump, not jitter.
    static let maxSkew: TimeInterval = 0.25

    private let origin: TimeInterval
    private var offset: TimeInterval?
    private var last: TimeInterval?

    init(origin: TimeInterval) { self.origin = origin }

    /// The last picture stays until `now`, also when the phone sent nothing new for a while.
    func end(now: TimeInterval) -> TimeInterval { max(now - origin, (last ?? 0) + 1.0 / 30) }

    /// nil = no later than the previous frame, drop it.
    mutating func place(capture: TimeInterval?, now: TimeInterval) -> TimeInterval? {
        let elapsed = now - origin
        let time = capture.map { align($0, elapsed) } ?? elapsed
        if let last, time <= last { return nil }
        last = time
        return time
    }

    private mutating func align(_ capture: TimeInterval, _ elapsed: TimeInterval) -> TimeInterval {
        if let offset, abs(capture + offset - elapsed) <= Self.maxSkew { return capture + offset }
        offset = elapsed - capture
        return elapsed
    }
}

/// H.264 in a .mov. The first frame fixes the size; a rotated phone is fitted in with black bars.
final class ScreenRecorder: @unchecked Sendable {
    /// What a crash or a full disk may cost at most.
    static let fragmentSeconds = 10.0

    let url: URL
    private let lock = NSLock()
    private let logger = Logger(subsystem: "AgentMobile", category: "recorder")

    // Under `lock`.
    private var track: Track?
    private var timeline: ScreenRecorderTimeline?
    private var failure: Error?
    private var closed = false

    private struct Track {
        let writer: AVAssetWriter
        let input: AVAssetWriterInput
        let adaptor: AVAssetWriterInputPixelBufferAdaptor
        let scaler: H264FrameScaler
    }

    /// With a first frame the file is opened here, so a bad location fails at once and not in the middle.
    init(url: URL, firstFrame: CVPixelBuffer?, now: TimeInterval) throws {
        guard !FileManager.default.fileExists(atPath: url.path) else { throw CocoaError(.fileWriteFileExists) }
        self.url = url
        if let firstFrame { try write(firstFrame, nil, now) }
    }

    /// `capture` is nil for a frame that was held, not just captured.
    /// False once, when the recording fails here. Nothing is recorded after that.
    func append(_ buffer: CVPixelBuffer, capture: TimeInterval?, now: TimeInterval) -> Bool {
        lock.withLock {
            guard !closed, failure == nil else { return true }
            do {
                try write(buffer, capture, now)
                return true
            } catch {
                failure = error
                logger.error("recording failed: \(String(describing: error), privacy: .private)")
                return false
            }
        }
    }

    func finish(now: TimeInterval) async throws -> URL {
        let (track, timeline, failure) = lock.withLock {
            closed = true
            return (self.track, self.timeline, self.failure)
        }
        guard let track else { throw failure ?? ScreenRecorderError.noFrames }
        if track.writer.status == .writing, let timeline {
            track.writer.endSession(atSourceTime: Self.time(timeline.end(now: now)))
            track.input.markAsFinished()
            await track.writer.finishWriting()
        }
        if failure == nil, track.writer.status == .completed { return url }
        if await Self.isPlayable(url) { throw ScreenRecorderError.partial(url) }
        track.writer.cancelWriting()
        try? FileManager.default.removeItem(at: url)
        throw failure ?? Self.error(of: track.writer)
    }

    private static func isPlayable(_ url: URL) async -> Bool {
        let tracks = try? await AVURLAsset(url: url).loadTracks(withMediaType: .video)
        return tracks?.isEmpty == false
    }

    // MARK: Under the lock

    private func write(_ buffer: CVPixelBuffer, _ capture: TimeInterval?, _ now: TimeInterval) throws {
        let track = try track ?? open(for: buffer)
        self.track = track
        guard track.input.isReadyForMoreMediaData else { return }
        var timeline = timeline ?? ScreenRecorderTimeline(origin: now)
        defer { self.timeline = timeline }
        guard let time = timeline.place(capture: capture, now: now) else { return }
        let accepted = track.adaptor.append(try track.scaler.scale(buffer), withPresentationTime: Self.time(time))
        if !accepted { throw Self.error(of: track.writer) }
    }

    private static func time(_ seconds: TimeInterval) -> CMTime {
        CMTime(seconds: seconds, preferredTimescale: 90_000)
    }

    private func open(for buffer: CVPixelBuffer) throws -> Track {
        // H.264 4:2:0 needs even sizes.
        let width = CVPixelBufferGetWidth(buffer) & ~1
        let height = CVPixelBufferGetHeight(buffer) & ~1
        let writer = try AVAssetWriter(outputURL: url, fileType: .mov)
        writer.movieFragmentInterval = CMTime(seconds: Self.fragmentSeconds, preferredTimescale: 600)
        let input = AVAssetWriterInput(mediaType: .video, outputSettings: [
            AVVideoCodecKey: AVVideoCodecType.h264,
            AVVideoWidthKey: width,
            AVVideoHeightKey: height,
        ])
        input.expectsMediaDataInRealTime = true
        let adaptor = AVAssetWriterInputPixelBufferAdaptor(assetWriterInput: input, sourcePixelBufferAttributes: nil)
        writer.add(input)
        guard writer.startWriting() else { throw Self.error(of: writer) }
        writer.startSession(atSourceTime: .zero)
        return Track(writer: writer, input: input, adaptor: adaptor,
                     scaler: try H264FrameScaler(width: width, height: height))
    }

    private static func error(of writer: AVAssetWriter) -> Error {
        ScreenRecorderError.writer(writer.error.map { String(describing: $0) } ?? "unknown")
    }
}
