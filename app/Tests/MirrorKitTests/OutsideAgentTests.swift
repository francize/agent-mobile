import Foundation
import Testing
@testable import MirrorKit

private typealias Client = OutsideAgent.Client
private typealias Call = OutsideAgent.Call
private typealias Effect = OutsideAgent.Effect
private typealias State = OutsideAgent.State

private let claude = Client(id: 1, name: "claude-code", launcher: "Terminal")
private let codex = Client(id: 2, name: "codex", launcher: "iTerm")
private let away = "Touch is still connecting."

/// A machine with a clock, and a phone that is ready.
private struct Stage {
    var machine = OutsideAgent()
    var now: TimeInterval = 1000
    var lastID: UInt64 = 0

    /// `stopped`: a person did that to both connections before, so they have to ask.
    init(ready: Bool = true, stopped: Bool = false) {
        if ready { send(.phone(id: "A", problem: nil)) }
        if stopped { machine.stops = [claude.id: 0, codex.id: 0] }
    }

    var state: State { machine.state }

    @discardableResult
    mutating func send(_ inputs: OutsideAgent.Input...) -> [Effect] {
        inputs.flatMap { machine.handle($0, now: now) }
    }

    /// Lets time pass and ticks whenever a timer of the app would.
    @discardableResult
    mutating func wait(_ seconds: TimeInterval) -> [Effect] {
        let end = now + seconds
        var effects: [Effect] = []
        while let due = machine.nextDeadline, due <= end {
            now = max(now, due)
            effects += machine.handle(.tick, now: now)
        }
        now = end
        return effects
    }

    @discardableResult
    mutating func call(_ tool: String = "observe", _ args: JSON = [:], by client: Client = claude, queued: Double = 0) -> [Effect] {
        lastID += 1
        return send(.call(Call(id: lastID, client: client, tool: tool, args: args), at: now - queued))
    }

    /// The helper answers the call that runs.
    @discardableResult
    mutating func finish() -> [Effect] {
        guard let grant = machine.pending?.grant else { return [] }
        return send(.finished(lastID, grant: grant, done))
    }

    /// The helper says that a call failed.
    @discardableResult
    mutating func fail(_ code: String, grant: UInt64) -> [Effect] {
        send(.finished(lastID, grant: grant, AgentAnswer(.failed(ToolError(code: code, message: "")))))
    }

    /// Only the card, which comes after a stop, has a choice of what the agent may do.
    mutating func admit(_ level: AgentLevel = .act) {
        if level == .view { machine.stops[claude.id] = 0 }
        call()
        send(.checked(nil), .allow(level))
        finish()
    }

    mutating func handOver() -> String {
        call("ask_human", ["reason": "Enter the passcode"])
        guard case .handedOver(let handoff) = state else { return "" }
        return handoff.id
    }
}

private let done = AgentAnswer(.done([:], text: "ok"))

/// Code of each answer among the effects: "ok", or that of the error.
private func answers(_ effects: [Effect]) -> [String] {
    effects.compactMap { effect in
        guard case .answer(_, let answer) = effect else { return nil }
        switch answer.result {
        case .done(let value, _): return value["state"]?.string ?? "ok"
        case .failed(let error): return error.code
        }
    }
}

/// What the agent reads of the first error among the effects.
private func message(_ effects: [Effect]) -> String {
    for case .answer(_, let answer) in effects {
        if case .failed(let error) = answer.result { return error.message }
    }
    return ""
}

private func isAnswer(_ effect: Effect) -> Bool { if case .answer = effect { true } else { false } }

/// What the agent reads of an answer.
private func text(_ effect: Effect) -> String {
    guard case .answer(_, let answer) = effect else { return "\(effect)" }
    switch answer.result {
    case .done(_, let text): return text
    case .failed(let error): return error.message
    }
}

private func text(_ effects: [Effect]) -> String { effects.map(text).joined(separator: "\n") }

/// The answer of a helper that says how far a batch got.
private func cut(_ code: String, step: Int, of steps: Int) -> AgentAnswer {
    let data: JSON = ["step": .number(Double(step)), "steps": .number(Double(steps))]
    return AgentAnswer(.failed(ToolError(code: code, message: "The words of the helper.", data: data)))
}

private func notes(_ effects: [Effect]) -> [OutsideAgent.Note] {
    effects.compactMap { if case .log(let note, _) = $0 { note } else { nil } }
}

private func starts(_ effects: [Effect]) -> [UInt64] {
    effects.compactMap { if case .start(let grant, _) = $0 { grant } else { nil } }
}

private func runs(_ effects: [Effect]) -> [UInt64] {
    effects.compactMap { if case .run(let call, _) = $0 { call.id } else { nil } }
}

@Suite struct OutsideAgentConsentTests {
    @Test func aNewAgentIsLetInWithoutAQuestion() {
        var stage = Stage()
        #expect(stage.call("tap_text", ["text": "OK"]) == [.check])
        #expect(stage.state == .checking)
        #expect(stage.machine.glow == 0)
        let effects = stage.send(.checked(nil))
        #expect(!effects.contains(.callPerson))
        #expect(starts(effects) == [1])
        #expect(runs(effects) == [1])
        #expect(notes(effects) == [.connected(.act)])
        #expect(stage.machine.level == .act)
        #expect(stage.machine.glow == 0.9)
        #expect(stage.finish() == [.answer(1, done)])
        #expect(stage.machine.glow == 0.4)
    }

    @Test func aPersonWhoUsesThePhoneTakesItFromAnAgentThatJustCame() {
        var stage = Stage()
        stage.call("tap")
        stage.send(.checked(nil))
        #expect(answers(stage.send(.humanInput)) == ["HUMAN_TAKEOVER"])
        #expect(stage.state == .paused(asked: false))
        #expect(answers(stage.call()) == ["HUMAN_TAKEOVER"], "calling again does not get around it")
    }

    /// Stop would not stop anything if the next call went through.
    @Test(arguments: [true, false]) func onlyAnAgentThatWasStoppedHasToAsk(_ runs: Bool) {
        var stage = Stage()
        stage.admit()
        if runs { stage.call("tap") }
        var told = answers(stage.send(.stop))
        if !runs { told = answers(stage.call()) }
        #expect(told == ["HUMAN_TAKEOVER"])
        #expect(stage.call("tap") == [.check])
        #expect(stage.send(.checked(nil)) == [.callPerson])
        #expect(stage.state == .asking)
        // Whatever else happens to the phone. An agent that may only look must not get more by that.
        stage.send(.allow(.view))
        #expect(stage.machine.level == .view)
        stage.send(.phone(id: "B", problem: nil))
        #expect(stage.call("tap") == [.check])
        #expect(stage.send(.checked(nil)) == [.callPerson])
        // Another connection has nothing to do with it, and neither has a new one of the same agent.
        stage.send(.left(claude.id))
        for client in [codex, claude] {
            #expect(stage.call("tap", by: client) == [.check])
            #expect(!stage.send(.checked(nil)).contains(.callPerson))
            #expect(stage.state == .active)
            stage.send(.left(client.id))
        }
    }

    @Test func anotherPhoneNeedsNoQuestion() {
        var stage = Stage()
        stage.admit()
        stage.send(.phone(id: "B", problem: nil))
        #expect(stage.state == .none)
        #expect(stage.call() == [.check])
        stage.send(.checked(nil))
        #expect(stage.state == .active)
    }

    @Test func theCardComesOnlyAfterTheHelperSaidThatThePhoneCanBeUsed() {
        var stage = Stage(stopped: true)
        #expect(stage.call() == [.check])
        #expect(stage.state == .checking)
        #expect(stage.send(.checked(nil)) == [.callPerson])
        #expect(stage.state == .asking)
        #expect(stage.machine.client == claude)
        #expect(!stage.machine.isAdmitted)
        #expect(stage.machine.glow == 0)
    }

    @Test func withoutTheRunnerThereIsNoCard() {
        var stage = Stage(stopped: true)
        stage.call()
        let error = ToolError(code: "RUNNER_REQUIRED", message: "")
        #expect(answers(stage.send(.checked(error))) == ["RUNNER_REQUIRED"])
        #expect(stage.state == .none)
        #expect(stage.call() == [.check], "asked again with the next call")
    }

    @Test func withoutAPhoneThereIsNoCard() {
        var stage = Stage(ready: false, stopped: true)
        #expect(answers(stage.call()) == ["PHONE_NOT_READY"])
        stage.send(.phone(id: "A", problem: away))
        #expect(stage.call() == [.answer(2, .phoneNotReady(away))])
        #expect(stage.state == .none)
    }

    @Test func allowingRunsTheCallThatWaited() {
        var stage = Stage(stopped: true)
        stage.call("tap_text", ["text": "OK"])
        stage.send(.checked(nil))
        let effects = stage.send(.allow(.act))
        #expect(starts(effects) == [1])
        #expect(runs(effects) == [1])
        #expect(notes(effects) == [.connected(.act)])
        #expect(stage.machine.glow == 0.9)
        #expect(stage.finish() == [.answer(1, done)])
        #expect(stage.machine.glow == 0.4)
    }

    @Test func aCallWaits50SecondsAndTheNextOneWaitsAtTheSameCard() {
        var stage = Stage(stopped: true)
        stage.call()
        stage.wait(2)
        stage.send(.checked(nil))
        #expect(stage.wait(47.9).isEmpty)
        #expect(answers(stage.wait(0.2)) == ["CONSENT_PENDING"])
        #expect(stage.state == .asking)
        #expect(stage.call().isEmpty, "no second card")
        #expect(runs(stage.send(.allow(.view))) == [2])
    }

    @Test func theWaitForAPersonCountsFromWhenACallArrived() {
        var stage = Stage(stopped: true)
        stage.call()
        stage.send(.checked(nil))
        #expect(answers(stage.wait(50)) == ["CONSENT_PENDING"])
        stage.call(queued: 50)
        #expect(answers(stage.wait(0)) == ["CONSENT_PENDING"], "it came with the first one")
        stage.call(queued: 40)
        #expect(stage.wait(9).isEmpty)
        #expect(answers(stage.wait(2)) == ["CONSENT_PENDING"])
        #expect(stage.state == .asking)
    }

    @Test func aCallThatRunsHasItsWholeTimeAlsoWhenItStoodInLine() {
        var stage = Stage()
        stage.admit()
        #expect(runs(stage.call("wait_for", queued: 290)) == [2])
        #expect(stage.wait(57).isEmpty)
        #expect(answers(stage.finish()) == ["ok"])
    }

    /// `agent-mobile mcp` gives up 60 seconds after a call is next, and can only guess what happened. See link.rs.
    @Test(arguments: [
        ("wait_for", ["timeout_s": 50], 3.0, true), ("wait_for", ["timeout_s": 50], 13, false), ("wait_for", ["timeout_s": 30], 43, false),
        ("wait_for", [:], 43, true), ("wait_for", ["timeout_s": 5], 45, true), ("batch", [:], 47, false), ("batch", [:], 4, true),
        ("draw", [:], 20, false), ("scroll", ["until": ["label": "Row 9"]], 20, false), ("scroll", [:], 20, true),
        ("shell", [:], 30, false), ("observe", [:], 40, true), ("tap", [:], 49, false), ("push_file", [:], 49, true),
    ] as [(String, JSON, Double, Bool)])
    func aCallThatIsAllowedLateRunsOnlyIfItCanEndInTime(_ tool: String, _ args: JSON, _ waited: Double, _ hasTime: Bool) {
        for isAgain in [false, true] {
            var stage = Stage(stopped: true)
            if isAgain {
                stage.admit()
                stage.wait(200)
                stage.send(.humanInput)
            }
            stage.call(tool, args)
            if !isAgain { stage.send(.checked(nil)) }
            stage.wait(waited)
            let effects = stage.send(isAgain ? .goOn : .allow(.act))
            #expect(runs(effects) == (hasTime ? [stage.lastID] : []))
            #expect(stage.state == .active)
            #expect(!starts(effects).isEmpty, "allowed is allowed")
            guard !hasTime else { continue }
            #expect(answers(effects) == ["CONSENT_PENDING"])
            #expect(message(effects).contains("has allowed it now") && message(effects).contains("Nothing was done"))
            #expect(message(effects).contains("Call the same tool again"))
            #expect(runs(stage.call(tool, args)) == [stage.lastID], "now it has its whole time")
        }
    }

    /// An iPhone types up to 45 seconds, see `typing_limit` in ios_client.rs. Android takes the text as a whole.
    @Test(arguments: [(2, false, 40.0, true), (400, false, 40, false), (400, false, 5, true), (1500, false, 40, false),
                      (100_000, false, 4, true), (2, true, 40, false), (2, true, 4, true)])
    func aTextIsStartedOnlyIfItCanBeTypedToItsEnd(_ letters: Int, _ clear: Bool, _ waited: Double, _ hasTime: Bool) {
        for isAndroid in [false, true] {
            var stage = Stage(ready: false, stopped: true)
            stage.send(.phone(id: "A", problem: nil, isAndroid: isAndroid))
            let args: JSON = ["text": .string(String(repeating: "x", count: letters)), "clear": .bool(clear)]
            stage.call("type_text", args)
            stage.send(.checked(nil))
            stage.wait(waited)
            let effects = stage.send(.allow(.act))
            #expect(runs(effects) == (hasTime || isAndroid ? [1] : []), "Android: \(isAndroid)")
            guard runs(effects).isEmpty else { continue }
            #expect(answers(effects) == ["CONSENT_PENDING"])
            #expect(runs(stage.call("type_text", args)) == [2], "now it has its whole time")
        }
    }

    @Test(arguments: [("observe", 40.0, 60.0), ("tap", 0, 60), ("batch", 0, 60), ("push_file", 40, 610), ("pull_file", 0, 610)])
    func whateverRunsEndsBeforeTheAgentStopsToWait(_ tool: String, _ waited: Double, _ limit: Double) {
        var stage = Stage(stopped: true)
        stage.call(tool)
        stage.send(.checked(nil))
        stage.wait(waited)
        stage.send(.allow(.act))
        #expect(answers(stage.wait(limit - 6 - waited)).isEmpty)
        #expect(answers(stage.wait(5)).count == 1)
    }

    @Test func quittingAtTheCardSaysThatNothingWasDone() {
        for isAsking in [false, true] {
            var stage = Stage(stopped: true)
            stage.call("tap_text")
            if isAsking { stage.send(.checked(nil)) }
            let effects = stage.send(.quit)
            #expect(answers(effects) == ["HUMAN_TAKEOVER"])
            #expect(message(effects).contains("quit AgentMobile") && message(effects).contains("Nothing was done"))
            #expect(stage.state == .none && notes(effects).isEmpty)
        }
    }

    @Test func consentGivenWhileNoCallWaitsHoldsForTheNextOne() {
        var stage = Stage(stopped: true)
        stage.call()
        stage.send(.checked(nil))
        stage.wait(60)
        #expect(starts(stage.send(.allow(.view))) == [1])
        #expect(stage.state == .active)
        #expect(stage.call() == [.run(Call(id: 2, client: claude, tool: "observe"), grant: 1)])
    }

    @Test func theCardLives10Minutes() {
        var stage = Stage(stopped: true)
        stage.call()
        stage.send(.checked(nil))
        stage.wait(595)
        #expect(stage.state == .asking)
        stage.call()
        #expect(answers(stage.wait(6)) == ["CONSENT_PENDING"])
        #expect(stage.state == .none)
        #expect(stage.call() == [.check], "asks anew")
    }

    @Test func aRefusalHoldsForTheConnectionOnly() {
        var stage = Stage(stopped: true)
        stage.call()
        stage.send(.checked(nil))
        let effects = stage.send(.refuse)
        #expect(answers(effects) == ["CONSENT_DENIED"])
        #expect(notes(effects) == [.refused])
        #expect(stage.state == .none)
        #expect(answers(stage.call()) == ["CONSENT_DENIED"])
        stage.send(.phone(id: "B", problem: nil))
        #expect(answers(stage.call()) == ["CONSENT_DENIED"])
        #expect(stage.call(by: codex) == [.check])
        stage.send(.left(codex.id), .left(claude.id))
        #expect(stage.call() == [.check], "a new connection")
    }

    @Test func aCheckThatHangsEnds() {
        var stage = Stage()
        stage.call()
        #expect(answers(stage.wait(21)) == ["PHONE_NOT_READY"])
        #expect(stage.state == .none)
    }

    @Test func anAgentThatGaveUpDuringTheCheckGetsNoCard() {
        var stage = Stage(stopped: true)
        stage.call()
        #expect(stage.send(.cancelled(1), .checked(nil)).isEmpty)
        #expect(stage.state == .none)
    }

    @Test func anAgentThatGaveUpAtTheCardFindsItAgain() {
        var stage = Stage(stopped: true)
        stage.call()
        stage.send(.checked(nil), .cancelled(1))
        #expect(stage.state == .asking)
        stage.call()
        #expect(runs(stage.send(.allow(.view))) == [2])
    }

    @Test func leavingTakesTheCardAway() {
        var stage = Stage(stopped: true)
        stage.call()
        stage.send(.checked(nil))
        #expect(stage.send(.left(claude.id)).isEmpty, "it was never let in, so there is nothing to stop or to log")
        #expect(stage.state == .none)
        #expect(stage.machine.client == nil)
    }
}

@Suite struct OutsideAgentLevelTests {
    @Test(arguments: AgentTool.allCases) func viewOnlyAllowsLooking(_ tool: AgentTool) {
        var stage = Stage()
        stage.admit(.view)
        let effects = stage.call(tool.rawValue, ["reason": "x"])
        let looks: Set<AgentTool> = [.observe, .waitFor, .listApps, .readLogs, .crashLogs, .askHuman]
        #expect(answers(effects) == (looks.contains(tool) ? [] : ["NOT_PERMITTED"]))
        #expect(stage.machine.isAdmitted)
    }

    @Test func aToolThatNobodyKnowsCountsAsActing() {
        var stage = Stage()
        stage.admit(.view)
        #expect(answers(stage.call("format_phone")) == ["NOT_PERMITTED"])
    }

    @Test func aToolThatNeedsMoreThanThePersonGaveIsNotRunAfterTheCard() {
        var stage = Stage(stopped: true)
        stage.call("tap")
        stage.send(.checked(nil))
        let effects = stage.send(.allow(.view))
        #expect(answers(effects) == ["NOT_PERMITTED"])
        #expect(runs(effects).isEmpty)
        #expect(stage.state == .active)
    }

    @Test(arguments: [false, true]) func anActionThatIsNotAllowedDoesNotWakeTheAgent(_ touched: Bool) {
        var stage = Stage()
        stage.admit(.view)
        stage.wait(181)
        if touched { stage.send(.humanInput) }
        let effects = stage.call("tap")
        #expect(answers(effects) == ["NOT_PERMITTED"])
        #expect(effects.count == 1, "no log, no card, nothing for the helper")
        #expect(stage.state == .standby(touched: touched))
        #expect(stage.machine.glow == 0)
        guard touched else { #expect(runs(stage.call("observe")) == [3]); return }
        stage.call("observe")
        stage.wait(51)
        #expect(answers(stage.call("tap")) == ["NOT_PERMITTED"], "Continue would not change it")
        #expect(stage.state == .paused(asked: true))
    }

    /// The strip has Stop while the agent is active, and Disconnect while it stands by or is paused.
    @Test func theWayToMoreNamesAButtonThatIsThere() {
        var stage = Stage()
        stage.admit(.view)
        #expect(message(stage.call("tap")).contains("press Stop or Disconnect next to your name"))
    }

    @Test func theRimIsBrightOnlyWhileAnActionRuns() {
        var stage = Stage()
        stage.admit()
        #expect(stage.machine.glow == 0.4)
        stage.call("observe")
        #expect(stage.machine.glow == 0.4)
        stage.finish()
        stage.call("tap")
        #expect(stage.machine.glow == 0.9)
        #expect(stage.machine.running?.tool == "tap")
    }
}

@Suite struct OutsideAgentOthersTests {
    @Test func onlyOneAgentHasThePhone() {
        var stage = Stage(stopped: true)
        for step in ["checking", "asking", "active", "standby", "paused"] {
            switch step {
            case "checking": stage.call()
            case "asking": stage.send(.checked(nil))
            case "active": stage.send(.allow(.act)); stage.lastID = 1; stage.finish()
            case "standby": stage.wait(200)
            default: stage.send(.humanInput); stage.call()
            }
            stage.lastID += 1
            #expect(answers(stage.call(by: codex)) == ["DEVICE_BUSY"], "\(step)")
        }
        let effects = stage.send(.left(claude.id))
        #expect(effects.contains(.stop))
        #expect(notes(effects) == [.disconnected])
        #expect(stage.call(by: codex) == [.check])
    }

    /// The first one never leaves by itself, also when it does nothing.
    @Test func whoeverComesSecondReadsHowThePhoneGetsFree() {
        var stage = Stage()
        stage.admit()
        stage.wait(7200)
        let text = message(stage.call(by: codex))
        #expect(text.contains("Do not keep trying") && text.contains("press Stop or Disconnect next to its name"))
        let status = stage.machine.access(of: codex).sentence(stage.machine.buttons)
        #expect(status.contains("press Stop or Disconnect"))
    }

    @Test func aStrangerWhoLeavesChangesNothing() {
        var stage = Stage()
        stage.admit()
        let before = stage.machine
        stage.call(by: codex)
        #expect(stage.send(.left(codex.id)).isEmpty)
        #expect(stage.machine == before)
    }

    @Test(arguments: ["tap", "observe"]) func anotherPhoneEndsTheGrant(_ tool: String) {
        var stage = Stage()
        stage.admit()
        stage.call(tool)
        let effects = stage.send(.phone(id: "B", problem: nil))
        #expect(answers(effects) == [tool == "tap" ? "UNKNOWN_OUTCOME" : "PHONE_NOT_READY"])
        #expect(effects.contains(.stop))
        #expect(stage.state == .none)
        #expect(stage.call() == [.check], "it has to be asked of the new phone")
    }

    @Test(arguments: ["asking", "active", "standby", "paused", "handedOver"])
    func theEndOfMirroringEndsTheGrant(_ from: String) {
        var stage = Stage(stopped: true)
        if from == "asking" { stage.call(); stage.send(.checked(nil)) } else { stage.admit() }
        if from == "standby" { stage.wait(200) }
        if from == "paused" { stage.send(.humanInput) }
        if from == "handedOver" { _ = stage.handOver() }
        let effects = stage.send(.phone(id: nil, problem: "No phone is mirrored."))
        #expect(effects.contains(.stop) == (from != "asking"))
        #expect(stage.state == .none)
        #expect(answers(stage.call()) == ["PHONE_NOT_READY"])
    }

    @Test func aShortInterruptionKeepsTheConsentAndTakesANewNumber() {
        var stage = Stage()
        stage.admit()
        stage.call("tap")
        let effects = stage.send(.phone(id: "A", problem: away))
        #expect(answers(effects) == ["UNKNOWN_OUTCOME"])
        #expect(stage.machine.glow == 0)
        #expect(answers(stage.call()) == ["PHONE_NOT_READY"])
        #expect(starts(stage.send(.phone(id: "A", problem: nil))) == [2])
        #expect(runs(stage.call()) == [4])
    }

    /// Touch may outlive the picture. Nobody sees then what the agent goes on doing, nor can anybody stop it.
    @Test(arguments: ["tap", "batch", "observe", nil]) func whatRunsEndsAtTheHelperWhenOnlyThePictureIsLost(_ tool: String?) {
        var stage = Stage()
        stage.admit()
        if let tool { stage.call(tool) }
        let effects = stage.send(.phone(id: "A", problem: away))
        #expect(effects.contains(.rest(1, handedOver: true)) && !effects.contains(.stop), "the Runner of an iPhone goes on")
        #expect(stage.send(.phone(id: "A", problem: "Still away.")).isEmpty, "once is enough")
        #expect(starts(stage.send(.phone(id: "A", problem: nil))) == [2])
    }

    @Test(arguments: ["asking", "standby", "paused", "handedOver"]) func nobodyWhoHasNoNumberGivesOneBack(_ from: String) {
        var stage = Stage(stopped: true)
        if from == "asking" { stage.call(); stage.send(.checked(nil)) } else { stage.admit() }
        if from == "standby" { stage.wait(200) }
        if from == "paused" { stage.send(.humanInput) }
        if from == "handedOver" { _ = stage.handOver() }
        #expect(stage.send(.phone(id: "A", problem: away)).isEmpty)
    }

    @Test func anInterruptedLookIsNoUnknownOutcome() {
        var stage = Stage()
        stage.admit()
        stage.call("observe")
        #expect(answers(stage.send(.phone(id: "A", problem: away))) == ["PHONE_NOT_READY"])
    }

    @Test func aPhoneThatGoesAwayDuringTheCheckEndsIt() {
        var stage = Stage()
        stage.call()
        #expect(answers(stage.send(.phone(id: "A", problem: away))) == ["PHONE_NOT_READY"])
        #expect(stage.state == .none)
    }
}

@Suite struct OutsideAgentTakeoverTests {
    @Test func aTouchEndsWhatRunsAndEverythingAfterIt() {
        var stage = Stage()
        stage.admit()
        stage.call("tap")
        let effects = stage.send(.humanInput)
        #expect(answers(effects) == ["HUMAN_TAKEOVER"])
        #expect(notes(effects) == [.paused])
        #expect(!effects.contains(.stop), "the input itself tells the helper, and the Runner stays")
        #expect(stage.state == .paused(asked: false))
        #expect(stage.machine.glow == 0)
        #expect(answers(stage.call()) == ["HUMAN_TAKEOVER"])
    }

    @Test(arguments: ["tap", "observe"]) func theMessageNamesTheStepAndForbidsARetry(_ tool: String) throws {
        var stage = Stage()
        stage.admit()
        stage.call(tool)
        guard case .answer(_, let answer)? = stage.send(.humanInput).first, case .failed(let error) = answer.result else {
            Issue.record("no answer"); return
        }
        #expect(error.message.contains(tool))
        #expect(error.message.contains("Do not retry"))
        #expect(error.message.contains("which step"))
        #expect(error.message.contains("may or may not") == (tool == "tap"))
    }

    /// Only the helper knows how far it got, and it hears of the takeover a moment later.
    @Test func aBatchSaysWhichStepsWereDone() {
        var stage = Stage()
        stage.admit()
        stage.call("batch")
        let effects = stage.send(.humanInput)
        #expect(answers(effects).isEmpty && notes(effects) == [.paused])
        #expect(stage.state == .paused(asked: false) && stage.machine.glow == 0 && stage.machine.running == nil)
        let told = stage.send(.finished(stage.lastID, grant: 1, cut("HUMAN_TAKEOVER", step: 3, of: 4)))
        #expect(answers(told) == ["HUMAN_TAKEOVER"])
        let text = message(told)
        #expect(text.contains("It was at step 3 of 4") && text.contains("The steps before it were done"))
        #expect(text.contains("press Continue") && !text.contains("words of the helper"), "\(text)")
        #expect(stage.send(.finished(stage.lastID, grant: 1, done)).isEmpty, "only once")
        #expect(stage.wait(5).isEmpty)
    }

    @Test func aBatchThatEndedInItsFirstStepHadNoneBefore() {
        var stage = Stage()
        stage.admit()
        stage.call("batch")
        stage.send(.humanInput)
        let text = message(stage.send(.finished(stage.lastID, grant: 1, cut("HUMAN_TAKEOVER", step: 1, of: 4))))
        #expect(text.contains("It was at step 1 of 4") && !text.contains("before it"), "\(text)")
    }

    @Test func withoutAWordOfTheHelperNobodyKnowsTheSteps() {
        var silent = Stage()
        silent.admit()
        silent.call("batch")
        silent.send(.humanInput)
        #expect(silent.wait(0.9).isEmpty)
        let late = silent.wait(0.2)
        #expect(answers(late) == ["HUMAN_TAKEOVER"] && message(late).contains("cannot know which of its steps"))
        #expect(silent.send(.finished(silent.lastID, grant: 1, cut("HUMAN_TAKEOVER", step: 3, of: 4))).isEmpty, "too late")
        var old = Stage()
        old.admit()
        old.call("batch")
        old.send(.humanInput)
        #expect(message(old.fail("HUMAN_TAKEOVER", grant: 1)).contains("cannot know which of its steps"))
    }

    @Test func whateverComesWhileTheStepsAreAwaitedAnswersOnce() {
        for (event, atOnce, later) in [(OutsideAgent.Input.stop, [], ["HUMAN_TAKEOVER"]), (.quit, ["HUMAN_TAKEOVER"], []),
                                       (.cancelled(2), [], []), (.goOn, [], ["HUMAN_TAKEOVER"])] {
            var stage = Stage()
            stage.admit()
            stage.call("batch")
            stage.send(.humanInput)
            let effects = stage.send(event)
            #expect(answers(effects) == atOnce)
            #expect(runs(effects).isEmpty, "nobody does it again")
            let rest = stage.wait(2)
            #expect(answers(rest) == later)
            guard event == .stop else { continue }
            #expect(message(rest).contains("pressed Stop"), "not that Continue lets it go on")
            #expect(stage.call() == [.check], "it knows of the stop already")
        }
    }

    /// These end the consent or keep the agent out, and the helper still says how far it got.
    @Test(arguments: [(OutsideAgent.Input.stop, "HUMAN_TAKEOVER", "pressed Stop during batch"),
                      (.skydive(isOpen: true), "HUMAN_TAKEOVER", "took over the phone during batch"),
                      (.phone(id: nil, problem: away), "UNKNOWN_OUTCOME", "broke during batch"),
                      (.phone(id: "B", problem: nil), "UNKNOWN_OUTCOME", "broke during batch")])
    func howeverAPersonEndsABatchItSaysWhichStepsWereDone(_ event: OutsideAgent.Input, _ code: String, _ words: String) {
        for isSilent in [false, true] {
            var stage = Stage()
            stage.admit()
            stage.call("batch")
            let effects = stage.send(event)
            #expect(answers(effects).isEmpty && effects.contains(.stop), "the helper hears of it")
            #expect(stage.machine.running == nil && stage.machine.glow == 0 && stage.machine.grant == nil)
            let told = isSilent ? stage.wait(1.1) : stage.send(.finished(stage.lastID, grant: 1, cut("HUMAN_TAKEOVER", step: 3, of: 4)))
            #expect(answers(told) == [code])
            let text = message(told)
            #expect(text.contains(words) && !text.contains("words of the helper"), "\(text)")
            #expect(text.contains("It was at step 3 of 4, ") == !isSilent && text.contains("The steps before it were done") == !isSilent, "\(text)")
            #expect(text.contains("cannot know which of its steps") == isSilent, "\(text)")
            #expect(answers(stage.wait(5)).isEmpty, "only once")
        }
    }

    /// The helper was done a moment before. What it read is not for an agent that may not look any more.
    @Test(arguments: [(OutsideAgent.Input.stop, "HUMAN_TAKEOVER"), (.humanInput, "HUMAN_TAKEOVER"),
                      (.skydive(isOpen: true), "HUMAN_TAKEOVER"), (.phone(id: nil, problem: away), "UNKNOWN_OUTCOME"),
                      (.phone(id: "B", problem: nil), "UNKNOWN_OUTCOME")])
    func nothingThatWasReadGetsOutOnceAPersonEndedIt(_ event: OutsideAgent.Input, _ code: String) {
        for isAwayBefore in [false, true] {
            var stage = Stage()
            stage.admit()
            stage.call("batch")
            if isAwayBefore { #expect(answers(stage.send(.phone(id: "A", problem: away))).isEmpty) }
            #expect(answers(stage.send(event)).isEmpty)
            let screen = AgentAnswer(.done([:], text: "THE LAST SCREEN"))
            let told = stage.send(.finished(stage.lastID, grant: 1, screen))
            #expect(answers(told) == [code])
            #expect(!text(told).contains("THE LAST SCREEN"))
        }
    }

    /// Nobody is there a second later.
    @Test func quittingWaitsForNoHelper() {
        for isStoppedBefore in [false, true] {
            var stage = Stage()
            stage.admit()
            stage.call("batch")
            if isStoppedBefore { stage.send(.stop) }
            let effects = stage.send(.quit)
            #expect(answers(effects) == ["HUMAN_TAKEOVER"])
            #expect(message(effects).contains("cannot know which of its steps"))
            #expect(effects.contains(.stop) == !isStoppedBefore)
            #expect(stage.machine.nextDeadline == nil)
        }
    }

    /// The picture goes away first. What the helper says after that has the steps in it.
    @Test func aBatchOnAPhoneThatIsLostKeepsTheWordsOfTheHelper() {
        var stage = Stage()
        stage.admit()
        stage.call("batch")
        #expect(answers(stage.send(.phone(id: "A", problem: away))).isEmpty)
        let lost = cut("UNKNOWN_OUTCOME", step: 3, of: 4)
        #expect(stage.send(.finished(stage.lastID, grant: 1, lost)) == [.answer(stage.lastID, lost)])
        stage.send(.phone(id: "A", problem: nil))
        stage.call("batch")
        stage.send(.phone(id: "A", problem: away))
        let silent = stage.wait(2)
        #expect(answers(silent) == ["UNKNOWN_OUTCOME"] && message(silent).contains("cannot know which of its steps"))
    }

    @Test func aTouchCountsWhileTheAgentOnlyMayLookAndDoesNothing() {
        var stage = Stage()
        stage.admit(.view)
        #expect(notes(stage.send(.humanInput)) == [.paused])
        #expect(answers(stage.call("observe")) == ["HUMAN_TAKEOVER"])
    }

    @Test func aResultOfTheOldNumberIsDropped() {
        var stage = Stage()
        stage.admit()
        stage.call("observe")
        let old = stage.machine.grant!
        stage.send(.humanInput)
        #expect(stage.send(.finished(stage.lastID, grant: old, done)).isEmpty)
        #expect(starts(stage.send(.goOn)) == [old + 1])
        #expect(stage.send(.finished(stage.lastID, grant: old, done)).isEmpty)
        stage.call("observe")
        #expect(stage.send(.finished(stage.lastID, grant: old, done)).isEmpty)
        #expect(answers(stage.finish()) == ["ok"])
    }

    @Test func continueBringsItBack() {
        var stage = Stage()
        stage.admit()
        stage.send(.humanInput)
        #expect(notes(stage.send(.goOn)) == [.resumed])
        #expect(stage.state == .active)
        #expect(runs(stage.call()) == [2])
    }

    /// It stood in line behind a batch, or behind an installation. The agent chose it for a screen that the person has
    /// changed since, and has not read yet that somebody took over.
    @Test func anActionFromBeforeContinueIsNotDoneAfterIt() {
        for events in [[OutsideAgent.Input.humanInput], [.skydive(isOpen: true), .skydive(isOpen: false)]] {
            var stage = Stage()
            stage.admit()
            stage.call("batch")
            events.forEach { stage.send($0) }
            stage.wait(0.6)
            stage.send(.goOn)
            #expect(answers(stage.wait(0.5)) == ["HUMAN_TAKEOVER"])
            for sent in [1.05, 0.8] {   // before the person took over, and before they gave it back
                let effects = stage.call("tap", queued: sent)
                #expect(answers(effects) == ["HUMAN_TAKEOVER"] && runs(effects).isEmpty)
                #expect(text(effects).contains("not done") && !text(effects).contains("End your turn"), "\(text(effects))")
            }
            #expect(runs(stage.call("observe", queued: 1.05)) == [stage.lastID], "to look does no harm")
            stage.finish()
            #expect(runs(stage.call("tap")) == [stage.lastID])
        }
    }

    /// Sent together with the request for help, so without knowing how it ended. After "Confirm the payment" and a no,
    /// a tap on "Pay" must not follow.
    @Test(arguments: [OutsideAgent.Input.handoffDone, .handoffRefused])
    func anActionThatWaitedBehindTheHelpIsNotDone(_ answer: OutsideAgent.Input) {
        var stage = Stage()
        stage.admit()
        _ = stage.handOver()
        stage.wait(1)
        stage.send(answer)
        let effects = stage.call("tap", queued: 1)
        #expect(answers(effects) == ["HUMAN_TAKEOVER"] && runs(effects).isEmpty)
        #expect(text(effects).contains("not done") && text(effects).contains("Look at the screen"), "\(text(effects))")
        #expect(runs(stage.call("observe", queued: 1)) == [stage.lastID], "to look does no harm")
        stage.finish()
        #expect(runs(stage.call("tap")) == [stage.lastID])
    }

    /// The first call asked the person, who had used the phone. The second one did not wait to read what it shows.
    @Test func anActionThatWaitedBehindTheQuestionToGoOnIsNotDone() {
        var stage = Stage()
        stage.admit()
        stage.wait(200)
        stage.send(.humanInput)
        stage.call("observe")
        stage.wait(1)
        #expect(runs(stage.send(.goOn)) == [stage.lastID], "the person let this one through")
        stage.finish()
        let effects = stage.call("tap", queued: 1)
        #expect(answers(effects) == ["HUMAN_TAKEOVER"] && runs(effects).isEmpty)
        #expect(runs(stage.call("tap")) == [stage.lastID])
    }

    @Test func theHelperSaysItAfterwardsAndThatChangesNothing() {
        var stage = Stage()
        stage.admit()
        let grant = stage.machine.grant!
        #expect(notes(stage.send(.humanInput)) == [.paused])
        #expect(stage.send(.revoked(grant)).isEmpty)
        stage.send(.goOn)
        #expect(stage.send(.revoked(grant)).isEmpty, "that number is over")
        #expect(stage.state == .active)
        #expect(stage.machine.grant == grant + 1)
    }

    /// Every input of a person goes through the app first. What the helper revokes by itself was the phone.
    @Test(arguments: [("tap", "UNKNOWN_OUTCOME"), ("observe", "PHONE_NOT_READY")])
    func aGrantThatTheHelperTookBackWasNotAPerson(_ tool: String, _ code: String) {
        var stage = Stage()
        stage.admit()
        stage.call(tool)
        #expect(stage.send(.revoked(1)).isEmpty, "the result follows")
        let effects = stage.fail(code, grant: 1)
        #expect(answers(effects) == [code])
        #expect(notes(effects).isEmpty)
        #expect(stage.state == .active)
        #expect(stage.send(.phone(id: "A", problem: away)).isEmpty, "the helper has let go already")
        #expect(starts(stage.send(.phone(id: "A", problem: nil))) == [2])
        #expect(runs(stage.call()) == [3])
    }

    @Test(arguments: [("tap", "UNKNOWN_OUTCOME"), ("observe", "PHONE_NOT_READY")])
    func theLossOfThePhoneAnswersWhatTheHelperDidNot(_ tool: String, _ code: String) {
        var stage = Stage()
        stage.admit()
        stage.call(tool)
        stage.send(.revoked(1))
        #expect(answers(stage.send(.phone(id: "A", problem: away))) == [code])
        #expect(stage.fail(code, grant: 1).isEmpty)
    }

    @Test func aPersonStillTakesOverAfterTheHelperTookTheGrantBack() {
        var stage = Stage()
        stage.admit()
        stage.call("tap")
        #expect(answers(stage.send(.revoked(1), .humanInput)) == ["HUMAN_TAKEOVER"])
        #expect(stage.fail("UNKNOWN_OUTCOME", grant: 1).isEmpty)
        #expect(stage.state == .paused(asked: false))
    }

    @Test(arguments: [("tap", "UNKNOWN_OUTCOME"), ("observe", "PHONE_NOT_READY")])
    func theHelperAloneNeverSpeaksOfAPerson(_ tool: String, _ code: String) {
        var stage = Stage()
        stage.admit()
        stage.call(tool)
        #expect(answers(stage.fail("HUMAN_TAKEOVER", grant: 1)) == [code])
        #expect(stage.state == .active)
    }

    @Test func aStartThatTheHelperRefusesIsTriedAgainWithTheNextCall() {
        var stage = Stage()
        stage.admit()
        stage.send(.skydive(isOpen: true), .skydive(isOpen: false))
        #expect(starts(stage.send(.goOn)) == [2])
        #expect(stage.send(.revoked(2)).isEmpty, "Skydive is still closing")
        #expect(stage.state == .active)
        let effects = stage.call("tap")
        #expect(starts(effects) == [3])
        #expect(runs(effects) == [2])
        stage.send(.revoked(3))
        #expect(answers(stage.fail("DEVICE_BUSY", grant: 3)) == ["DEVICE_BUSY"], "the helper knows why")
        stage.call("tap")
        #expect(answers(stage.finish()) == ["ok"])
    }

    @Test func touchesMeanNothingBeforeAnybodyWasLetIn() {
        var stage = Stage(stopped: true)
        #expect(stage.send(.humanInput).isEmpty)
        stage.call()
        stage.send(.checked(nil))
        #expect(stage.send(.humanInput).isEmpty)
        #expect(stage.state == .asking)
    }

    @Test func stopTellsTheAgentOnceAndThenAsksAnew() {
        var stage = Stage()
        stage.admit()
        stage.call("tap")
        let effects = stage.send(.stop)
        #expect(answers(effects) == ["HUMAN_TAKEOVER"])
        #expect(effects.contains(.stop))
        #expect(notes(effects) == [.stopped])
        #expect(stage.state == .none)
        #expect(stage.call() == [.check])
        stage.send(.checked(nil), .allow(.act))
        stage.finish()
        #expect(answers(stage.send(.stop)).isEmpty)
        #expect(answers(stage.call()) == ["HUMAN_TAKEOVER"], "it did not know yet")
        #expect(stage.call() == [.check])
    }

    @Test(arguments: ["tap", "observe"]) func stopSaysWhetherAnActionMayHaveHappened(_ tool: String) {
        var stage = Stage()
        stage.admit()
        stage.call(tool)
        let text = message(stage.send(.stop))
        #expect(text.contains("pressed Stop"))
        #expect(text.contains("may or may not") == (tool == "tap"))
        #expect(text.contains("Do not retry"))
    }

    @Test func whatWasSentBeforeStopIsOverAsWell() {
        var stage = Stage()
        stage.admit()
        stage.call("observe")
        stage.wait(3)
        stage.send(.stop)
        #expect(answers(stage.call("read_logs", queued: 2)) == ["HUMAN_TAKEOVER"])
        #expect(answers(stage.call("list_apps", queued: 1)) == ["HUMAN_TAKEOVER"])
        #expect(stage.state == .none, "no new card right after Stop")
        stage.wait(1)
        #expect(stage.call() == [.check])
    }

    @Test func stopLetsAnotherAgentIn() {
        var stage = Stage()
        stage.admit()
        stage.send(.stop)
        #expect(stage.call(by: codex) == [.check])
    }

    @Test func aCancelledActionEndsWithItsNumber() {
        var stage = Stage()
        stage.admit()
        stage.call("scroll")
        let old = stage.machine.grant!
        #expect(stage.send(.cancelled(stage.lastID)) == [.start(old + 1, .act)])
        #expect(stage.send(.finished(stage.lastID, grant: old, done)).isEmpty)
        #expect(stage.state == .active)
        #expect(stage.send(.cancelled(77)).isEmpty)
    }

    @Test func aHelperThatHangsDoesNotHoldTheAgentForever() {
        var stage = Stage()
        stage.admit()
        stage.call("tap")
        let acted = stage.wait(301)
        #expect(answers(acted).first == "UNKNOWN_OUTCOME")
        #expect(message(acted).contains("did not come to an end") && !message(acted).contains("connection broke"))
        stage.call("observe")
        #expect(answers(stage.wait(301)).first == "TIMEOUT")
    }
}

@Suite struct OutsideAgentStandbyTests {
    @Test func threeQuietMinutesEndTheLooking() {
        var stage = Stage()
        stage.admit()
        #expect(stage.wait(179).isEmpty)
        let effects = stage.wait(2)
        #expect(effects.first == .rest(1, handedOver: false))
        #expect(notes(effects) == [.standby])
        #expect(!effects.contains(.stop), "the Runner of an iPhone goes on")
        #expect(stage.state == .standby(touched: false))
        #expect(stage.machine.glow == 0)
        #expect(stage.machine.isAdmitted, "its name stays")
        #expect(stage.machine.nextDeadline == nil)
    }

    @Test func anUntouchedPhoneLetsTheNextCallThrough() {
        var stage = Stage()
        stage.admit()
        stage.wait(4000)
        let effects = stage.call("tap")
        #expect(starts(effects) == [2])
        #expect(runs(effects) == [2])
        #expect(notes(effects) == [.resumed])
        #expect(answers(stage.finish()) == ["ok"])
    }

    @Test func aTouchedPhoneAsksThePersonFirst() {
        var stage = Stage()
        stage.admit()
        stage.wait(200)
        #expect(stage.send(.humanInput).isEmpty, "nothing shows yet")
        #expect(stage.state == .standby(touched: true))
        #expect(stage.call("observe") == [.callPerson])
        #expect(stage.state == .paused(asked: true))
        #expect(answers(stage.wait(51)) == ["CONSENT_PENDING"])
        #expect(stage.call("observe").isEmpty, "goes on waiting")
        #expect(runs(stage.send(.goOn)) == [3])
    }

    @Test func everyCallStartsTheTimeAnew() {
        var stage = Stage()
        stage.admit()
        for _ in 0..<5 {
            stage.wait(150)
            stage.call()
            stage.finish()
        }
        #expect(stage.state == .active)
    }

    @Test func aRunningCallIsNotQuiet() {
        var stage = Stage()
        stage.admit()
        stage.wait(170)
        stage.call("wait_for")
        #expect(stage.wait(50).isEmpty)
        #expect(stage.state == .active)
        stage.finish()
        #expect(stage.wait(170).isEmpty)
        #expect(notes(stage.wait(20)) == [.standby])
    }

    @Test func disconnectWorksInStandby() {
        var stage = Stage()
        stage.admit()
        stage.wait(200)
        #expect(stage.send(.stop).contains(.stop))
        #expect(stage.state == .none)
    }
}

@Suite struct OutsideAgentSkydiveTests {
    @Test func openingSkydivePausesTheAgent() {
        var stage = Stage()
        stage.admit()
        stage.call("tap")
        let effects = stage.send(.skydive(isOpen: true))
        #expect(answers(effects) == ["HUMAN_TAKEOVER"], "busy would invite it to tap once more")
        #expect(message(effects).contains("may or may not"))
        #expect(effects.contains(.stop), "no input of a person tells the helper this time")
        #expect(notes(effects) == [.paused])
        #expect(answers(stage.call()) == ["DEVICE_BUSY"])
        #expect(stage.send(.goOn).isEmpty, "not while Skydive runs")
        stage.send(.skydive(isOpen: false))
        #expect(answers(stage.call()) == ["HUMAN_TAKEOVER"], "only the person lets it go on")
        #expect(starts(stage.send(.goOn)) == [2])
    }

    @Test func aLookThatSkydiveEndedMaySimplyBeRepeated() {
        var stage = Stage()
        stage.admit()
        stage.call("observe")
        #expect(answers(stage.send(.skydive(isOpen: true))) == ["DEVICE_BUSY"])
    }

    @Test func skydiveComesBeforeTheCard() {
        var stage = Stage(stopped: true)
        stage.send(.skydive(isOpen: true))
        #expect(answers(stage.call()) == ["DEVICE_BUSY"])
        stage.send(.skydive(isOpen: false))
        stage.call()
        stage.send(.checked(nil))
        #expect(answers(stage.send(.skydive(isOpen: true))) == ["DEVICE_BUSY"])
        #expect(stage.state == .none)
        stage.send(.skydive(isOpen: false))
        #expect(stage.call() == [.check])
    }

    @Test(arguments: ["standby", "handedOver", "paused"]) func itPausesFromEveryOtherState(_ from: String) {
        var stage = Stage()
        stage.admit()
        if from == "standby" { stage.wait(200) }
        if from == "handedOver" { _ = stage.handOver() }
        if from == "paused" { stage.send(.humanInput) }
        stage.send(.skydive(isOpen: true), .skydive(isOpen: false))
        #expect(stage.state == .paused(asked: false))
    }
}

@Suite struct OutsideAgentHandoffTests {
    @Test func thePersonDoesItAndTheAgentGoesOn() {
        var stage = Stage()
        stage.admit()
        let effects = stage.call("ask_human", ["reason": "Enter the\npasscode"])
        #expect(effects.first == .rest(1, handedOver: true))
        #expect(effects.contains(.callPerson))
        guard case .handedOver(let handoff) = stage.state else { Issue.record("\(stage.state)"); return }
        #expect(handoff.reason == "Enter the passcode")
        #expect(stage.machine.glow == 0)
        #expect(stage.send(.humanInput, .revoked(1)).isEmpty, "that is what it asked for")
        let end = stage.send(.handoffDone)
        #expect(answers(end) == ["done"])
        #expect(starts(end) == [2])
        #expect(notes(end) == [.helpDone])
        #expect(stage.state == .active)
    }

    /// The helper rests already, but what the agent has seen still counted until then.
    @Test func theHelperHearsOfItAlsoAfterAQuietTime() {
        var stage = Stage()
        stage.admit()
        stage.wait(181)
        #expect(stage.state == .standby(touched: false))
        #expect(stage.call("ask_human", ["reason": "Enter the passcode"]).contains(.rest(1, handedOver: true)))
        #expect(starts(stage.send(.handoffDone)) == [2])
    }

    @Test func aRefusalIsAnAnswerToo() {
        var stage = Stage()
        stage.admit()
        _ = stage.handOver()
        #expect(answers(stage.send(.handoffRefused)) == ["refused"])
        #expect(stage.state == .active)
    }

    @Test func itWaits50SecondsAndGoesOnWithTheNumber() {
        var stage = Stage()
        stage.admit()
        let id = stage.handOver()
        #expect(answers(stage.wait(51)) == ["waiting"])
        #expect(stage.call("ask_human", ["handoff_id": .string(id)]).isEmpty)
        #expect(answers(stage.wait(51)) == ["waiting"])
        stage.send(.handoffDone)
        #expect(answers(stage.call("ask_human", ["handoff_id": .string(id)])) == ["done"], "also when it is over")
    }

    @Test func nothingElseWorksMeanwhile() {
        var stage = Stage()
        stage.admit()
        let id = stage.handOver()
        stage.wait(51)
        for tool in ["observe", "tap"] {
            guard case .answer(_, let answer)? = stage.call(tool).first, case .failed(let error) = answer.result else {
                Issue.record("no answer"); return
            }
            #expect(error.code == "CONSENT_PENDING")
            #expect(error.data?["handoff_id"] == .string(id))
        }
    }

    @Test func thereIsOneCardAtATime() {
        var stage = Stage()
        stage.admit()
        let id = stage.handOver()
        stage.wait(51)
        #expect(stage.call("ask_human", ["reason": "Something else"]).isEmpty)
        guard case .handedOver(let handoff) = stage.state else { Issue.record("\(stage.state)"); return }
        #expect(handoff.id == id)
        #expect(handoff.reason == "Enter the passcode")
    }

    /// The person may have done it on the phone itself, which nobody here can see, and was promised that the agent does
    /// not look before they answered.
    @Test(arguments: [true, false]) func after10MinutesItIsOverAndNobodyLooksWithoutAsking(_ touched: Bool) {
        var stage = Stage()
        stage.admit()
        let id = stage.handOver()
        if touched { stage.send(.humanInput) }
        stage.wait(590)
        stage.call("ask_human", ["handoff_id": .string(id)])
        let over = stage.wait(11)
        #expect(answers(over) == ["TIMEOUT"])
        #expect(!message(over).contains("Nobody did it"), "nobody knows that")
        #expect(answers(stage.call("ask_human", ["handoff_id": .string(id)])) == ["TIMEOUT"])
        #expect(stage.machine.access(of: claude) == .asksAgain)
        #expect(stage.call("observe") == [.callPerson])
        #expect(stage.state == .paused(asked: true))
        let waiting = stage.wait(51)
        #expect(answers(waiting) == ["CONSENT_PENDING"])
        #expect(!message(waiting).contains("the person used the phone"), "nobody knows that either")
        #expect(runs(stage.send(.goOn)).isEmpty)
        #expect(runs(stage.call("observe")) == [stage.lastID])
    }

    /// Whatever ends the wait, the agent reads what is true: the call that waits at that moment, and each later one with
    /// the number.
    @Test func howItEndedIsToldAtOnceAndAlsoLater() {
        func ended(_ events: OutsideAgent.Input...) -> String {
            var stage = Stage()
            stage.admit()
            let number: JSON = ["handoff_id": .string(stage.handOver())]
            var waiting = stage
            stage.wait(51)
            events.forEach { stage.send($0) }
            stage.wait(60)
            let first = stage.call("ask_human", number)
            #expect(stage.call("ask_human", number).map(text) == first.map(text), "each time the same")
            #expect(waiting.send(events[0]).filter(isAnswer).map(text) == first.map(text), "it does not know the number yet")
            return text(first)
        }
        #expect(ended(.handoffDone).contains("The person says it is done"))
        #expect(ended(.handoffDone, .stop).contains("The person says it is done"))
        #expect(ended(.handoffDone, .skydive(isOpen: true)).contains("The person says it is done"))
        #expect(ended(.handoffRefused, .humanInput).contains("The person did not do it"))
        let cutOff = [
            (ended(.stop), "pressed Stop"), (ended(.quit), "quit AgentMobile"),
            (ended(.phone(id: nil, problem: away)), "ended mirroring"),
            (ended(.skydive(isOpen: true)), "opened Skydive"),
            (ended(.skydive(isOpen: true), .skydive(isOpen: false)), "opened Skydive"),
        ]
        for (heard, why) in cutOff {
            #expect(heard.contains(why) && heard.contains("nobody knows whether it was done"), "\(heard)")
            #expect(!heard.contains("did not do it") && !heard.contains("Nothing was done"), "\(heard)")
        }
    }

    /// The next call of any kind hears of Stop when none waits.
    @Test func whoeverIsStoppedDuringTheHelpHearsThatNobodyAnswered() {
        var stage = Stage()
        stage.admit()
        _ = stage.handOver()
        stage.wait(51)
        stage.send(.stop)
        let next = stage.call("observe")
        #expect(answers(next) == ["HUMAN_TAKEOVER"])
        #expect(text(next).contains("nobody knows whether it was done") && !text(next).contains("Nothing was done"), "\(text(next))")
        #expect(stage.call("observe") == [.check])
    }

    @Test func whoeverWasStoppedAfterTheHelpStillHearsOfTheStop() {
        var stage = Stage()
        stage.admit()
        let number: JSON = ["handoff_id": .string(stage.handOver())]
        stage.wait(51)
        stage.send(.handoffDone, .stop)
        #expect(answers(stage.call("ask_human", number)) == ["done"])
        #expect(answers(stage.call()) == ["HUMAN_TAKEOVER"], "before a new card")
        #expect(stage.call() == [.check])
    }

    @Test func wrongNumbersAndMissingReasonsAreRefused() {
        var stage = Stage()
        #expect(answers(stage.call("ask_human")) == ["INVALID_ARGUMENT"], "also without consent, and without a card")
        #expect(answers(stage.call("ask_human", ["handoff_id": "h9"])) == ["INVALID_ARGUMENT"])
        #expect(stage.state == .none)
        stage.admit()
        #expect(answers(stage.call("ask_human", ["reason": " \n"])) == ["INVALID_ARGUMENT"])
        _ = stage.handOver()
        #expect(answers(stage.call("ask_human", ["handoff_id": "h9"])) == ["INVALID_ARGUMENT"])
    }

    @Test func askingForHelpFirstNeedsConsent() {
        var stage = Stage(stopped: true)
        stage.call("ask_human", ["reason": "Unlock it"])
        stage.send(.checked(nil))
        stage.wait(30)
        stage.send(.allow(.view))
        guard case .handedOver = stage.state else { Issue.record("\(stage.state)"); return }
        #expect(answers(stage.wait(20)) == ["waiting"], "50 seconds for both questions")
    }

    @Test func leavingEndsIt() {
        var stage = Stage()
        stage.admit()
        _ = stage.handOver()
        #expect(stage.send(.left(claude.id)).contains(.stop))
        #expect(stage.state == .none)
    }

    @Test func stopEndsIt() {
        var stage = Stage()
        stage.admit()
        _ = stage.handOver()
        #expect(answers(stage.send(.stop)) == ["HUMAN_TAKEOVER"])
        #expect(stage.state == .none)
    }
}

@Suite struct OutsideAgentStatusTests {
    @Test func everyAgentHearsWhatItMayDo() {
        var stage = Stage(stopped: true)
        #expect(stage.machine.access(of: claude) == .none)
        stage.call()
        #expect(stage.machine.access(of: claude) == .asking)
        #expect(stage.machine.access(of: codex) == .busy)
        stage.send(.checked(nil), .allow(.view))
        #expect(stage.machine.access(of: claude) == .view)
        stage.finish()
        _ = stage.handOver()
        #expect(stage.machine.access(of: claude) == .handedOver)
        stage.send(.handoffDone, .humanInput)
        #expect(stage.machine.access(of: claude) == .paused)
        stage.send(.stop)
        stage.call(by: codex)
        stage.send(.checked(nil), .refuse)
        #expect(stage.machine.access(of: codex) == .refused)
        stage.send(.skydive(isOpen: true))
        #expect(stage.machine.access(of: claude) == .busy)
    }

    @Test func whoeverWasNotStoppedMayActFromTheStart() {
        var stage = Stage()
        #expect(stage.machine.access(of: claude) == .act)
        stage.call()
        #expect(stage.machine.access(of: claude) == .act)
        stage.send(.checked(nil), .stop)
        #expect(stage.machine.access(of: claude) == .none)
        #expect(stage.machine.access(of: codex) == .act)
        let next = stage.machine.access(of: claude).sentence(stage.machine.buttons)
        #expect(next.contains("The next other call asks them"))
    }

    @Test func afterATouchInStandbyTheStatusSaysThatThePersonIsAsked() {
        var stage = Stage()
        stage.admit()
        stage.wait(181)
        #expect(stage.machine.access(of: claude) == .act, "it goes on by itself")
        stage.send(.humanInput)
        let access = stage.machine.access(of: claude)
        #expect(access == .asksAgain)
        #expect(access.sentence(stage.machine.buttons).contains("The next call asks them whether you may go on"))
    }

    /// The agent repeats them to the person, who looks for a button with these words.
    @Test func theButtonsAreCalledAsInTheWindow() {
        var stage = Stage()
        stage.machine = OutsideAgent(buttons: .init(stop: "停止", goOn: "继续", disconnect: "断开"))
        stage.send(.phone(id: "A", problem: nil))
        stage.admit(.view)
        var texts = [message(stage.call("tap")), message(stage.call(by: codex))]
        stage.call("observe")
        texts.append(message(stage.send(.humanInput)))
        texts.append(message(stage.call()))
        texts.append(stage.machine.access(of: claude).sentence(stage.machine.buttons))
        texts.append(stage.machine.access(of: codex).sentence(stage.machine.buttons))
        stage.send(.stop)
        texts.append(message(stage.call()))
        for text in texts {
            #expect(["停止", "继续", "断开"].contains { text.contains($0) }, "\(text)")
            #expect(!["Stop", "Continue", "Disconnect"].contains { text.contains($0) }, "\(text)")
        }
    }

    /// Whatever happens in whatever order: each call has one answer at most, a call only runs with a live number, and
    /// the rim shines exactly while a look would be answered.
    @Test(arguments: 0..<300) func randomLivesKeepTheRules(_ seed: UInt64) {
        var random = Dice(state: seed)
        var stage = Stage()
        var answered: Set<UInt64> = []
        var started: UInt64 = 0
        var open: Set<Int> = []   // connections with a call that has no answer
        for _ in 0..<60 {
            let who = Bool.random(using: &random) ? claude : codex
            let before = stage.state
            var isHelped = false
            let effects: [Effect]
            switch Int.random(in: 0..<17, using: &random) {
            case 0...4 where !open.contains(who.id):
                open.insert(who.id)
                effects = stage.call(["observe", "tap", "ask_human", "wait_for", "batch"].randomElement(using: &random)!, ["reason": "r"], by: who)
            case 5: effects = stage.send(.checked(nil))
            case 6: effects = stage.send(.allow(Bool.random(using: &random) ? .act : .view))
            case 7: effects = stage.send(.humanInput)
            case 8: effects = stage.send(.goOn)
            case 9: effects = stage.finish()
            case 10: effects = stage.wait(Double.random(in: 1...200, using: &random))
            case 11: isHelped = true; effects = stage.send(.handoffDone)
            case 12: effects = stage.send(.phone(id: "A", problem: Bool.random(using: &random) ? nil : away))
            case 13: effects = stage.send(.skydive(isOpen: Bool.random(using: &random)))
            case 14: effects = stage.send(Bool.random(using: &random) ? .stop : .quit)
            case 15: effects = stage.machine.grant.map { stage.send(.revoked($0)) } ?? []
            default: effects = stage.send(.left(who.id)); open.remove(who.id)
            }
            // A help that nobody spoke of ends in no state from which the agent looks by itself.
            if case .handedOver = before, !isHelped, stage.state == .active || stage.state == .standby(touched: false) {
                Issue.record("nobody was asked")
            }
            for effect in effects {
                switch effect {
                case .answer(let id, _): #expect(answered.insert(id).inserted, "answered twice")
                case .start(let grant, _): #expect(grant > started); started = grant
                case .run(let call, let grant):
                    #expect(grant == started && stage.machine.state != .none)
                    #expect(!answered.contains(call.id))
                default: break
                }
            }
            if let pending = stage.machine.pending { open = [pending.call.client.id] } else { open = [] }
            if let batch = stage.machine.endedBatch { open.insert(batch.call.client.id) }
            guard stage.machine.pending == nil, let client = stage.machine.client else { continue }
            let state = stage.state
            var next = stage
            let wouldLook = !runs(next.call("observe", by: client)).isEmpty
            #expect((stage.machine.glow > 0) == (wouldLook && state != .standby(touched: false)), "\(state)")
        }
    }
}

/// SplitMix64. The same seed gives the same life.
private struct Dice: RandomNumberGenerator {
    var state: UInt64

    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
