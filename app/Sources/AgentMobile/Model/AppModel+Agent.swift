import AVFoundation
import AppKit
import MirrorKit

struct Account: Equatable {
    var isSignedIn: Bool
    var email: String?
    var plan: String?
}

/// What still has to happen before the AI bar can open. The first two are popovers, the others sheets.
enum AgentGate: Equatable { case macOS, touch, signIn, consent }

enum SignInState: Equatable {
    case idle, opening
    case waiting(URL)
    case failed(String)
}

struct MicPress {
    /// Shorter presses toggle the microphone, longer ones are push-to-talk.
    static let holdSeconds: TimeInterval = 0.25
    var since: TimeInterval
    var wasOn: Bool
}

extension AppModel {
    static let consentKey = "SkydiveConsentGiven"
    /// Another phone, another screen: asked once more.
    static let androidConsentKey = "SkydiveConsentGiven.Android"
    private var consentKey: String { isAndroid ? Self.androidConsentKey : Self.consentKey }

    var agentIsBusy: Bool {
        switch bar.state {
        case .working, .acting: return true
        default: return false
        }
    }

    // MARK: Opening

    /// Skydive button and Cmd+K. Asks for one missing thing at a time.
    func openAgent() {
        guard !switchingDisplay else { return }
        showsDesktopGuide = false
        if isVirtual && !verifiedVirtualApp {
            return show(Toast(message: L("desktop.restricted")))
        }
        guard bar.state == .closed else { return returnToBar() }
        // Without a picture there is no button to show a gate at. The picture is the first thing missing.
        if setupCard == .ready, let selectedID { return connect(selectedID) }
        if proxyChanged { restartHelperForProxy() }
        gate = nextGate()
        switch gate {
        case nil:
            agent(.open)
            focusBar()
        case .touch: controlBannerHidden = false
        case .signIn: startSignIn()
        case .macOS, .consent: break
        }
    }

    private func nextGate() -> AgentGate? {
        let skipsAccountGates = options.demoAI
        if !skipsAccountGates, !macOSRunsSkydive() { return .macOS }
        if control != .ready || !isLive { return .touch }
        if skipsAccountGates { return nil }
        if account?.isSignedIn != true { return .signIn }
        if isVirtual { return virtualConsent ? nil : .consent }
        return defaults.bool(forKey: consentKey) ? nil : .consent
    }

    private func returnToBar() {
        if bar.state == .paused { agent(.resume) }
        focusBar()
    }

    func giveConsent() {
        if isVirtual { virtualConsent = true } else { defaults.set(true, forKey: consentKey) }
        openAgent()
    }

    func closeAgent() {
        virtualConsent = false
        micPress = nil
        prompt = ""
        guard bar.state != .closed else { return }
        agent(.close)
        if focus == .bar { focus = .none }
    }

    // MARK: Sign-in

    func startSignIn() {
        gate = .signIn
        signIn = .opening
        if proxyChanged { restartHelperForProxy() }
        // A helper that is still starting gets it after its hello.
        if helperStatus == .running { send(.login) }
    }

    func cancelSignIn() {
        if signIn != .idle { send(.loginCancel) }
        signIn = .idle
        gate = nil
    }

    func openSignInPage() {
        if case .waiting(let url) = signIn { NSWorkspace.shared.open(url) }
    }

    func signOut() {
        showsLimits = false
        closeAgent()
        send(.logout)
    }

    func loginChanged(_ event: LoginEvent) {
        guard signIn != .idle else { return }
        switch event {
        case .waiting(let url):
            signIn = .waiting(url)
            openSignInPage()
        case .failed(let message): signIn = .failed(message)
        case .cancelled:
            signIn = .idle
            gate = nil
        case .done:
            signIn = .idle
            account = account.map { Account(isSignedIn: true, email: $0.email, plan: $0.plan) }
                ?? Account(isSignedIn: true)
            NSApp.activate()
            continueAfterSignIn()
        }
    }

    private func continueAfterSignIn() {
        gate = nil
        guard bar.state == .closed else { return agent(.retry) }
        openAgent()
    }

    // MARK: State machine

    func agent(_ input: AIBarMachine.Input) {
        let before = bar.state
        let wasStreaming = bar.isStreaming
        let effects = bar.handle(input, now: uptime())
        // First, so that Skydive and an outside agent never both drive the phone.
        if (before == .closed) != (bar.state == .closed) { tellOutside(.skydive(isOpen: bar.state != .closed)) }
        effects.forEach(perform)
        syncEncoder()
        if bar.state != before { logTransition(from: before) }
        if bar.isStreaming != wasStreaming { readLimits() }
        barTimer = bar.nextDeadline.map { due in
            Deadline(after: due - uptime()) { [weak self] in self?.agent(.tick) }
        }
    }

    private func perform(_ effect: AIBarMachine.Effect) {
        switch effect {
        case .start: startSession()
        case .stop: send(.agentStop)
        case .send(let text): send(.agentText(text))
        case .setMic(let on): send(.agentMic(on))
        case .halt: send(.agentHalt)
        case .pause: send(.agentPause)
        case .resume: send(.agentResume)
        }
    }

    /// An Android phone encodes the picture for Skydive itself, and the helper asks it to.
    private func startSession() {
        guard isAndroid else { return video.beginSession() }
        guard let frameSize else { return }
        send(.agentStart(width: Int(frameSize.width), height: Int(frameSize.height)))
    }

    /// Frames are encoded only while a session needs them. Before `streaming` they stay in the helper.
    private func syncEncoder() {
        guard !isAndroid else { return }
        let wanted = bar.isStreaming || bar.state == .connecting
        guard wanted != isEncoding else { return }
        isEncoding = wanted
        if wanted { video.open() } else { video.close() }
    }

    // MARK: Bar actions

    func submitPrompt() {
        let text = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, case .ready = bar.state else { return }
        activity.add(.prompt(text))
        prompt = ""
        agent(.submit(text))
    }

    /// Esc while the bar owns the keyboard. False lets the key through.
    func escape() -> Bool {
        switch bar.state {
        case .closed, .paused: return false
        case .ready where !prompt.isEmpty: prompt = ""
        case .ready, .connecting, .failed: closeAgent()
        case .working, .acting: agent(.halt)
        case .listening: agent(.setMic(false))
        }
        return true
    }

    /// The right button of the error state.
    func fixAgentError(_ error: AgentError) {
        switch error.code {
        case .signedOut: startSignIn()
        case .microphone: openSystemSettings("com.apple.preference.security?Privacy_Microphone")
        default: retryAgent()
        }
    }

    /// A new proxy needs a new helper, and that one has to connect touch first.
    private func retryAgent() {
        guard proxyChanged else { return agent(.retry) }
        agent(.close)
        openAgent()
    }

    func openSystemSettings(_ pane: String) {
        URL(string: "x-apple.systempreferences:\(pane)").map { _ = NSWorkspace.shared.open($0) }
    }

    // MARK: Microphone

    var micIsAvailable: Bool {
        switch bar.state {
        case .ready, .listening, .paused: return true
        case .closed, .connecting, .working, .acting, .failed: return bar.micOn
        }
    }

    func micPressed() {
        guard micPress == nil else { return }
        micPress = MicPress(since: uptime(), wasOn: bar.micOn)
        if !bar.micOn { turnMicOn() }
    }

    func micReleased() {
        guard let press = micPress else { return }
        micPress = nil
        if press.wasOn || uptime() - press.since >= MicPress.holdSeconds { agent(.setMic(false)) }
    }

    func toggleMic() {
        if bar.micOn { agent(.setMic(false)) } else { turnMicOn() }
    }

    private func turnMicOn() {
        if bar.state == .paused { agent(.resume) }
        switch microphoneStatus() {
        case .authorized: agent(.setMic(true))
        case .notDetermined: requestMicrophone()
        default: microphoneDenied()
        }
    }

    /// The prompt takes the mouse away, so the press that caused it counts as a click.
    private func requestMicrophone() {
        micPress = nil
        AVCaptureDevice.requestAccess(for: .audio) { [weak self] granted in
            onMain { [weak self] in
                guard let self, self.bar.state != .closed else { return }
                if granted { self.agent(.setMic(true)) } else { self.microphoneDenied() }
            }
        }
    }

    private func microphoneDenied() {
        micPress = nil
        microphoneWasDenied = true
        agent(.micDenied)
    }

    // MARK: Helper events

    /// Also while the bar is closed: the machine waits for the old session to end.
    func sessionChanged(_ event: AgentSessionEvent) {
        agent(.session(event))
    }

    func actionChanged(_ name: AgentActionName, _ status: AgentActionStatus) {
        agent(.action(name, status))
        activity.update(name, status)
    }

    func safetyChanged(_ active: Bool) {
        agent(.safety(active))
        if active { activity.add(.safety) }
    }

    private func logTransition(from before: AIBarMachine.State) {
        switch bar.state {
        case .ready where before == .connecting:
            activity.add(.connected)
            if inspectorIsVisible { inspectorTab = .activity }
        case .paused: activity.add(.paused)
        case .failed(let error):
            activity.add(.failed(error))
            if error.code == .rateLimited { readLimits() }
        case .closed: activity.add(.disconnected)
        default: break
        }
    }
}
