import CoreMedia
import os
import XCTest
@testable import MirrorKit

/// Every start, stop and reconnect decision, without a device and without waiting.
final class ScreenCaptureMachineTests: XCTestCase {
    private typealias Machine = ScreenCaptureMachine

    private var machine = Machine()

    override func setUp() { machine = Machine() }

    // MARK: Starting

    func testAskingForTheCameraComesBeforeAnythingElse() {
        XCTAssertNil(machine.nextDeadline)
        XCTAssertEqual(machine.handle(.start, now: 0), [.report(.waitingForDevice), .requestPermission])
        XCTAssertNil(machine.nextDeadline, "the permission prompt may stay open as long as the user likes")
        XCTAssertEqual(machine.handle(.permission(nil), now: 60), [.discover])
        XCTAssertEqual(machine.handle(.present(false), now: 60), [])
        XCTAssertEqual(machine.handle(.present(true), now: 61), [.report(.starting), .startSession])
        XCTAssertEqual(machine.handle(.frame(width: 1284, height: 2778), now: 62),
                       [.report(.live(width: 1284, height: 2778))])
        XCTAssertNil(machine.nextDeadline, "a static phone screen sends no frames, that is no error")
    }

    func testARefusedCameraEndsTheStart() {
        for failure in [CaptureFailure.cameraDenied, .cameraRestricted] {
            machine = Machine()
            _ = machine.handle(.start, now: 0)
            XCTAssertEqual(machine.handle(.permission(failure), now: 1),
                           [.stopSession, .stopDiscovery, .report(.failed(failure))])
            XCTAssertNil(machine.nextDeadline)
            XCTAssertEqual(machine.handle(.present(true), now: 2), [])
        }
    }

    func testNoPhoneWithinTenSecondsFails() {
        discovering(at: 0)
        XCTAssertEqual(machine.nextDeadline, 10)
        XCTAssertEqual(machine.handle(.tick, now: 9.9), [])
        XCTAssertEqual(machine.handle(.tick, now: 10), [.withdraw])
        XCTAssertEqual(machine.handle(.tick, now: 11), [.discover])
        XCTAssertEqual(machine.handle(.tick, now: 20.9), [])
        XCTAssertEqual(machine.handle(.tick, now: 21), [.withdraw] + teardown + [.report(.failed(.deviceNotFound))])
    }

    func testNoPictureWithinTenSecondsFails() {
        starting(at: 5)
        XCTAssertEqual(machine.nextDeadline, 15)
        XCTAssertEqual(machine.handle(.tick, now: 14.9), [])
        XCTAssertEqual(machine.handle(.tick, now: 15), teardown + [.report(.failed(.session("no picture within 10 s")))])
    }

    func testRotationReportsTheNewSizeAndTheSameSizeNothing() {
        live(at: 0)
        XCTAssertEqual(machine.handle(.frame(width: 100, height: 200), now: 1), [])
        XCTAssertEqual(machine.handle(.frame(width: 200, height: 100), now: 2),
                       [.report(.live(width: 200, height: 100))])
    }

    // MARK: Leaving USB while the capture starts

    func testTheUsualShortGapDuringTheStartChangesNothing() {
        starting(at: 0)
        XCTAssertEqual(machine.handle(.present(false), now: 0.5), [])
        XCTAssertEqual(machine.nextDeadline, 2.5)
        XCTAssertEqual(machine.handle(.present(true), now: 1), [], "a restart would only cause the next gap")
        XCTAssertEqual(machine.handle(.frame(width: 1, height: 2), now: 2), [.report(.live(width: 1, height: 2))])
        XCTAssertNil(machine.nextDeadline)
    }

    func testASessionThatStaysSilentAfterTheGapIsRestarted() {
        starting(at: 0)
        _ = machine.handle(.present(false), now: 0.5)
        _ = machine.handle(.present(true), now: 1)
        XCTAssertEqual(machine.handle(.present(true), now: 1.5), [])
        XCTAssertEqual(machine.nextDeadline, 3)
        XCTAssertEqual(machine.handle(.tick, now: 3), [.startSession])
        XCTAssertEqual(machine.nextDeadline, 10, "restarts must not extend the wait forever")
        _ = machine.handle(.present(false), now: 8)
        _ = machine.handle(.present(true), now: 9)
        XCTAssertEqual(machine.nextDeadline, 10)
        XCTAssertEqual(machine.handle(.tick, now: 10), teardown + [.report(.failed(.session("no picture within 10 s")))])
    }

    func testASecondGapDuringTheStartIsWatchedAgain() {
        starting(at: 0)
        _ = machine.handle(.present(false), now: 0.5)
        _ = machine.handle(.present(true), now: 1)
        XCTAssertEqual(machine.handle(.present(false), now: 1.2), [])
        XCTAssertEqual(machine.handle(.tick, now: 3.2), [.stopSession, .report(.reconnecting)])
        XCTAssertEqual(machine.nextDeadline, 16.2)
    }

    func testAGapDuringTheStartThatDoesNotEndIsADisconnect() {
        starting(at: 0)
        _ = machine.handle(.present(false), now: 0.5)
        XCTAssertEqual(machine.handle(.tick, now: 2.5), [.stopSession, .report(.reconnecting)])
        XCTAssertEqual(machine.nextDeadline, 15.5)
    }

    func testAPictureDuringTheGapWins() {
        starting(at: 0)
        _ = machine.handle(.present(false), now: 0.5)
        XCTAssertEqual(machine.handle(.frame(width: 1, height: 2), now: 0.9), [.report(.live(width: 1, height: 2))])
        XCTAssertEqual(machine.handle(.present(true), now: 1), [])
    }

    // MARK: Unplugging

    func testReplugWithinFifteenSecondsComesBackByItself() {
        live(at: 0)
        XCTAssertEqual(machine.handle(.present(false), now: 100), [.stopSession, .report(.reconnecting)])
        XCTAssertEqual(machine.handle(.present(false), now: 101), [])
        XCTAssertEqual(machine.nextDeadline, 115)
        XCTAssertEqual(machine.handle(.present(true), now: 114), [.startSession], "still shown as reconnecting")
        XCTAssertEqual(machine.nextDeadline, 124)
        XCTAssertEqual(machine.handle(.frame(width: 100, height: 200), now: 115),
                       [.report(.live(width: 100, height: 200))])
    }

    func testNoReplugWithinFifteenSecondsFails() {
        live(at: 0)
        _ = machine.handle(.present(false), now: 100)
        XCTAssertEqual(machine.handle(.tick, now: 114.9), [])
        XCTAssertEqual(machine.handle(.tick, now: 115), [.withdraw] + teardown + [.report(.failed(.deviceNotFound))])
        XCTAssertEqual(machine.handle(.present(true), now: 116), [], "only the user starts again after a failure")
    }

    // MARK: Session errors

    func testASessionErrorFailsOnlyWhenThePhoneIsStillThere() {
        live(at: 0)
        XCTAssertEqual(machine.handle(.sessionError("boom"), now: 1), [])
        XCTAssertEqual(machine.nextDeadline, 2)
        XCTAssertEqual(machine.handle(.sessionError("again"), now: 1.5), [], "the first error is the cause")
        XCTAssertEqual(machine.handle(.tick, now: 2), teardown + [.report(.failed(.session("boom")))])
    }

    func testAnErrorJustBeforeTheDisconnectIsADisconnect() {
        live(at: 0)
        _ = machine.handle(.sessionError("device was disconnected"), now: 1)
        XCTAssertEqual(machine.handle(.present(false), now: 1.2), [.stopSession, .report(.reconnecting)])
    }

    func testAnErrorJustAfterTheDisconnectIsADisconnect() {
        starting(at: 0)
        _ = machine.handle(.present(false), now: 1)
        XCTAssertEqual(machine.handle(.sessionError("gone"), now: 1.1), [.stopSession, .report(.reconnecting)])
        XCTAssertEqual(machine.handle(.sessionError("gone"), now: 1.2), [])
    }

    func testAnErrorAfterTheGapRestartsOnce() {
        starting(at: 0)
        _ = machine.handle(.present(false), now: 0.5)
        _ = machine.handle(.present(true), now: 1)
        XCTAssertEqual(machine.handle(.sessionError("gone"), now: 1.1), [.startSession])
        XCTAssertEqual(machine.nextDeadline, 10)
        XCTAssertEqual(machine.handle(.sessionError("boom"), now: 2), [])
        XCTAssertEqual(machine.handle(.tick, now: 3), teardown + [.report(.failed(.session("boom")))])
    }

    // MARK: Stop

    func testStopWorksInEveryStateAndOnlyOnce() {
        let states: [(String, () -> Void)] = [
            ("authorizing", { _ = self.machine.handle(.start, now: 0) }),
            ("discovering", { self.discovering(at: 0) }),
            ("starting", { self.starting(at: 0) }),
            ("live", { self.live(at: 0) }),
            ("faulted", { self.live(at: 0); _ = self.machine.handle(.sessionError("x"), now: 1) }),
            ("reconnecting", { self.live(at: 0); _ = self.machine.handle(.present(false), now: 1) }),
        ]
        for (name, enter) in states {
            machine = Machine()
            enter()
            XCTAssertEqual(machine.handle(.stop, now: 2), teardown + [.report(.idle)], name)
            XCTAssertNil(machine.nextDeadline, name)
            XCTAssertEqual(machine.handle(.stop, now: 3), [], name)
        }
    }

    func testStopAfterAFailureClearsIt() {
        discovering(at: 0)
        _ = machine.handle(.tick, now: 10)
        _ = machine.handle(.tick, now: 11)
        _ = machine.handle(.tick, now: 21)
        XCTAssertEqual(machine.handle(.stop, now: 11), [.report(.idle)])
    }

    func testLateAnswersAfterStopChangeNothing() {
        _ = machine.handle(.start, now: 0)
        _ = machine.handle(.stop, now: 1)
        for input in [Machine.Input.permission(nil), .permission(.cameraDenied), .present(true), .present(false),
                      .frame(width: 1, height: 1), .sessionError("x"), .tick] {
            XCTAssertEqual(machine.handle(input, now: 2), [], "\(input)")
        }
    }

    func testStartAgain() {
        live(at: 0)
        XCTAssertEqual(machine.handle(.start, now: 1), teardown + [.report(.waitingForDevice), .requestPermission],
                       "another phone replaces the running one")
        _ = machine.handle(.permission(.cameraDenied), now: 2)
        XCTAssertEqual(machine.handle(.start, now: 3), [.report(.waitingForDevice), .requestPermission], "retry")
    }

    /// The app was closed and opened again within 10 s: launchd does not start the capture service yet.
    func testASilentServiceIsAskedAgainAfterARest() {
        discovering(at: 0)
        XCTAssertEqual(machine.handle(.serviceSilent, now: 5), [.withdraw])
        XCTAssertEqual(machine.nextDeadline, 5 + Machine.serviceRest)
        XCTAssertEqual(machine.handle(.tick, now: 15.9), [], "asking too early would prolong the silence")
        XCTAssertEqual(machine.handle(.tick, now: 16), [.discover])
        XCTAssertEqual(machine.handle(.present(true), now: 16.1), [.report(.starting), .startSession])
    }

    /// The phone was paired or unlocked after it was plugged in. The service only looks at the moment of plugging in.
    func testAPhoneTheServiceGaveUpOnAppearsAfterARestart() {
        discovering(at: 0)
        _ = machine.handle(.tick, now: 10)
        XCTAssertEqual(machine.nextDeadline, 10 + Machine.serviceRestart)
        _ = machine.handle(.tick, now: 11)
        XCTAssertEqual(machine.handle(.present(true), now: 11.2), [.report(.starting), .startSession])
    }

    func testAServiceThatStaysSilentIsAFailureThatCanBeRetried() {
        discovering(at: 0)
        _ = machine.handle(.serviceSilent, now: 5)
        _ = machine.handle(.tick, now: 16)
        XCTAssertEqual(machine.handle(.serviceSilent, now: 21), [.withdraw] + teardown + [.report(.failed(.deviceNotFound))])
        XCTAssertNil(machine.nextDeadline)
        discovering(at: 30)
        XCTAssertEqual(machine.handle(.serviceSilent, now: 35), [.withdraw], "each start may rest once")
    }

    func testStopWhileResting() {
        discovering(at: 0)
        _ = machine.handle(.serviceSilent, now: 5)
        XCTAssertEqual(machine.handle(.stop, now: 6), teardown + [.report(.idle)])
        XCTAssertNil(machine.nextDeadline)
        XCTAssertEqual(machine.handle(.serviceSilent, now: 7), [])
    }

    func testALateSilenceDoesNotStopAPicture() {
        live(at: 0)
        XCTAssertEqual(machine.handle(.serviceSilent, now: 1), [])
    }

    private let teardown: [Machine.Effect] = [.stopSession, .stopDiscovery]

    private func discovering(at now: TimeInterval) {
        _ = machine.handle(.start, now: now)
        XCTAssertEqual(machine.handle(.permission(nil), now: now), [.discover])
    }

    private func starting(at now: TimeInterval) {
        discovering(at: now)
        XCTAssertEqual(machine.handle(.present(true), now: now), [.report(.starting), .startSession])
    }

    private func live(at now: TimeInterval) {
        starting(at: now)
        XCTAssertEqual(machine.handle(.frame(width: 100, height: 200), now: now),
                       [.report(.live(width: 100, height: 200))])
    }
}

final class ScreenCaptureTests: XCTestCase {
    func testTheSamePhoneIsRecognisedInBothSpellings() {
        let usb = "00008110-000A1B2C3D4E5F60"
        XCTAssertTrue(finds(usb, udid: usb))
        XCTAssertTrue(finds(usb, udid: "00008110000a1b2c3d4e5f60"))
        XCTAssertTrue(finds(String(repeating: "ab", count: 20), udid: String(repeating: "AB", count: 20)))
        XCTAssertFalse(finds(usb, udid: "00008110-000A1B2C3D4E5F61"))
        XCTAssertFalse(finds(usb, udid: "00008110"))
        XCTAssertFalse(finds("", udid: ""))
    }

    private func finds(_ id: String, udid: String) -> Bool {
        var target = ScreenSourceTarget(udid: udid, name: nil)
        return target.pick([.init(id: id, name: "Phone")]) == id
    }

    /// macOS 27 gives the screen of a phone an identifier of its own. Only the name says whose it is.
    func testAPhoneIsRecognisedByItsNameWhenMacOSHidesTheUDID() {
        var target = ScreenSourceTarget(udid: Self.udid, name: "Studio")
        XCTAssertNil(target.pick([]))
        XCTAssertNil(target.pick([other]), "the screen of another phone is never shown")
        XCTAssertEqual(target.pick([other, studio]), studio.id)
    }

    func testTheUDIDWinsOverAName() {
        var target = ScreenSourceTarget(udid: Self.udid, name: "Studio")
        XCTAssertEqual(target.pick([studio, .init(id: Self.udid, name: "Renamed")]), Self.udid)
    }

    func testTwoPhonesWithOneNameAreNotGuessed() {
        var target = ScreenSourceTarget(udid: Self.udid, name: "Studio")
        XCTAssertNil(target.pick([studio, .init(id: "B", name: "Studio")]))
        var unnamed = ScreenSourceTarget(udid: Self.udid, name: nil)
        XCTAssertNil(unnamed.pick([studio]), "the app gives no name when it is not unique")
        var empty = ScreenSourceTarget(udid: Self.udid, name: "")
        XCTAssertNil(empty.pick([.init(id: "C", name: "")]))
    }

    /// The cable moves from one phone to another of the same name while the app waits for the first.
    func testAReconnectOnlyTakesTheSamePhone() {
        var target = ScreenSourceTarget(udid: Self.udid, name: "Studio")
        XCTAssertEqual(target.pick([studio]), studio.id)
        XCTAssertTrue(target.isChosen(studio.id))
        XCTAssertFalse(target.isChosen("B"))
        XCTAssertNil(target.pick([]))
        XCTAssertNil(target.pick([.init(id: "B", name: "Studio")]))
        XCTAssertEqual(target.pick([.init(id: "B", name: "Studio"), .init(id: studio.id, name: "Renamed")]), studio.id)
    }

    private static let udid = "00008110-000A1B2C3D4E5F60"
    private let studio = ScreenSourceTarget.Source(id: "401D8FCF-0000-4000-8000-000000000001", name: "Studio")
    private let other = ScreenSourceTarget.Source(id: "401D8FCF-0000-4000-8000-000000000002", name: "Kitchen")

    func testStopWithoutStartCompletesEachTime() {
        let capture = ScreenCapture()
        capture.onState = { XCTFail("nothing changed, got \($0)") }
        for _ in 0..<2 {
            let stopped = expectation(description: "stopped")
            capture.stop { stopped.fulfill() }
            wait(for: [stopped], timeout: 2)
        }
    }
}

final class SyntheticPhoneScrollTests: XCTestCase {
    private var scroll = SyntheticPhoneScroll(maxOffset: 500)

    override func setUp() { scroll = SyntheticPhoneScroll(maxOffset: 500) }

    func testTheListSticksToTheFinger() {
        scroll.touch(.down, y: 400, now: 0)
        for (step, y) in [390.0, 350, 300, 320].enumerated() {
            scroll.touch(.move, y: y, now: 0.02 * Double(step + 1))
            XCTAssertEqual(scroll.offset, 400 - y, accuracy: 1e-9)
        }
    }

    func testAFlickCoastsAndSlowsDownToAStop() {
        flick(from: 400, to: 340)
        let released = scroll.offset
        var last = released
        var steps: [Double] = []
        for frame in 1...300 {
            scroll.advance(to: 0.1 + Double(frame) / 30)
            steps.append(scroll.offset - last)
            last = scroll.offset
        }
        XCTAssertGreaterThan(last, released + 100)
        XCTAssertLessThan(last, 500)
        XCTAssertGreaterThan(steps[0], steps[20])
        XCTAssertEqual(steps.last, 0)
    }

    func testLiftingAfterAPauseDoesNotCoast() {
        scroll.touch(.down, y: 400, now: 0)
        scroll.touch(.move, y: 300, now: 0.1)
        scroll.touch(.up, y: 300, now: 0.5)
        scroll.advance(to: 1)
        XCTAssertEqual(scroll.offset, 100)
    }

    func testTheListEndsAtBothEdges() {
        scroll.touch(.down, y: 100, now: 0)
        scroll.touch(.move, y: 800, now: 0.1)
        XCTAssertEqual(scroll.offset, 0)
        scroll.touch(.move, y: -900, now: 0.2)
        XCTAssertEqual(scroll.offset, 500)
    }

    func testANewTouchCatchesTheCoastingList() {
        flick(from: 400, to: 340)
        scroll.touch(.down, y: 200, now: 0.2)
        let caught = scroll.offset
        scroll.advance(to: 2)
        XCTAssertEqual(scroll.offset, caught)
    }

    func testATapLightsTheRowForAMoment() {
        scroll.touch(.down, y: 300, now: 0)
        XCTAssertEqual(scroll.highlight, 300)
        scroll.touch(.move, y: 304, now: 0.05)
        scroll.touch(.up, y: 304, now: 0.1)
        scroll.advance(to: 0.3)
        XCTAssertEqual(scroll.highlight, 300)
        scroll.advance(to: 0.5)
        XCTAssertNil(scroll.highlight)
    }

    func testADragOrACancelIsNotATap() {
        scroll.touch(.down, y: 300, now: 0)
        scroll.touch(.move, y: 280, now: 0.05)
        XCTAssertNil(scroll.highlight)
        scroll.touch(.up, y: 280, now: 1)
        scroll.touch(.down, y: 300, now: 2)
        scroll.touch(.cancel, y: 300, now: 2.1)
        XCTAssertNil(scroll.highlight)
    }

    func testMoveAndUpWithoutADownAreIgnored() {
        let before = scroll.offset
        scroll.touch(.move, y: 10, now: 1)
        scroll.touch(.up, y: 10, now: 1)
        XCTAssertEqual(scroll.offset, before)
        XCTAssertNil(scroll.highlight)
    }

    private func flick(from start: Double, to end: Double) {
        scroll.touch(.down, y: start, now: 0)
        for step in 1...5 {
            scroll.touch(.move, y: start + (end - start) * Double(step) / 5, now: 0.02 * Double(step))
        }
        scroll.touch(.up, y: end, now: 0.1)
    }
}

final class SyntheticSourceTests: XCTestCase {
    func testItBehavesLikeAPhoneThatIsAlwaysThere() {
        let source = SyntheticSource()
        let record = OSAllocatedUnfairLock(initialState: (states: [CaptureState](), times: [Double]()))
        let enough = expectation(description: "a second of frames")
        source.onState = { state in record.withLock { $0.states.append(state) } }
        source.onFrame = { buffer, time in
            XCTAssertEqual(CVPixelBufferGetWidth(buffer), 1170)
            XCTAssertEqual(CVPixelBufferGetHeight(buffer), 2532)
            XCTAssertNotNil(CVPixelBufferGetIOSurface(buffer), "the display layer needs it")
            let count = record.withLock { $0.times.append(time.seconds); return $0.times.count }
            if count == 30 { enough.fulfill() }
        }
        source.start(deviceID: "any", name: nil)
        wait(for: [enough], timeout: 5)

        let stopped = expectation(description: "stopped")
        source.stop { stopped.fulfill() }
        wait(for: [stopped], timeout: 2)
        let frames = record.withLock { $0.times }
        XCTAssertEqual(record.withLock { $0.states }, [.starting, .live(width: 1170, height: 2532), .idle])
        XCTAssertEqual(frames, frames.sorted())
        Thread.sleep(forTimeInterval: 0.2)
        XCTAssertEqual(record.withLock { $0.times.count }, frames.count, "no frame after stop")

        let again = expectation(description: "stopped again")
        source.stop { again.fulfill() }
        wait(for: [again], timeout: 2)
        XCTAssertEqual(record.withLock { $0.states.count }, 3)
    }

    func testAFingerMovesThePicture() async throws {
        let source = SyntheticSource()
        let pipeline = FramePipeline()
        source.onFrame = { pipeline.consume($0, at: $1) }
        source.start(deviceID: "any", name: nil)
        defer { source.stop() }
        try await eventually("a light row and a dark title") {
            guard let seen = try? await self.probes(pipeline) else { return false }
            return seen.title < 200 && seen.row > 253
        }

        source.touch(.down, x: 0.5, y: pressedRow.midY / SyntheticPhone.size.height)
        try await eventually("the pressed row is darker") { try await self.probes(pipeline).row < 240 }

        source.touch(.move, x: 0.5, y: 0.2)
        source.touch(.cancel, x: 0.5, y: 0.2)
        try await eventually("the large title has scrolled away") { try await self.probes(pipeline).title > 220 }
    }

    private func eventually(_ what: String, _ condition: () async throws -> Bool) async throws {
        let end = Date().addingTimeInterval(5)
        while Date() < end {
            if try await condition() { return }
            try await Task.sleep(for: .milliseconds(30))
        }
        XCTFail("never happened: \(what)")
    }

    private let pressedRow = SyntheticPhone.rowFrames[4]

    /// Mean brightness where the large title starts, and between title and value of the pressed row.
    private func probes(_ pipeline: FramePipeline) async throws -> (title: Double, row: Double) {
        let image = try Picture(png: try await pipeline.snapshotPNG())
        return (image.brightness(CGRect(x: 0.05, y: 0.08, width: 0.3, height: 0.035)),
                image.brightness(CGRect(x: 0.5, y: pressedRow.midY / SyntheticPhone.size.height,
                                        width: 0.08, height: 0.01)))
    }
}
