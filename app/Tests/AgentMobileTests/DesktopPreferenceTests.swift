import SwiftUI
import XCTest
@testable import AgentMobile
@testable import MirrorKit

final class DesktopPreferenceTests: AppTestCase {
    private let id = "DROID-0001"

    private func mirror(auto: Bool = true) async throws {
        set("FAKE_ANDROID", "alone")
        try await launch(live: auto, auto: auto)
        if !auto { try await until("phone") { self.model.selectedID == self.id } }
    }

    func testFirstPicturePresentsGuideInTheWindow() async throws {
        try await mirror()
        let window = openWindow()
        defer { window.close() }
        // Offscreen test windows don't activate the application.
        window.contentView = NSHostingView(rootView: StageHeader().environment(model).environment(\.controlActiveState, .key))
        model.pictureTurned(1)
        try await until("desktop guide", 3) { self.model.showsDesktopGuide }
        XCTAssertFalse(model.humanDown(at: .zero))
        model.disconnect()
        XCTAssertFalse(model.showsDesktopGuide)
    }

    func testQuestionWaitsForLivePhoneAndRemembersOnlyThisPhone() async throws {
        try await mirror(auto: false)
        model.connect(id)
        model.introduceDesktop(for: id)
        XCTAssertFalse(model.showsDesktopGuide)
        model.answerConnectQuestion(for: id, automatically: false)
        try await until("ready") { self.model.control == .ready }
        model.introduceDesktop(for: id)
        XCTAssertNil(model.autoVirtual[id])
        model.pictureTurned(1)
        model.recordingSeconds = 1
        model.introduceDesktop(for: id)
        XCTAssertFalse(model.showsDesktopGuide)
        model.recordingSeconds = nil
        model.introduceDesktop(for: id)
        XCTAssertTrue(model.showsDesktopGuide)
        model.openDesktopByDefault(for: id)
        XCTAssertFalse(model.showsDesktopGuide)
        XCTAssertTrue(model.switchingDisplay)
        XCTAssertTrue(model.virtualRequested)
        XCTAssertNil(model.autoMirror[id])
        XCTAssertEqual(defaults.dictionary(forKey: AppModel.autoVirtualKey) as? [String: Bool], [id: true])
        model.pictureTurned(0x600002)
        model.autoVirtual[id] = false
        XCTAssertTrue(model.isVirtual)
        XCTAssertFalse(model.switchingDisplay)
        model.disconnect()
        model.connect(id)
        model.answerConnectQuestion(for: id, automatically: false)
        XCTAssertFalse(model.virtualRequested)
        try await until("ready again") { self.model.control == .ready }
        model.pictureTurned(3)
        model.introduceDesktop(for: id)
        XCTAssertFalse(model.showsDesktopGuide)
    }

    func testAutomaticStartSkipsMainAndManualMainSurvivesReconnect() async throws {
        defaults.set([id: true], forKey: AppModel.autoVirtualKey)
        try await mirror()
        XCTAssertTrue(model.virtualRequested)
        model.sendDisplayCommand(.screenStart(id: id))
        let sent = try await flush()
        XCTAssertTrue(sent.contains("screen.virtual"))
        XCTAssertFalse(sent.contains("screen.start"))
        model.pictureTurned(0x600001)
        model.introduceDesktop(for: id)
        XCTAssertFalse(model.showsDesktopGuide)
        model.disconnect()
        model.changeDisplay("main")
        try await until("main") { self.model.control == .ready }
        XCTAssertFalse(model.virtualRequested)
        model.pictureTurned(2)
        model.reconnect()
        try await until("reconnected") { self.model.control == .ready }
        XCTAssertFalse(model.virtualRequested)
        model.disconnect()
        model.connect(id)
        XCTAssertTrue(model.virtualRequested)
    }

    func testDismissalAndOneTimeUseDoNotEnableTheDefault() async throws {
        try await mirror()
        model.pictureTurned(1)
        model.introduceDesktop(for: id)
        model.showsDesktopGuide = false
        model.introduceDesktop(for: id)
        XCTAssertFalse(model.showsDesktopGuide)
        model.changeDisplay("virtual")
        model.pictureTurned(0x600002)
        XCTAssertEqual(defaults.dictionary(forKey: AppModel.autoVirtualKey) as? [String: Bool], [id: false])
        XCTAssertEqual(model.autoMirror[id], true)
    }

    func testFirstConnectionDirectlyToVirtualDoesNotOpenItTwice() async throws {
        try await mirror(auto: false)
        model.changeDisplay("virtual")
        XCTAssertNotNil(model.connectQuestion)
        model.answerConnectQuestion(for: id, automatically: false)
        try await until("virtual") { self.model.control == .ready }
        model.pictureTurned(0x600001)
        model.introduceDesktop(for: id)
        XCTAssertTrue(model.showsDesktopGuide)
        model.openDesktopByDefault(for: id)
        XCTAssertEqual(model.autoVirtual[id], true)
        XCTAssertFalse(model.switchingDisplay)
        XCTAssertFalse(model.virtualConsent)
    }

    func testWaitingForThePhoneIsNoSuccessAndEndsWithThatScreen() async throws {
        try await mirror()
        for (turn, isShown) in [(0xd00001, true), (0x600002, false)] {
            model.toast = nil
            model.pictureTurned(turn)
            model.changeDisplay("back")
            _ = try await flush()
            try await Task.sleep(for: .milliseconds(100))
            XCTAssertEqual(model.toast, isShown ? Toast(message: L("desktop.waiting"), isWaiting: true) : nil)
        }
    }

    func testSwitchingPhoneUsesItsOwnPreferenceAndNeverFallsBack() async throws {
        try await mirror()
        var second = model.devices[0]
        second.id = "DROID-0002"
        model.devicesChanged(model.devices + [second])
        model.autoVirtual[second.id] = true
        model.connect(second.id)
        XCTAssertFalse(model.virtualRequested)
        model.answerConnectQuestion(for: second.id, automatically: true)
        try await until("other phone") { self.model.control == .ready }
        XCTAssertTrue(model.virtualRequested)
        model.disconnect()
        model.virtualScreenAvailable = false
        model.connect(second.id)
        try await until("stopped") { !self.model.isStoppingCapture }
        XCTAssertFalse(model.wantsMirror)
        XCTAssertFalse(model.isCapturing)
        XCTAssertNil(model.autoVirtual[id])
        model.connect(id)
        XCTAssertFalse(model.virtualRequested)
        XCTAssertTrue(model.wantsMirror)
    }
}
