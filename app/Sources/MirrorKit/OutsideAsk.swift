import Foundation

/// The app that would come or go, as the helper read it from the file or from the phone.
public struct AppOnPhone: Equatable, Sendable {
    public var name: String
    public var id: String
    public var version: String?
    /// It is on the phone already.
    public var replaces: Bool

    public init(name: String, id: String, version: String? = nil, replaces: Bool = false) {
        self.name = name; self.id = id; self.version = version; self.replaces = replaces
    }
}

extension OutsideAgent {
    /// One `install_app` or `uninstall_app`. It has a life beside the calls and the grant: the agent goes on with other
    /// tools meanwhile, and whoever confirms on the phone takes over without ending it.
    public struct Ask: Equatable, Sendable {
        public enum Phase: Equatable, Sendable {
            /// Nobody was asked yet, because the file or the name may be wrong.
            case checking
            case asking(AppOnPhone)
            /// The person agreed. Somebody could have changed the file while they read the card.
            case agreed(AppOnPhone)
            /// The phone may ask the person as well.
            case underWay(AppOnPhone)
        }

        /// For the log and for whoever has to tidy up.
        public enum End: Equatable, Sendable { case done, failed, refused, interrupted }

        /// The `handoff_id` of the agent.
        public var id: String
        public var tool: AgentTool
        public var args: JSON
        public internal(set) var phase = Phase.checking
        var expires: TimeInterval

        public init(id: String, tool: AgentTool, args: JSON, expires: TimeInterval) {
            self.id = id; self.tool = tool; self.args = args; self.expires = expires
        }

        public var isUnderWay: Bool { if case .underWay = phase { true } else { false } }
        /// Nothing happened to the phone yet.
        var isOpen: Bool { !isUnderWay }
        /// What the person said yes to.
        public var agreedTo: AppOnPhone? {
            switch phase {
            case .agreed(let app), .underWay(let app): app
            case .checking, .asking: nil
            }
        }
    }

    /// The answer of an ask or a handoff that is over, for the agent that comes back with its number.
    struct KeptAnswer: Equatable, Sendable {
        var connection: Int
        var answer: AgentAnswer
        /// The same for as long as the person has the phone. They may have it back by the time the agent asks.
        var whilePaused: AgentAnswer
        var until: TimeInterval
    }

    enum AskTiming {
        /// Longer than the helper gives an installation.
        static let underWay = 660.0
        /// Reading a file, twice. Only a helper that hangs gets there.
        static let reading = 300.0
    }

    /// A card is on the stage that a person answers with yes or no.
    public var asksYesOrNo: Bool {
        if case .asking = ask?.phase { true } else { state == .asking }
    }

    // When the helper speaks of a takeover, it means that the grant was gone when the call came. So it did nothing.

    // MARK: From the call to the card

    mutating func beginAsk(_ call: Call, _ since: TimeInterval, _ now: TimeInterval) -> [Effect] {
        if let ask { return [.answer(call.id, .oneQuestion(ask))] }
        guard let tool = AgentTool(rawValue: call.tool) else { return [] }
        let begun = grant == nil ? begin() : []
        guard let grant else { return begun }
        handoffs += 1
        let ask = Ask(id: "h\(handoffs)", tool: tool, args: call.args, expires: now + AskTiming.reading)
        self.ask = ask
        pending = Pending(call: call, since: since, isForAsk: true)
        return begun + [.inspect(ask, grant: grant)]
    }

    mutating func inspected(_ id: String, _ result: Result<AppOnPhone, ToolError>, _ now: TimeInterval) -> [Effect] {
        guard let ask, ask.id == id, ask.phase == .checking else { return [] }
        switch result {
        case .success(let app):
            self.ask?.phase = .asking(app)
            self.ask?.expires = now + Timing.card
            return [.callPerson]
        case .failure(let error):
            let answer = AgentAnswer(.failed(error))
            return endAsk(.failed, answer.speaksOfTakeover ? .cutOff : answer, now)
        }
    }

    // MARK: The person

    mutating func agree(_ now: TimeInterval) -> [Effect] {
        guard case .asking(let app) = ask?.phase, problem == nil else { return [] }
        ask?.phase = .agreed(app)
        ask?.expires = now + AskTiming.reading
        return ask.map { [.recheck($0)] } ?? []
    }

    mutating func rechecked(_ id: String, _ error: ToolError?, _ now: TimeInterval) -> [Effect] {
        guard let asked = ask, asked.id == id, case .agreed(let app) = asked.phase else { return [] }
        if let error { return endAsk(.failed, AgentAnswer(.failed(error)), now) }
        if let problem { return endAsk(.interrupted, .phoneNotReady(problem).over(asked), now) }
        ask?.phase = .underWay(app)
        ask?.expires = now + AskTiming.underWay
        // The helper starts nothing without a grant. If the agent has none now, it does not get to use this one.
        let isBorrowed = grant == nil && state != .active
        let begun = grant == nil ? begin() : []
        guard let ask, let grant else { return begun }
        if isBorrowed { self.grant = nil }
        return begun + [.carryOut(ask, grant: grant)] + (isBorrowed ? [.rest(grant, handedOver: false)] : [])
    }

    mutating func decline(_ now: TimeInterval) -> [Effect] {
        guard case .asking = ask?.phase, let ask else { return [] }
        return endAsk(.refused, .declined(ask), whilePaused: .declined(ask, takenOverMeanwhile), now)
    }

    // MARK: How it ends

    mutating func carriedOut(_ id: String, _ answer: AgentAnswer, _ now: TimeInterval) -> [Effect] {
        guard let ask, ask.id == id, ask.isUnderWay else { return [] }
        guard case .done(_, let text) = answer.result else {
            return endAsk(.failed, answer.speaksOfTakeover ? .cutOff.over(ask) : answer, now)
        }
        return endAsk(.done, .handoff(id, "done", text), whilePaused: .handoff(id, "done", "\(text) \(takenOverMeanwhile)"), now)
    }

    /// The answer goes to the call that waits for it, and to every later one with this number.
    mutating func endAsk(_ end: Ask.End, _ answer: AgentAnswer, whilePaused: AgentAnswer? = nil, _ now: TimeInterval) -> [Effect] {
        guard let ask else { return [] }
        self.ask = nil
        keep(ask.id, answer, whilePaused: whilePaused, now)
        return [.askEnded(ask, end)] + settleAsk(isPaused ? whilePaused ?? answer : answer, now)
    }

    mutating func keep(_ id: String, _ answer: AgentAnswer, whilePaused: AgentAnswer? = nil, _ now: TimeInterval) {
        guard let client else { return }
        kept = kept.filter { now < $1.until }
        kept[id] = KeptAnswer(connection: client.id, answer: answer, whilePaused: whilePaused ?? answer, until: now + Timing.card)
    }

    /// While the helper reads, it needs the grant. After that nothing here depends on one.
    mutating func endInspection(_ answer: AgentAnswer, _ now: TimeInterval) -> [Effect] {
        ask?.phase == .checking ? endAsk(.interrupted, answer, now) : []
    }

    /// The agent gave up before anybody was asked. A card that is there stays, for when it comes back.
    mutating func forgetUnasked() -> [Effect] {
        guard let ask, ask.phase == .checking else { return [] }
        self.ask = nil
        return [.askEnded(ask, .interrupted)]
    }

    mutating func askLostWithHelper(_ now: TimeInterval) -> [Effect] {
        guard let ask else { return [] }
        return ask.isUnderWay ? endAsk(.failed, .unknownOutcome(ask.tool.rawValue), now) : endInspection(.cutOff, now)
    }

    mutating func askTookTooLong(_ now: TimeInterval) -> [Effect] {
        guard let ask else { return [] }
        switch ask.phase {
        case .checking, .agreed: return endAsk(.interrupted, .timeout(ask.tool.rawValue, mayHaveActed: false), now)
        case .asking: return endAsk(.refused, .nobodyAgreed(ask), now)
        case .underWay: return endAsk(.interrupted, .unknownOutcome(ask.tool.rawValue), now)
        }
    }

    mutating func stillWaitsForAsk(_ now: TimeInterval) -> [Effect] {
        ask.map { settleAsk(.stillAsks($0, meanwhile), now) } ?? []
    }

    /// What the agent can do beside waiting.
    private var meanwhile: String {
        if isPaused { return "The person took over the phone meanwhile, so no other tool works until they press \(buttons.goOn) in AgentMobile." }
        if case .handedOver = state { return "Every other tool waits until the person has done what you asked them for." }
        return AgentAnswer.otherToolsWork
    }

    private var takenOverMeanwhile: String {
        "The person took over the phone meanwhile. End your turn and tell them. They press \(buttons.goOn) in AgentMobile to let "
            + "you go on."
    }

    var isPaused: Bool { if case .paused = state { true } else { false } }

    private mutating func settleAsk(_ answer: AgentAnswer, _ now: TimeInterval) -> [Effect] {
        guard let pending, pending.isForAsk else { return [] }
        self.pending = nil
        quietSince = now
        return [.answer(pending.call.id, answer)]
    }
}

extension OutsideAgent.Call {
    var handoffID: String? {
        guard let tool = AgentTool(rawValue: tool), tool == .askHuman || tool.needsAgreement else { return nil }
        return args["handoff_id"]?.string
    }
}

// MARK: - What the agent reads

extension AgentAnswer {
    fileprivate static let otherToolsWork = "You can use other tools meanwhile."

    static func stillAsks(_ ask: OutsideAgent.Ask, _ meanwhile: String) -> AgentAnswer {
        handoff(ask.id, "waiting", "\(ask.progress) \(ask.howToWait) \(meanwhile)")
    }

    /// There is one card at a time, and one app at a time comes or goes.
    static func oneQuestion(_ ask: OutsideAgent.Ask) -> AgentAnswer {
        failed("CONSENT_PENDING", "This was not done, because an earlier \(ask.tool.rawValue) is not over. \(ask.progress) \(ask.howToWait) "
                   + otherToolsWork,
               data: ["handoff_id": .string(ask.id)])
    }

    /// For an ask that came to nothing, or the agent would go on trying with its number.
    func over(_ ask: OutsideAgent.Ask) -> AgentAnswer {
        guard case .failed(var error) = result else { return self }
        error.message += " This \(ask.tool.rawValue) is over, and \(ask.nothing). Call it without a handoff_id to ask the person again."
        return AgentAnswer(.failed(error))
    }

    static func declined(_ ask: OutsideAgent.Ask, _ next: String = "Find another way, or end your turn and tell them what is missing.") -> AgentAnswer {
        handoff(ask.id, "refused", "The person refused, so \(ask.nothing). Do not ask again for the same. \(next)")
    }

    static func nobodyAgreed(_ ask: OutsideAgent.Ask) -> AgentAnswer {
        failed("TIMEOUT", "Nobody answered within 10 minutes, so \(ask.nothing). End your turn and tell the person.",
               data: ["handoff_id": .string(ask.id)])
    }
}

extension OutsideAgent.Ask {
    fileprivate var nothing: String { tool == .installApp ? "nothing was installed" : "nothing was removed" }

    fileprivate var progress: String {
        switch phase {
        case .checking: return "AgentMobile is still reading what it is about."
        case .asking: return "The person has not answered yet, and \(nothing) so far."
        case .agreed: return "The person agreed, and AgentMobile makes sure that nothing has changed since they were asked."
        case .underWay where tool == .installApp:
            return "The person agreed and the app is being installed. The phone may ask as well: tell the person to tap "
                + "Install on the phone."
        case .underWay: return "The person agreed and the app is being removed."
        }
    }

    fileprivate var howToWait: String {
        "Call \(tool.rawValue) with the same \(tool == .installApp ? "path" : "name") and handoff_id “\(id)” to go on waiting."
    }
}
