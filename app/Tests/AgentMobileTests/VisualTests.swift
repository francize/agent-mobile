import SwiftUI
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// Draws states that a plain demo start does not reach. Set SHOTS to a folder to keep the pictures.
final class VisualTests: AppTestCase {
    private let shots = ProcessInfo.processInfo.environment["SHOTS"].map(URL.init(fileURLWithPath:))
    private func save(_ view: NSView, _ name: String) throws {
        let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds)!
        view.cacheDisplay(in: view.bounds, to: rep)
        let png = try XCTUnwrap(rep.representation(using: .png, properties: [:]))
        try shots.map { try png.write(to: $0.appendingPathComponent(name + ".png")) }
    }
    private func still(_ window: NSWindow, _ name: String) async throws {
        try await until("screen") { (self.model.screen?.bounds.width ?? 0) > 100 }
        model.screen?.stillFrame = NSImage(data: try await model.pipeline.snapshotPNG())
        try await Task.sleep(for: .milliseconds(700))
        try save(window.contentView!.superview!, name)
        window.close()
    }
    private func card(_ view: some View, _ name: String) throws {
        let host = NSHostingView(rootView: view.environment(model).background(Color(white: 0.17)).environment(\.colorScheme, .dark))
        host.appearance = NSAppearance(named: .darkAqua)
        host.frame.size = host.fittingSize; host.layoutSubtreeIfNeeded()
        try save(host, name)
    }
    func testStates() async throws {
        set("FAKE_MORE", "1")
        try await launch("--demo-ai")
        model.agent(.submit("Open Settings and turn on Dark Mode"))
        model.activity.add(.prompt("Open Settings and turn on Dark Mode"))
        model.activity.update(.home, .done); model.activity.update(.tap, .started); model.activity.update(.type, .skipped)
        model.activity.add(.safety)
        model.inspectorTab = .activity
        model.toggleRecording()
        model.show(Toast(message: L("toast.screenshot"), file: URL(fileURLWithPath: "/tmp/x.png")))
        try await still(openWindow(), "activity-recording-toast")
        await model.finishRecording()
        model.focusPhone()
        source.frame(2532, 1170)
        try await until("rotated") { self.model.frameSize == CGSize(width: 2532, height: 1170) }
        try await still(openWindow(), "landscape")
    }
    func testConnecting() async throws {
        set("FAKE_ANDROID", "both"); set("FAKE_LIMITS", "18000:36,604800:95")
        try await launch("--demo", live: false, auto: false)
        let window = openWindow()
        try await until("listed") { self.model.devices.count == 2 && self.model.tightestLimit != nil }
        try await Task.sleep(for: .milliseconds(700))
        try save(window.contentView!.superview!, "plugged-in")
        model.connect("DEMO-0001")
        try await until("question") { window.attachedSheet != nil }
        try await Task.sleep(for: .milliseconds(500))
        try save(window.attachedSheet!.contentView!, "connect-question")
        model.answerConnectQuestion(for: "DEMO-0001", automatically: true)
        try await until("ready") { self.model.control == .ready }
        model.select("DROID-0001")
        try await until("answered") { window.attachedSheet == nil }
        model.screen?.stillFrame = NSImage(data: try await model.pipeline.snapshotPNG())
        try await Task.sleep(for: .milliseconds(700))
        try save(window.contentView!.superview!, "other-phone")
        model.select("DEMO-0001")
        model.masksDetails = true
        try await still(window, "masked")
    }
    /// The panel and the chip in every state that has its own look.
    func testLimits() async throws {
        try await launch("--demo", live: false)
        try await until("limits") { self.model.limits != nil }
        let email = "a.rather.long.address.for.this.panel@example.com"
        func shoot(_ name: String, _ used: [(Int, Double)]?, age: TimeInterval = 0, failed: Bool = false) throws {
            model.account = Account(isSignedIn: true, email: email, plan: "plus")
            model.limitsClock = Date()
            model.limits = used.map { all in
                PlanLimits(windows: all.map { LimitWindow(seconds: $0.0, used: $0.1, resetsAt: Date(timeIntervalSinceNow: Double($0.0) / 2)) },
                           readAt: Date(timeIntervalSinceNow: -age))
            }
            model.limitsFailed = failed
            try card(VStack(alignment: .trailing, spacing: 8) { LimitChip(); LimitPanel() }.padding(8), "limits-\(name)")
        }
        try shoot("two", [(18_000, 0), (604_800, 80)])
        try shoot("one-low", [(604_800, 93)])
        try shoot("stale", [(18_000, 36), (604_800, 80)], age: 840, failed: true)
        try shoot("loading", nil)
        try shoot("failed", nil, failed: true)
        try shoot("none", [])
        model.masksDetails = true
        try shoot("masked", [(18_000, 36), (604_800, 95)])
    }
    func testAdb() async throws {
        set("FAKE_ANDROID", "none"); set("FAKE_LIMITS", "18000:36,604800:95")
        try await launch("app", live: false, auto: false)
        model.adbIsRunning = { false }; model.findAdb = { nil }
        let window = openWindow()
        try await until("account") { self.model.account != nil }
        model.androidsOnUSB(["DROID-0001"])
        for state in [AppModel.AdbState.stopped, .starting, .notInstalled, .failed] {
            model.adb = state
            try await Task.sleep(for: .milliseconds(300))
            try save(window.contentView!.superview!, "adb-\(state)")
        }
        model.adb = .stopped
        model.adbClicked()
        try await until("help") { window.attachedSheet != nil }
        try await Task.sleep(for: .milliseconds(500))
        try save(window.attachedSheet!.contentView!, "adb-help")
        model.showsAdbHelp = false
        try await until("closed") { window.attachedSheet == nil }
        window.close()
    }
    func testImage() async throws {
        set("FAKE_CONTROL", "ddi_missing")
        try await launch("app", live: false)
        let window = openWindow()
        try await until("banner") { self.model.bannerReason != nil }
        for (name, setup) in [("missing", nil), ("downloading", .downloading(8_200_000)), ("installing", .installing),
                              ("failed", .failed(.install(.other)))] as [(String, ImageSetup?)] {
            model.imageSetup = setup
            try await Task.sleep(for: .milliseconds(300))
            try save(window.contentView!.superview!, "image-\(name)")
        }
        model.imageSetup = nil
        for reason in [ControlUnavailable.ddiOutdated, .developerModeOff] {
            model.adoptControl(.unavailable(reason, detail: nil))
            try await Task.sleep(for: .milliseconds(300))
            try save(window.contentView!.superview!, "image-\(reason)")
        }
        model.asksForDownload = true
        try await until("question") { window.attachedSheet != nil }
        try await Task.sleep(for: .milliseconds(500))
        try save(window.attachedSheet!.contentView!, "image-ask")
        model.asksForDownload = false
        try await until("closed") { window.attachedSheet == nil }
        window.close()
    }
    func testFocusAndNoBezel() async throws {
        try await launch("--demo")
        let window = openWindow()
        try await until("screen") { self.model.screen?.window != nil }
        model.focusPhone()
        try await still(window, "phone-focused")
    }
    func testZoomedStaysOutOfTheHeader() async throws {
        try await launch("--demo")
        model.zoom = 1.25
        try await still(openWindow(), "zoomed")
    }
    func testNoBezel() async throws {
        try await launch("--demo")
        model.showsBezel = false; model.showsTouchHint = true
        try await still(openWindow(CGSize(width: 860, height: 640)), "no-bezel")
    }
    func testGates() async throws {
        try await launch("--demo")
        for language in [ProcessInfo.processInfo.environment["TEST_LANG"] ?? "en"] {
            try card(MacOSGateView(), "gate-macos-\(language)")
            try card(TouchGateView(), "gate-touch-\(language)")
            try card(ConsentSheet(), "gate-consent-\(language)")
            model.signIn = .waiting(URL(string: "https://example.com")!)
            try card(SignInSheet(), "gate-signin-\(language)")
        }
    }
}
