import Foundation
import Testing
@testable import MirrorKit

private typealias Client = OutsideAgent.Client
private typealias Call = OutsideAgent.Call
private typealias Effect = OutsideAgent.Effect

private let claude = Client(id: 1, name: "claude-code", launcher: "Terminal")
private let codex = Client(id: 2, name: "codex", launcher: "iTerm")
private let basil = AppOnPhone(name: "Basil", id: "com.example.basil", version: "1.2")

/// A machine with a clock, a phone that is ready, and an agent that may act.
private struct Stage {
    var machine = OutsideAgent()
    var now: TimeInterval = 1000
    var lastID: UInt64 = 0

    init(admitted: Bool = true) {
        send(.phone(id: "A", problem: nil))
        guard admitted else { return }
        call("observe")
        send(.checked(nil), .allow(.act), .finished(1, grant: 1, AgentAnswer(.done([:], text: ""))))
    }

    @discardableResult
    mutating func send(_ inputs: OutsideAgent.Input...) -> [Effect] { inputs.flatMap { machine.handle($0, now: now) } }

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
    mutating func call(_ tool: String, _ args: JSON = [:], by client: Client = claude, queued: Double = 0) -> [Effect] {
        lastID += 1
        return send(.call(Call(id: lastID, client: client, tool: tool, args: args), at: now - queued))
    }

    @discardableResult
    mutating func install(_ more: JSON = [:]) -> [Effect] {
        var args = more
        args["path"] = "/a.apk"
        return call("install_app", args)
    }

    mutating func underWay() {
        install()
        send(.inspected("h1", .success(basil)), .agree, .rechecked("h1", nil))
    }
}

/// "ok", the state of a handoff, or the code of the error.
private func answers(_ effects: [Effect]) -> [String] {
    effects.compactMap { effect in
        guard case .answer(_, let answer) = effect else { return nil }
        switch answer.result {
        case .done(let value, _): return value["state"]?.string ?? "ok"
        case .failed(let error): return error.code
        }
    }
}

private func text(_ effects: [Effect]) -> String {
    effects.compactMap { effect in
        guard case .answer(_, let answer) = effect else { return nil }
        switch answer.result {
        case .done(_, let text): return text
        case .failed(let error): return error.message
        }
    }.joined(separator: "\n")
}

private func ends(_ effects: [Effect]) -> [OutsideAgent.Ask.End] {
    effects.compactMap { if case .askEnded(_, let end) = $0 { end } else { nil } }
}

@Suite struct OutsideAskTests {
    private let done = AgentAnswer(.done([:], text: "Installed."))

    @Test func nobodyIsAskedBeforeTheHelperHasLooked() throws {
        var stage = Stage()
        let effects = stage.install()
        guard case .inspect(let ask, grant: 1)? = effects.first, effects.count == 1 else { Issue.record("\(effects)"); return }
        #expect(ask.id == "h1")
        #expect(!stage.machine.asksYesOrNo)
        #expect(stage.send(.agree).isEmpty, "to nothing")
        #expect(stage.send(.inspected("h1", .success(basil))) == [.callPerson])
        #expect(stage.machine.asksYesOrNo)
        guard case .recheck? = stage.send(.agree).first else { Issue.record("not looked at again"); return }
        #expect(stage.send(.agree).isEmpty, "only once")
        #expect(stage.send(.rechecked("h2", nil)).isEmpty, "of another one")
        guard case .carryOut(_, grant: 1)? = stage.send(.rechecked("h1", nil)).first else { Issue.record("not carried out"); return }
        #expect(stage.send(.rechecked("h1", nil)).isEmpty, "only once")
        #expect(!stage.machine.asksYesOrNo)
        #expect(answers(stage.send(.carriedOut("h1", done))) == ["done"])
    }

    @Test func theTimeInLineCountsAsWaiting() {
        var stage = Stage()
        stage.call("install_app", ["path": "/a.apk"], queued: 45)
        #expect(answers(stage.wait(4)).isEmpty)
        #expect(answers(stage.wait(2)) == ["waiting"])
    }

    /// Reading needs the grant. The question and the installation do not.
    @Test func aTakeoverEndsOnlyTheReading() {
        var stage = Stage()
        stage.install()
        let effects = stage.send(.humanInput)
        #expect(answers(effects) == ["HUMAN_TAKEOVER"])
        #expect(ends(effects) == [.interrupted])
        #expect(stage.machine.ask == nil)
        stage.send(.goOn)
        stage.install()
        stage.send(.inspected("h2", .success(basil)))
        #expect(answers(stage.send(.humanInput)).isEmpty)
        #expect(stage.machine.asksYesOrNo)
        #expect(stage.machine.state == .paused(asked: false))
    }

    @Test func aHelperThatMissedTheGrantIsNoTakeover() {
        let missed = ToolError(code: "HUMAN_TAKEOVER", message: "")
        var stage = Stage()
        stage.install()
        #expect(answers(stage.send(.inspected("h1", .failure(missed)))) == ["PHONE_NOT_READY"])
        stage.install()
        stage.send(.inspected("h2", .success(basil)), .agree, .rechecked("h2", nil))
        #expect(answers(stage.send(.carriedOut("h2", AgentAnswer(.failed(missed))))) == ["PHONE_NOT_READY"])
        #expect(stage.machine.state == .active)
    }

    @Test func aPhoneThatIsAwayForAMomentKeepsTheQuestion() {
        var stage = Stage()
        stage.install()
        stage.send(.inspected("h1", .success(basil)), .phone(id: "A", problem: "away"))
        #expect(stage.machine.asksYesOrNo)
        #expect(stage.send(.agree).isEmpty, "nothing could be installed now")
        stage.send(.phone(id: "A", problem: nil))
        #expect(!stage.send(.agree).isEmpty)
        #expect(!stage.send(.rechecked("h1", nil)).isEmpty)
        #expect(ends(stage.send(.phone(id: "A", problem: "away"))).isEmpty, "the helper says how it ends")
    }

    @Test(arguments: [false, true]) func skydiveTakesTheQuestionAwayButNotTheInstallation(_ isUnderWay: Bool) {
        var stage = Stage()
        if isUnderWay { stage.underWay() } else { stage.install(); stage.send(.inspected("h1", .success(basil))) }
        let effects = stage.send(.skydive(isOpen: true))
        #expect(answers(effects) == (isUnderWay ? [] : ["DEVICE_BUSY"]))
        #expect(ends(effects) == (isUnderWay ? [] : [.interrupted]))
        #expect((stage.machine.ask != nil) == isUnderWay)
    }

    @Test func givingUpTakesAQuestionAwayThatNobodyHasSeen() {
        var stage = Stage()
        stage.install()
        #expect(ends(stage.send(.cancelled(2))) == [.interrupted])
        stage.install()
        stage.send(.inspected("h2", .success(basil)))
        #expect(stage.send(.cancelled(3)).isEmpty)
        #expect(stage.machine.asksYesOrNo, "the agent may come back to it")
    }

    @Test func everyWaitHasAnEnd() {
        var stage = Stage()
        stage.install()
        #expect(ends(stage.wait(400)) == [.interrupted], "a helper that does not answer")
        stage.install()
        stage.send(.inspected("h2", .success(basil)))
        #expect(ends(stage.wait(601)) == [.refused])
        stage.install()
        stage.send(.inspected("h3", .success(basil)), .agree, .rechecked("h3", nil))
        #expect(ends(stage.wait(601)).isEmpty, "the helper has ten minutes")
        #expect(ends(stage.wait(60)) == [.interrupted])
        #expect(answers(stage.install(["handoff_id": "h3"])) == ["UNKNOWN_OUTCOME"])
    }

    /// Between the yes and the installation nothing has reached the phone, so nobody has to guess.
    @Test func whateverEndsItBeforeTheFileWasLookedAtAgainHasChangedNothing() {
        let events: [(OutsideAgent.Input, String)] = [
            (.rechecked("h1", ToolError(code: "NOT_PERMITTED", message: "changed")), "NOT_PERMITTED"),
            (.stop, "HUMAN_TAKEOVER"), (.phone(id: "B", problem: nil), "PHONE_NOT_READY"), (.skydive(isOpen: true), "DEVICE_BUSY"),
        ]
        for (event, code) in events {
            var stage = Stage()
            stage.install()
            stage.send(.inspected("h1", .success(basil)), .agree)
            let effects = stage.send(event)
            #expect(answers(effects) == [code])
            #expect(!text(effects).contains("may not have reached"), "\(text(effects))")
            #expect(stage.machine.ask == nil)
            #expect(stage.send(.rechecked("h1", nil)).isEmpty, "too late")
        }
        var away = Stage()
        away.install()
        away.send(.inspected("h1", .success(basil)), .agree)
        #expect(answers(away.send(.phone(id: "A", problem: "away"))).isEmpty)
        #expect(answers(away.send(.rechecked("h1", nil))) == ["PHONE_NOT_READY"])
        var silent = Stage()
        silent.install()
        silent.send(.inspected("h1", .success(basil)), .agree)
        #expect(ends(silent.wait(301)) == [.interrupted])
    }

    /// Whoever touches the picture right after "Install" does so for the phone's own question.
    @Test func aTakeoverBeforeTheFileWasLookedAtAgainEndsNothing() {
        var stage = Stage()
        stage.install()
        stage.send(.inspected("h1", .success(basil)), .agree)
        #expect(ends(stage.send(.humanInput)).isEmpty)
        let effects = stage.send(.rechecked("h1", nil))
        #expect(effects.contains { if case .carryOut = $0 { true } else { false } })
        #expect(stage.machine.state == .paused(asked: false) && stage.machine.grant == nil)
    }

    @Test func whoeverWaitsReadsWhatElseWorks() {
        var stage = Stage()
        stage.underWay()
        #expect(text(stage.wait(51)).contains("You can use other tools meanwhile."))
        stage.install(["handoff_id": "h1"])
        stage.send(.humanInput)
        let paused = text(stage.wait(51))
        #expect(paused.contains("handoff_id “h1”") && paused.contains("no other tool works until they press Continue"))
        #expect(!paused.contains("You can use other tools"))
        stage.send(.goOn)
        stage.call("ask_human", ["reason": "Passcode"])
        stage.wait(51)
        stage.install(["handoff_id": "h1"])
        let helping = text(stage.wait(51))
        #expect(helping.contains("Every other tool waits") && !helping.contains("You can use other tools"))
    }

    @Test func aPausedAgentThatIsRefusedIsNotSentToFindAnotherWay() {
        var stage = Stage()
        stage.install()
        stage.send(.inspected("h1", .success(basil)))
        var active = stage
        #expect(text(active.send(.refuse)).contains("Find another way"))
        stage.send(.humanInput)
        let refused = text(stage.send(.refuse))
        #expect(refused.contains("nothing was installed") && refused.contains("They press Continue"))
        #expect(!refused.contains("Find another way"))
    }

    /// Whoever confirms on the phone takes over, and mostly presses Continue before the agent comes back.
    @Test func thePauseIsToldOnlyWhileItLasts() {
        for isRefused in [false, true] {
            var stage = Stage()
            if isRefused { stage.install(); stage.send(.inspected("h1", .success(basil))) } else { stage.underWay() }
            stage.wait(51)
            stage.send(.humanInput)
            stage.send(isRefused ? .refuse : .carriedOut("h1", done))
            let paused = text(stage.install(["handoff_id": "h1"]))
            #expect(paused.contains("End your turn") && paused.contains("They press Continue"), "\(paused)")
            stage.send(.goOn)
            let after = text(stage.install(["handoff_id": "h1"]))
            #expect(!after.contains("took over") && !after.contains("Continue"), "\(after)")
            #expect(after.contains(isRefused ? "Find another way" : "Installed."))
            stage.send(.humanInput)
            #expect(text(stage.install(["handoff_id": "h1"])) == paused)
        }
    }

    @Test func anotherAgentDoesNotHearHowItEnded() {
        var stage = Stage()
        stage.underWay()
        stage.send(.carriedOut("h1", done), .stop)
        #expect(answers(stage.call("install_app", ["handoff_id": "h1"], by: codex)) == ["INVALID_ARGUMENT"])
    }

    @Test func theAgentThatWasStoppedStillHearsHowItEnded() {
        var stage = Stage()
        stage.underWay()
        stage.wait(51)
        stage.send(.stop)
        for _ in 1...2 {
            let effects = stage.install(["handoff_id": "h1"])
            #expect(answers(effects) == ["HUMAN_TAKEOVER"])
            #expect(text(effects).contains("pressed Stop during install_app. It may or may not have reached the phone"))
            #expect(!text(effects).contains("Nothing was done"))
        }
        #expect(stage.machine.state == .none, "no new card for that")
        #expect(stage.call("observe") == [.check], "it knows of the stop")
    }

    /// The person watched it being installed, and then pressed Stop.
    @Test func whatWasDoneBeforeStopIsToldAsDone() {
        var stage = Stage()
        stage.underWay()
        stage.wait(51)
        stage.send(.carriedOut("h1", done), .stop)
        for _ in 1...2 {
            let effects = stage.install(["handoff_id": "h1"])
            #expect(answers(effects) == ["done"] && text(effects) == "Installed.")
        }
        let next = stage.call("observe")
        #expect(answers(next) == ["HUMAN_TAKEOVER"] && text(next).contains("Nothing was done for this call"))
        #expect(stage.call("observe") == [.check])
    }

    /// Whichever call hears of Stop, it also hears of the installation that Stop cut off.
    @Test func whoeverIsStoppedHearsOfTheInstallationToo() {
        for end in [OutsideAgent.Input.stop, .quit] {
            for tool in ["observe", "tap", "batch", nil] {
                var stage = Stage()
                stage.underWay()
                stage.wait(51)
                if let tool { stage.call(tool) }
                var effects = stage.send(end)
                if tool == "batch" { effects += stage.wait(2) }
                if tool == nil { effects += stage.call("observe") }
                #expect(answers(effects) == ["HUMAN_TAKEOVER"])
                let heard = text(effects)
                #expect(heard.contains("install_app") && heard.contains("may or may not have reached the phone"), "\(tool ?? "-"): \(heard)")
                #expect(heard.contains("Nothing was done for this call") == (tool == "observe"), "\(heard)")
                #expect(heard.contains("during tap") == (tool == "tap") && heard.contains("during batch") == (tool == "batch"))
            }
        }
        var idle = Stage()
        idle.call("tap")
        #expect(!text(idle.send(.stop)).contains("install"), "there was none")
    }

    /// It asked for help while the app was being installed, and hears of both.
    @Test(arguments: ["ask_human", "install_app", nil]) func whoeverIsStoppedHearsOfTheHelpAndTheInstallation(_ waiting: String?) {
        var stage = Stage()
        stage.underWay()
        stage.wait(51)
        stage.call("ask_human", ["reason": "Pay"])
        if waiting != "ask_human" { stage.wait(51) }
        if waiting == "install_app" { stage.install(["handoff_id": "h1"]) }
        var effects = stage.send(.stop)
        if waiting == nil { effects = stage.call("observe") }
        #expect(answers(effects) == ["HUMAN_TAKEOVER"])
        let heard = text(effects)
        #expect(heard.contains("install_app") && heard.contains("may or may not have reached the phone"), "\(heard)")
        #expect(heard.contains("your request for help, so nobody knows whether it was done"), "\(heard)")
        #expect(!heard.contains("Nothing was done"), "\(heard)")
    }

    /// It says nothing about the screen, and nobody else can say it.
    @Test func howItEndedIsToldWhoeverHasThePhoneBySince() {
        let others: [[OutsideAgent.Input]] = [
            [.stop, .call(Call(id: 90, client: codex, tool: "observe"), at: 0), .checked(nil), .allow(.act), .humanInput],
            [.skydive(isOpen: true)], [.phone(id: "B", problem: nil)], [.phone(id: nil, problem: "away")],
        ]
        for events in others {
            var stage = Stage()
            stage.underWay()
            stage.wait(51)
            stage.send(.carriedOut("h1", done))
            events.forEach { stage.send($0) }
            let effects = stage.install(["handoff_id": "h1"])
            #expect(answers(effects) == ["done"] && text(effects).contains("Installed."), "\(events)")
            #expect(text(effects).contains("Continue") == (events == [.skydive(isOpen: true)]), "of the pause of another agent")
        }
    }

    /// The question is gone, so waiting for it with the number leads nowhere.
    @Test func aQuestionThatWasTakenAwayIsNotWaitedForAgain() {
        var closed = Stage()
        closed.install()
        closed.send(.inspected("h1", .success(basil)))
        closed.wait(51)
        closed.send(.skydive(isOpen: true), .skydive(isOpen: false), .goOn)
        var away = Stage()
        away.install()
        away.send(.inspected("h1", .success(basil)))
        away.wait(51)
        away.send(.agree, .phone(id: "A", problem: "away"), .rechecked("h1", nil), .phone(id: "A", problem: nil))
        for var stage in [closed, away] {
            let heard = text(stage.install(["handoff_id": "h1"]))
            #expect(heard.contains("nothing was installed") && heard.contains("Call it without a handoff_id"), "\(heard)")
        }
    }

    /// Whatever happens in whatever order: every ask ends once, only a yes carries it out, and it is the only card.
    @Test(arguments: 0..<300) func randomLivesKeepTheRules(_ seed: UInt64) {
        var random = Dice(state: seed)
        var stage = Stage(admitted: false)
        var answered: Set<UInt64> = []
        var (begun, over, agreed): (Set<String>, Set<String>, Set<String>) = ([], [], [])
        for _ in 0..<80 {
            let id = stage.machine.ask?.id ?? "h1"
            let effects: [Effect]
            switch Int.random(in: 0..<22, using: &random) {
            case 0...4 where stage.machine.pending == nil:
                let tool = ["observe", "ask_human", "install_app", "uninstall_app"].randomElement(using: &random)!
                effects = stage.call(tool, Bool.random(using: &random) ? ["reason": "r", "handoff_id": .string(id)] : ["reason": "r"])
            case 5: effects = stage.send(.checked(nil))
            case 6: effects = stage.send(.allow(.act))
            case 7: effects = stage.send(.humanInput)
            case 8: effects = stage.send(.goOn)
            case 9: effects = stage.send(.finished(stage.lastID, grant: stage.machine.grant ?? 0, done))
            case 10: effects = stage.wait(Double.random(in: 1...400, using: &random))
            case 11: effects = stage.send(.handoffDone)
            case 12: effects = stage.send(.phone(id: "A", problem: Bool.random(using: &random) ? nil : "away"))
            case 13: effects = stage.send(.skydive(isOpen: Bool.random(using: &random)))
            case 14: effects = stage.send([.stop, .refuse, .helperGone, .left(claude.id)].randomElement(using: &random)!)
            case 15...16: effects = stage.send(.inspected(id, .success(basil)))
            case 17...18:
                if case .asking = stage.machine.ask?.phase { agreed.insert(id) }
                effects = stage.send(.agree)
            case 19...20: effects = stage.send(.rechecked(id, nil))
            default: effects = stage.send(.carriedOut(id, done))
            }
            for effect in effects {
                switch effect {
                case .answer(let id, _): #expect(answered.insert(id).inserted, "answered twice")
                case .inspect(let ask, _): #expect(begun == over); begun.insert(ask.id)
                case .carryOut(let ask, let grant): #expect(agreed.contains(ask.id)); #expect(grant == stage.machine.lastGrant)
                case .askEnded(let ask, _): #expect(begun.contains(ask.id) && over.insert(ask.id).inserted)
                default: break
                }
            }
            #expect(begun.subtracting(over) == Set([stage.machine.ask?.id].compactMap { $0 }))
            if case .asking = stage.machine.ask?.phase {
                if case .handedOver = stage.machine.state { Issue.record("two cards") }
                #expect(stage.machine.isAdmitted)
            }
        }
        stage.wait(2000)
        #expect(stage.machine.ask == nil && stage.machine.pending == nil, "nothing waits for ever")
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
