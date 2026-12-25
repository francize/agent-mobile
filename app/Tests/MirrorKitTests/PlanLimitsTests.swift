import XCTest
@testable import MirrorKit

final class PlanLimitsTests: XCTestCase {
    private let now = Date(timeIntervalSince1970: 1_800_000_000)
    private func fiveHours(_ used: Double, resetsIn: TimeInterval? = 3600) -> LimitWindow {
        LimitWindow(seconds: 18_000, used: used, resetsAt: resetsIn.map(now.addingTimeInterval))
    }
    private func week(_ used: Double, resetsIn: TimeInterval? = 86_400) -> LimitWindow {
        LimitWindow(seconds: 604_800, used: used, resetsAt: resetsIn.map(now.addingTimeInterval))
    }
    private func limits(_ windows: LimitWindow..., age: TimeInterval = 0) -> PlanLimits {
        PlanLimits(windows: windows, readAt: now.addingTimeInterval(-age))
    }

    func testRemainingIsWholeAndZeroOnlyWhenNothingIsLeft() {
        let cases: [(Double, Int)] = [(0, 100), (18, 82), (36.5, 64), (99, 1), (99.6, 1), (100, 0), (130, 0), (-5, 100)]
        for (used, remaining) in cases { XCTAssertEqual(week(used).remaining, remaining, "\(used)") }
        XCTAssertFalse(week(89).isLow)
        XCTAssertTrue(week(90).isLow)
    }

    func testTheTightestWindowIsTheOneThatEndsFirst() {
        XCTAssertEqual(limits(fiveHours(36), week(88)).tightest(at: now), week(88))
        XCTAssertEqual(limits(fiveHours(70), week(12)).tightest(at: now), fiveHours(70))
        XCTAssertEqual(limits(week(18)).tightest(at: now), week(18), "Pro has one window")
        XCTAssertEqual(limits(fiveHours(100), week(100)).tightest(at: now), week(100), "the longer wait counts")
        XCTAssertNil(limits().tightest(at: now))
    }

    func testAWindowThatStartedOverIsNotShownWithItsOldNumber() {
        let old = limits(fiveHours(100, resetsIn: -1), week(40), age: 60)
        XCTAssertEqual(old.current(at: now), [week(40)])
        XCTAssertEqual(old.tightest(at: now), week(40))
        XCTAssertTrue(old.isDue(at: now, streaming: false))
        XCTAssertEqual(limits(week(40, resetsIn: nil)).current(at: now).count, 1, "without a reset time it stays")
    }

    func testBlockedUntilEveryUsedUpWindowIsBack() {
        XCTAssertNil(limits(fiveHours(99), week(20)).blockedUntil(at: now))
        XCTAssertEqual(limits(fiveHours(100), week(20)).blockedUntil(at: now), now.addingTimeInterval(3600))
        XCTAssertEqual(limits(fiveHours(100), week(100)).blockedUntil(at: now), now.addingTimeInterval(86_400))
        XCTAssertNil(limits(week(100, resetsIn: nil)).blockedUntil(at: now))
    }

    func testReadingsAgeFasterWhileSkydiveWorks() {
        XCTAssertFalse(limits(week(1), age: 30).isDue(at: now, streaming: true))
        XCTAssertTrue(limits(week(1), age: 60).isDue(at: now, streaming: true))
        XCTAssertFalse(limits(week(1), age: 240).isDue(at: now, streaming: false))
        XCTAssertTrue(limits(week(1), age: 300).isDue(at: now, streaming: false))
        XCTAssertFalse(limits(week(1), age: 600).isStale(at: now))
        XCTAssertTrue(limits(week(1), age: 601).isStale(at: now))
    }
}
