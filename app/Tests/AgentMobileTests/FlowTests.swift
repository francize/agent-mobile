import IOKit.pwr_mgt
import XCTest
@testable import AgentMobile
@testable import MirrorKit

final class FlowTests: AppTestCase {
    func testStartsCaptureThenGeometryThenConnect() async throws {
        try await launch()
        let c = try await flush()
        XCTAssertEqual(c, ["capture.start", "geometry.1170x2532", "connect"])
        XCTAssertEqual(model.status, .live)
        XCTAssertNil(model.setupCard)
    }
    func testNoDevice() async throws {
        set("FAKE_NODEV", "1")
        try await launch(live: false)
        try await until("card") { self.model.setupCard == .noDevice }
        XCTAssertEqual(source.calls, [])
    }
    func testUntrustedPhoneIsOnlyPairedOnClick() async throws {
        set("FAKE_TRUST", "untrusted"); set("FAKE_PAIR", "trusted")
        try await launch(live: false)
        try await until("card") { self.model.setupCard == .trust(.untrusted, isWaiting: false) }
        XCTAssertEqual(source.calls, [])
        XCTAssertFalse(commands().contains("pair"))
        model.perform(model.setupCard!)
        XCTAssertEqual(model.setupCard, .trust(.untrusted, isWaiting: true))
        try await until("ready") { self.model.control == .ready }
        XCTAssertEqual(commands().filter { $0 == "pair" }.count, 1)
    }
    func testTrustDenied() async throws {
        set("FAKE_TRUST", "untrusted"); set("FAKE_PAIR", "denied")
        try await launch(live: false)
        try await until("card") { self.model.setupCard != nil }
        model.pair()
        try await until("denied") { self.model.setupCard == .trust(.denied, isWaiting: false) }
        XCTAssertNotNil(model.setupCard?.button)
    }
    /// While the phone is locked the helper keeps asking. When it gives up, the user needs a button at once.
    func testPairingThatEndsWithoutAnAnswerOffersToTryAgain() async throws {
        for (answer, button) in [("locked", "card.tryAgain"), ("untrusted", "card.pair")] {
            set("FAKE_TRUST", "untrusted"); set("FAKE_PAIR", answer)
            try await launch(live: false)
            try await until("card") { self.model.setupCard == .trust(.untrusted, isWaiting: false) }
            model.pair()
            try await until("asking") { self.model.selectedDevice?.trust == .pending }
            XCTAssertEqual(model.setupCard, .trust(.pending, isWaiting: true))
            XCTAssertNil(model.setupCard?.button)
            try await until("over") { self.model.selectedDevice?.trust.rawValue == answer }
            XCTAssertEqual(model.setupCard?.isWaiting, false)
            XCTAssertEqual(model.setupCard?.button, L(button))
            await withCheckedContinuation { done in model.shutDown { done.resume() } }
        }
    }
    func testUnpluggingDuringPairingEndsTheWait() async throws {
        set("FAKE_TRUST", "untrusted")
        try await launch(live: false)
        try await until("card") { self.model.setupCard == .trust(.untrusted, isWaiting: false) }
        let list = model.devices
        model.pair()
        try await until("asking") { self.model.selectedDevice?.trust == .pending }
        model.devicesChanged([])
        try await until("dropped", 5) { self.model.setupCard == .noDevice }
        model.devicesChanged(list)
        XCTAssertEqual(model.setupCard, .trust(.untrusted, isWaiting: false))
    }
    /// Otherwise the display goes dark in the middle of a video, and on battery the whole Mac sleeps.
    func testTheMacStaysAwakeExactlyWhileThereIsAPicture() async throws {
        func held() -> Set<String> {
            var all: Unmanaged<CFDictionary>?
            IOPMCopyAssertionsByProcess(&all)
            let byProcess = all?.takeRetainedValue() as? [NSNumber: [[String: Any]]] ?? [:]
            let mine = byProcess[NSNumber(value: getpid())] ?? []
            return Set(mine.filter { $0["AssertName"] as? String == "Mirroring an iPhone" }.compactMap { $0["AssertType"] as? String })
        }
        XCTAssertEqual(held(), [])
        try await launch()
        XCTAssertTrue(held().isSuperset(of: ["PreventUserIdleDisplaySleep", "PreventUserIdleSystemSleep"]), "\(held())")
        source.frame(2532, 1170)
        try await until("rotated") { self.model.frameSize?.width == 2532 }
        XCTAssertFalse(held().isEmpty)
        model.stopMirroring()
        XCTAssertEqual(held(), [])
    }
    func testCameraDeniedCard() async throws {
        source.autoFrame = nil
        try await launch(live: false)
        try await until("start") { self.source.calls.count == 1 }
        source.onState?(.failed(.cameraDenied))
        try await until("card") { self.model.setupCard == .cameraDenied }
    }
    func testCaptureFailureRetry() async throws {
        source.autoFrame = nil
        try await launch(live: false)
        try await until("start") { self.source.calls.count == 1 }
        source.onState?(.failed(.session("x")))
        try await until("card") { self.model.setupCard == .captureFailed(.session("x")) }
        source.autoFrame = (1170, 2532)
        model.perform(model.setupCard!)
        try await until("ready") { self.model.control == .ready }
        XCTAssertEqual(source.calls.map { String($0.prefix(5)) }, ["start", "stop", "start"])
    }
    func testTheCaptureKnowsThePhoneByName() async throws {
        try await launch()
        XCTAssertEqual(source.names, [model.selectedDevice!.name])
    }
    /// macOS offers the screens by name only, so the app must not guess between two phones of one name.
    func testTwoPhonesOfOneNameAreExplained() async throws {
        source.autoFrame = nil
        try await launch(live: false)
        try await until("start") { self.source.calls.count == 1 }
        var twin = model.selectedDevice!
        twin.id = "DEMO-TWIN"
        model.devicesChanged(model.devices + [twin])
        source.onState?(.failed(.deviceNotFound))
        try await until("card") { self.model.setupCard == .sameName }
        model.perform(model.setupCard!)
        try await until("retry") { self.source.names.count == 2 }
        XCTAssertNil(source.names[1])
        model.devicesChanged(model.devices.filter { $0.id != twin.id })
        source.onState?(.failed(.deviceNotFound))
        try await until("other card") { self.model.setupCard == .captureFailed(.deviceNotFound) }
    }
    func testControlClosedIsRetriedAfter1_2_4ThenViewOnly() async throws {
        set("FAKE_CONTROL", "closed")
        try await launch(live: false)
        try await until("view only", 14) { self.model.control == .unavailable(.error, detail: nil) }
        XCTAssertEqual(commands().filter { $0 == "connect" }.count, 4)
        let stamps = try String(contentsOf: log, encoding: .utf8).split(separator: "\n")
            .compactMap { try JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] }
            .filter { $0["t"] as? String == "connect" }.map { $0["at"] as! Double }
        for (gap, wanted) in zip(zip(stamps.dropFirst(), stamps).map { $0 - $1 }, [1.1, 2.1, 4.1]) { XCTAssertEqual(gap, wanted, accuracy: 0.6) }
        XCTAssertEqual(model.status, .viewOnly(.error))
        XCTAssertTrue(model.isLive, "video goes on")
        set("FAKE_CONTROL", "closed")
        model.recheckControl()
        XCTAssertEqual(model.control, .connecting)
    }
    func testMissingDeveloperImageIsNotRetried() async throws {
        set("FAKE_CONTROL", "ddi_missing")
        try await launch(live: false)
        try await until("view only") { self.model.status == .viewOnly(.ddiMissing) }
        try await Task.sleep(for: .seconds(1.3))
        XCTAssertEqual(commands().filter { $0 == "connect" }.count, 1)
        XCTAssertFalse(model.controlBannerHidden)
        model.controlBannerHidden = true
        XCTAssertFalse(model.humanDown(at: .init(x: 0.5, y: 0.5)))
        XCTAssertFalse(model.controlBannerHidden, "clicking the phone brings the banner back")
    }
    func testSwitchingDevicesDisconnectsBeforeStoppingCapture() async throws {
        set("FAKE_MORE", "1")
        try await launch()
        source.delaysStop = true
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5)))
        model.connect("DEMO-0002")
        try await until("stop") { self.source.calls.contains("stop") }
        let c = commands()
        XCTAssertLessThan(c.firstIndex(of: "touch.cancel")!, c.firstIndex(of: "disconnect")!)
        XCTAssertLessThan(c.firstIndex(of: "disconnect")!, c.firstIndex(of: "capture.stop")!)
        XCTAssertEqual(model.setupCard, .trust(.untrusted, isWaiting: true))
        XCTAssertFalse(model.hasVideo)
        model.connect("DEMO-0001")
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(source.calls.count, 2, "does not start before the stop has finished")
        model.devicesChanged(model.devices.map { var device = $0; device.trust = .trusted; return device })
        source.delaysStop = false; source.holdStop?()
        try await until("ready again") { self.model.control == .ready }
        XCTAssertEqual(source.calls, ["start DEMO-0001", "stop", "start DEMO-0001"])
    }
    func testAndroidIsListedButNeverCaptured() async throws {
        set("FAKE_MORE", "1")
        try await launch()
        model.connect("emu-1")
        XCTAssertTrue(model.isLive, "a phone that cannot be mirrored takes no picture away")
        model.disconnect()
        model.select("emu-1")
        XCTAssertEqual(model.setupCard, .android)
        try await until("stop") { self.source.calls.contains("stop") }
        XCTAssertEqual(source.calls.filter { $0.hasPrefix("start") }.count, 1)
        XCTAssertEqual(model.listedDevices.last?.platform, .android)
    }
    func testShortAbsenceKeepsThePhoneAndLongAbsenceDropsIt() async throws {
        try await launch()
        let list = model.devices
        model.devicesChanged([])
        XCTAssertEqual(model.selectedDevice?.name, "Demo iPhone")
        XCTAssertEqual(model.listedDevices.count, 1)
        model.devicesChanged(list)
        XCTAssertNil(model.missingDevice)
        source.onState?(.reconnecting)
        try await until("reconnecting") { self.model.status == .reconnecting }
        model.devicesChanged([])
        try await until("dropped", 5) { self.model.setupCard == .noDevice }
        model.devicesChanged(list)
        try await until("back") { self.model.control == .ready }
    }
    func testPictureBackAfterUsbDropReconnectsTouch() async throws {
        try await launch()
        source.onState?(.reconnecting)
        try await until("reconnecting") { self.model.capture == .reconnecting }
        XCTAssertFalse(model.humanDown(at: .zero))
        source.frame(1170, 2532)
        try await until("connect again") { self.commands().filter { $0 == "connect" }.count == 2 }
        try await until("ready") { self.model.control == .ready }
    }
    func testRotationCancelsTouchThenSendsGeometry() async throws {
        try await launch()
        XCTAssertTrue(model.humanDown(at: .init(x: 0.2, y: 0.2)))
        source.frame(2532, 1170)
        try await until("rotated") { self.model.frameSize == CGSize(width: 2532, height: 1170) }
        let c = try await flush()
        XCTAssertEqual(Array(c.suffix(3)), ["touch.down", "touch.cancel", "geometry.2532x1170"])
        XCTAssertFalse(model.fingerIsDown)
        XCTAssertEqual(c.filter { $0 == "connect" }.count, 1)
    }
    func testHelperCrashRestartsOnceThenCard() async throws {
        try await launch()
        killHelper()
        try await until("reconnected", 10) { self.commands().filter { $0 == "connect" }.count == 2 && self.model.control == .ready }
        XCTAssertTrue(model.isLive, "video survives the helper")
        killHelper()
        try await until("failed", 10) { self.model.helperStatus == .failed(.crashed) }
        XCTAssertTrue(model.isLive)
        XCTAssertEqual(model.bannerReason, .error, "a visible message")
        XCTAssertEqual(model.status, .viewOnly(.error), "not connecting forever")
        source.onState?(.reconnecting); source.frame(1170, 2532)
        try await until("picture is back") { self.model.isLive }
        XCTAssertEqual(model.bannerReason, .error)
        model.recheckControl() // the button of the banner
        try await until("works again", 10) { self.model.control == .ready }
        XCTAssertNil(model.bannerReason)
        XCTAssertEqual(source.calls.count, 1, "the picture never stopped")
    }
    func testACrashLongAfterTheLastOneIsRepairedToo() async throws {
        try await launch()
        for connects in 2...3 {
            model.helperRunningSince = uptime() - 11
            killHelper()
            try await until("reconnected", 10) { self.commands().filter { $0 == "connect" }.count == connects && self.model.control == .ready }
        }
    }
    func testIncompatibleHelper() async throws {
        set("FAKE_PROTOCOL", "2")
        try await launch(live: false)
        try await until("card") { self.model.setupCard == .helper(.incompatible) }
    }
    func testShutDownLiftsDisconnectsAndEndsTheHelperInTime() async throws {
        try await launch()
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5)))
        let started = Date()
        await withCheckedContinuation { done in model.shutDown { done.resume() } }
        XCTAssertLessThan(Date().timeIntervalSince(started), 2.1)
        let c = commands()
        XCTAssertEqual(Array(c.suffix(5)), ["touch.down", "touch.cancel", "disconnect", "EOF", "capture.stop"])
    }
    private func killHelper() {
        let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/bin/pkill")
        p.arguments = ["-9", "-P", "\(ProcessInfo.processInfo.processIdentifier)", "-f", "Fixtures/mirror-helper"]
        try! p.run(); p.waitUntilExit()
    }
}
