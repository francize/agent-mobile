import CoreVideo
import Foundation
import os

/// Lets through at most `fps` frames per second. Keeps its phase across jitter and never builds up a backlog.
struct FramePipelinePacer {
    let step: TimeInterval
    private(set) var next: TimeInterval?

    init(fps: Int) { step = 1 / Double(fps) }

    mutating func admit(_ now: TimeInterval) -> Bool {
        guard let due = next else {
            next = now + step
            return true
        }
        guard now >= due - step / 5 else { return false }
        next = now > due + step ? now + step : due + step
        return true
    }
}

/// One `startEncoding` … `stopEncoding`. Always encodes the newest frame, and repeats it while the screen is static.
final class FramePipelineEncoding: @unchecked Sendable {
    /// Repeat rate of a picture that does not change.
    static let idleInterval: TimeInterval = 0.5

    typealias ConfiguredHandler = @Sendable (_ width: Int, _ height: Int) -> Void

    private let latest: @Sendable () -> CVPixelBuffer?
    private let onConfigured: ConfiguredHandler
    private let onPacket: H264Encoder.PacketHandler
    private let queue = DispatchQueue(label: "mirror.pipeline.encode", qos: .userInitiated)
    private let logger = Logger(subsystem: "AgentMobile", category: "encoder")
    /// Held during every callback, so `stop` returns only when none is running.
    private let callbackLock = NSRecursiveLock()
    private var active = true   // callbackLock

    // Queue only.
    private var encoder: H264Encoder?
    private var configured: (Int, Int)?
    private var pacer = FramePipelinePacer(fps: H264Encoder.framesPerSecond)
    private var needsKey = false
    private var idle: DispatchSourceTimer?

    init(latest: @escaping @Sendable () -> CVPixelBuffer?, onConfigured: @escaping ConfiguredHandler,
         onPacket: @escaping H264Encoder.PacketHandler) {
        self.latest = latest
        self.onConfigured = onConfigured
        self.onPacket = onPacket
    }

    func start() {
        queue.async { [self] in
            let timer = DispatchSource.makeTimerSource(queue: queue)
            timer.setEventHandler { [weak self] in self?.encodeLatest() }
            timer.schedule(deadline: .now(), repeating: Self.idleInterval)
            timer.resume()
            idle = timer
        }
    }

    func frameArrived() {
        queue.async { [self] in encodeLatest() }
    }

    /// Does not wait for a new frame: the phone sends none while its screen is static.
    func requestKeyframe() {
        queue.async { [self] in
            needsKey = true
            encodeLatest()
        }
    }

    /// No callback runs after this returns. May be called from a callback.
    func stop() {
        callbackLock.withLock { active = false }
        queue.async { [self] in
            idle?.cancel()
            idle = nil
            encoder?.finish()
            encoder = nil
        }
    }

    // MARK: Queue only

    private var isActive: Bool { callbackLock.withLock { active } }

    private func scheduleIdle(after delay: TimeInterval) {
        idle?.schedule(deadline: .now() + delay, repeating: Self.idleInterval)
    }

    private func encodeLatest() {
        guard isActive, let frame = latest() else { return }
        let now = Self.now
        guard pacer.admit(now) else {
            // This may be the last frame of an animation. Half a step later a live source has already sent another.
            return scheduleIdle(after: (pacer.next ?? now) - now + pacer.step / 2)
        }
        scheduleIdle(after: Self.idleInterval)
        encode(frame)
    }

    private func encode(_ frame: CVPixelBuffer) {
        do {
            let encoder = try encoder(for: frame)
            let accepted = try encoder.encode(frame, timestamp: DispatchTime.now().uptimeNanoseconds,
                                              forceKey: needsKey)
            if accepted { needsKey = false }
        } catch {
            // For example an invalidated session after sleep. The next frame gets a new encoder.
            logger.error("encoding failed: \(String(describing: error), privacy: .public)")
            encoder?.finish()
            encoder = nil
        }
    }

    private func encoder(for frame: CVPixelBuffer) throws -> H264Encoder {
        let (width, height) = (CVPixelBufferGetWidth(frame), CVPixelBufferGetHeight(frame))
        if let encoder, (encoder.sourceWidth, encoder.sourceHeight) == (width, height) { return encoder }

        encoder?.finish()   // delivers the last packets of the old size first
        encoder = nil
        let created = try H264Encoder(sourceWidth: width, sourceHeight: height) { [weak self] timestamp, key, data in
            self?.whileActive { $0.onPacket(timestamp, key, data) }
        }
        encoder = created
        if configured.map({ $0 != (created.width, created.height) }) ?? true {
            configured = (created.width, created.height)
            whileActive { $0.onConfigured(created.width, created.height) }
        }
        return created
    }

    private func whileActive(_ body: (FramePipelineEncoding) -> Void) {
        callbackLock.withLock {
            if active { body(self) }
        }
    }

    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
}
