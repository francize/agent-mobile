import Foundation
import Testing
@testable import MirrorKit

private typealias State = AIBarMachine.State
private typealias Input = AIBarMachine.Input
private typealias Effect = AIBarMachine.Effect

/// A machine with a clock.
private struct Bar {
    var machine = AIBarMachine()
    var now: TimeInterval = 100

    var state: State { machine.state }

    @discardableResult
    mutating func send(_ inputs: Input...) -> [Effect] {
        inputs.flatMap { machine.handle($0, now: now) }
    }

    /// Lets time pass and ticks once, as the app does for a late timer.
    @discardableResult
    mutating func wait(_ seconds: TimeInterval) -> [Effect] {
        now += seconds
        return machine.handle(.tick, now: now)
    }
}

private let failure = AgentError(code: .network, message: "gone")
private let micDenied = AgentError(code: .microphone, message: "microphone access denied")

/// One way into each state.
private enum Start: String, CaseIterable, CustomTestStringConvertible {
    case closed, connecting, ready, working, listening, acting, paused, failed

    var testDescription: String { rawValue }

    var bar: Bar {
        var bar = Bar()
        if self == .closed { return bar }
        bar.send(.open)
        if self == .connecting { return bar }
        if self == .failed {
            bar.send(.session(.closed(failure)))
            return bar
        }
        bar.send(.session(.ready))
        switch self {
        case .working: bar.send(.submit("go"))
        case .listening: bar.send(.setMic(true), .mic(on: true, error: nil))
        case .acting: bar.send(.submit("go"), .action(.tap, .started))
        case .paused: bar.send(.session(.paused))
        default: break
        }
        return bar
    }

    var state: State {
        switch self {
        case .closed: .closed
        case .connecting: .connecting
        case .ready: .ready(nil)
        case .working: .working
        case .listening: .listening
        case .acting: .acting(.action(.tap))
        case .paused: .paused
        case .failed: .failed(failure)
        }
    }
}

private struct Outcome {
    var state: State
    var effects: [Effect]
    init(_ state: State, _ effects: [Effect] = []) {
        self.state = state
        self.effects = effects
    }
}

/// An input, and the states in which it does anything. Everywhere else it must do nothing.
private struct Row: CustomTestStringConvertible {
    var input: Input
    var outcomes: [Start: Outcome]
    var testDescription: String { "\(input)" }

    init(_ input: Input, _ outcomes: [Start: Outcome]) {
        self.input = input
        self.outcomes = outcomes
    }
}

private let live: [Start] = [.ready, .working, .listening, .acting]
private let withSession: [Start] = [.connecting] + live + [.paused]

private func all(_ starts: [Start], _ outcome: Outcome) -> [Start: Outcome] {
    Dictionary(uniqueKeysWithValues: starts.map { ($0, outcome) })
}

private let table: [Row] = [
    Row(.open, [.closed: Outcome(.connecting, [.start])]),
    Row(.close, all(withSession + [.failed], Outcome(.closed, [.stop]))),
    Row(.retry, [.failed: Outcome(.connecting, [.start])]),
    Row(.submit("  open Settings\n"), [
        .ready: Outcome(.working, [.send("open Settings")]),
        .listening: Outcome(.working, [.send("open Settings")]),
        .paused: Outcome(.working, [.resume, .send("open Settings")]),
    ]),
    Row(.submit(" \n\t "), [:]),
    Row(.submit(""), [:]),
    Row(.setMic(true), [
        .ready: Outcome(.ready(nil), [.setMic(true)]),
        .working: Outcome(.working, [.setMic(true)]),
        .acting: Outcome(.acting(.action(.tap)), [.setMic(true)]),
    ]),
    Row(.setMic(false), [.listening: Outcome(.listening, [.setMic(false)])]),
    Row(.halt, [
        .ready: Outcome(.ready(nil), [.halt]),
        .working: Outcome(.ready(nil), [.halt]),
        .listening: Outcome(.ready(nil), [.halt, .setMic(false)]),
        .acting: Outcome(.ready(nil), [.halt]),
    ]),
    Row(.resume, [.paused: Outcome(.ready(nil), [.resume])]),
    Row(.humanTouch, all(live, Outcome(.paused, [.pause]))),
    Row(.micDenied, all([.ready, .listening], Outcome(.failed(micDenied), [.stop]))),
    Row(.edited, [:]),
    Row(.tick, [:]),
    Row(.session(.connecting), [:]),
    Row(.session(.streaming), [:]),
    Row(.session(.ready), [.connecting: Outcome(.ready(nil)), .paused: Outcome(.ready(nil))]),
    Row(.session(.paused), all(withSession, Outcome(.paused))),
    Row(.session(.closed(nil)), all(live + [.paused], Outcome(.closed, [.stop]))),
    Row(.session(.closed(AgentError(code: .service, message: "x"))),
        all(withSession, Outcome(.failed(AgentError(code: .service, message: "x"))))),
    Row(.accepted, [:]),
    Row(.action(.scrollDown, .started), all(live, Outcome(.acting(.action(.scrollDown))))),
    Row(.action(.tap, .done), [:]),
    Row(.action(.tap, .failed), [:]),
    Row(.action(.tap, .skipped), all(live, Outcome(.acting(.skipped)))),
    Row(.action(.unsupported, .started), all(live, Outcome(.acting(.skipped)))),
    Row(.action(.stop, .started), [.working: Outcome(.ready(.noAction))]),
    Row(.safety(true), all(live, Outcome(.acting(.safety)))),
    Row(.safety(false), [:]),
    Row(.mic(on: true, error: nil), [.ready: Outcome(.listening)]),
    Row(.mic(on: false, error: nil), [.listening: Outcome(.ready(nil))]),
    Row(.mic(on: false, error: "unplugged"), [.listening: Outcome(.ready(nil))]),
    Row(.micLevel(0.5), [:]),
]

@Suite struct AIBarMachineTests {
    // MARK: Table

    @Test(arguments: table, Start.allCases)
    private func transition(_ row: Row, from start: Start) {
        var bar = start.bar
        let expected = row.outcomes[start] ?? Outcome(start.state)
        #expect(bar.state == start.state)
        #expect(bar.send(row.input) == expected.effects)
        #expect(bar.state == expected.state)
    }

    @Test func startsClosedAndQuiet() {
        let machine = AIBarMachine()
        #expect(machine.state == .closed)
        #expect(!machine.micOn)
        #expect(machine.level == 0)
        #expect(machine.nextDeadline == nil)
    }

    @Test(arguments: Start.allCases)
    private func streamingAndGlow(_ start: Start) {
        let machine = start.bar.machine
        #expect(machine.isStreaming == live.contains(start))
        #expect(machine.glow == (start == .acting ? 0.9 : live.contains(start) ? 0.4 : 0))
    }

    // MARK: Connecting

    @Test func connectingGivesUpWithoutAnAnswer() {
        var bar = Start.connecting.bar
        #expect(bar.wait(29.9) == [])
        #expect(bar.wait(0.2) == [.stop])
        guard case .failed(let error) = bar.state else { return #expect(Bool(false), "\(bar.state)") }
        #expect(error.code == .network)
    }

    @Test func micIsOffAfterReopening() {
        var bar = Start.listening.bar
        bar.send(.close)
        #expect(!bar.machine.micOn)
        bar.send(.session(.closed(nil)), .open, .session(.connecting), .session(.ready))
        #expect(bar.state == .ready(nil))
    }

    // MARK: Working

    @Test func workingTimesOutWithAHint() {
        var bar = Start.working.bar
        #expect(bar.machine.nextDeadline == bar.now + 8)
        bar.wait(7.9)
        #expect(bar.state == .working)
        bar.wait(0.11)
        #expect(bar.state == .ready(.noAction))
        bar.wait(3.4)
        #expect(bar.state == .ready(.noAction))
        bar.wait(0.2)
        #expect(bar.state == .ready(nil))
        #expect(bar.machine.nextDeadline == nil)
    }

    @Test func typingClearsTheHint() {
        var bar = Start.working.bar
        bar.wait(8)
        bar.send(.edited)
        #expect(bar.state == .ready(nil))
        #expect(bar.machine.nextDeadline == nil)
    }

    @Test func acceptedDoesNotExtendTheTimeout() {
        var bar = Start.working.bar
        bar.wait(7)
        bar.send(.accepted)
        bar.wait(1)
        #expect(bar.state == .ready(.noAction))
    }

    @Test func aCommandAfterTheTimeoutStillShows() {
        var bar = Start.working.bar
        bar.wait(8)
        bar.send(.action(.tap, .started))
        #expect(bar.state == .acting(.action(.tap)))
    }

    @Test func workingTimesOutToListeningWhenTheMicIsOn() {
        var bar = Start.listening.bar
        bar.send(.submit("go"))
        bar.wait(8)
        #expect(bar.state == .listening)
    }

    @Test func aSecondReturnDoesNotSendTwice() {
        var bar = Start.ready.bar
        #expect(bar.send(.submit("go"), .submit("go")) == [.send("go")])
    }

    // MARK: Acting

    @Test func actingDecaysToDoneAndThenToReady() {
        var bar = Start.acting.bar
        bar.wait(20)
        #expect(bar.state == .acting(.action(.tap)), "a running action holds")
        bar.send(.action(.tap, .done))
        bar.wait(1.4)
        #expect(bar.state == .acting(.action(.tap)))
        bar.wait(0.11)
        #expect(bar.state == .ready(.done))
        bar.wait(0.9)
        #expect(bar.state == .ready(.done))
        bar.wait(0.2)
        #expect(bar.state == .ready(nil))
    }

    @Test func eachActionRestartsTheDecay() {
        var bar = Start.acting.bar
        bar.send(.action(.tap, .done))
        bar.wait(1.4)
        bar.send(.action(.type, .started), .action(.type, .done))
        bar.wait(1.4)
        #expect(bar.state == .acting(.action(.type)))
        bar.wait(0.11)
        #expect(bar.state == .ready(.done))
    }

    @Test func waitHoldsForItsWholeLength() {
        var bar = Start.acting.bar
        bar.send(.action(.tap, .done), .action(.wait, .started))
        bar.wait(10)
        #expect(bar.state == .acting(.action(.wait)))
        bar.send(.action(.wait, .done))
        bar.wait(1.4)
        #expect(bar.state == .acting(.action(.wait)))
        bar.wait(0.11)
        #expect(bar.state == .ready(.done))
    }

    @Test func stopSettlesFast() {
        var bar = Start.acting.bar
        bar.send(.action(.tap, .done), .action(.stop, .started))
        #expect(bar.state == .acting(.action(.tap)), "keeps showing what was done")
        bar.wait(0.3)
        bar.send(.action(.stop, .done))
        bar.wait(0.11)
        #expect(bar.state == .ready(.done))
    }

    @Test func anActionReportedAfterStopDoesNotDelayTheEnd() {
        var bar = Start.acting.bar
        bar.send(.action(.stop, .started), .action(.tap, .done))
        bar.wait(0.41)
        #expect(bar.state == .ready(.done))
    }

    @Test func stopDoesNotDelayADecayThatIsAlmostOver() {
        var bar = Start.acting.bar
        bar.send(.action(.tap, .done))
        bar.wait(1.4)
        bar.send(.action(.stop, .started))
        bar.wait(0.11)
        #expect(bar.state == .ready(.done))
    }

    @Test func decaysToListeningWhenTheMicIsOn() {
        var bar = Start.listening.bar
        bar.send(.action(.scrollUp, .started), .action(.scrollUp, .done))
        bar.wait(1.5)
        #expect(bar.state == .listening)
        bar.send(.action(.tap, .started), .action(.tap, .done), .action(.stop, .started))
        bar.wait(0.4)
        #expect(bar.state == .listening)
    }

    @Test func aMicTurnedOffWhileActingDecaysToReady() {
        var bar = Start.listening.bar
        bar.send(.action(.tap, .started))
        #expect(bar.send(.setMic(false)) == [.setMic(false)])
        bar.send(.mic(on: false, error: nil), .action(.tap, .done))
        bar.wait(1.5)
        #expect(bar.state == .ready(.done))
    }

    @Test(arguments: [(AgentActionName.unsupported, AgentActionStatus.done), (.tap, .skipped)])
    func skippedShowsFor1200ms(_ name: AgentActionName, _ status: AgentActionStatus) {
        var bar = Start.working.bar
        bar.send(.action(name, status))
        bar.wait(1.1)
        #expect(bar.state == .acting(.skipped))
        bar.wait(0.11)
        #expect(bar.state == .ready(nil), "nothing was done, so no tick")
    }

    @Test func stopDoesNotCutSkippedShort() {
        var bar = Start.acting.bar
        bar.send(.action(.tap, .done), .action(.unsupported, .skipped), .action(.stop, .started))
        bar.wait(1.1)
        #expect(bar.state == .acting(.skipped))
        bar.wait(0.11)
        #expect(bar.state == .ready(.done))
    }

    @Test func aRunningActionReplacesSkipped() {
        var bar = Start.working.bar
        bar.send(.action(.unsupported, .skipped), .action(.tap, .started))
        bar.wait(5)
        #expect(bar.state == .acting(.action(.tap)))
    }

    @Test func aFailedActionDecaysWithoutDone() {
        var bar = Start.acting.bar
        bar.send(.action(.tap, .failed))
        bar.wait(1.5)
        #expect(bar.state == .ready(nil))
    }

    @Test func doneBelongsToOneRunOnly() {
        var bar = Start.acting.bar
        bar.send(.action(.tap, .done))
        bar.wait(1.5)
        bar.send(.action(.drag, .started), .action(.drag, .failed))
        bar.wait(1.5)
        #expect(bar.state == .ready(nil))
    }

    @Test func safetyCheckHoldsUntilItEnds() {
        var bar = Start.working.bar
        bar.send(.safety(true))
        bar.wait(30)
        #expect(bar.state == .acting(.safety))
        bar.send(.safety(false))
        bar.wait(1.4)
        #expect(bar.state == .acting(.safety))
        bar.wait(0.11)
        #expect(bar.state == .ready(nil))
    }

    @Test func anActionEndingDuringTheSafetyCheckDoesNotHideIt() {
        var bar = Start.acting.bar
        bar.send(.safety(true), .action(.tap, .done))
        bar.wait(5)
        #expect(bar.state == .acting(.safety))
    }

    // MARK: Halt

    @Test func haltIgnoresWhatWasAlreadyOnItsWay() {
        var bar = Start.acting.bar
        #expect(bar.send(.halt) == [.halt])
        bar.send(.action(.tap, .failed), .action(.drag, .started), .action(.drag, .skipped), .safety(true))
        #expect(bar.state == .ready(nil))
        #expect(bar.machine.isStreaming)
    }

    @Test func haltIsNotSentTwice() {
        var bar = Start.acting.bar
        #expect(bar.send(.halt, .halt) == [.halt])
    }

    @Test func aNewInstructionEndsTheHalt() {
        var bar = Start.acting.bar
        bar.send(.halt)
        #expect(bar.send(.submit("again")) == [.send("again")])
        bar.send(.action(.tap, .started))
        #expect(bar.state == .acting(.action(.tap)))
        #expect(bar.send(.halt) == [.halt])
    }

    @Test func speakingAgainEndsTheHalt() {
        var bar = Start.listening.bar
        #expect(bar.send(.halt) == [.halt, .setMic(false)])
        bar.send(.mic(on: false, error: nil))
        #expect(bar.send(.setMic(true)) == [.setMic(true)])
        bar.send(.mic(on: true, error: nil), .action(.tap, .started))
        #expect(bar.state == .acting(.action(.tap)))
    }

    @Test func haltWinsOverAMicThatIsStillStarting() {
        var bar = Start.ready.bar
        bar.send(.setMic(true))
        #expect(bar.send(.halt) == [.halt, .setMic(false)])
        bar.send(.mic(on: true, error: nil))
        #expect(bar.state == .ready(nil))
        #expect(bar.machine.micOn, "still the truth until the helper answers")
        bar.send(.mic(on: false, error: nil))
        #expect(!bar.machine.micOn)
        #expect(bar.state == .ready(nil))
    }

    // MARK: Pause

    @Test func aTouchStopsStreamingAtOnce() {
        var bar = Start.acting.bar
        #expect(bar.send(.humanTouch) == [.pause])
        #expect(!bar.machine.isStreaming)
        #expect(bar.machine.glow == 0)
        #expect(bar.send(.session(.paused), .humanTouch) == [], "the helper's own pause changes nothing")
    }

    /// The picture is still uploaded after Stop, so the hand of the user has to end that too.
    @Test func aTouchAfterStopEndsStreaming() {
        var bar = Start.acting.bar
        #expect(bar.send(.halt) == [.halt])
        #expect(bar.machine.isStreaming)
        #expect(bar.send(.humanTouch) == [.pause])
        #expect(!bar.machine.isStreaming)
        #expect(bar.machine.glow == 0)
        #expect(bar.send(.submit("go on")) == [.resume, .send("go on")])
        bar.send(.action(.tap, .started))
        #expect(bar.state == .acting(.action(.tap)), "the halt is over as well")
    }

    @Test func aTouchBetweenTwoStepsStopsTheRest() {
        var bar = Start.acting.bar
        bar.send(.action(.tap, .done))
        bar.wait(1.5)
        #expect(bar.state == .ready(.done), "the service still plans the next step")
        #expect(bar.send(.humanTouch) == [.pause])
        bar.send(.action(.drag, .started))
        #expect(bar.state == .paused)
    }

    @Test func nothingMovesThePausedBarButTheUserOrTheHelper() {
        var bar = Start.paused.bar
        bar.send(.action(.tap, .started), .action(.tap, .skipped), .safety(true), .accepted, .micLevel(0.5))
        bar.wait(60)
        #expect(bar.state == .paused)
        #expect(bar.machine.nextDeadline == nil)
        #expect(bar.machine.level == 0)
    }

    @Test func resumeReturnsToListeningWhenTheMicWasLatched() {
        var bar = Start.listening.bar
        bar.send(.action(.tap, .started), .humanTouch)
        #expect(bar.send(.resume) == [.resume])
        #expect(bar.state == .listening)
    }

    @Test func resumeEndsAHaltAsWell() {
        var bar = Start.acting.bar
        bar.send(.halt, .session(.paused), .resume, .action(.tap, .started))
        #expect(bar.state == .acting(.action(.tap)))
    }

    @Test func releasingPushToTalkWhilePausedUnlatchesTheMic() {
        var bar = Start.listening.bar
        bar.send(.micLevel(0.5), .session(.paused))
        #expect(bar.machine.level == 0)
        #expect(bar.send(.setMic(false)) == [.setMic(false)])
        bar.send(.resume)
        #expect(bar.state == .ready(nil))
    }

    @Test func theMicCannotRestartStreaming() {
        var bar = Start.paused.bar
        #expect(bar.send(.setMic(true)) == [])
        #expect(!bar.machine.isStreaming)
    }

    @Test func theHelperHasTheLastWordAboutStreaming() {
        var bar = Start.paused.bar
        bar.send(.resume, .session(.paused))
        #expect(!bar.machine.isStreaming)
        bar.send(.session(.ready))
        #expect(bar.machine.isStreaming)
    }

    // MARK: Microphone

    @Test func askingForTheMicIsOnlyARequest() {
        var bar = Start.ready.bar
        #expect(bar.send(.setMic(true), .setMic(true)) == [.setMic(true)])
        #expect(!bar.machine.micOn)
        #expect(bar.state == .ready(nil))
        bar.send(.mic(on: true, error: nil))
        #expect(bar.machine.micOn)
        #expect(bar.state == .listening)
        #expect(bar.send(.setMic(false)) == [.setMic(false)])
        #expect(bar.machine.micOn)
        bar.send(.mic(on: false, error: nil))
        #expect(!bar.machine.micOn)
        #expect(bar.state == .ready(nil))
    }

    @Test func aQuickPushToTalkEndsMuted() {
        var bar = Start.ready.bar
        #expect(bar.send(.setMic(true), .setMic(false)) == [.setMic(true), .setMic(false)])
        bar.send(.mic(on: true, error: nil), .mic(on: false, error: nil))
        #expect(bar.state == .ready(nil))
        #expect(!bar.machine.micOn)
    }

    @Test func aMicDeniedByMacOSIsShownAndEndsTheSession() {
        var bar = Start.ready.bar
        #expect(bar.send(.micDenied) == [.stop])
        #expect(bar.state == .failed(micDenied))
        #expect(!bar.machine.isStreaming)
        #expect(bar.send(.session(.closed(nil)), .retry) == [.start])
        bar.send(.session(.connecting), .session(.ready))
        #expect(bar.state == .ready(nil))
    }

    /// A Mac without an input device. Permission was granted, and typing needs no microphone.
    @Test func aMissingMicIsAHintAndTheSessionGoesOn() {
        var bar = Start.ready.bar
        bar.send(.setMic(true))
        #expect(bar.send(.mic(on: false, error: "could not be opened")) == [])
        #expect(bar.state == .ready(.noMicrophone))
        #expect(bar.send(.setMic(true)) == [.setMic(true)], "can be tried again")
        bar.send(.mic(on: false, error: "could not be opened"))
        bar.wait(3.4)
        #expect(bar.state == .ready(.noMicrophone))
        bar.wait(0.2)
        #expect(bar.state == .ready(nil))
        #expect(bar.send(.submit("go")) == [.send("go")])
    }

    @Test func aMicLostLaterIsNotAFailure() {
        var bar = Start.listening.bar
        #expect(bar.send(.mic(on: false, error: "unplugged")) == [])
        #expect(bar.state == .ready(nil))
        #expect(!bar.machine.micOn)
    }

    @Test func aRefusedMicDoesNotInterruptARunningInstruction() {
        var bar = Start.ready.bar
        bar.send(.setMic(true), .submit("go"))
        #expect(bar.send(.mic(on: false, error: "denied"), .micDenied) == [])
        #expect(bar.state == .working)
        #expect(bar.send(.setMic(true)) == [.setMic(true)], "can be asked for again")
    }

    @Test func thirtyQuietSecondsMuteTheMicOnce() {
        var bar = Start.listening.bar
        for _ in 0..<29 {
            #expect(bar.wait(1) == [])
            bar.send(.micLevel(0.001))
        }
        #expect(bar.wait(1) == [.setMic(false)])
        #expect(bar.state == .listening, "until the helper confirms")
        #expect(bar.wait(30) == [])
        bar.send(.mic(on: false, error: nil))
        #expect(bar.state == .ready(nil))
    }

    @Test func speechRestartsTheSilenceTimer() {
        var bar = Start.listening.bar
        bar.wait(29)
        bar.send(.micLevel(0.1))
        #expect(bar.wait(29) == [])
        #expect(bar.wait(1) == [.setMic(false)])
    }

    @Test func levelIsClampedAndZeroWithoutAMic() {
        var bar = Start.listening.bar
        bar.send(.micLevel(0.25))
        #expect(bar.machine.level == 0.25)
        bar.send(.micLevel(7))
        #expect(bar.machine.level == 1)
        bar.send(.micLevel(-1))
        #expect(bar.machine.level == 0)
        bar.send(.micLevel(0.25), .mic(on: false, error: nil))
        #expect(bar.machine.level == 0)
        bar.send(.micLevel(0.25))
        #expect(bar.machine.level == 0)
    }

    // MARK: Closing

    @Test(arguments: withSession)
    private func nothingRevivesAClosedBar(_ start: Start) {
        var bar = start.bar
        #expect(bar.send(.close, .close) == [.stop])
        let late: [Input] = [
            .session(.ready), .session(.paused), .action(.tap, .started), .safety(true), .accepted,
            .mic(on: true, error: nil), .micLevel(0.9), .session(.closed(failure)), .session(.ready),
        ]
        for input in late {
            #expect(bar.send(input) == [])
            #expect(bar.state == .closed)
        }
        #expect(!bar.machine.micOn)
        #expect(bar.machine.level == 0)
        #expect(bar.wait(60) == [])
    }

    @Test func theOldSessionCannotTouchTheNextOne() {
        var bar = Start.listening.bar
        #expect(bar.send(.close, .open) == [.stop, .start])
        bar.send(.session(.paused), .action(.tap, .started), .mic(on: true, error: nil), .session(.closed(failure)))
        #expect(bar.state == .connecting)
        #expect(!bar.machine.micOn)
        bar.send(.session(.connecting), .session(.ready))
        #expect(bar.state == .ready(nil))
    }

    @Test func reopeningBeforeTheHelperAnsweredAtAll() {
        var bar = Bar()
        #expect(bar.send(.open, .close, .open) == [.start, .stop, .start])
        bar.send(.session(.connecting), .session(.closed(nil)))
        #expect(bar.state == .connecting)
        bar.send(.session(.connecting), .session(.ready))
        #expect(bar.state == .ready(nil))
    }

    @Test func twoStopsMayGetOneAnswer() {
        var bar = Start.ready.bar
        bar.send(.close, .open, .close, .open)
        bar.send(.session(.closed(nil)), .session(.connecting), .session(.ready))
        #expect(bar.state == .ready(nil))
    }

    /// The helper never saw the first start, so it reports no end for it.
    @Test func aStopWithoutAnAnswerDoesNotBlockTheNextSession() {
        var bar = Start.connecting.bar
        #expect(bar.wait(30) == [.stop])
        #expect(bar.send(.retry) == [.start])
        bar.send(.session(.connecting), .session(.ready))
        #expect(bar.state == .ready(nil))
    }

    // MARK: Invariants

    /// The picture leaves this Mac before the service takes instructions, and the glow says so.
    @Test func theGlowStartsWithTheUplink() {
        var bar = Bar()
        bar.send(.open, .session(.connecting))
        #expect(!bar.machine.isStreaming)
        bar.send(.session(.streaming))
        #expect(bar.state == .connecting)
        #expect(bar.machine.isStreaming)
        #expect(bar.machine.glow == 0.4)
        #expect(bar.send(.submit("too early"), .setMic(true), .halt) == [])
        bar.send(.session(.closed(failure)))
        #expect(!bar.machine.isStreaming)
        bar.send(.retry)
        #expect(!bar.machine.isStreaming, "a new attempt starts dark")
    }

    @Test func aTouchWhileConnectingStopsTheUploadUntilResume() {
        var bar = Bar()
        bar.send(.open, .session(.connecting))
        #expect(bar.send(.humanTouch) == [], "nothing is uploaded yet")
        bar.send(.session(.streaming))
        #expect(bar.send(.humanTouch) == [.pause])
        #expect(bar.state == .paused)
        #expect(!bar.machine.isStreaming)
        #expect(bar.machine.glow == 0)
        // The service gets ready meanwhile, and the helper confirms the pause.
        bar.send(.session(.ready))
        #expect(bar.state == .paused)
        bar.send(.session(.paused))
        #expect(bar.send(.resume) == [.resume])
        #expect(bar.state == .ready(nil))
    }

    @Test func resumingBeforeTheServiceIsReadyGoesOnConnecting() {
        var bar = Bar()
        bar.send(.open, .session(.connecting), .session(.streaming), .humanTouch)
        #expect(bar.send(.resume) == [.resume])
        #expect(bar.state == .connecting)
        #expect(!bar.machine.isStreaming, "the helper opens the uplink again with ready")
        bar.send(.session(.ready), .session(.paused), .session(.ready))
        #expect(bar.state == .ready(nil))
    }

    @Test(arguments: 1...20)
    func invariantsHoldOnRandomWalks(_ seed: UInt64) {
        var random = SplitMix(state: seed)
        var bar = Bar()
        var sessionStarted = false
        var micAsked = false
        var uplinkReported = false
        for _ in 0..<3000 {
            bar.now += [0, 0.05, 0.4, 1.5, 8].randomElement(using: &random)!
            let input = table.randomElement(using: &random)!.input
            let before = bar.state
            if input == .session(.streaming) { uplinkReported = true }
            let effects = bar.send(input)
            let machine = bar.machine

            switch machine.state {
            case .ready, .working, .listening, .acting: #expect(machine.isStreaming)
            case .connecting: #expect(!machine.isStreaming || uplinkReported)
            case .closed, .paused, .failed: #expect(!machine.isStreaming)
            }
            #expect((machine.glow > 0) == machine.isStreaming)
            #expect(machine.level == 0 || machine.micOn)
            if machine.state == .closed { #expect(!machine.micOn) }
            if before != .closed, machine.state == .closed { #expect(effects == [.stop]) }
            if case .failed = machine.state, before != machine.state { sessionStarted = false }

            for effect in effects {
                switch effect {
                case .start:
                    #expect(!sessionStarted)
                    sessionStarted = true
                    micAsked = false
                    uplinkReported = false
                case .stop: sessionStarted = false
                case .setMic(let on):
                    #expect(on != micAsked || on != machine.micOn)
                    micAsked = on
                default: break
                }
            }

            var again = bar
            #expect(again.send(input) == [], "\(input) repeated its effects in \(machine.state)")

            if let deadline = machine.nextDeadline {
                var later = machine
                _ = later.handle(.tick, now: deadline)
                #expect(later != machine, "a timer that does nothing would spin")
            }
        }
    }
}

private struct SplitMix: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
