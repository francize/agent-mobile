import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// Plugged in is not mirrored: who starts a picture, what is asked, and what stars hide.
final class ConnectTests: AppTestCase {
    private let first = "DEMO-0001"
    private let droid = "DROID-0001"

    private func idle(_ arguments: String = "app") async throws {
        try await launch(arguments, live: false, auto: false)
        try await until("listed") { !self.model.devices.isEmpty && self.model.account != nil }
    }
    private func device(_ id: String) -> Device { model.devices.first { $0.id == id }! }
    private func replug(_ list: [Device]) async throws {
        model.devicesChanged([])
        try await until("forgotten", 5) { self.model.knownIDs.isEmpty && self.model.selectedID == nil }
        model.devicesChanged(list)
    }
    private func quit() async { await withCheckedContinuation { done in model.shutDown { done.resume() } } }

    // MARK: Nothing starts by itself

    func testAPluggedInPhoneOnlyLightsUp() async throws {
        try await idle()
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(source.calls, [])
        XCTAssertEqual(model.setupCard, .ready)
        XCTAssertEqual(model.selectedID, first)
        XCTAssertTrue(model.isFresh(device(first)))
        let sent = try await flush()
        XCTAssertEqual(sent, [])
    }
    func testAnAndroidPhoneOnlyLightsUpToo() async throws {
        set("FAKE_ANDROID", "alone")
        try await idle()
        try await until("shown") { self.model.selectedID == self.droid }
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(android.calls, [])
        XCTAssertEqual(model.setupCard, .ready)
        XCTAssertTrue(model.isFresh(device(droid)))
    }
    func testAllowingDebuggingIsNoConnectClick() async throws {
        set("FAKE_ANDROID", "alone"); set("FAKE_TRUST", "untrusted")
        try await idle()
        try await until("card") { self.model.setupCard == .androidDebugging }
        var allowed = model.devices[0]; allowed.trust = .trusted
        model.devicesChanged([allowed])
        XCTAssertEqual(model.setupCard, .ready)
        XCTAssertEqual(android.calls, [])
    }
    func testClickingTheRowEndsTheLightButStartsNothing() async throws {
        try await idle()
        model.select(first)
        XCTAssertFalse(model.isFresh(device(first)))
        XCTAssertEqual(source.calls, [])
        XCTAssertNil(model.connectQuestion)
    }
    func testAPhoneThatIsTooOldNeverLightsUp() async throws {
        set("FAKE_ANDROID", "alone"); set("FAKE_SUPPORT", "planned")
        try await idle()
        XCTAssertFalse(model.isFresh(device(droid)))
        model.connect(droid)
        XCTAssertNil(model.connectQuestion)
    }

    // MARK: The question

    func testConnectAsksBeforeAnythingStarts() async throws {
        try await idle()
        model.perform(.ready)
        XCTAssertEqual(model.connectQuestion?.id, first)
        XCTAssertEqual(source.calls, [])
        model.answerConnectQuestion(for: first, automatically: true)
        try await until("ready") { self.model.control == .ready }
        XCTAssertNil(model.connectQuestion)
        XCTAssertFalse(model.isFresh(device(first)))
        XCTAssertEqual(defaults.dictionary(forKey: AppModel.autoMirrorKey) as? [String: Bool], [first: true])
    }
    func testOnlyThisTimeIsAskedAgainUnlessTheUserDoesNotWantThat() async throws {
        try await idle()
        for never in [false, true] {
            model.connect(first)
            XCTAssertNotNil(model.connectQuestion)
            XCTAssertFalse(model.dontAskAgain, "starts unticked")
            model.dontAskAgain = never
            model.answerConnectQuestion(for: first, automatically: false)
            try await until("ready") { self.model.control == .ready }
            XCTAssertEqual(model.autoMirror, never ? [first: false] : [:])
            model.disconnect()
        }
        model.connect(first)
        XCTAssertNil(model.connectQuestion, "not asked any more")
        try await until("ready") { self.model.control == .ready }
    }
    func testCancellingStartsAndRemembersNothing() async throws {
        try await idle()
        model.connect(first)
        model.dontAskAgain = true
        model.connectQuestion = nil
        XCTAssertEqual(model.autoMirror, [:])
        XCTAssertFalse(model.wantsMirror)
        XCTAssertEqual(source.calls, [])
        model.connect(first)
        XCTAssertFalse(model.dontAskAgain)
    }
    func testTheQuestionGoesAwayWithThePhone() async throws {
        try await idle()
        model.connect(first)
        model.devicesChanged([])
        try await until("closed", 5) { self.model.connectQuestion == nil }
        model.answerConnectQuestion(for: first, automatically: false)
        XCTAssertFalse(model.wantsMirror, "a late answer starts nothing")
    }
    /// The question and the row in the sidebar end with a timer each. The question may be the first.
    func testAnAnswerThatComesWhileThePhoneIsStillListedStartsNothing() async throws {
        try await idle()
        model.connect(first)
        model.devicesChanged([])
        model.forget(first)
        XCTAssertNil(model.connectQuestion)
        XCTAssertEqual(model.listedDevices.map(\.id), [first])
        model.answerConnectQuestion(for: first, automatically: false)
        XCTAssertFalse(model.wantsMirror)
    }
    /// The cable came out while capture was still looking for the phone, so the list kept it.
    func testDisconnectingAlsoTakesAwayAPhoneThatIsGone() async throws {
        source.autoFrame = nil
        try await idle()
        model.connect(first)
        model.answerConnectQuestion(for: first, automatically: true)
        try await until("starting") { self.model.capture == .starting }
        let list = model.devices
        model.devicesChanged([])
        try await until("missing", 5) { self.model.missingTooLong && self.model.knownIDs.isEmpty }
        XCTAssertEqual(model.listedDevices.map(\.id), [first])
        model.disconnect()
        XCTAssertEqual(model.listedDevices, [], "nothing to click on that would do nothing")
        XCTAssertNil(model.selectedID)
        source.autoFrame = (1170, 2532)
        model.devicesChanged(list)
        try await until("ready") { self.model.control == .ready }
    }
    func testAnUntrustedPhoneIsAskedAboutFirstThenPaired() async throws {
        set("FAKE_TRUST", "untrusted"); set("FAKE_PAIR", "trusted")
        try await idle()
        try await until("card") { self.model.setupCard == .trust(.untrusted, isWaiting: false) }
        model.perform(model.setupCard!)
        XCTAssertNotNil(model.connectQuestion)
        let before = try await flush()
        XCTAssertFalse(before.contains("pair"))
        model.answerConnectQuestion(for: first, automatically: false)
        try await until("ready") { self.model.control == .ready }
        XCTAssertEqual(commands().count { $0 == "pair" }, 1)
    }

    // MARK: By itself

    func testAPhoneThatMayStartsWhenPluggedIn() async throws {
        try await idle()
        model.autoMirror[first] = true
        XCTAssertFalse(model.wantsMirror, "the switch itself starts nothing")
        try await replug(model.devices)
        try await until("ready") { self.model.control == .ready }
        model.autoMirror[first] = false
        source.onState?(.reconnecting)
        try await until("reconnecting") { self.model.capture == .reconnecting }
        try await replug(model.devices)
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(model.setupCard, .ready)
        XCTAssertEqual(source.calls.count { $0.hasPrefix("start") }, 1)
    }
    func testStartingByItselfNeverOpensTheTrustDialog() async throws {
        set("FAKE_TRUST", "untrusted")
        try await launch(live: false)
        try await until("card") { self.model.setupCard == .trust(.untrusted, isWaiting: false) }
        let sent = try await flush()
        XCTAssertFalse(sent.contains("pair"))
        model.devicesChanged(model.devices.map { var device = $0; device.trust = .trusted; return device })
        try await until("ready") { self.model.control == .ready }
    }
    /// Stopping the capture takes an iPhone off USB for a moment.
    func testAShortAbsenceAfterDisconnectingIsNoArrival() async throws {
        try await launch()
        let list = model.devices
        model.disconnect()
        model.devicesChanged([])
        model.devicesChanged(list)
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(model.setupCard, .ready)
        XCTAssertFalse(model.wantsMirror)
        XCTAssertFalse(model.isFresh(device(first)))
        XCTAssertEqual(source.calls, ["start \(first)", "stop"])
    }
    func testAnAndroidPhoneThatMayStartsNextToAnIPhoneThatMayNot() async throws {
        set("FAKE_ANDROID", "both")
        defaults.set([droid: true], forKey: AppModel.autoMirrorKey)
        try await idle()
        try await until("ready") { self.model.control == .ready }
        XCTAssertEqual(model.selectedID, droid)
        XCTAssertEqual(source.calls, [])
    }

    // MARK: Two phones

    func testLookingAtAnotherPhoneKeepsThePictureAndSkydive() async throws {
        set("FAKE_ANDROID", "both")
        try await launch("--demo-ai")
        try await until("agent") { self.model.bar.state == .ready(nil) }
        model.select(droid)
        XCTAssertEqual(model.inspectedDevice?.id, droid)
        XCTAssertEqual(model.selectedDevice?.id, first, "the stage stays")
        XCTAssertNil(model.setupCard)
        XCTAssertEqual(model.bar.state, .ready(nil))
        XCTAssertEqual(model.connectTitle(device(droid)), L("connect.switch"))
        XCTAssertTrue(model.connectQuestionDetail(device(droid)).contains(L("connect.ask.endsSkydive")))
        model.select(first)
        XCTAssertNil(model.inspectedID)
        XCTAssertEqual(source.calls, ["start \(first)"])
    }
    func testNoOtherPhoneLightsUpWhileOneIsMirrored() async throws {
        set("FAKE_ANDROID", "both")
        try await idle()
        XCTAssertEqual(model.freshIDs, [first, droid])
        model.connect(first)
        XCTAssertTrue(model.isFresh(device(droid)), "nothing is mirrored before the answer")
        model.answerConnectQuestion(for: first, automatically: false)
        XCTAssertEqual(model.freshIDs, [], "the light of the other one goes out")
        try await until("ready") { self.model.control == .ready }
        let list = model.devices
        model.devicesChanged([device(first)])
        try await until("unplugged", 5) { self.model.knownIDs == [self.first] }
        model.devicesChanged(list)
        XCTAssertFalse(model.isFresh(device(droid)), "plugged in during the picture")
        model.disconnect()
        XCTAssertEqual(model.freshIDs, [], "and not lit up afterwards")
    }
    func testConnectSwitchesAndDisconnectShowsThePhoneInTheInspector() async throws {
        set("FAKE_ANDROID", "both")
        try await launch()
        model.select(droid)
        model.connect(droid)
        try await until("switched") { self.model.control == .ready && self.model.isAndroid }
        XCTAssertNil(model.inspectedID)
        XCTAssertEqual(source.calls, ["start \(first)", "stop"])
        model.select(first)
        model.disconnect()
        XCTAssertEqual(model.selectedID, first)
        XCTAssertEqual(model.setupCard, .ready)
        try await until("stopped") { self.android.calls == ["start \(self.droid)", "stop"] }
        XCTAssertEqual(source.calls.count, 2, "nothing starts in its place")
    }
    func testReconnectOfAPhoneThatIsNotMirroredConnects() async throws {
        try await idle()
        model.reconnect()
        XCTAssertNotNil(model.connectQuestion)
        XCTAssertEqual(source.calls, [])
    }

    func testCommandKWithoutAPictureConnectsFirst() async throws {
        try await idle()
        model.openAgent()
        XCTAssertEqual(model.connectQuestion?.id, first)
        XCTAssertNil(model.gate, "nothing pops up later")
        XCTAssertEqual(model.bar.state, .closed)
    }

    // MARK: Stars

    func testStarsHideTheAllowanceAndStayAfterARestart() async throws {
        try await idle()
        try await until("limits") { self.model.tightestLimit != nil }
        XCTAssertTrue(model.limitsSummary.contains("%"))
        model.masksDetails = true
        XCTAssertEqual(model.limitsSummary, L("a11y.masked"))
        await quit()
        try await idle()
        XCTAssertTrue(model.masksDetails)
    }
}
