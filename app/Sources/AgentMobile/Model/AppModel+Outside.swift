import AppKit
import MirrorKit

/// A call of an outside agent that has no answer yet.
struct OutsideCall {
    /// Where the answer goes.
    var connection: Int
    var request: UInt64
    var step: OutsideStep
    /// In the activity log, since the helper has it.
    var row: Int?
    var wantsImage: Bool
    // For +OutsideEyes.
    /// The picture before the action, and whether it is that of the moment when the finger went down.
    var before: FrameMoment?
    var hasTouched = false
    /// The picture changed before the finger landed, so the words that it was for are not there any more.
    var whyStale: ToolError?
    /// The helper reads the screen first, in a call of this app, and then this goes on.
    var reading: (id: UInt64, then: (ToolResult) -> Void)?
    /// What this app does for it beside the main thread.
    var work: Task<Void, Never>?
}

/// Agents that came through `agent-mobile mcp`: the socket, what the state machine decides, and the way to the helper.
/// What they may know about the phones without asking is in +OutsidePhones, and what the picture has to do with it in
/// +OutsideEyes.
extension AppModel {
    static let pausedPillSeconds: TimeInterval = 6

    // MARK: Socket

    /// With the first helper, so that both say the same version. One that runs without the app package has no other.
    func openAgentSocket(version: String) {
        guard agentSocket == nil, !isShuttingDown,
              let path = AgentSocket.path(environment: ProcessInfo.processInfo.environment, isDemo: options.demo) else { return }
        let socket = AgentSocket(path: path, version: version, clock: outsideClock) { [weak self] event in
            onMain { [weak self] in self?.heardAgent(event) }
        }
        agentSocket = socket
        let left = copies.leftBehind()
        Task.detached(priority: .utility) { [copies] in left.forEach(copies.delete) }
        socket.start()
    }

    /// At quit. What the agent holds is lifted while the helper still listens.
    func closeAgentSocket() {
        tellOutside(.quit)
        agentSocket?.stop()
        agentSocket = nil
        outsideTimer = nil
    }

    private func heardAgent(_ event: AgentSocket.Event) {
        guard !isShuttingDown else { return }
        switch event {
        case .opened(let id, let hello):
            agentClients[id] = OutsideAgent.Client(id: id, name: hello.client, launcher: hello.launcher)
            nameAgent()
        case .called(let connection, let request, let tool, let args, let at):
            called(tool, args, from: connection, request, at)
        case .cancelled(let connection, let request):
            guard let id = outsideCalls.first(where: { $1.connection == connection && $1.request == request })?.key else { return }
            tellOutside(.cancelled(id))
            forgetCall(id, .interrupted)
        case .closed(let connection):
            tellOutside(.left(connection))
            agentClients[connection] = nil
            nameAgent()
            for id in outsideCalls.filter({ $1.connection == connection }).keys { forgetCall(id, .interrupted) }
        }
    }

    /// For the MCP button. The one that uses the phone comes before one that only connected.
    private func nameAgent() {
        let first = agentClients.values.min { $0.id < $1.id }
        outsideAgentName = (outside.client ?? first)?.shownName
    }

    private func called(_ tool: String, _ args: JSON, from connection: Int, _ request: UInt64, _ at: TimeInterval) {
        guard let client = agentClients[connection] else { return }
        // The socket may already have queued this behind a call for the old display.
        if at < outsideDisplaySince && !["phone_status", "list_phones"].contains(tool) {
            let error = ToolError(code: "SCREEN_CHANGED", message: "The display changed. Observe again.")
            agentSocket?.answer(connection, id: request, AgentAnswer(.failed(error)))
            return
        }
        if tool == AgentTool.virtualDesktop.rawValue {
            guard let action = args["action"]?.string, allowsDesktopAction(action) else {
                let error = ToolError(code: "PHONE_NOT_READY", message: "Show the virtual desktop first. Only home works from a virtual app.")
                agentSocket?.answer(connection, id: request, AgentAnswer(.failed(error)))
                return
            }
            if action == "view" { return called("observe", ["image": true], from: connection, request, at) }
        }
        if let answer = answerAboutPhones(tool, to: client) {
            agentSocket?.answer(connection, id: request, answer)
            return
        }
        if isVirtual && (isRecording || bar.state != .closed || !virtualTool(tool, args)) {
            let error = ToolError(code: "UNSUPPORTED", message: "This action is unavailable on the current virtual display. Check phone_status.")
            agentSocket?.answer(connection, id: request, AgentAnswer(.failed(error)))
            return
        }
        let call = OutsideAgent.Call(id: nextOutsideID(), client: client, tool: tool, args: args)
        outsideCalls[call.id] = OutsideCall(connection: connection, request: request, step: OutsideStep(tool: tool, args: args),
                                            wantsImage: tool == AgentTool.observe.rawValue && args["image"]?.bool == true)
        // The state machine knows whether the agent may do this now.
        guard outside.phoneID == nil, tool == AgentTool.recordScreen.rawValue, args["on"]?.bool == false else {
            return tellOutside(.call(call, at: at))
        }
        Task {
            let answer = await recordingWithoutPhone(of: connection)
            // The agent may have cancelled it, or be gone.
            guard outsideCalls[call.id] != nil else { return }
            guard let answer else { return tellOutside(.call(call, at: at)) }
            if case .done = answer.result { agentRecording = nil }
            give(answer, to: call.id)
        }
    }

    // Screen actions only. Exclude Mac-side operations before inspecting any files or requesting consent.
    private func virtualTool(_ tool: String, _ args: JSON) -> Bool {
        switch tool {
        case "virtual_desktop", "observe", "tap", "tap_text", "double_tap", "long_press", "swipe", "scroll", "draw",
             "wait_for", "list_apps", "open_app", "press", "type_text", "ask_human": return true
        case "batch":
            return args["steps"]?.array?.allSatisfy {
                guard let name = $0["tool"]?.string, name != "batch" else { return false }
                return virtualTool(name, $0["args"] ?? [:])
            } == true
        default: return false
        }
    }

    /// Also for the questions that the app itself asks the helper.
    func nextOutsideID() -> UInt64 {
        lastOutsideID += 1
        return lastOutsideID
    }

    // MARK: State machine

    func tellOutside(_ input: OutsideAgent.Input) {
        let (before, askBefore, wasAsking) = (outside.state, outside.ask, outside.asksYesOrNo)
        for effect in outside.handle(input, now: outsideClock()) { perform(effect) }
        if outside.asksYesOrNo, !wasAsking { questionCameUp = uptime() }
        // Also while it waits for the person, or the first thing it does could not be told from a video.
        pipeline.remembers = outside.client != nil
        if outside.state != before { outsideChanged() }
        if outside.ask != askBefore, outsideQuestion == nil { withdrawCall() }
        endAgentRecording()
        outsideTimer = outside.nextDeadline.map { due in
            Deadline(after: due - outsideClock()) { [weak self] in self?.tellOutside(.tick) }
        }
    }

    private func perform(_ effect: OutsideAgent.Effect) {
        switch effect {
        case .check:
            let id = nextOutsideID()
            readyCheck = id
            // The helper knows best whether the Runner of an iPhone is there. Reads nothing, so it needs no grant.
            send(.outsideCall(id: id, grant: 0, tool: "ready", args: [:]))
        case .start(let grant, let level):
            send(isVirtual ? .outsideVirtual(grant: grant, level: level, turn: turn) : .outsideStart(grant: grant, level: level))
            warmUpWords()
        case .rest(let grant, let handedOver):
            send(.outsideCall(id: nextOutsideID(), grant: grant, tool: "rest", args: handedOver ? ["handed_over": true] : [:]))
        case .stop: send(.outsideStop)
        case .run(let call, let grant): run(call, grant)
        case .answer(let id, let answer): give(answer, to: id)
        case .inspect(let ask, let grant): inspect(ask, grant)
        case .recheck(let ask): recheck(ask)
        case .carryOut(let ask, let grant): carryOut(ask, grant)
        case .askEnded(let ask, let end): askEnded(ask, end)
        case .callPerson: callPersonIfAway()
        case .log(let note, let client): record(note, client)
        }
    }

    private func record(_ note: OutsideAgent.Note, _ client: OutsideAgent.Client) {
        activity.add(.outside(note, client))
        if case .connected = note, inspectorIsVisible { inspectorTab = .activity }
    }

    /// The pill does not stay over a picture that the person took over to use. The strip goes on saying it.
    private func outsideChanged() {
        var isPaused = false
        if case .paused = outside.state { isPaused = bar.state == .closed }
        showsPausedPill = isPaused
        pausedPillTimer = isPaused ? Deadline(after: Self.pausedPillSeconds) { [weak self] in self?.showsPausedPill = false } : nil
        if outsideQuestion == nil { withdrawCall() }
        nameAgent()
        forgetWordsOfOthers()
    }

    // MARK: Calls

    private func run(_ call: OutsideAgent.Call, _ grant: UInt64) {
        if let step = outsideCalls[call.id]?.step { outsideCalls[call.id]?.row = activity.begin(step) }
        if call.tool == AgentTool.recordScreen.rawValue { return record(call, grant) }
        // From here on nobody sees the arguments as the agent wrote them.
        var call = call
        do { call.args = try allowed(call.tool, call.args) } catch {
            let error = error as? ToolError ?? ToolError(code: "INVALID_ARGUMENT", message: "The arguments are wrong.")
            return tellOutside(.finished(call.id, grant: grant, AgentAnswer(.failed(error))))
        }
        hideSecrets(of: call)
        guard !beginsWithPicture(call, grant) else { return }
        var args = call.args
        // The picture comes from this app. The helper would not know what to do with it.
        args["image"] = nil
        pass(call.id, grant, call.tool, args)
    }

    func outsideResult(_ id: UInt64, _ grant: UInt64, _ result: ToolResult) {
        if id == readyCheck {
            readyCheck = nil
            let error = whyNotReady(result)
            // Not any more: it may be about the phone before.
            if outside.state == .checking { noteCheck(error) }
            return tellOutside(.checked(error))
        }
        if askResult(id, grant, result) || endsReading(id, result) { return }
        guard let call = outsideCalls[id] else { return }
        call.work?.cancel()
        let result = whyCancelled(orStale(result, call))
        noteRunner(result, call.step.tool)
        let isLeftToPicture = endsWithPicture(result, id, grant)
        if !call.step.onlyLooks { pipeline.forgetMovement() }
        if !isLeftToPicture { tellOutside(.finished(id, grant: grant, AgentAnswer(result.forAgent))) }
    }

    /// A helper that does not know the question can drive an Android phone, but no iPhone. It says so, or misses the grant.
    private func whyNotReady(_ result: ToolResult) -> ToolError? {
        guard let error = result.error else { return nil }
        guard ["UNSUPPORTED", "HUMAN_TAKEOVER"].contains(error.code) else { return error }
        return isAndroid ? nil : ToolError(
            code: "RUNNER_REQUIRED",
            message: "An iPhone needs the Runner of AgentMobile, which is not installed on this one. Tell the person.")
    }

    /// Remembered for `phone_status`, which asks nobody. Other errors pass by themselves or say nothing about the phone.
    private func noteRunner(_ result: ToolResult, _ tool: AgentTool?) {
        if let error = result.error, error.code.hasPrefix("RUNNER_") { runnerProblem = error }
        if result.comesFromScreen(tool) { runnerProblem = nil }
    }

    /// It only finds out whether the Runner is there, not whether it starts.
    private func noteCheck(_ error: ToolError?) {
        if let error { return noteRunner(.failed(error), nil) }
        if runnerProblem?.code != "RUNNER_FAILED" { runnerProblem = nil }
    }

    private func give(_ answer: AgentAnswer, to id: UInt64) {
        guard let call = outsideCalls[id] else { return }
        agentSocket?.answer(call.connection, id: call.request, answer)
        switch answer.result {
        case .done: forgetCall(id, .done)
        case .failed(let error): forgetCall(id, error.code == "HUMAN_TAKEOVER" ? .interrupted : .failed)
        }
    }

    private func forgetCall(_ id: UInt64, _ state: ActivityLog.StepState) {
        let call = outsideCalls.removeValue(forKey: id)
        call?.work?.cancel()
        if let row = call?.row { activity.end(row, state) }
    }

    // MARK: The person

    /// With the first touch, because what has to be touched may lie below the card.
    func isFolded(_ handoff: OutsideAgent.Handoff) -> Bool {
        helpChoice?.handoff == handoff.id ? helpChoice?.isFolded == true : handoff.touched
    }

    func foldOrUnfold(_ handoff: OutsideAgent.Handoff) { helpChoice = (handoff.id, !isFolded(handoff)) }

    /// What waits for an answer of the person, and how a notification says it.
    var outsideQuestion: (title: String, detail: String)? {
        guard let name = outside.client?.shownName else { return nil }
        if let ask = outside.ask, case .asking(let app) = ask.phase { return (ask.title(app), L("outside.ask.who", name)) }
        switch outside.state {
        case .asking: return (L("outside.card.title", name), L("outside.call.detail"))
        case .paused(asked: true): return (L("outside.call.goOn", name), L("outside.call.detail"))
        case .handedOver(let handoff): return (L("outside.help.title", name), handoff.reason)
        default: return nil
        }
    }

    private func callPersonIfAway() {
        guard let question = outsideQuestion else { return }
        AccessibilityNotification.Announcement(question.title).post()
        if !appIsInFront() { callPerson(question.title, question.detail) }
    }
}

extension ToolResult {
    /// So the Runner of an iPhone works. A few tools do without it, and so does a batch of them.
    fileprivate func comesFromScreen(_ tool: AgentTool?) -> Bool {
        guard case .done(let ok, _) = self else { return false }
        switch tool {
        case .listApps, .readLogs, .crashLogs: return false
        case .batch: return ok["screen"] != nil
        default: return true
        }
    }
}
