import AVFoundation
import AppKit
import MirrorKit
import Observation
import os

/// The one owner of the helper process, the capture source, the frame pipeline and the AI bar.
/// Who is mirrored is in AppModel+Connecting, how in +Mirroring, what touch on an iPhone needs in +DeveloperImage, the way to Android phones in +Adb, input in +Input, the AI bar in +Agent, files in +Files.
@MainActor
@Observable
final class AppModel {
    enum HelperStatus: Equatable { case starting, running, failed(HelperProblem) }
    enum HelperProblem: Equatable { case missing, crashed, incompatible }
    enum KeyFocus: Equatable { case none, phone, bar }
    enum InspectorTab: Equatable { case info, activity }

    /// A helper that ran this long may crash again without counting as broken.
    static let stableHelperSeconds: TimeInterval = 10

    let options: LaunchOptions
    let pipeline = FramePipeline()

    // Devices and mirroring
    var helperStatus = HelperStatus.starting
    var devices: [Device] = []
    /// The phone on the stage. Without `wantsMirror` it is only looked at.
    var selectedID: String?
    var wantsMirror = false
    /// Another phone that the user looks at while this one is mirrored.
    var inspectedID: String?
    /// Plugged in while nothing was mirrored, and nobody has clicked it yet.
    var freshIDs: Set<String> = []
    var connectQuestion: Device?
    var dontAskAgain = false
    /// By device ID: starts when plugged in, or never asks. A phone that is missing here is asked about.
    var autoMirror: [String: Bool] = [:] { didSet { defaults.set(autoMirror, forKey: Self.autoMirrorKey) } }
    /// Nil unless an Android phone is plugged in that only a running adb server can list.
    var adb: AdbState?
    var showsAdbHelp = false
    /// The selected phone while it is briefly off USB.
    var missingDevice: Device?
    /// The user asked for the Trust dialog and there is no answer yet.
    var isPairing = false
    var capture = CaptureState.idle
    var control = ControlState.closed
    /// Nil exactly while there is no picture.
    var frameSize: CGSize? { didSet { keepMacAwake(hasVideo) } }
    var fps = 0.0
    var askingForCamera = false
    var controlBannerHidden = false
    var showsTouchHint = false
    /// Nil unless the user asked for the developer disk image.
    var imageSetup: ImageSetup?
    var asksForDownload = false

    // Window
    var showsSidebar = true
    var showsInspector = true
    /// The window is too narrow for an inspector column; it opens as a popover instead.
    var isNarrow = false
    var showsInspectorPopover = false
    var showsBezel = true
    /// Stars in place of what the window tells about the phone and the account.
    var masksDetails = false { didSet { defaults.set(masksDetails, forKey: Self.masksDetailsKey) } }
    var inspectorTab = InspectorTab.info
    /// Nil fits the phone into the stage. 1 shows phone points as Mac points.
    var zoom: CGFloat?
    var fitScale: CGFloat = 1
    var focus = KeyFocus.none
    var toast: Toast?
    var recordingSeconds: Int?

    // AI bar
    var bar = AIBarMachine()
    var prompt = ""
    var gate: AgentGate?
    var account: Account?
    var signIn = SignInState.idle
    var activity = ActivityLog()

    // Allowances of the ChatGPT plan
    var limits: PlanLimits?
    var limitsFailed = false
    var showsLimits = false
    /// Moves once a minute, so that a reading grows old on screen.
    var limitsClock = Date()
    @ObservationIgnored var limitsTimer: Deadline?

    @ObservationIgnored let source: FrameSource
    @ObservationIgnored let android: AndroidSource
    @ObservationIgnored let video: AgentVideoLink
    @ObservationIgnored weak var screen: PhoneScreenNSView?
    @ObservationIgnored weak var window: NSWindow?
    @ObservationIgnored let defaults: UserDefaults
    @ObservationIgnored let clipboard: NSPasteboard
    @ObservationIgnored let output: OutputFolder
    @ObservationIgnored let logger = Logger(subsystem: "AgentMobile", category: "app")

    // Helper process
    @ObservationIgnored private var helper: HelperClient?
    @ObservationIgnored private var helperRun = 0
    @ObservationIgnored private var helperRestarts = 0
    @ObservationIgnored var helperRunningSince: TimeInterval?
    @ObservationIgnored private var helperEnvironment: [String: String] = [:]
    @ObservationIgnored var systemProxy = HelperEnvironment.systemProxy
    @ObservationIgnored var macOSRunsSkydive = { SkydiveRequirement.isMet() }
    @ObservationIgnored private var helloTimeout: Deadline?
    @ObservationIgnored private var helperStopped: Deadline?
    @ObservationIgnored private var shutDownLimit: Timer?
    @ObservationIgnored var isShuttingDown = false

    // Mirroring
    @ObservationIgnored var captureRun = 0
    @ObservationIgnored var isCapturing = false
    @ObservationIgnored var isStoppingCapture = false
    @ObservationIgnored var controlAttempts = 0
    @ObservationIgnored var controlReadySince: TimeInterval?
    @ObservationIgnored var missingTooLong = false
    @ObservationIgnored var missingGrace: Deadline?
    @ObservationIgnored var pairingTimeout: Deadline?
    @ObservationIgnored var controlRetry: Deadline?
    @ObservationIgnored var controlClosed: Deadline?
    @ObservationIgnored var captureStopped: Deadline?
    /// The one that was started last.
    @ObservationIgnored var runningSource: FrameSource
    /// Which turn of an Android phone the picture shows. An iPhone is asked by the helper.
    @ObservationIgnored var turn = 0
    @ObservationIgnored var knownIDs: Set<String> = []
    @ObservationIgnored var departures: [String: Deadline] = [:]
    /// Just plugged in and allowed to start by themselves.
    @ObservationIgnored var starters: Set<String> = []
    @ObservationIgnored var androidGrace: Deadline?

    // adb
    @ObservationIgnored var androidUSB: AndroidUSB?
    /// Serial numbers, which are also the device IDs.
    @ObservationIgnored var usbAndroids: Set<String> = []
    @ObservationIgnored var adbWait: Deadline?
    @ObservationIgnored var adbIsRunning: () async -> Bool = { await AdbServer.isRunning() }
    @ObservationIgnored var findAdb: () -> URL? = { AdbServer.locate() }
    @ObservationIgnored var startAdbServer: (URL) async -> Bool = { await AdbServer.start($0) }
    @ObservationIgnored private var awake: NSObjectProtocol?

    // Developer disk image
    @ObservationIgnored var developerImage = DeveloperImage()
    @ObservationIgnored var imageDownload: Task<Void, Never>?

    // Input
    @ObservationIgnored var fingerIsDown = false
    @ObservationIgnored var lastTouch = CGPoint.zero
    @ObservationIgnored var heldKeys: Set<UInt16> = []
    @ObservationIgnored var scrollGesture = ScrollGesture()
    @ObservationIgnored var scrollTravel = 0.0
    @ObservationIgnored var scrollWaitsForTravel = false
    @ObservationIgnored var lastWheel: TimeInterval = 0
    @ObservationIgnored var scrollTimer: Deadline?
    @ObservationIgnored var touchHintTimer: Deadline?
    @ObservationIgnored var saidWhichKeys = false

    // AI bar and files
    @ObservationIgnored var barTimer: Deadline?
    @ObservationIgnored var isEncoding = false
    @ObservationIgnored var micPress: MicPress?
    @ObservationIgnored var microphoneStatus: () -> AVAuthorizationStatus
    /// macOS refused, so a permission granted in System Settings changes something.
    @ObservationIgnored var microphoneWasDenied = false
    @ObservationIgnored var recordingClock: Timer?
    @ObservationIgnored var toastTimer: Deadline?

    init(options: LaunchOptions, source: FrameSource? = nil, defaults: UserDefaults = .standard,
         clipboard: NSPasteboard = .general, output: OutputFolder = OutputFolder(),
         android: AndroidSource = AndroidCapture()) {
        self.options = options
        self.defaults = defaults
        self.clipboard = clipboard
        self.output = output
        let source = source ?? (options.demo ? SyntheticSource() : ScreenCapture())
        self.source = source
        self.android = android
        runningSource = source
        microphoneStatus = { options.demo ? .authorized : AVCaptureDevice.authorizationStatus(for: .audio) }
        video = AgentVideoLink(pipeline: pipeline)
        autoMirror = defaults.dictionary(forKey: Self.autoMirrorKey) as? [String: Bool] ?? [:]
        masksDetails = defaults.bool(forKey: Self.masksDetailsKey)
        connectPipeline()
    }

    private func connectPipeline() {
        source.onFrame = { [pipeline] in pipeline.consume($0, at: $1) }
        android.onFrame = { [pipeline] in pipeline.consume($0, at: $1) }
        android.onTurn = { [weak self] turn in onMain { [weak self] in self?.pictureTurned(turn) } }
        android.send = { [weak self] command in onMain { [weak self] in self?.send(command) } }
        pipeline.onSize = { [weak self] width, height in
            onMain { [weak self] in self?.frameSizeChanged(CGSize(width: width, height: height)) }
        }
        pipeline.onStats = { [weak self] fps in onMain { [weak self] in self?.fps = fps } }
        pipeline.onRecordingFailed = { [weak self] in
            onMain { [weak self] in Task { await self?.finishRecording() } }
        }
    }

    /// Watching the phone or the AI gives the Mac no input, and a sleeping Mac loses both.
    private func keepMacAwake(_ isOn: Bool) {
        guard isOn != (awake != nil) else { return }
        awake.map(ProcessInfo.processInfo.endActivity)
        awake = isOn ? ProcessInfo.processInfo.beginActivity(
            options: [.userInitiated, .idleDisplaySleepDisabled], reason: "Mirroring an iPhone") : nil
    }

    // MARK: Helper process

    func startHelper() {
        helperRun += 1
        let run = helperRun
        guard let executable = HelperLocator.locate() else { return helperFailed(.missing) }
        helperEnvironment = wantedHelperEnvironment
        helperRunningSince = nil
        let client = HelperClient(executable: executable, arguments: options.demo ? ["--simulate"] : [],
                                  environment: helperEnvironment)
        client.onEvent = { [weak self] event in
            onMain { [weak self] in if self?.helperRun == run { self?.handle(event) } }
        }
        client.onExit = { [weak self] status in
            onMain { [weak self] in if self?.helperRun == run { self?.helperExited(status) } }
        }
        helperStatus = .starting
        helper = client
        video.helper = client
        helloTimeout = Deadline(after: 10) { [weak self] in self?.helperFailed(.crashed) }
        do { try client.start() } catch { helperFailed(.crashed) }
    }

    /// From the card button. Gives the helper a fresh chance.
    func restartHelper() {
        helperRestarts = 0
        startHelper()
    }

    func send(_ command: HelperCommand) { helper?.send(command) }

    private var wantedHelperEnvironment: [String: String] {
        HelperEnvironment.make(from: ProcessInfo.processInfo.environment, systemProxy: systemProxy())
    }

    var proxyChanged: Bool { helperStatus == .running && helperEnvironment != wantedHelperEnvironment }

    /// The proxy is fixed for the life of a helper. `helperExited` starts the next one, which connects touch again.
    func restartHelperForProxy() {
        helperRestarts = 0
        helperStatus = .starting
        controlLostWithHelper()
        helper?.stop()
    }

    private func helperFailed(_ problem: HelperProblem) {
        helperRun += 1   // drops late events of this process
        helloTimeout = nil
        helper?.stop()
        helper = nil
        helperStatus = .failed(problem)
        controlLostWithHelper()
        if hasVideo { adoptControl(Self.touchFailed) }
    }

    private func helperExited(_ status: Int32) {
        if let helperStopped { return helperStopped.fire() }
        logger.error("helper exited with status \(status)")
        if let since = helperRunningSince, uptime() - since > Self.stableHelperSeconds { helperRestarts = 0 }
        guard helperRestarts == 0 else { return helperFailed(.crashed) }
        helperRestarts += 1
        controlLostWithHelper()
        startHelper()
    }

    private func controlLostWithHelper() {
        cancelInput()
        cancelImageSetup()
        controlRetry = nil
        control = .closed
        controlClosed?.fire()
        guard bar.state != .closed else { return }
        agent(.session(.closed(AgentError(code: .service, message: "helper exited"))))
    }

    private func helloReceived(protocolVersion: Int) {
        helloTimeout = nil
        guard protocolVersion == helperProtocolVersion else { return helperFailed(.incompatible) }
        helperStatus = .running
        helperRunningSince = uptime()
        if signIn == .opening { send(.login) }
        // The picture of an Android phone came through the last helper. Touch follows it.
        if isAndroid { return android.helperStarted() }
        if isCapturing, frameSize != nil { connectControl() }
    }

    private func handle(_ event: HelperEvent) {
        switch event {
        case .hello(let version, _): helloReceived(protocolVersion: version)
        case .devices(let list): devicesChanged(list)
        case .control(let state): controlChanged(state)
        case .imageInstalled(let id, let error): imageInstalled(on: id, error: error)
        case .developerModeRevealed(_, let error): developerModeRevealed(error)
        case .account(let signedIn, let email, let plan):
            accountChanged(Account(isSignedIn: signedIn, email: email, plan: plan))
        case .limits(let windows): limitsRead(windows)
        case .login(let event): loginChanged(event)
        case .session(let event): sessionChanged(event)
        case .accepted: agent(.accepted)
        case .action(let name, let status): actionChanged(name, status)
        case .safety(let active): safetyChanged(active)
        case .agentTouch(let phase, let x, let y): agentTouched(phase, CGPoint(x: x, y: y))
        case .keyframeNeeded: pipeline.requestKeyframe()
        case .mic(let on, let error): agent(.mic(on: on, error: error))
        case .micLevel(let level): agent(.micLevel(level))
        case .screen(let state): android.handle(state)
        case .pasteRefused: show(Toast(message: L("toast.paste.refused"), isError: true))
        case .unknown: break
        }
    }

    // MARK: Quit

    /// Lifts everything, lets the helper exit and stops capture. Never longer than 2 s.
    func shutDown(completion: @escaping @MainActor () -> Void) {
        guard !isShuttingDown else { return }
        isShuttingDown = true
        // A run loop timer: the main queue stands still when quitting was itself started from it.
        let limit = Timer(timeInterval: 2, repeats: false) { _ in MainActor.assumeIsolated(completion) }
        RunLoop.main.add(limit, forMode: .common)
        shutDownLimit = limit
        closeAgent()
        cancelInput()
        send(.disconnect)
        Task {
            await finishRecording()
            await stopHelper()
            runningSource.stop { [weak self] in onMain { [weak self] in self?.shutDownLimit?.fire() } }
        }
    }

    private func stopHelper() async {
        guard let helper, case .running = helperStatus else { return }
        await withCheckedContinuation { exited in
            helperStopped = Deadline(after: 2) { exited.resume() }
            helper.stop()
        }
    }
}
