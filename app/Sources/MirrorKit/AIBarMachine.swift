import Foundation

/// State of the AI bar. Pure: feed it inputs with the current time, run the returned effects in
/// order, and send `.tick` at `nextDeadline`.
public struct AIBarMachine: Equatable, Sendable {
    public enum Note: Equatable, Sendable { case done, noAction, noMicrophone }
    public enum Activity: Equatable, Sendable { case action(AgentActionName), safety, skipped }

    public enum State: Equatable, Sendable {
        case closed, connecting
        case ready(Note?)
        /// A typed instruction was sent and no command has come back yet.
        case working
        case listening
        case acting(Activity)
        case paused
        /// There is no session. `retry` starts a new one.
        case failed(AgentError)
    }

    public enum Input: Equatable, Sendable {
        // From the user.
        case open, close, retry
        case submit(String)
        case setMic(Bool)
        case halt, resume, humanTouch, edited
        /// macOS refuses the microphone. The helper was never asked.
        case micDenied
        // From the helper.
        case session(AgentSessionEvent)
        case accepted
        case action(AgentActionName, AgentActionStatus)
        case safety(Bool)
        case mic(on: Bool, error: String?)
        case micLevel(Double)
        // From the clock.
        case tick
    }

    public enum Effect: Equatable, Sendable {
        case start, stop
        case send(String)
        case setMic(Bool)
        case halt, pause, resume
    }

    private enum Timing {
        static let connecting = 30.0
        static let working = 8.0
        static let actingDecay = 1.5
        static let stopSettle = 0.4
        static let skipped = 1.2
        static let done = 1.0
        static let hint = 3.5
        static let silence = 30.0
    }

    /// RMS, about -40 dBFS. Quieter than speech at a desk, louder than an idle microphone.
    private static let speechLevel = 0.01

    public private(set) var state = State.closed
    /// What the helper confirmed, not what was asked for.
    public private(set) var micOn = false
    public private(set) var level = 0.0
    public private(set) var nextDeadline: TimeInterval?

    /// The answer to `.setMic` that has not arrived yet.
    private var micRequest: Bool?
    /// The helper refuses commands until the next instruction. What still arrives is old news.
    private var halted = false
    /// An action succeeded since `acting` began.
    private var acted = false
    /// The session we stopped has not reported its end. Its events must not reach the next one.
    private var draining = false
    /// Connected but not ready yet: the picture is already on its way.
    private var uplinkOpen = false
    /// The service has been ready once in this session.
    private var serviceReady = false

    public init() {}

    /// True only while frames leave this Mac.
    public var isStreaming: Bool { isRunning || (state == .connecting && uplinkOpen) }

    /// The session takes instructions.
    private var isRunning: Bool {
        switch state {
        case .ready, .working, .listening, .acting: true
        case .closed, .connecting, .paused, .failed: false
        }
    }

    /// Opacity of the glow around the phone.
    public var glow: Double {
        if case .acting = state { return 0.9 }
        return isStreaming ? 0.4 : 0
    }

    public mutating func handle(_ input: Input, now: TimeInterval) -> [Effect] {
        switch input {
        case .open: return state == .closed ? start(now) : []
        case .close: return state == .closed ? [] : stop(then: .closed)
        case .retry:
            guard case .failed = state else { return [] }
            return start(now)
        case .submit(let text): return submit(text, now)
        case .setMic(let on): return requestMic(on)
        case .micDenied: return micDenied()
        case .halt: return halt()
        case .resume: return resume(now)
        case .humanTouch: return takeOver()
        case .edited:
            if case .ready = state { enter(.ready(nil)) }
            return []
        case .tick: return expire(now)
        case .session, .accepted, .action, .safety, .mic, .micLevel:
            return hear(input, now)
        }
    }
}

// MARK: - User

extension AIBarMachine {
    private mutating func start(_ now: TimeInterval) -> [Effect] {
        uplinkOpen = false
        serviceReady = false
        enter(.connecting, until: now + Timing.connecting)
        return [.start]
    }

    private mutating func stop(then next: State) -> [Effect] {
        if hasSession { draining = true }
        end(next)
        return [.stop]
    }

    /// Clear the text field only when the effects contain `.send`.
    private mutating func submit(_ raw: String, _ now: TimeInterval) -> [Effect] {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else { return [] }
        let effects: [Effect]
        switch state {
        case .ready, .listening: effects = [.send(text)]
        case .paused: effects = [.resume, .send(text)]
        case .closed, .connecting, .working, .acting, .failed: return []
        }
        halted = false
        enter(.working, until: now + Timing.working)
        return effects
    }

    /// Off is honoured while paused too: releasing push-to-talk must not leave the mic latched.
    private mutating func requestMic(_ on: Bool) -> [Effect] {
        guard on ? isRunning : hasSession, on != (micRequest ?? micOn) else { return [] }
        micRequest = on
        if on { halted = false }
        if state == .listening { nextDeadline = nil }
        return [.setMic(on)]
    }

    /// A running instruction goes on without the microphone.
    private mutating func micDenied() -> [Effect] {
        switch state {
        case .ready, .listening:
            return stop(then: .failed(AgentError(code: .microphone, message: "microphone access denied")))
        default:
            return []
        }
    }

    private mutating func halt() -> [Effect] {
        guard isRunning, !halted else { return [] }
        halted = true
        enter(.ready(nil))
        return [.halt] + requestMic(false)
    }

    private mutating func resume(_ now: TimeInterval) -> [Effect] {
        guard state == .paused else { return [] }
        halted = false
        if serviceReady { rest(nil, now) } else { enter(.connecting, until: now + Timing.connecting) }
        return [.resume]
    }

    /// Whenever the picture is being uploaded, also when the agent rests, was halted or has not started.
    private mutating func takeOver() -> [Effect] {
        guard isStreaming else { return [] }
        pause()
        return [.pause]
    }
}

// MARK: - Helper

extension AIBarMachine {
    private mutating func hear(_ input: Input, _ now: TimeInterval) -> [Effect] {
        guard !draining else {
            drain(input)
            return []
        }
        guard hasSession else { return [] }
        switch input {
        case .session(let event): return sessionChanged(event, now)
        case .action(let name, let status): actionChanged(name, status, now)
        case .safety(let active): safetyChanged(active, now)
        case .mic(let on, let error): micChanged(on, error, now)
        case .micLevel(let rms): levelChanged(rms, now)
        default: break  // `.accepted`: `working` began when the text was sent.
        }
        return []
    }

    /// The helper runs one session at a time, so `connecting` also proves that the old one is over.
    private mutating func drain(_ input: Input) {
        switch input {
        case .session(.closed), .session(.connecting): draining = false
        default: break
        }
    }

    private mutating func sessionChanged(_ event: AgentSessionEvent, _ now: TimeInterval) -> [Effect] {
        switch event {
        case .connecting:
            return []
        case .streaming:
            uplinkOpen = true
            return []
        case .ready:
            // The first one does not answer a resume, so it does not end a pause made while connecting.
            let answersResume = serviceReady
            serviceReady = true
            if state == .connecting || (state == .paused && answersResume) { rest(nil, now) }
            return []
        case .paused:
            pause()
            return []
        case .closed(let error?):
            end(.failed(error))
            return []
        case .closed(nil):
            // Without an error it was asked for. While connecting, that was the previous session.
            guard state != .connecting else { return [] }
            end(.closed)
            return [.stop]
        }
    }

    private mutating func actionChanged(_ name: AgentActionName, _ status: AgentActionStatus, _ now: TimeInterval) {
        guard isRunning, !halted else { return }
        if name == .stop { return settle(now) }
        if name == .unsupported || status == .skipped {
            return act(.skipped, until: now + Timing.skipped)
        }
        if status == .started { return act(.action(name)) }
        finish(succeeded: status == .done, now)
    }

    /// The agent says it is finished.
    private mutating func settle(_ now: TimeInterval) {
        switch state {
        case .working: rest(.noAction, now)
        case .acting(.skipped): break
        case .acting: nextDeadline = min(nextDeadline ?? .infinity, now + Timing.stopSettle)
        default: break
        }
    }

    /// Outside `acting` this is the tail of something halted or paused.
    private mutating func finish(succeeded: Bool, _ now: TimeInterval) {
        guard case .acting(let activity) = state else { return }
        if succeeded { acted = true }
        if activity != .safety { nextDeadline = nextDeadline ?? now + Timing.actingDecay }
    }

    private mutating func safetyChanged(_ active: Bool, _ now: TimeInterval) {
        guard isRunning, !halted else { return }
        if active { return act(.safety) }
        if state == .acting(.safety) { nextDeadline = now + Timing.actingDecay }
    }

    private mutating func micChanged(_ on: Bool, _ error: String?, _ now: TimeInterval) {
        let refused = error != nil && micRequest == true
        micOn = on
        if !on { level = 0 }
        if on == micRequest || error != nil { micRequest = nil }
        switch state {
        case .ready, .listening:
            // Typing still works without one, so the session goes on.
            if refused { return rest(.noMicrophone, now) }
            if on != (state == .listening) { rest(nil, now) }
        default:
            break  // A running instruction goes on without the microphone.
        }
    }

    private mutating func levelChanged(_ rms: Double, _ now: TimeInterval) {
        guard micOn, isRunning else { return }
        level = min(max(rms, 0), 1)
        if state == .listening, micRequest != false, level >= Self.speechLevel {
            nextDeadline = now + Timing.silence
        }
    }
}

// MARK: - Transitions

extension AIBarMachine {
    private var hasSession: Bool {
        switch state {
        case .closed, .failed: false
        default: true
        }
    }

    /// Every state has at most one timer, and entering a state replaces it.
    private mutating func enter(_ next: State, until deadline: TimeInterval? = nil) {
        state = next
        nextDeadline = deadline
    }

    /// Nothing to do for the agent. A live microphone must be visible, so it wins over the note.
    private mutating func rest(_ note: Note?, _ now: TimeInterval) {
        if micOn, micRequest != false { return enter(.listening, until: now + Timing.silence) }
        switch note {
        case .done: enter(.ready(.done), until: now + Timing.done)
        case .noAction, .noMicrophone: enter(.ready(note), until: now + Timing.hint)
        case nil: enter(.ready(nil))
        }
    }

    /// Without a deadline the activity lasts until the helper reports its end.
    private mutating func act(_ activity: Activity, until deadline: TimeInterval? = nil) {
        if case .acting = state {} else { acted = false }
        enter(.acting(activity), until: deadline)
    }

    private mutating func pause() {
        level = 0
        uplinkOpen = false
        enter(.paused)
    }

    private mutating func end(_ next: State) {
        micOn = false
        level = 0
        micRequest = nil
        halted = false
        enter(next)
    }

    private mutating func expire(_ now: TimeInterval) -> [Effect] {
        guard let nextDeadline, now >= nextDeadline else { return [] }
        switch state {
        case .connecting:
            return stop(then: .failed(AgentError(code: .network, message: "no answer from the service")))
        case .working: rest(.noAction, now)
        case .acting: rest(acted ? .done : nil, now)
        case .ready: enter(.ready(nil))
        case .listening: return requestMic(false)
        case .closed, .paused, .failed: break
        }
        return []
    }
}
