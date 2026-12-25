import AVFoundation
import os

/// The screen of a USB iPhone, as macOS offers it to QuickTime: CoreMediaIO device plus AVCaptureSession.
///
/// Needs the Camera permission, which is requested by the first `start`. Starting and stopping makes the phone
/// leave USB for about half a second, so every other channel to it must be opened after the first frame.
public final class ScreenCapture: FrameSource, @unchecked Sendable {
    public var onFrame: (@Sendable (CVPixelBuffer, CMTime) -> Void)?
    public var onState: (@Sendable (CaptureState) -> Void)?

    private let control = DispatchQueue(label: "mirror.capture.control", qos: .userInitiated)
    private let frames = DispatchQueue(label: "mirror.capture.frames", qos: .userInteractive)
    private let logger = Logger(subsystem: "AgentMobile", category: "capture")

    // Control queue only.
    private var machine = ScreenCaptureMachine()
    private var target = ScreenSourceTarget(udid: "", name: nil)
    private var discovery: ScreenCaptureDiscovery?
    private var sourceCount = 0
    private var run: ScreenCaptureRun?
    private var runNumber = 0
    private var timer: DispatchWorkItem?

    public init() {}

    public func start(deviceID: String, name: String?) {
        control.async { [self] in
            target = ScreenSourceTarget(udid: deviceID, name: name)
            feed(.start)
        }
    }

    public func stop(completion: (@Sendable () -> Void)? = nil) {
        control.async { [self] in
            feed(.stop)
            completion?()
        }
    }

    // MARK: Control queue

    private func feed(_ input: ScreenCaptureMachine.Input) {
        machine.handle(input, now: Self.now).forEach(perform)
        timer?.cancel()
        timer = nil
        guard let deadline = machine.nextDeadline else { return }
        let tick = DispatchWorkItem { [weak self] in self?.feed(.tick) }
        timer = tick
        control.asyncAfter(deadline: .now() + max(0, deadline - Self.now), execute: tick)
    }

    /// Never calls `feed` directly: a result must not overtake the effects still in the list.
    private func perform(_ effect: ScreenCaptureMachine.Effect) {
        switch effect {
        case .requestPermission: requestPermission()
        case .discover: discover()
        case .withdraw: ScreenCaptureDiscovery.allowScreenDevices(false)
        case .startSession: startSession()
        case .stopSession: stopSession()
        case .stopDiscovery: discovery = nil
        case .report(let state): report(state)
        }
    }

    private func report(_ state: CaptureState) {
        if case .failed(let failure) = state {
            logger.error("no picture: \(String(describing: failure), privacy: .public), \(self.sourceCount) sources")
        }
        if case .live(let width, let height) = state { logger.notice("picture \(width) x \(height)") }
        onState?(state)
    }

    private func requestPermission() {
        switch AVCaptureDevice.authorizationStatus(for: .video) {
        case .authorized: feedLater(.permission(nil))
        case .restricted: feedLater(.permission(.cameraRestricted))
        case .notDetermined:
            AVCaptureDevice.requestAccess(for: .video) { [weak self] granted in
                self?.feedLater(.permission(granted ? nil : .cameraDenied))
            }
        default: feedLater(.permission(.cameraDenied))
        }
    }

    private func discover() {
        sourceCount = 0
        // First listen, then allow. The phone is announced once, about 0.1 s after `allowScreenDevices`, and
        // AVFoundation needs longer than that to start. An announcement it misses never comes again.
        discovery = ScreenCaptureDiscovery(target: target) { [weak self] lost in
            self?.devicesChanged(lost: lost)
        }
        let asked = Self.now
        let status = ScreenCaptureDiscovery.allowScreenDevices(true)
        if status != noErr { logger.error("screen devices not enabled: \(status)") }
        guard Self.now - asked >= ScreenCaptureDiscovery.silence else { return }
        logger.error("the capture service of macOS did not answer")
        feedLater(.serviceSilent)
    }

    private func devicesChanged(lost: String?) {
        control.async { [weak self] in
            guard let self, let discovery else { return }
            if let lost, discovery.isChosen(lost) { feed(.present(false)) }
            sourceCount = discovery.sourceCount
            feed(.present(discovery.findDevice() != nil))
        }
    }

    private func startSession() {
        stopSession()
        guard let device = discovery?.findDevice() else { return feedLater(.present(false)) }
        do {
            let run = try ScreenCaptureRun(device: device, frames: frames, callbacks: callbacks())
            self.run = run
            run.start()
        } catch {
            feedLater(.sessionError(ScreenCaptureRun.message(error as NSError)))
        }
    }

    private func stopSession() {
        run?.stop()
        run = nil
        runNumber += 1
    }

    /// A late report of an earlier session must not end or confirm the current one.
    private func callbacks() -> ScreenCaptureRun.Callbacks {
        let number = runNumber
        let report: @Sendable (ScreenCaptureMachine.Input) -> Void = { [weak self] input in
            self?.control.async { [weak self] in
                guard let self, runNumber == number else { return }
                feed(input)
            }
        }
        return .init(frame: { [weak self] in self?.onFrame?($0, $1) },
                     size: { report(.frame(width: $0, height: $1)) },
                     error: { report(.sessionError($0)) })
    }

    private func feedLater(_ input: ScreenCaptureMachine.Input) {
        control.async { [weak self] in self?.feed(input) }
    }

    private static var now: TimeInterval { ProcessInfo.processInfo.systemUptime }
}
