import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// The same app with an Android phone. What an iPhone gets is in the other files, unchanged.
final class AndroidTests: AppTestCase {
    private let iPhone = Device(id: "DEMO-0001", platform: .ios, name: "Demo iPhone", model: "iPhone 14 Plus",
                                productType: "iPhone14,8", osVersion: "27.3", support: .supported, trust: .trusted)

    private func alone(_ arguments: String = "app", live: Bool = true) async throws {
        set("FAKE_ANDROID", "alone")
        try await launch(arguments, live: live)
    }
    private func press(_ point: CGPoint = .init(x: 0.5, y: 0.5)) {
        XCTAssertTrue(model.humanDown(at: point)); model.humanUp(at: point)
    }

    // MARK: Which phone

    func testAnAndroidPhoneAloneIsShownAndTouched() async throws {
        try await alone()
        press()
        let sent = try await flush()
        XCTAssertEqual(sent, ["capture.start", "screen.geometry.720x1600@0", "connect", "touch.down", "touch.up"])
        XCTAssertEqual(android.calls, ["start DROID-0001"])
        XCTAssertEqual(source.calls, [], "the capture of an iPhone is left alone")
        XCTAssertNil(model.setupCard)
        XCTAssertFalse(model.askingForCamera)
    }
    func testAnIPhoneComesFirst() async throws {
        set("FAKE_ANDROID", "both")
        try await launch()
        try await Task.sleep(for: .seconds(AppModel.androidGraceSeconds + 0.3))
        XCTAssertEqual(model.selectedID, "DEMO-0001")
        XCTAssertEqual(android.calls, [])
        let received = try await flush()
        XCTAssertFalse(received.contains { $0.hasPrefix("screen.") })
    }
    func testAPhoneThatIsMirroredIsNotReplaced() async throws {
        try await alone()
        model.devicesChanged([iPhone] + model.devices)
        try await Task.sleep(for: .seconds(AppModel.androidGraceSeconds + 0.3))
        XCTAssertEqual(model.selectedID, "DROID-0001")
        XCTAssertEqual(source.calls, [])
        XCTAssertFalse(model.isFresh(iPhone), "nor does it call for attention")
    }
    func testAPhoneThatDoesNotAllowDebuggingYet() async throws {
        set("FAKE_TRUST", "untrusted")
        try await alone(live: false)
        try await until("card") { self.model.setupCard == .androidDebugging }
        XCTAssertEqual(android.calls, [])
        var allowed = model.devices[0]; allowed.trust = .trusted
        model.devicesChanged([allowed])
        try await until("ready") { self.model.control == .ready }
        XCTAssertNil(model.setupCard)
    }
    func testAPhoneThatIsTooOldIsNeverStarted() async throws {
        set("FAKE_SUPPORT", "planned"); set("FAKE_ANDROID", "both")
        try await launch(live: false)
        try await until("listed") { self.model.devices.count == 2 }
        model.disconnect()
        model.select("DROID-0001")
        XCTAssertEqual(model.setupCard, .android)
        XCTAssertFalse(model.canMirror)
        XCTAssertEqual(android.calls, [])
    }
    func testAFailedPictureHasItsOwnCardAndRetry() async throws {
        try await alone()
        android.onState?(.failed(.session("no encoder")))
        try await until("card") { self.model.setupCard == .androidFailed }
        model.reconnect()
        try await until("again") { self.model.control == .ready }
        XCTAssertEqual(android.calls, ["start DROID-0001", "stop", "start DROID-0001"])
    }

    // MARK: Turning

    func testEveryTurnIsToldAlsoWhenTheSizeStays() async throws {
        try await alone()
        _ = try await flush()
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5)))
        android.frame(1600, 720, turn: 1)
        try await until("wide") { self.model.turn == 1 }
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5)))
        android.frame(1600, 720, turn: 3)
        try await until("half a turn") { self.model.turn == 3 }
        let sent = try await flush()
        XCTAssertEqual(sent.suffix(from: 3), ["touch.down", "touch.cancel", "screen.geometry.1600x720@0",
            "screen.geometry.1600x720@1", "touch.down", "touch.cancel", "screen.geometry.1600x720@3"])
    }
    func testTheFirstPictureMayBeWide() async throws {
        android.autoFrame = nil
        try await alone(live: false)
        try await until("started") { self.android.calls == ["start DROID-0001"] }
        android.frame(1600, 720, turn: 1)
        try await until("ready") { self.model.control == .ready && self.model.turn == 1 }
        let received = try await flush()
        XCTAssertEqual(received, ["capture.start", "screen.geometry.1600x720@0", "connect", "screen.geometry.1600x720@1"])
    }

    // MARK: Keys and text

    func testOnlyKeysThatAPhoneKnowsAreSentOrStopTheAgent() async throws {
        try await alone("--demo-ai")
        try await until("agent") { self.model.bar.state == .ready(nil) }
        model.keyDown(0x04); model.chord([0xE0], 0x28); model.chord([0xE3], 0x04); model.keyDown(0xE1)
        XCTAssertEqual(model.bar.state, .ready(nil), "a key that does nothing is no takeover")
        XCTAssertEqual(model.toast?.message, L("toast.android.keys"))
        let received = try await flush()
        XCTAssertFalse(received.contains { $0.hasPrefix("key.") })
        model.keyDown(0x28); model.keyUp(0x28)
        XCTAssertEqual(model.bar.state, .paused)
        let keys = try await flush()
        XCTAssertEqual(keys.filter { $0.hasPrefix("key.") }, ["key.40.down", "key.40.up"])
    }
    func testTheHintAboutKeysComesOnce() async throws {
        try await alone()
        model.keyDown(0xE1); XCTAssertNil(model.toast, "shift alone says nothing")
        model.keyDown(0x04); XCTAssertNotNil(model.toast)
        model.toast = nil
        model.keyDown(0x05); XCTAssertNil(model.toast)
    }
    func testBackAndARefusedPaste() async throws {
        try await alone()
        model.press(.back)
        model.send(.text("refuse me"))
        try await until("refused") { self.model.toast?.message == L("toast.paste.refused") }
        let received = try await flush()
        XCTAssertTrue(received.contains("button.back"))
    }

    // MARK: Skydive

    func testThePhoneEncodesForSkydiveAndTheMacNever() async throws {
        try await alone("--demo-ai")
        try await until("agent") { self.model.bar.state == .ready(nil) }
        for _ in 0..<5 { android.noise(720, 1600) }
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertFalse(model.isEncoding)
        press()
        XCTAssertEqual(model.bar.state, .paused)
        model.openAgent()
        try await until("resumed") { self.model.bar.state == .ready(nil) }
        model.closeAgent()
        let sent = try await flush()
        XCTAssertEqual(sent.filter { $0.hasPrefix("skydive.") || $0.hasPrefix("video") },
                       ["skydive.start.720x1600", "skydive.pause", "skydive.resume", "skydive.stop"])
    }
    func testEachKindOfPhoneIsAllowedOnItsOwn() async throws {
        defaults.set(true, forKey: AppModel.consentKey)
        try await alone()
        model.openAgent()
        XCTAssertEqual(model.gate, .consent, "the iPhone was allowed, this phone was not")
        let received = try await flush()
        XCTAssertFalse(received.contains { $0.hasPrefix("skydive.start") })
        model.giveConsent()
        try await until("agent") { self.model.bar.state == .ready(nil) }
        model.closeAgent()
        model.openAgent()
        XCTAssertNil(model.gate, "asked once")
        defaults.removeObject(forKey: AppModel.consentKey)
        XCTAssertTrue(defaults.bool(forKey: AppModel.androidConsentKey))
    }

    func testSkydiveGoesFromTheVirtualDesktopIntoAnyAppAndBack() async throws {
        try await alone()
        var device = model.devices[0]
        device.osVersion = "16"
        model.devicesChanged([device])
        model.pictureTurned(1)
        model.changeDisplay("virtual")
        for last in [0x440007, 0x040007] {
            model.pictureTurned(0x600002)
            model.openAgent()
            XCTAssertEqual(model.gate, .consent, "asked for each session")
            model.giveConsent()
            try await until("agent") { self.model.bar.state == .ready(nil) }
            for turn in [0xd00003, 0xc00004, 0x400005, 0x600006] {
                model.pictureTurned(turn)
                XCTAssertEqual(model.bar.state, .ready(nil), String(turn, radix: 16))
            }
            model.pictureTurned(last)
            XCTAssertEqual(model.bar.state, .closed, String(last, radix: 16))
        }
    }

    // MARK: Leaving

    func testEverythingEndsInOrder() async throws {
        try await alone("--demo-ai")
        try await until("agent") { self.model.bar.state == .ready(nil) }
        _ = try await flush()
        let before = commands().count
        model.reconnect()
        try await until("again") { self.android.calls.count == 3 }
        XCTAssertEqual(commands().filter { !$0.hasPrefix("text.") }.dropFirst(before - 1).prefix(4),
                       ["skydive.stop", "disconnect", "capture.stop", "capture.start"])
    }
    func testANewHelperBringsThePictureBeforeTouch() async throws {
        try await alone()
        _ = try await flush()
        model.restartHelper()
        try await until("asked") { self.android.calls == ["start DROID-0001", "helper"] }
        XCTAssertEqual(commands().count { $0 == "connect" }, 1, "touch waits for the picture")
        android.onState?(.reconnecting)
        try await until("reconnecting") { self.model.status == .reconnecting }
        android.onState?(.live(width: 720, height: 1600))
        try await until("connects") { self.commands().count { $0 == "connect" } == 2 }
        XCTAssertEqual(commands().suffix(2), ["screen.geometry.720x1600@0", "connect"])
    }
}

extension AndroidTests {
    func testVirtualAccessRequiresTheRightDisplayAndCapability() async throws {
        try await alone()
        var device = model.devices[0]
        device.osVersion = "16"
        model.devicesChanged([device])
        model.pictureTurned(1)
        XCTAssertFalse(model.allowsDesktopAction("view"))
        model.changeDisplay("virtual")
        model.pictureTurned(0x600002)
        for action in ["view", "next", "previous", "wallpaper"] { XCTAssertTrue(model.allowsDesktopAction(action)) }
        for action in ["main", "move", "write:Test", "home", "back"] { XCTAssertFalse(model.allowsDesktopAction(action)) }
        model.pictureTurned(0xc00003)
        XCTAssertFalse(model.virtualFocusProtected)
        XCTAssertFalse(model.canWriteVirtual)
        XCTAssertTrue(model.allowsDesktopAction("home"))
        XCTAssertFalse(model.allowsDesktopAction("view"))
        model.pictureTurned(0xc40004)
        XCTAssertTrue(model.virtualViewOnly)
        XCTAssertFalse(model.canWriteVirtual)
        model.pictureTurned(0x400005)
        XCTAssertTrue(model.canWriteVirtual)
        model.desktopText = "Test\n"
        model.writeVirtual()
        XCTAssertFalse(model.switchingDisplay)
        model.desktopText = "你好"
        model.writeVirtual()
        XCTAssertTrue(model.writingVirtual)
        XCTAssertTrue(model.switchingDisplay)
        XCTAssertFalse(model.allowsDesktopAction("home"))
        model.pictureTurned(0x480006)
        XCTAssertFalse(model.writingVirtual)
        XCTAssertEqual(model.desktopText, "")
        XCTAssertFalse(model.hasDisplayConflict)
        device.osVersion = "15"
        model.devicesChanged([device])
        XCTAssertFalse(model.canWriteVirtual)
        model.recordingSeconds = 1
        XCTAssertFalse(model.allowsDesktopAction("home"))
    }

    func testBorrowingIsDistinctFromProtectedInputAndNeverEnablesOutsideTyping() async throws {
        try await alone()
        var device = model.devices[0]
        device.osVersion = "16"
        model.devicesChanged([device])
        model.pictureTurned(1)
        model.changeDisplay("virtual")
        model.pictureTurned(0xd00002)
        XCTAssertTrue(model.borrowsFocus)
        XCTAssertFalse(model.virtualFocusProtected)
        XCTAssertTrue(model.canWriteVirtual)
        XCTAssertFalse(model.allowsDesktopAction("write:Test"))
        XCTAssertFalse(model.allowsDesktopAction("view"))
        XCTAssertEqual(model.outside.phoneID, device.id + "#virtual")
        model.pictureTurned(0xc00003)
        XCTAssertFalse(model.borrowsFocus)
        XCTAssertFalse(model.canWriteVirtual)
    }

    func testVirtualScreenKeepsTypingAndButtonsOffThePhone() async throws {
        try await alone()
        var device = model.devices[0]
        device.osVersion = "16"
        model.devicesChanged([device])
        model.pictureTurned(1)
        model.virtualScreenAvailable = false
        XCTAssertFalse(model.offersDesktop)
        model.virtualScreenAvailable = true
        XCTAssertTrue(model.canIntroduceDesktop)
        model.changeDisplay("virtual")
        XCTAssertTrue(model.switchingDisplay)
        XCTAssertFalse(model.humanDown(at: .zero))
        model.pictureTurned(0x600002)
        XCTAssertTrue(model.isDesktopHome)
        XCTAssertFalse(model.switchingDisplay)
        XCTAssertNil(model.autoVirtual[device.id], "manual switching never sets a default")
        XCTAssertFalse(defaults.bool(forKey: AppModel.androidConsentKey))
        XCTAssertEqual(model.outside.phoneID, device.id + "#virtual")
        let before = try await flush()
        model.press(.lock)
        model.press(.home)
        model.keyDown(0x28)
        model.pasteToPhone()
        let sent = try await flush()
        XCTAssertEqual(sent, before)
        model.pictureTurned(0x440003)
        model.openAgent()
        XCTAssertNil(model.gate, "an app that can only be watched")
        XCTAssertEqual(model.bar.state, .closed)
        model.recordingSeconds = 1
        model.changeDisplay("main")
        XCTAssertFalse(model.switchingDisplay)
        model.recordingSeconds = nil
        model.changeDisplay("main")
        XCTAssertTrue(model.switchingDisplay)
        model.pictureTurned(0x040004)
        XCTAssertFalse(model.switchingDisplay)
        XCTAssertFalse(model.isVirtual)
        XCTAssertEqual(model.outside.phoneID, device.id)
        press()
    }

    func testDesktopUsesExistingAndroidBaselineAndPreservesAutomaticConnection() async throws {
        try await alone()
        let original = model.autoMirror
        var device = model.devices[0]
        for version in ["", "7"] {
            device.osVersion = version
            model.devicesChanged([device])
            XCTAssertFalse(model.offersDesktop)
        }
        for version in ["8", "9", "10", "11", "12", "13", "14", "15", "16"] {
            device.osVersion = version
            model.devicesChanged([device])
            XCTAssertTrue(model.offersDesktop, version)
            XCTAssertEqual(model.virtualViewOnly, ["8", "9"].contains(version))
            XCTAssertFalse(model.canWriteVirtual)
        }
        model.pictureTurned(1)
        model.changeDisplay("virtual")
        model.pictureTurned(0x600002)
        model.disconnect()
        XCTAssertFalse(model.isVirtual)
        XCTAssertFalse(model.virtualRequested)
        XCTAssertFalse(model.virtualConsent)
        XCTAssertEqual(model.autoMirror, original)
    }
}
