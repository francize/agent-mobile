import AppKit
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// From the banner on the virtual screen to a phone that can be typed on. The phone is the fake helper.
final class KeyboardTests: AppTestCase {
    private let id = "DROID-0001"
    private let desktop = 0x600001

    private func openVirtual(_ state: String = "missing", version: String = "16") async throws {
        set("FAKE_ANDROID", "alone"); set("FAKE_ANDROID_OS", version); set("FAKE_KEYBOARD", state)
        defaults.set([id: true], forKey: AppModel.autoVirtualKey)
        try await launch(live: true, auto: true)
        model.pictureTurned(desktop)
    }
    private func asked() throws -> [String] {
        try String(contentsOf: log, encoding: .utf8).split(separator: "\n")
            .compactMap { try JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] }
            .filter { $0["t"] as? String == "keyboard" }
            .map { "\($0["action"] as? String ?? "") \($0["id"] as? String ?? "")" }
    }

    // MARK: Consent

    func testItIsOfferedAndNothingIsInstalledWithoutAClick() async throws {
        try await openVirtual()
        try await until("banner") { self.model.showsKeyboardBanner }
        XCTAssertEqual(model.keyboard, .missing)
        try await Task.sleep(for: .milliseconds(200))
        _ = try await flush()
        XCTAssertEqual(try asked(), ["check \(id)"])
    }
    func testOneClickInstallsItAndReopensTheVirtualScreen() async throws {
        try await openVirtual()
        try await until("banner") { self.model.showsKeyboardBanner }
        model.installKeyboard()
        XCTAssertEqual(model.keyboard, .installing)
        XCTAssertTrue(model.showsKeyboardBanner)
        model.installKeyboard()   // a second click
        try await until("reopening") { self.model.switchingDisplay }
        XCTAssertEqual(model.toast?.message, L("keyboard.done"))
        XCTAssertTrue(model.virtualRequested)
        XCTAssertFalse(model.showsKeyboardBanner)
        try await until("touch") { self.model.control == .ready }
        model.pictureTurned(desktop)
        try await until("ready") { self.model.keyboard == .ready }
        XCTAssertFalse(model.showsKeyboardBanner)
        XCTAssertEqual(try asked(), ["check \(id)", "install \(id)", "check \(id)"])
    }
    func testANoIsRememberedForThisPhoneButInfoStillOffersIt() async throws {
        try await openVirtual()
        try await until("banner") { self.model.showsKeyboardBanner }
        model.declineKeyboard()
        XCTAssertFalse(model.showsKeyboardBanner)
        XCTAssertEqual(defaults.dictionary(forKey: AppModel.keyboardDeclinedKey) as? [String: Bool], [id: true])
        XCTAssertEqual(model.keyboard, .missing)
        model.installKeyboard()
        XCTAssertEqual(model.keyboard, .installing)
        XCTAssertTrue(model.showsKeyboardBanner, "progress is shown to who clicked")
    }

    // MARK: Where it has nothing to say

    func testPhonesItDoesNotWorkOnAreNeverAsked() async throws {
        try await openVirtual(version: "15")
        try await Task.sleep(for: .milliseconds(200))
        _ = try await flush()
        XCTAssertEqual(try asked(), [])
        XCTAssertFalse(model.showsKeyboardBanner)
    }
    func testNoBannerWhenItIsThereOrUnsupportedOrUnknown() async throws {
        try await openVirtual("ready")
        try await until("ready") { self.model.keyboard == .ready }
        XCTAssertFalse(model.showsKeyboardBanner)
        model.installKeyboard()
        XCTAssertEqual(model.keyboard, .ready, "nothing to install")
        model.keyboardAnswered(on: id, state: .unsupported, error: nil)
        XCTAssertNil(model.keyboard)
        model.keyboardAnswered(on: id, state: nil, error: .other)
        XCTAssertNil(model.keyboard, "a look that failed says nothing")
        XCTAssertFalse(model.showsKeyboardBanner)
        model.installKeyboard()
        XCTAssertNil(model.keyboard)
        _ = try await flush()
        XCTAssertEqual(try asked(), ["check \(id)"])
    }
    func testAnAnswerForAnotherPhoneOrAfterTheScreenIsClosedIsIgnored() async throws {
        try await openVirtual()
        try await until("banner") { self.model.showsKeyboardBanner }
        model.keyboardAnswered(on: "DROID-0002", state: .ready, error: nil)
        XCTAssertEqual(model.keyboard, .missing)
        model.disconnect()
        XCTAssertNil(model.keyboard)
        model.keyboardAnswered(on: id, state: .missing, error: nil)
        XCTAssertNil(model.keyboard)
    }

    // MARK: What goes wrong

    func testARefusalOnThePhoneCanBeRetried() async throws {
        set("FAKE_SETUP", "other,device_gone,ok")
        try await openVirtual()
        try await until("banner") { self.model.showsKeyboardBanner }
        var steps = Set([model.keyboardTexts.step])
        for error in [SetupError.other, .deviceGone] {
            model.installKeyboard()
            try await until("\(error)") { self.model.keyboard == .failed(error) }
            XCTAssertTrue(model.showsKeyboardBanner)
            steps.insert(model.keyboardTexts.step)
        }
        XCTAssertEqual(steps.count, 3)
        XCTAssertFalse(model.switchingDisplay, "the virtual screen stays as it is")
        model.installKeyboard()
        try await until("reopening") { self.model.switchingDisplay }
    }
    func testNothingRestartsWhileRecording() async throws {
        try await openVirtual()
        try await until("banner") { self.model.showsKeyboardBanner }
        model.recordingSeconds = 1
        model.installKeyboard()
        XCTAssertEqual(model.keyboard, .missing)
        model.recordingSeconds = nil
        model.installKeyboard()
        model.recordingSeconds = 1
        try await until("installed") { self.model.keyboard == .ready }
        XCTAssertFalse(model.switchingDisplay)
        XCTAssertTrue(model.isVirtual)
        model.recordingSeconds = nil
    }

    // MARK: Remove

    func testRemovingItIsNotFollowedByAnOffer() async throws {
        try await openVirtual("ready")
        try await until("ready") { self.model.keyboard == .ready }
        model.removeKeyboard()
        XCTAssertEqual(model.keyboard, .removing)
        try await until("reopening") { self.model.switchingDisplay }
        XCTAssertEqual(model.toast?.message, L("keyboard.removed"))
        try await until("touch") { self.model.control == .ready }
        model.pictureTurned(desktop)
        try await until("missing") { self.model.keyboard == .missing }
        XCTAssertFalse(model.showsKeyboardBanner)
    }
    func testAFailedRemovalLeavesItInPlace() async throws {
        set("FAKE_SETUP", "other")
        try await openVirtual("ready")
        try await until("ready") { self.model.keyboard == .ready }
        model.removeKeyboard()
        try await until("kept") { self.model.keyboard == .ready }
        XCTAssertEqual(model.toast?.message, L("keyboard.remove.failed"))
        XCTAssertFalse(model.switchingDisplay)
    }
}
