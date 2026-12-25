import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// How much of the ChatGPT plan is left, from the helper to the words on screen.
final class LimitTests: AppTestCase {
    private func known() async throws {
        try await until("limits") { self.model.limits != nil }
    }
    private func windows(_ all: (Int, Double)...) -> [LimitWindow] {
        all.map { LimitWindow(seconds: $0.0, used: $0.1, resetsAt: Date(timeIntervalSinceNow: 7200)) }
    }

    func testProShowsItsWeekAndPlusTheTighterOfTwo() async throws {
        try await launch("--demo", live: false)
        try await known()
        XCTAssertEqual(model.currentLimits.map(\.seconds), [604_800])
        XCTAssertEqual(model.tightestLimit?.remainingText, "82% left")
        model.limitsRead(windows((18_000, 36), (604_800, 88)))
        XCTAssertEqual(model.currentLimits.map(\.name), ["5-hour limit", "7-day limit"])
        XCTAssertEqual(model.tightestLimit?.shortName, "7d")
        XCTAssertTrue(model.limitsSummary.hasPrefix("5-hour limit: 64% left · Resets "), model.limitsSummary)
        XCTAssertEqual(model.limitsSummary.split(separator: "\n").count, 2)
    }
    func testSignedOutAsksNobody() async throws {
        set("FAKE_ACCOUNT", "0")
        try await launch("--demo")
        model.appBecameActive(); model.readLimits()
        _ = try await flush()
        XCTAssertEqual(limitReads(), 0)
        XCTAssertNil(model.tightestLimit)
    }
    func testAnotherAccountNeverShowsTheOldNumbers() async throws {
        try await launch("--demo", live: false)
        try await known()
        model.accountChanged(Account(isSignedIn: true, email: "other@example.com", plan: "plus"))
        XCTAssertNil(model.limits)
        try await known()
        model.accountChanged(Account(isSignedIn: false))
        XCTAssertNil(model.limits)
        model.limitsRead(windows((604_800, 5)))
        XCTAssertNil(model.limits, "an answer that comes after the sign-out")
    }
    func testAFailureKeepsTheLastAnswerAndOnlyThenSaysSo() async throws {
        try await launch("--demo", live: false)
        try await known()
        let before = model.limits
        model.limitsRead(nil)
        XCTAssertEqual(model.limits, before)
        XCTAssertFalse(model.limitsAreStale)
        XCTAssertNil(model.limitsAge)
        model.limits?.readAt = Date(timeIntervalSinceNow: -840)
        XCTAssertTrue(model.limitsAreStale)
        XCTAssertTrue(model.limitsAge!.contains("14 min"), model.limitsAge!)
    }
    func testOpeningThePanelAsksAgainOnlyForAnOldAnswer() async throws {
        try await launch("--demo", live: false)
        try await known()
        _ = try await flush()
        let before = limitReads()
        model.toggleLimits()
        XCTAssertTrue(model.showsLimits)
        _ = try await flush()
        XCTAssertEqual(limitReads(), before, "read a moment ago")
        model.toggleLimits()
        XCTAssertFalse(model.showsLimits)
        model.limits?.readAt = Date(timeIntervalSinceNow: -301)
        model.toggleLimits()
        _ = try await flush()
        XCTAssertEqual(limitReads(), before + 1)
        model.toggleLimits()
        model.limits = nil; model.limitsFailed = true
        model.toggleLimits()
        _ = try await flush()
        XCTAssertEqual(limitReads(), before + 2, "nothing to show yet")
    }
    func testThePanelClosesWithTheSignOut() async throws {
        try await launch("--demo", live: false)
        try await known()
        model.toggleLimits()
        model.signOut()
        XCTAssertFalse(model.showsLimits)
        model.showsLimits = true
        model.accountChanged(Account(isSignedIn: true, email: "other@example.com", plan: "plus"))
        XCTAssertTrue(model.showsLimits, "still an account to show")
        model.accountChanged(Account(isSignedIn: false))
        XCTAssertFalse(model.showsLimits)
    }
    func testReadsAgainWhenTheScreenStartsAndStopsBeingShared() async throws {
        try await launch("--demo-ai")
        try await until("ready") { self.model.bar.state == .ready(nil) }
        // The first session can start before the account is known, so a second one is counted.
        try await known()
        model.closeAgent()
        try await until("closed") { self.model.bar.state == .closed }
        _ = try await flush()
        let before = limitReads()
        model.openAgent()
        try await until("ready again") { self.model.bar.state == .ready(nil) }
        _ = try await flush()
        let started = limitReads()
        XCTAssertEqual(started, before + 1, "at the start")
        model.appBecameActive()
        _ = try await flush()
        XCTAssertEqual(limitReads(), started, "a fresh answer is good for minutes")
        model.agent(.humanTouch)
        _ = try await flush()
        XCTAssertEqual(limitReads(), started + 1)
        model.limits?.readAt = Date(timeIntervalSinceNow: -301)
        model.appBecameActive()
        _ = try await flush()
        XCTAssertEqual(limitReads(), started + 2, "Codex may have used some since")
    }
    func testOutOfUsageSaysWhenItGoesOn() async throws {
        set("FAKE_AGENT", "error:rate_limited"); set("FAKE_LIMITS", "18000:20,604800:100")
        try await launch("--demo-ai")
        try await until("failed") { if case .failed = self.model.bar.state { true } else { false } }
        try await known()
        let error = AgentError(code: .rateLimited, message: "")
        XCTAssertTrue(model.title(of: error).hasPrefix("Out of usage until "), model.title(of: error))
        XCTAssertEqual(model.title(of: AgentError(code: .network, message: "")), "AI disconnected")
        model.limitsRead(windows((604_800, 20)))
        XCTAssertEqual(model.title(of: error), "Out of usage", "the service refused for a reason we cannot see")
    }
    func testANewSessionShowsItsLogOnceAndCountsItsSteps() async throws {
        set("FAKE_AGENT", "done")
        try await launch("--demo-ai")
        try await until("two steps") { self.model.activity.stepCount == 2 }
        XCTAssertEqual(model.inspectorTab, .activity)
        model.showInspector(.info)
        model.agent(.humanTouch); model.agent(.resume)
        XCTAssertEqual(model.inspectorTab, .info, "resuming is not a new session")
        model.activity.add(.connected)
        XCTAssertEqual(model.activity.stepCount, 0)
    }
    func testAClosedInspectorStaysClosedUntilItsButtonIsClicked() async throws {
        try await launch("--demo", live: true)
        model.showsInspector = false
        defaults.set(true, forKey: AppModel.consentKey)
        model.openAgent()
        try await until("ready") { self.model.bar.state == .ready(nil) }
        XCTAssertFalse(model.showsInspector)
        XCTAssertEqual(model.inspectorTab, .info)
        model.showInspector(.activity)
        XCTAssertTrue(model.showsInspector)
        XCTAssertEqual(model.inspectorTab, .activity)
        model.setNarrow(true)
        model.showInspector(.activity)
        XCTAssertTrue(model.showsInspectorPopover)
    }
    func testResetTimeIsAsShortAsItCanBe() {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Asia/Shanghai")!
        let now = calendar.date(from: DateComponents(year: 2026, month: 12, day: 23, hour: 14))!
        func text(_ hours: Double, _ language: String) -> String {
            now.addingTimeInterval(hours * 3600).resetText(from: now, locale: Locale(identifier: language), calendar: calendar)
        }
        XCTAssertEqual(text(3, "zh_CN"), "17:00")
        XCTAssertEqual(text(11, "zh_CN"), "周四 01:00", "tomorrow is not today")
        XCTAssertEqual(text(6.5 * 24, "zh_CN").filter { !$0.isWhitespace }, "12月30日02:00")
        XCTAssertEqual(text(24, "en_GB"), "Thu 14:00")
    }
}
