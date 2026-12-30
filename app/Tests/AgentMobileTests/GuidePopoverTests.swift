import SwiftUI
import XCTest
@testable import AgentMobile

/// Exercise the nested popovers in the app, without moving the system pointer.
final class GuidePopoverTests: OutsideCase {
    private func showing(_ key: String) -> NSWindow? {
        NSApp.windows.first { window in
            window.isVisible && elements(in: window).contains {
                (property($0, "Label") as? String ?? property($0, "Value") as? String) == L(key)
            }
        }
    }

    private func choose(_ key: String, afterReadingInput: Bool = false) async throws {
        set("FAKE_ANDROID", "alone")
        try await launch()
        let window = openReadableWindow()
        defer { window.close() }
        window.contentView = NSHostingView(rootView: StageHeader().environment(model).environment(\.controlActiveState, .key))
        model.pictureTurned(1)
        try await until("automatic explanation") { self.showing("desktop.screenHelp") != nil }
        let guide = try XCTUnwrap(showing("desktop.inputTitle"))
        if afterReadingInput {
            click(try await button("desktop.inputTitle", in: guide), in: guide)
            try await until("input explanation") {
                self.showing("desktop.inputHelp") != nil && self.showing("desktop.screenHelp") == nil
            }
        }
        XCTAssertFalse(model.virtualRequested)
        click(try await button(key, in: guide), in: guide)
        try await until("guide closed") { !self.model.showsDesktopGuide }
        XCTAssertEqual(model.virtualRequested, key != "desktop.later")
        XCTAssertEqual(model.autoVirtual["DROID-0001"], key == "desktop.always")
    }

    func testDeclineWithExplanationOpen() async throws { try await choose("desktop.later") }
    func testOpenOnceWithExplanationOpen() async throws { try await choose("desktop.once") }
    func testSetDefaultAfterChangingExplanation() async throws {
        try await choose("desktop.always", afterReadingInput: true)
    }
}
