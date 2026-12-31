import AVFoundation
import AppKit
import MirrorKit
import Observation
import os

/// The one owner of the helper process, the capture source, the frame pipeline, the AI bar and the outside agent.
/// Who is mirrored is in AppModel+Connecting, how in +Mirroring, what touch on an iPhone needs in +DeveloperImage, the way to Android phones in +Adb, input in +Input, the AI bar in +Agent, agents of other programs in +Outside, +OutsideEyes, +OutsideAsks and +OutsideFiles, files in +Files.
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
    var wantsMirror = false { didSet { phoneMayHaveChanged() } }
    /// Another phone that the user looks at while this one is mirrored.
    var inspectedID: String?
    /// Plugged in while nothing was mirrored, and nobody has clicked it yet.
    var freshIDs: Set<String> = []
    var connectQuestion: Device?
    var connectVirtual: Bool?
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
    var capture = CaptureState.idle { didSet { phoneMayHaveChanged() } }
    var control = ControlState.closed { didSet { phoneMayHaveChanged() } }
    /// Nil exactly while there is no picture.
    var frameSize: CGSize? { didSet { keepMacAwake(hasVideo); phoneMayHaveChanged() } }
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

    // Outside agent
    var outside = OutsideAgent(buttons: .init(stop: L("bar.stop"), goOn: L("outside.continue"), disconnect: L("menu.disconnect")))
    /// Everybody who came through `agent-mobile mcp` and is still there, by connection.
    var agentClients: [Int: OutsideAgent.Client] = [:]
    var showsPausedPill = false
    /// Whether the person wants to see all of a help card. Without it, `isFolded` decides.
    var helpChoice: (handoff: String, isFolded: Bool)?
    /// Behind the card that asks for an installation.
    var askWork: AskWork?
    /// Set only in the menu, never stored. See +OutsideFiles.
    var sharedFolder: SharedFolder?
    var agentMayUseShell = false

    // Allowances of the ChatGPT plan
    var limits: PlanLimits?
    var limitsFailed = false
    var showsLimits = false
    /// Moves once a minute, so that a reading grows old on screen.
    var limitsClock = Date()
    @ObservationIgnored var limitsTimer: Deadline?

    // The way in for outside agents
    /// Of the agent that is connected now, as it calls itself.
    var outsideAgentName: String?
    var showsMcp = false
    /// Just copied, so its button says so.
    var copiedMcp: McpClient?
    @ObservationIgnored var copiedMcpTimer: Deadline?
    @ObservationIgnored var findMcpTool = { McpTool.find() }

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
    var turn = 0
    /// Per Android phone, independent of whether plugging it in starts a mirror.
    var autoVirtual: [String: Bool] = [:] { didSet { defaults.set(autoVirtual, forKey: Self.autoVirtualKey) } }
    var virtualScreenAvailable = false
    var virtualRequested = false
    var switchingDisplay = false
    var showsDesktopGuide = false
    var keyboard: KeyboardSetup?
    /// Phones whose user does not want to be asked for it.
    var keyboardDeclined: [String: Bool] = [:] { didSet { defaults.set(keyboardDeclined, forKey: Self.keyboardDeclinedKey) } }
    var virtualConsent = false
    var asksToCloseDesktop = false
    var asksToShowPhone = false
    var desktopFilter = ""
    var desktopText = ""
    var writingVirtual = false
    @ObservationIgnored var displayDeadline: Deadline?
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
    /// The agent that started the recording that runs. Nil: the person did.
    @ObservationIgnored var recordingOwner: Int?
    /// Closes the file of the last one.
    @ObservationIgnored var recordingEnd: Task<Void, Never>?
    @ObservationIgnored var agentRecording: AgentRecording?
    @ObservationIgnored var toastTimer: Deadline?

    // Outside agent
    @ObservationIgnored var agentSocket: AgentSocket?
    @ObservationIgnored var outsideCalls: [UInt64: OutsideCall] = [:]
    @ObservationIgnored var lastOutsideID: UInt64 = 0
    @ObservationIgnored var readyCheck: UInt64?
    /// What the agent saw of the picture without controls.
    @ObservationIgnored var words = ScreenText()
    /// What the helper last said is wrong with the Runner on the phone in the picture.
    @ObservationIgnored var runnerProblem: ToolError?
    /// The last card with a yes and a no.
    @ObservationIgnored var questionCameUp: TimeInterval = 0
    @ObservationIgnored var outsideTimer: Deadline?
    @ObservationIgnored var pausedPillTimer: Deadline?
    /// Also asked on the queue of the socket.
    @ObservationIgnored var outsideDisplaySince: TimeInterval = 0
    @ObservationIgnored var outsideClock: @Sendable () -> TimeInterval = uptime
    @ObservationIgnored var appIsInFront = { NSApp.isActive }
    @ObservationIgnored var callPerson = PersonCall.send
    @ObservationIgnored var withdrawCall = PersonCall.withdraw
    @ObservationIgnored var copies = PrivateCopies()
    @ObservationIgnored var pickFolder = FolderPanel.ask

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
        autoVirtual = defaults.dictionary(forKey: Self.autoVirtualKey) as? [String: Bool] ?? [:]
        keyboardDeclined = defaults.dictionary(forKey: Self.keyboardDeclinedKey) as? [String: Bool] ?? [:]
        masksDetails = defaults.bool(forKey: Self.masksDetailsKey)
        connectPipeline()
    }

    private func connectPipeline() {
        source.onFrame = { [pipeline] in pipeline.consume($0, at: $1) }
        android.onFrame = { [pipeline] in pipeline.consume($0, at: $1) }
        android.onTurn = { [weak self] turn in onMain { [weak self] in self?.pictureTurned(turn) } }
        android.send = { [weak self] command in onMain { [weak self] in self?.sendDisplayCommand(command) } }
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
        client.onEvent = { [weak self, pipeline] event in
            // When a busy main thread gets to it, the picture may show already what the finger did.
            let moment = event.isAgentLanding ? pipeline.moment : nil
            onMain { [weak self] in if self?.helperRun == run { self?.handle(event, moment) } }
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
        phoneMayHaveChanged()
        // An agent still gets to know what is wrong.
        openAgentSocket(version: Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "")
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
        // The next helper knows nothing of a finger that this one had down.
        agentTouched(.cancel, .zero)
        tellOutside(.helperGone)
        cancelImageSetup()
        controlRetry = nil
        control = .closed
        controlClosed?.fire()
        guard bar.state != .closed else { return }
        agent(.session(.closed(AgentError(code: .service, message: "helper exited"))))
    }

    private func helloReceived(protocolVersion: Int, version: String) {
        helloTimeout = nil
        guard protocolVersion == helperProtocolVersion else { return helperFailed(.incompatible) }
        helperStatus = .running
        helperRunningSince = uptime()
        phoneMayHaveChanged()
        openAgentSocket(version: version)
        if signIn == .opening { send(.login) }
        // The picture of an Android phone came through the last helper. Touch follows it.
        if isAndroid { return android.helperStarted() }
        if isCapturing, frameSize != nil { connectControl() }
    }

    private func handle(_ event: HelperEvent, _ moment: FrameMoment?) {
        switch event {
        case .hello(let number, let version, let virtualScreen):
            virtualScreenAvailable = virtualScreen
            helloReceived(protocolVersion: number, version: version)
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
        case .virtualWait(let target):
            if borrowsFocus && !switchingDisplay && turn == target {
                show(Toast(message: L("desktop.waiting"), isWaiting: true))
            }
        case .keyboard(let id, let state, let error): keyboardAnswered(on: id, state: state, error: error)
        case .pasteRefused: show(Toast(message: L("toast.paste.refused"), isError: true))
        case .outsideResult(let id, let grant, let result): outsideResult(id, grant, result)
        case .outsideRevoked(let grant): tellOutside(.revoked(grant))
        case .outsideTouch(let grant, let phase, let x, let y): outsideTouched(grant, phase, CGPoint(x: x, y: y), moment)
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
        closeAgentSocket()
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
