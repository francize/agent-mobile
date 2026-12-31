import AVFoundation
import AppKit
import MirrorKit

/// Trust, capture, first frame, touch of the phone that is to be mirrored. Every step is entered through `advance`, which is safe to repeat.
extension AppModel {
    static let missingGraceSeconds = 2.5
    static let controlRetryDelays: [TimeInterval] = [1, 2, 4]
    /// A connection that held this long gets the full set of retries again.
    static let stableControlSeconds: TimeInterval = 10
    static let touchFailed = ControlState.unavailable(.error, detail: nil)

    var selectedDevice: Device? { devices.first { $0.id == selectedID } ?? missingDevice }

    /// Everything that differs between the two asks here.
    var isAndroid: Bool { selectedDevice?.platform == .android }

    var canMirror: Bool { selectedDevice.map(Self.canMirror) ?? false }

    var hasVideo: Bool { frameSize != nil }

    var isLive: Bool {
        if case .live = capture { return frameSize != nil }
        return false
    }

    var status: StageStatus {
        .derive(capture: capture, control: control, recordingSeconds: recordingSeconds)
    }

    // MARK: Devices

    func devicesChanged(_ list: [Device]) {
        let current = selectedDevice
        devices = list
        trackMissing(current)
        updatePairing(from: current?.trust)
        noteArrivals()
        giveTurns()
        lookForAdb()
        advance()
    }

    /// Capture start and stop make the phone leave USB for a moment, so a short absence is normal.
    private func trackMissing(_ current: Device?) {
        guard let current, !devices.contains(where: { $0.id == current.id }) else {
            missingDevice = nil
            missingGrace = nil
            missingTooLong = false
            return
        }
        guard missingDevice == nil else { return }
        missingDevice = current
        missingGrace = Deadline(after: Self.missingGraceSeconds) { [weak self] in
            self?.missingTooLong = true
            self?.dropMissingDevice()
        }
    }

    /// While capture is still trying, its own timeout decides.
    func dropMissingDevice() {
        guard missingTooLong, let missing = missingDevice else { return }
        switch capture {
        case .live, .starting, .waitingForDevice: return
        case .idle, .reconnecting, .failed: break
        }
        stopMirroring()
        forget(missing.id)
        wantsMirror = false
        missingDevice = nil
        missingTooLong = false
        isPairing = false
        selectedID = devices.first { $0.id == inspectedID }?.id
        inspectedID = nil
        giveTurns()
    }

    // MARK: Trust

    func pair() {
        guard let device = selectedDevice else { return }
        isPairing = true
        pairingTimeout = Deadline(after: 65) { [weak self] in self?.isPairing = false }
        send(.pair(udid: device.id))
    }

    /// The helper keeps the phone `pending` while it asks. Anything after that is the answer.
    private func updatePairing(from previous: DeviceTrust?) {
        guard isPairing, let trust = selectedDevice?.trust else { return }
        let wasAnswered = previous == .pending && trust != .pending
        if wasAnswered || [.trusted, .denied, .locked].contains(trust) { isPairing = false }
    }

    // MARK: Capture

    func advance() {
        guard wantsMirror, !isCapturing, !isStoppingCapture, !isShuttingDown else { return }
        guard let device = selectedDevice, canMirror else { return }
        guard device.trust == .trusted || device.trust == .unknown && !isAndroid else { return }
        if virtualRequested && !offersDesktop { return displayUnavailable() }
        startCapture(device)
    }

    private func startCapture(_ device: Device) {
        captureRun += 1
        let run = captureRun
        isCapturing = true
        capture = .waitingForDevice
        controlAttempts = 0
        controlBannerHidden = false
        askingForCamera = !options.demo && !isAndroid
            && AVCaptureDevice.authorizationStatus(for: .video) == .notDetermined
        turn = 0
        if virtualRequested { awaitDisplay() }
        let source = isAndroid ? android : self.source
        runningSource = source
        source.onState = { [weak self] state in
            onMain { [weak self] in if self?.captureRun == run { self?.captureChanged(state) } }
        }
        source.start(deviceID: device.id, name: hasNamesake(device) ? nil : device.name)
    }

    /// macOS offers the screen of a phone under its name, so two phones of one name cannot be told apart.
    func hasNamesake(_ device: Device) -> Bool {
        devices.contains { $0.platform == .ios && $0.id != device.id && $0.name == device.name }
    }

    private func captureChanged(_ state: CaptureState) {
        guard isCapturing else { return }
        let previous = capture
        capture = state
        if state != .waitingForDevice { askingForCamera = false }
        switch state {
        case .live where previous == .reconnecting:
            controlAttempts = 0
            connectControl()
        case .reconnecting: cancelInput()
        case .failed: captureFailed()
        default: break
        }
        dropMissingDevice()
    }

    private func captureFailed() {
        if switchingDisplay || isVirtual { return displayUnavailable() }
        cancelInput()
        closeAgent()
        cancelImageSetup()
        controlRetry = nil
        send(.disconnect)
        control = .closed
        frameSize = nil
        Task { await finishRecording() }
    }

    /// First frame and every rotation.
    func frameSizeChanged(_ size: CGSize) {
        guard isCapturing, size != frameSize else { return }
        let isFirst = frameSize == nil
        cancelInput()
        frameSize = size
        if isFirst { connectControl() } else { sendGeometry() }
    }

    /// Comes right after the first frame of that turn. Half a turn leaves the size as it was.
    func pictureTurned(_ turn: Int) {
        guard isCapturing, isAndroid, turn != self.turn else { return }
        cancelInput()
        // Skydive goes from the virtual desktop into apps and back. It ends with that display.
        if isVirtual && (turn & 0x400000 == 0 || turn & 0x040000 != 0) { closeAgent() }
        if isVirtual || turn & 0x400000 != 0 {
            words.forget()
            outsideDisplaySince = outsideClock()
        }
        let opened = !isVirtual && turn & 0x400000 != 0
        self.turn = turn
        if opened { checkKeyboard() }
        desktopText = ""
        if writingVirtual {
            writingVirtual = false
            let verified = isVirtual && !isDesktopHome && turn & 0x080000 != 0
            show(Toast(message: L(verified ? "desktop.written" : "desktop.unverified"), isError: !verified))
        }
        if virtualRequested == isVirtual {
            switchingDisplay = false
            displayDeadline = nil
            phoneMayHaveChanged()
        }
        if hasVideo { sendGeometry() }
    }

    /// Order matters: lift fingers, close touch, then stop capture, because that drops the phone off USB.
    func stopMirroring() {
        resetDisplay()
        closeAgent()
        cancelInput()
        cancelImageSetup()
        controlRetry = nil
        guard isCapturing else { return }
        isCapturing = false
        isStoppingCapture = true
        let controlWasOpen = control == .ready || control == .connecting
        // The picture first: an outside agent would read the other two as a connection that broke and comes back.
        frameSize = nil
        capture = .idle
        control = .closed
        fps = 0
        askingForCamera = false
        send(.disconnect)
        controlClosed = Deadline(after: controlWasOpen ? 1 : 0) { [weak self] in self?.stopSource() }
    }

    private func stopSource() {
        controlClosed = nil
        captureStopped = Deadline(after: 5) { [weak self] in self?.sourceStopped() }
        Task {
            await finishRecording()
            runningSource.stop { [weak self] in onMain { [weak self] in self?.captureStopped?.fire() } }
        }
    }

    private func sourceStopped() {
        captureStopped = nil
        pipeline.reset()
        isStoppingCapture = false
        advance()
    }

    /// The user may come back from System Settings with a permission granted.
    func appBecameActive() {
        if capture == .failed(.cameraDenied), AVCaptureDevice.authorizationStatus(for: .video) == .authorized {
            reconnect()
        }
        if case .failed(let error) = bar.state, error.code == .microphone, microphoneWasDenied,
           microphoneStatus() == .authorized {
            microphoneWasDenied = false
            agent(.retry)
        }
        lookForInstalledAdb()
        refreshLimits()
    }

    // MARK: Touch channel

    func connectControl() {
        guard isCapturing, hasVideo, let id = selectedID else { return }
        if case .failed = helperStatus { return adoptControl(Self.touchFailed) }
        controlRetry = nil
        if case .failed = imageSetup { imageSetup = nil }
        control = .connecting
        sendGeometry()
        send(.connect(udid: id))
    }

    /// Recheck and Retry in the banner. Video goes on.
    func recheckControl() {
        controlAttempts = 0
        guard case .failed = helperStatus else { return connectControl() }
        control = .connecting
        restartHelper()   // its hello connects touch
    }

    private func sendGeometry() {
        guard let frameSize else { return }
        let (width, height) = (Int(frameSize.width), Int(frameSize.height))
        send(isAndroid ? .screenGeometry(width: width, height: height, turn: turn)
                       : .geometry(width: width, height: height))
    }

    func controlChanged(_ state: ControlState) {
        if state == .closed { controlClosed?.fire() }
        guard isCapturing, hasVideo else { return }
        if state != .ready { cancelInput() }
        switch state {
        case .closed, .unavailable(.deviceGone, _): retryControl()
        case .connecting, .unavailable: adoptControl(state)
        case .ready:
            controlReadySince = uptime()
            showsTouchHint = false
            if gate == .touch { gate = nil }
            adoptControl(.ready)
            if options.demoAI, bar.state == .closed { openAgent() }
        }
    }

    func adoptControl(_ state: ControlState) {
        controlRetry = nil
        if case .unavailable = state { controlBannerHidden = false }
        control = state
    }

    private func retryControl() {
        if let since = controlReadySince, uptime() - since > Self.stableControlSeconds { controlAttempts = 0 }
        controlReadySince = nil
        // A lost picture comes back through `captureChanged`, which connects again.
        guard isLive else { control = .closed; return }
        guard controlAttempts < Self.controlRetryDelays.count else {
            return adoptControl(Self.touchFailed)
        }
        control = .connecting
        controlRetry = Deadline(after: Self.controlRetryDelays[controlAttempts]) { [weak self] in self?.connectControl() }
        controlAttempts += 1
    }
}
