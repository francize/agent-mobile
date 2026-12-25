import Foundation

/// An agent that came through `agent-mobile mcp`, and what it may do with the phone right now. Pure: feed it inputs
/// with the current time, run the returned effects in order, and send `.tick` at `nextDeadline`. See docs/mcp.md.
public struct OutsideAgent: Equatable, Sendable {
    public struct Client: Equatable, Sendable {
        /// Of its connection.
        public var id: Int
        /// What it says about itself.
        public var name: String
        public var launcher: String

        public init(id: Int, name: String, launcher: String) { self.id = id; self.name = name; self.launcher = launcher }
    }

    public struct Call: Equatable, Sendable {
        public var id: UInt64
        public var client: Client
        public var tool: String
        public var args: JSON

        public init(id: UInt64, client: Client, tool: String, args: JSON = [:]) {
            self.id = id; self.client = client; self.tool = tool; self.args = args
        }
    }

    /// Something that a person has to do on the phone.
    public struct Handoff: Equatable, Sendable {
        public var id: String
        public var reason: String
        /// The person has begun to do it in the picture.
        public internal(set) var touched = false
    }

    /// What the buttons of the window say. An agent repeats it to the person.
    public struct Buttons: Equatable, Sendable {
        public var stop: String
        public var goOn: String
        public var disconnect: String

        public init(stop: String = "Stop", goOn: String = "Continue", disconnect: String = "Disconnect") {
            self.stop = stop; self.goOn = goOn; self.disconnect = disconnect
        }
    }

    public enum State: Equatable, Sendable {
        case none
        /// The helper is asked whether it can work with this phone at all. The person sees nothing yet.
        case checking
        /// The card is on the stage that asks whether it may use the phone again. Only after the person stopped it.
        case asking
        case active
        /// Quiet for a while. It may not look, and goes on by itself if the person left the picture alone. `touched` also
        /// after a request for help that nobody answered.
        case standby(touched: Bool)
        /// Only the person lets it go on. `asked`: it came back after a while and waits for that.
        case paused(asked: Bool)
        case handedOver(Handoff)
    }

    public enum Input: Equatable, Sendable {
        // From the agent. A connection has one call at a time, the others wait in line since `at`.
        case call(Call, at: TimeInterval)
        case cancelled(UInt64)
        case left(Int)
        // From the person.
        /// `refuse` also says no to an `Ask`.
        case allow(AgentLevel), refuse
        /// To the `Ask` on the stage.
        case agree
        /// Anything that was sent to the phone by hand.
        case humanInput
        case goOn, stop
        /// The app ends in this moment.
        case quit
        case handoffDone, handoffRefused
        // From the app.
        /// The phone in the picture. `problem` tells the agent why it cannot be used now. An iPhone types slowly.
        case phone(id: String?, problem: String?, isAndroid: Bool = false)
        case skydive(isOpen: Bool)
        // From the helper.
        case checked(ToolError?)
        case finished(UInt64, grant: UInt64, AgentAnswer)
        case revoked(UInt64)
        /// What the ask with this number is about, or why nobody has to be asked.
        case inspected(String, Result<AppOnPhone, ToolError>)
        /// Whether it still is what the person has agreed to.
        case rechecked(String, ToolError?)
        case carriedOut(String, AgentAnswer)
        /// It ended, and what it was doing with it.
        case helperGone
        // From the clock.
        case tick
    }

    public enum Effect: Equatable, Sendable {
        /// Answer with `.checked`.
        case check
        case start(UInt64, AgentLevel)
        /// Let others read the screen. The next `start` is not far. `handedOver`: a person uses the phone until then, and
        /// may do it on the phone itself, where the helper does not see it.
        case rest(UInt64, handedOver: Bool)
        case stop
        /// Answer with `.finished`.
        case run(Call, grant: UInt64)
        case answer(UInt64, AgentAnswer)
        /// Answer with `.inspected`.
        case inspect(Ask, grant: UInt64)
        /// The person agreed. Answer with `.rechecked`.
        case recheck(Ask)
        /// Goes on without the grant. Answer with `.carriedOut`.
        case carryOut(Ask, grant: UInt64)
        case askEnded(Ask, Ask.End)
        /// Something waits for the person, who may be in another app.
        case callPerson
        case log(Note, Client)
    }

    /// For the log of the person.
    public enum Note: Equatable, Sendable {
        case connected(AgentLevel)
        case refused, paused, resumed, standby, stopped, disconnected, askedForHelp, helpDone, helpRefused
    }

    enum Timing {
        /// A call that waits for a person. Codex gives up after 60.
        static let wait = 50.0
        static let card = 600.0
        static let quiet = 180.0
        /// The Runner of an iPhone takes up to 7.
        static let check = 20.0
        /// `agent-mobile mcp` stops waiting 60 seconds after a call is next, and then it can only guess what happened.
        static let run = 58.0
        /// For a file it waits 610, and the helper 600.
        static let copy = 605.0
        /// The helper hears of the end of a batch at once.
        static let steps = 1.0
    }

    struct Pending: Equatable, Sendable {
        var call: Call
        /// What it runs with. Nil while it waits for a person.
        var grant: UInt64?
        /// When it arrived. For one that runs, from when on the agent waits for the end of it.
        var since: TimeInterval
        /// It waits for `ask`, whatever happens to the grant.
        var isForAsk = false
        var isRunning: Bool { grant != nil }
    }

    /// A batch that ended in here. How far it got only the helper knows, and it says so a moment later.
    struct EndedBatch: Equatable, Sendable {
        enum Reason: Equatable, Sendable {
            /// Skydive counts as a person too.
            case takenOver
            /// With what else it ended, see `cutOff`.
            case stopped(String?)
            /// The person ended mirroring or went to another phone.
            case disconnected
            /// Only for a moment, so the consent goes on.
            case phoneLost
        }

        var call: Call
        var grant: UInt64
        var reason: Reason
        var until: TimeInterval
    }

    public internal(set) var state = State.none
    /// Who has the phone, or asks for it.
    public internal(set) var client: Client?
    public internal(set) var level = AgentLevel.view
    /// The phone in the picture, and why it cannot be used now.
    public internal(set) var phoneID: String?
    public internal(set) var problem: String? = "AgentMobile is still starting. Try again in a few seconds."
    var isAndroid = false

    /// What the helper answers to. Nil while the agent may not look, and until a phone that was away is back or, when
    /// the helper took it back, until the next call.
    public internal(set) var grant: UInt64?
    var lastGrant: UInt64 = 0
    /// The helper holds something for the agent.
    var isStarted = false
    /// Of `client`. Every other call is answered at once. Whatever ends the right to look also ends this one, so a
    /// result counts exactly while its call is here.
    var pending: Pending?
    var endedBatch: EndedBatch?
    var quietSince: TimeInterval = 0
    /// End of a card, or of the check.
    var expires: TimeInterval?
    var skydiveIsOpen = false
    /// Connections that a person refused. They do not get another card.
    var refused: Set<Int> = []
    /// What connections still have to hear that a person stopped.
    var untold: [Int: AgentAnswer] = [:]
    /// When that was. Calls from before it do not ask for a new card, and those after it do, as long as the connection
    /// lasts.
    var stops: [Int: TimeInterval] = [:]
    /// When the person let it go on after they had, or may have had, the phone. An action from before that was meant for
    /// another screen.
    var continued: TimeInterval?
    var handoffs = 0
    /// At most one, and never beside another card.
    public internal(set) var ask: Ask?
    /// Answers of asks and handoffs that are over, by their number.
    var kept: [String: KeptAnswer] = [:]

    public let buttons: Buttons

    public init(buttons: Buttons = Buttons()) { self.buttons = buttons }

    // MARK: What the window shows

    /// The picture goes to an agent when it asks.
    public var mayLook: Bool { state == .active && problem == nil }

    public var running: Call? { pending.flatMap { $0.isRunning ? $0.call : nil } }

    /// Runs, and may already have reached the phone.
    private var acting: Call? { running.flatMap { Self.onlyLooks($0) ? nil : $0 } }

    /// Opacity of the glow around the phone.
    public var glow: Double {
        guard mayLook else { return 0 }
        return acting == nil ? 0.4 : 0.9
    }

    /// It was let in, and is still there.
    public var isAdmitted: Bool {
        switch state {
        case .none, .checking, .asking: false
        case .active, .standby, .paused, .handedOver: true
        }
    }

    public var nextDeadline: TimeInterval? {
        let quiet = state == .active && pending == nil ? quietSince + Timing.quiet : nil
        return [pending?.deadline, endedBatch?.until, expires, ask?.expires, quiet].compactMap { $0 }.min()
    }

    static func onlyLooks(_ call: Call) -> Bool { AgentTool(rawValue: call.tool)?.onlyLooks == true }

    // MARK: Inputs

    public mutating func handle(_ input: Input, now: TimeInterval) -> [Effect] {
        switch input {
        case .call(let call, let at): return hear(call, at, now)
        case .cancelled(let id): return cancel(id, now)
        case .left(let connection): return leave(connection)
        case .allow(let level): return allow(level, now)
        case .refuse: return state == .asking ? refuse() : decline(now)
        case .agree: return agree(now)
        case .humanInput: return humanInput(now)
        case .goOn: return goOn(now)
        case .stop: return stopped(now)
        // Nobody is there any more when the helper answers.
        case .quit: return stopped(now) + settleBatch(nil)
        case .handoffDone: return endHandoff(AgentAnswer.helped, .helpDone, now)
        case .handoffRefused: return endHandoff(AgentAnswer.notHelped, .helpRefused, now)
        case .phone(let id, let problem, let isAndroid):
            self.isAndroid = isAndroid
            return phoneChanged(id, problem, now)
        case .skydive(let isOpen): return skydiveChanged(isOpen, now)
        case .checked(let error): return checked(error, now)
        case .finished(let id, let grant, let answer): return finished(id, grant, answer, now)
        case .revoked(let grant):
            // Never a person: their input ends the grant in here first. The phone is gone, or the helper could not
            // start. The result of the running call follows and says so.
            if grant == self.grant { self.grant = nil }
            return []
        case .inspected(let id, let result): return inspected(id, result, now)
        case .rechecked(let id, let error): return rechecked(id, error, now)
        case .carriedOut(let id, let answer): return carriedOut(id, answer, now)
        case .helperGone: return askLostWithHelper(now)
        case .tick: return expire(now)
        }
    }
}

extension OutsideAgent.Pending {
    var deadline: TimeInterval { since + (isRunning ? call.limit : OutsideAgent.Timing.wait) }
}

extension OutsideAgent.Call {
    /// For the whole call, since it is next in line.
    fileprivate var limit: TimeInterval {
        switch AgentTool(rawValue: tool) {
        case .pushFile, .pullFile: OutsideAgent.Timing.copy
        default: OutsideAgent.Timing.run
        }
    }

    /// How long it may take when nothing hangs. The helper ends the long ones after 50 seconds and a last look.
    fileprivate func need(isAndroid: Bool) -> TimeInterval {
        switch AgentTool(rawValue: tool) {
        case .typeText where !isAndroid: args["clear"]?.bool == true ? 53 : min(15 + 0.1 * letters, 53)
        case .waitFor: min(max(args["timeout_s"]?.number ?? 10, 0), 50) + 3
        case .scroll where args["until"] != nil: 53
        case .batch, .draw: 53
        case .shell: 33
        default: 15
        }
    }

    /// Of the text. An iPhone gets 0.1 seconds for each of them, and never more than 45. With `clear` it always gets 45,
    /// because nobody knows how much there is to delete. See `typing_limit` in ios_client.rs.
    private var letters: Double { Double(args["text"]?.string?.unicodeScalars.count ?? 0) }
}

// MARK: - Calls

extension OutsideAgent {
    private mutating func hear(_ call: Call, _ at: TimeInterval, _ now: TimeInterval) -> [Effect] {
        if let answer = turnedAway(call, at, now) { return [.answer(call.id, answer)] }
        if let ask, call.handoffID == ask.id {
            pending = Pending(call: call, since: at, isForAsk: true)
            return []
        }
        switch state {
        case .none:
            if let problem { return [.answer(call.id, .phoneNotReady(problem))] }
            client = call.client
            enter(.checking, until: now + Timing.check)
            wait(call, since: at)
            return [.check]
        case .standby where !allows(call), .paused(asked: true) where !allows(call):
            // Nothing to wake up for, and nothing that Continue would change.
            return [.answer(call.id, .lookingOnly(call.tool, buttons))]
        case .checking, .asking, .paused(asked: true):
            wait(call, since: at)
            return []
        case .paused(asked: false):
            return [.answer(call.id, .takenOver(buttons))]
        case .handedOver(let handoff):
            guard call.tool == AgentTool.askHuman.rawValue else { return [.answer(call.id, .handedOver(handoff.id))] }
            wait(call, since: at)
            return []
        case .standby(touched: true):
            enter(.paused(asked: true))
            wait(call, since: at)
            return [.callPerson]
        case .standby(touched: false):
            enter(.active)
            return log(.resumed) + proceed(call, since: at, turn: now, now)
        case .active:
            if let continued, at < continued, !Self.onlyLooks(call) { return [.answer(call.id, .fromBefore)] }
            return proceed(call, since: at, turn: now, now)
        }
    }

    /// Before anybody looks at the state of the phone.
    private mutating func turnedAway(_ call: Call, _ at: TimeInterval, _ now: TimeInterval) -> AgentAnswer? {
        // First, because it is true whatever happened since, and says nothing about the screen.
        if let answer = keptAnswer(call, now) { return answer }
        if refused.contains(call.client.id) { return .refused }
        if skydiveIsOpen { return .busyWithSkydive }
        if let client, client.id != call.client.id { return .busyWithAnother(buttons) }
        if let answer = untold.removeValue(forKey: call.client.id) { return answer }
        if let stop = stops[call.client.id], at < stop { return .stopped(during: nil, buttons) }
        if let id = call.handoffID { return id == currentHandoff || id == ask?.id ? nil : .unknownHandoff(id, call.tool) }
        return call.tool == AgentTool.askHuman.rawValue ? withoutReason(call) : nil
    }

    private func allows(_ call: Call) -> Bool { level == .act || Self.onlyLooks(call) }

    /// `since`: when it arrived. Who sent it gives up a while after that, however long it stood in line.
    private mutating func wait(_ call: Call, since: TimeInterval) {
        pending = Pending(call: call, since: since)
    }

    /// `turn`: from when on the agent waits for the end of it. A person may have taken most of that time already.
    private mutating func proceed(_ call: Call, since: TimeInterval, turn: TimeInterval, _ now: TimeInterval) -> [Effect] {
        pending = nil
        quietSince = now
        guard allows(call) else { return [.answer(call.id, .lookingOnly(call.tool, buttons))] }
        if let problem { return [.answer(call.id, .phoneNotReady(problem))] }
        if call.tool == AgentTool.askHuman.rawValue {
            if let ask, ask.isOpen { return [.answer(call.id, .oneQuestion(ask))] }
            return handOver(call, since, now)
        }
        if AgentTool(rawValue: call.tool)?.needsAgreement == true { return beginAsk(call, since, now) }
        guard now + call.need(isAndroid: isAndroid) <= turn + call.limit else { return [.answer(call.id, .allowedLate)] }
        let begun = grant == nil ? begin() : []
        guard let grant else { return begun }
        pending = Pending(call: call, grant: grant, since: turn)
        return begun + [.run(call, grant: grant)]
    }

    /// Dropped if a person took over in the meantime: the call has its answer already.
    private mutating func finished(_ id: UInt64, _ grant: UInt64, _ answer: AgentAnswer, _ now: TimeInterval) -> [Effect] {
        if let batch = endedBatch, batch.call.id == id, batch.grant == grant { return settleBatch(answer) }
        guard let pending, pending.call.id == id, pending.grant == grant else { return [] }
        quietSince = now
        // Whoever takes over does so in here. The helper only means that the grant was gone when the call came.
        return settle(answer.speaksOfTakeover ? brokenOff(.cutOff) : answer)
    }

    /// The card stays: the agent may come back to it. A new grant ends what runs.
    private mutating func cancel(_ id: UInt64, _ now: TimeInterval) -> [Effect] {
        if endedBatch?.call.id == id { endedBatch = nil }
        guard let pending, pending.call.id == id else { return [] }
        self.pending = nil
        quietSince = now
        if pending.isForAsk { return forgetUnasked() }
        return pending.isRunning ? begin() : []
    }

    /// Not for one that waits for an ask, which has an end of its own.
    private mutating func settle(_ answer: AgentAnswer) -> [Effect] {
        guard let pending, !pending.isForAsk else { return [] }
        self.pending = nil
        return [.answer(pending.call.id, answer)]
    }

    /// Gives the helper a moment to say how far it got. Any other call is answered at once, with `answer`.
    private mutating func breakOff(_ answer: AgentAnswer, _ reason: EndedBatch.Reason, _ now: TimeInterval) -> [Effect] {
        // One may still wait for the helper, because the phone was lost a moment ago. The person decides since.
        if endedBatch?.call.client == client { endedBatch?.reason = reason }
        guard let pending, let grant = pending.grant, pending.call.tool == AgentTool.batch.rawValue else { return settle(answer) }
        self.pending = nil
        endedBatch = EndedBatch(call: pending.call, grant: grant, reason: reason, until: now + Timing.steps)
        return []
    }

    /// `heard` is nil when the helper said nothing in time.
    private mutating func settleBatch(_ heard: AgentAnswer?) -> [Effect] {
        guard let batch = endedBatch else { return [] }
        endedBatch = nil
        return [.answer(batch.call.id, told(heard, batch))]
    }

    /// After a person ended it, nothing that the helper still read gets out, only the numbers.
    private func told(_ heard: AgentAnswer?, _ batch: EndedBatch) -> AgentAnswer {
        let (tool, step) = (batch.call.tool, heard?.step)
        switch batch.reason {
        case .takenOver: return .interrupted(tool, mayHaveActed: true, at: step, buttons)
        case .stopped(let other): return .stopped(during: tool, at: step, and: other, buttons)
        case .disconnected: return .unknownOutcome(tool, at: step)
        case .phoneLost:
            // The helper speaks of a takeover also when this app took the grant back, because it has no phone any more.
            guard let heard, !heard.speaksOfTakeover else { return .unknownOutcome(tool, at: step) }
            return heard
        }
    }
}

// MARK: - Consent

extension OutsideAgent {
    /// Whoever connects may use the phone. An agent that the person stopped has to ask, or Stop would only hold until its
    /// next call.
    private mutating func checked(_ error: ToolError?, _ now: TimeInterval) -> [Effect] {
        guard state == .checking else { return [] }
        if let error { return settle(AgentAnswer(.failed(error))) + end() }
        guard pending != nil, let client else { return end() }
        guard stops[client.id] != nil else { return letIn(.act, now) }
        enter(.asking, until: now + Timing.card)
        return [.callPerson]
    }

    private mutating func allow(_ level: AgentLevel, _ now: TimeInterval) -> [Effect] {
        guard state == .asking else { return [] }
        return letIn(level, now)
    }

    private mutating func letIn(_ level: AgentLevel, _ now: TimeInterval) -> [Effect] {
        self.level = level
        return log(.connected(level)) + goOnWith(now)
    }

    private mutating func refuse() -> [Effect] {
        guard state == .asking, let client else { return [] }
        refused.insert(client.id)
        return log(.refused) + settle(.refused) + end()
    }

    private mutating func goOn(_ now: TimeInterval) -> [Effect] {
        guard isPaused, !skydiveIsOpen else { return [] }
        continued = now
        return log(.resumed) + goOnWith(now)
    }

    private mutating func goOnWith(_ now: TimeInterval) -> [Effect] {
        enter(.active)
        quietSince = now
        let begun = problem == nil ? begin() : []
        guard let pending else { return begun }
        return begun + proceed(pending.call, since: pending.since, turn: pending.since, now)
    }

    /// The agent hears it once. If it calls again after that, the person decides. Before anybody was let in, only
    /// quitting the app gets here.
    private mutating func stopped(_ now: TimeInterval) -> [Effect] {
        guard let client else { return [] }
        guard isAdmitted else { return settle(.stopped(during: nil, buttons)) + end() }
        // The person agreed to it, and it may be done. Whoever hears of the end hears that too.
        let cutOff = ask?.isUnderWay == true ? ask?.tool.rawValue : nil
        let isHelping = currentHandoff != nil
        let answer = AgentAnswer.stopped(during: cutOff, isHelping: isHelping, buttons)
        if pending == nil, endedBatch?.call.client != client { untold[client.id] = answer }
        stops[client.id] = now
        endHelp(answer, now)
        let answers = breakOff(.stopped(during: acting?.tool, and: cutOff, isHelping: isHelping, buttons), .stopped(cutOff), now)
            + endAsk(.interrupted, answer, now)
        return answers + log(.stopped) + end()
    }

    private mutating func leave(_ connection: Int) -> [Effect] {
        refused.remove(connection)
        untold[connection] = nil
        stops[connection] = nil
        kept = kept.filter { $1.connection != connection }
        guard client?.id == connection else { return [] }
        return (isAdmitted ? log(.disconnected) : []) + end()
    }

    mutating func begin() -> [Effect] {
        lastGrant += 1
        grant = lastGrant
        isStarted = true
        return [.start(lastGrant, level)]
    }

    /// Nobody has the phone any more.
    private mutating func end() -> [Effect] {
        enter(.none)
        client = nil
        pending = nil
        grant = nil
        continued = nil
        let dropped = ask.map { [Effect.askEnded($0, .interrupted)] } ?? []
        ask = nil
        defer { isStarted = false }
        return dropped + (isStarted ? [.stop] : [])
    }

    private mutating func enter(_ next: State, until deadline: TimeInterval? = nil) {
        state = next
        expires = deadline
    }

    private func log(_ note: Note) -> [Effect] { client.map { [.log(note, $0)] } ?? [] }
}

// MARK: - Whoever else uses the phone

extension OutsideAgent {
    private mutating func humanInput(_ now: TimeInterval) -> [Effect] {
        switch state {
        case .active: return takeOver(now)
        case .standby: enter(.standby(touched: true))
        case .handedOver(var handoff):
            handoff.touched = true
            state = .handedOver(handoff)
        case .none, .checking, .asking, .paused: break
        }
        return []
    }

    /// The helper hears of it through the input itself.
    private mutating func takeOver(_ now: TimeInterval) -> [Effect] {
        let answer = running.map { AgentAnswer.interrupted($0.tool, mayHaveActed: acting != nil, buttons) }
        grant = nil
        enter(.paused(asked: false))
        return breakOff(answer ?? .takenOver(buttons), .takenOver, now) + endInspection(.takenOver(buttons), now) + log(.paused)
    }

    private mutating func skydiveChanged(_ isOpen: Bool, _ now: TimeInterval) -> [Effect] {
        guard isOpen != skydiveIsOpen else { return [] }
        skydiveIsOpen = isOpen
        guard isOpen else { return [] }
        guard isAdmitted else { return settle(.busyWithSkydive) + end() }
        endHelp(.skydiveBeforeHelp, now)
        let wasPaused = if case .paused = state { true } else { false }
        // "Busy" would invite the agent to do an action once more that the phone may have carried out.
        let answer = acting.map { AgentAnswer.interrupted($0.tool, mayHaveActed: true, buttons) }
            ?? (currentHandoff == nil ? .busyWithSkydive : .skydiveBeforeHelp)
        grant = nil
        enter(.paused(asked: false))
        defer { isStarted = false }
        let unasked = ask.map { $0.isOpen ? endAsk(.interrupted, .busyWithSkydive.over($0), now) : [] } ?? []
        return breakOff(answer, .takenOver, now) + unasked + (isStarted ? [.stop] : []) + (wasPaused ? [] : log(.paused))
    }

    /// Consent is for one phone, and only while it is in the picture. A short interruption does not end it.
    private mutating func phoneChanged(_ id: String?, _ problem: String?, _ now: TimeInterval) -> [Effect] {
        let isOther = id != phoneID
        let wasReady = self.problem == nil
        phoneID = id
        self.problem = problem
        if isOther {
            guard client != nil else { return [] }
            let gone = ask?.isUnderWay == true ? ask.map { AgentAnswer.unknownOutcome($0.tool.rawValue) } : nil
            let answer = currentHandoff == nil ? AgentAnswer.phoneGone : .phoneGoneBeforeHelp
            endHelp(answer, now)
            let answers = breakOff(brokenOff(answer), .disconnected, now) + endAsk(.interrupted, gone ?? .phoneGone, now)
            return answers + (isAdmitted ? log(.disconnected) : []) + end()
        }
        guard wasReady != (problem == nil) else { return [] }
        if let problem { return phoneLost(problem, now) }
        return state == .active ? begin() : []
    }

    private mutating func phoneLost(_ problem: String, _ now: TimeInterval) -> [Effect] {
        // Touch may still work when only the picture is gone, and then nobody sees what the helper goes on doing.
        // Without a picture the person may go on on the phone itself.
        let rest = grant.map { [Effect.rest($0, handedOver: true)] } ?? []
        grant = nil
        if state == .checking { return settle(.phoneNotReady(problem)) + end() }
        let unasked = endInspection(.phoneNotReady(problem), now)
        return rest + unasked + (running == nil ? [] : breakOff(brokenOff(.phoneNotReady(problem)), .phoneLost, now))
    }

    /// `answer` is the whole truth only when nothing was being done to the phone.
    private func brokenOff(_ answer: AgentAnswer) -> AgentAnswer {
        acting.map { .unknownOutcome($0.tool) } ?? answer
    }
}

// MARK: - Handing over to the person

extension OutsideAgent {
    private mutating func handOver(_ call: Call, _ since: TimeInterval, _ now: TimeInterval) -> [Effect] {
        // Also when the helper rests already, because it still knows what the agent has seen.
        let rest = Effect.rest(grant ?? lastGrant, handedOver: true)
        grant = nil
        handoffs += 1
        let reason = AgentWords.oneLine(call.args["reason"]?.string, limit: 300)
        enter(.handedOver(Handoff(id: "h\(handoffs)", reason: reason)), until: now + Timing.card)
        pending = Pending(call: call, since: since)
        return [rest] + log(.askedForHelp) + [.callPerson]
    }

    /// Both answers give the phone back. To end it there is Stop.
    private mutating func endHandoff(_ answer: (String) -> AgentAnswer, _ note: Note, _ now: TimeInterval) -> [Effect] {
        guard let id = currentHandoff else { return [] }
        endHelp(answer(id), now)
        enter(.active)
        quietSince = now
        continued = now
        return settle(answer(id)) + log(note) + (problem == nil ? begin() : [])
    }

    /// For the agent that comes back with the number later. Does nothing when nobody was asked for help.
    private mutating func endHelp(_ answer: AgentAnswer, _ now: TimeInterval) {
        if let id = currentHandoff { keep(id, answer, now) }
    }

    /// The number that the agent waits at now.
    private var currentHandoff: String? { if case .handedOver(let handoff) = state { handoff.id } else { nil } }

    /// Of what is over. It needs nobody.
    private mutating func keptAnswer(_ call: Call, _ now: TimeInterval) -> AgentAnswer? {
        guard let id = call.handoffID, let kept = kept[id], kept.connection == call.client.id, now < kept.until else { return nil }
        let answer = isPaused && client?.id == call.client.id ? kept.whilePaused : kept.answer
        // This is how it hears of Stop.
        if untold[call.client.id] == answer { untold[call.client.id] = nil }
        return answer
    }

    private func withoutReason(_ call: Call) -> AgentAnswer? {
        let reason = AgentWords.oneLine(call.args["reason"]?.string, limit: 300)
        return reason.isEmpty && currentHandoff == nil ? .noReason : nil
    }
}

// MARK: - Time

extension OutsideAgent {
    private mutating func expire(_ now: TimeInterval) -> [Effect] {
        var effects: [Effect] = []
        if let pending, now >= pending.deadline { effects += callTookTooLong(pending, now) }
        if let batch = endedBatch, now >= batch.until { effects += settleBatch(nil) }
        if let expires, now >= expires { effects += cardTookTooLong(now) }
        if let ask, now >= ask.expires { effects += askTookTooLong(now) }
        if state == .active, pending == nil, now >= quietSince + Timing.quiet { effects += standBy(touched: false) }
        return effects
    }

    /// The card stays. The next call goes on waiting at it.
    private mutating func callTookTooLong(_ pending: Pending, _ now: TimeInterval) -> [Effect] {
        if pending.isRunning {
            quietSince = now
            return settle(.timeout(pending.call.tool, mayHaveActed: acting != nil)) + begin()
        }
        if pending.isForAsk { return stillWaitsForAsk(now) }
        if case .handedOver(let handoff) = state { return settle(.stillHandedOver(handoff.id)) }
        return settle(state == .paused(asked: true) ? .waitsToGoOn : .waitsForConsent)
    }

    private mutating func cardTookTooLong(_ now: TimeInterval) -> [Effect] {
        guard let id = currentHandoff else {
            let answer = state == .checking ? AgentAnswer.phoneNotReady("The phone did not get ready in time.") : .waitsForConsent
            return settle(answer) + end()
        }
        let answer = AgentAnswer.nobodyHelped(id)
        endHelp(answer, now)
        // They may have done it on the phone itself, and were promised that the agent does not look before they answer.
        return settle(answer) + standBy(touched: true)
    }

    private mutating func standBy(touched: Bool) -> [Effect] {
        let rest = grant.map { [Effect.rest($0, handedOver: false)] } ?? []
        grant = nil
        enter(.standby(touched: touched))
        return rest + log(.standby)
    }
}
