import CoreMedia
import CoreVideo
import Foundation

/// A demo phone for tests, screenshots and `--simulate`. 1170 x 2532 at 30 fps; its list follows `touch`.
public final class SyntheticSource: FrameSource, @unchecked Sendable {
    static let framesPerSecond = 30

    public var onFrame: (@Sendable (CVPixelBuffer, CMTime) -> Void)?
    public var onState: (@Sendable (CaptureState) -> Void)?

    private let queue = DispatchQueue(label: "mirror.synthetic", qos: .userInteractive)

    // Queue only.
    private lazy var phone = SyntheticPhone()
    private lazy var scroll = SyntheticPhoneScroll(maxOffset: phone.maxOffset)
    private lazy var pool = SyntheticSource.makePool()
    private var timer: DispatchSourceTimer?

    public init() {}

    /// The demo phone is always there, whatever the id.
    public func start(deviceID: String, name: String?) {
        queue.async { [self] in
            timer?.cancel()
            onState?(.starting)
            deliverFrame()
            onState?(.live(width: SyntheticPhone.pixelWidth, height: SyntheticPhone.pixelHeight))
            let step = 1 / Double(Self.framesPerSecond)
            let timer = DispatchSource.makeTimerSource(flags: .strict, queue: queue)
            timer.schedule(deadline: .now() + step, repeating: step, leeway: .milliseconds(1))
            timer.setEventHandler { [weak self] in self?.deliverFrame() }
            timer.resume()
            self.timer = timer
        }
    }

    public func stop(completion: (@Sendable () -> Void)? = nil) {
        queue.async { [self] in
            if let timer {
                timer.cancel()
                self.timer = nil
                onState?(.idle)
            }
            completion?()
        }
    }

    /// 0...1 of the visible picture, origin at the top left.
    public func touch(_ phase: TouchPhase, x: Double, y: Double) {
        queue.async { [self] in
            scroll.touch(phase, y: y * SyntheticPhone.size.height, now: Self.now)
        }
    }

    private func deliverFrame() {
        var buffer: CVPixelBuffer?
        CVPixelBufferPoolCreatePixelBuffer(nil, pool, &buffer)
        guard let buffer else { return }
        scroll.advance(to: Self.now)
        phone.draw(into: buffer, offset: scroll.offset, highlight: scroll.highlight, date: Date())
        onFrame?(buffer, CMClockGetTime(CMClockGetHostTimeClock()))
    }

    private static func makePool() -> CVPixelBufferPool {
        var pool: CVPixelBufferPool?
        CVPixelBufferPoolCreate(nil, nil, [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA,
            kCVPixelBufferWidthKey: SyntheticPhone.pixelWidth,
            kCVPixelBufferHeightKey: SyntheticPhone.pixelHeight,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
        ] as CFDictionary, &pool)
        return pool!   // fails only when memory is exhausted
    }

    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
}
