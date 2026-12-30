import CoreMedia
import SwiftUI
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// Draws states that a plain demo start does not reach. Set SHOTS to a folder to keep the pictures.
final class VisualTests: AppTestCase {
    private let shots = ProcessInfo.processInfo.environment["SHOTS"].map(URL.init(fileURLWithPath:))
    /// The material behind an alert is not part of its view: `backdrop` stands in for it.
    private func save(_ view: NSView, _ name: String, over backdrop: NSColor? = nil) throws {
        let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds)!
        view.cacheDisplay(in: view.bounds, to: rep)
        if let backdrop {
            NSGraphicsContext.saveGraphicsState()
            defer { NSGraphicsContext.restoreGraphicsState() }
            NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
            NSGraphicsContext.current?.compositingOperation = .destinationOver
            backdrop.setFill()
            CGRect(origin: .zero, size: rep.size).fill(using: .destinationOver)
        }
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
    /// The way in for agents: the panel in each state, and the row in the smallest window.
    func testMcp() async throws {
        try await launch("--demo")
        let place = "/Users/tester/Applications (work)/AgentMobile.app/Contents/Helpers/agent-mobile"
        for (name, tool) in [("ready", McpTool.ready(place)), ("move", .mustMove), ("missing", .missing)] {
            model.findMcpTool = { tool }
            try card(McpPanel(), "mcp-\(name)")
        }
        model.findMcpTool = { .ready("/Applications/AgentMobile.app/Contents/Helpers/agent-mobile") }
        model.outsideAgentName = "claude-code"
        model.copyMcp(.codex, tool: place)
        try card(McpPanel(), "mcp-connected")
        for (name, size) in [("wide", Metrics.window), ("smallest", Metrics.windowMin),
                             ("inspector", CGSize(width: Metrics.inspectorMinWindow, height: 700))] {
            try await still(openWindow(size), "mcp-row-\(name)")
        }
    }
    func testDesktopPreference() async throws {
        set("FAKE_ANDROID", "alone")
        try await launch()
        model.pictureTurned(1)
        model.introduceDesktop(for: "DROID-0001")
        try card(DesktopGuide(), "desktop-guide")
        try card(DesktopExplanation(text: L("desktop.screenHelp")), "desktop-screen-help")
        try card(DesktopExplanation(text: L("desktop.inputHelp")), "desktop-input-help")
        model.openDesktopByDefault(for: "DROID-0001")
        model.pictureTurned(0x600002)
        try card(InfoTab().frame(width: Metrics.inspector, height: 460), "desktop-options")
    }
    func testMcpWithAndroid() async throws {
        set("FAKE_ANDROID", "alone")
        try await launch("app")
        for (name, size) in [("smallest", Metrics.windowMin), ("inspector", CGSize(width: Metrics.inspectorMinWindow, height: 700))] {
            try await still(openWindow(size), "mcp-android-\(name)")
        }
        model.control = .connecting
        try await still(openWindow(Metrics.windowMin), "mcp-android-connecting")
    }
    /// Everything the person sees of an outside agent. The phone stays where it is.
    func testOutsideAgent() async throws {
        try await launch("--demo")
        let window = openWindow()
        defer { window.close() }
        try await until("screen") { (self.model.screen?.bounds.width ?? 0) > 100 }
        model.screen?.stillFrame = NSImage(data: try await model.pipeline.snapshotPNG())
        let place = model.screen!.convert(model.screen!.bounds, to: nil)
        var id: UInt64 = 500
        func call(_ tool: String, _ args: JSON = [:]) {
            id += 1
            let client = OutsideAgent.Client(id: 1, name: "claude-code", launcher: "Terminal")
            model.tellOutside(.call(OutsideAgent.Call(id: id, client: client, tool: tool, args: args), at: model.outsideClock()))
        }
        func shoot(_ name: String) async throws {
            try await Task.sleep(for: .milliseconds(400))
            XCTAssertEqual(model.screen!.convert(model.screen!.bounds, to: nil), place, "\(name) moved the phone")
            try save(window.contentView!.superview!, "agent-\(name)")
        }
        model.wasStopped(1)
        call("wait_for")
        model.tellOutside(.checked(nil))
        try await shoot("consent")
        model.tellOutside(.allow(.act))
        try await shoot("looking")
        model.tellOutside(.finished(id, grant: 1, AgentAnswer(.done([:], text: ""))))
        model.activity.begin(OutsideStep(tool: "open_url", args: ["url": "https://example.com/a"]))
        try await shoot("idle")
        call("type_text")
        try await shoot("acting")
        model.tellOutside(.humanInput)
        try await shoot("paused")
        model.tellOutside(.goOn)
        call("ask_human", ["reason": "Enter the passcode of the phone, then open Settings again."])
        try await shoot("help")
        model.tellOutside(.humanInput)
        try await shoot("help-folded")
        model.tellOutside(.handoffDone)
        clock.pass(200)
        model.tellOutside(.tick)
        try await shoot("standby")
        model.tellOutside(.humanInput)
        call("observe")
        try await shoot("wants-to-go-on")
        window.setContentSize(CGSize(width: Metrics.windowMin.width, height: Metrics.windowMin.height))
        try await Task.sleep(for: .milliseconds(400))
        try save(window.contentView!.superview!, "agent-narrow")
        model.tellOutside(.goOn)
        call("ask_human", ["reason": "Enter the passcode of the phone, then open Settings again."])
        model.tellOutside(.humanInput)
        try await Task.sleep(for: .milliseconds(400))
        try save(window.contentView!.superview!, "agent-help-folded-narrow")
    }
    /// What an agent wants to do with the apps of the phone, and what the person sees while it happens.
    func testAsks() async throws {
        let work = files.appendingPathComponent("work"), go = files.appendingPathComponent("go")
        try FileManager.default.createDirectory(at: work, withIntermediateDirectories: true)
        set("FAKE_GO", go.path); set("FAKE_ANDROID", "alone")
        try await launch("app")
        let window = openWindow()
        defer { window.close() }
        try await until("screen") { (self.model.screen?.bounds.width ?? 0) > 100 }
        model.screen?.stillFrame = NSImage(data: try await model.pipeline.snapshotPNG())
        let place = model.screen!.convert(model.screen!.bounds, to: nil)
        var id: UInt64 = 500
        func call(_ tool: String, _ args: JSON = [:]) {
            id += 1
            let client = OutsideAgent.Client(id: 1, name: "claude-code", launcher: "Terminal")
            model.tellOutside(.call(OutsideAgent.Call(id: id, client: client, tool: tool, args: args), at: model.outsideClock()))
        }
        func install(_ file: String) async throws {
            try "wait".write(to: work.appendingPathComponent(file), atomically: true, encoding: .utf8)
            call("install_app", ["path": .string(work.appendingPathComponent(file).path)])
            try await until("card") { self.model.outside.asksYesOrNo }
        }
        func shoot(_ name: String) async throws {
            try await Task.sleep(for: .milliseconds(400))
            XCTAssertEqual(model.screen!.convert(model.screen!.bounds, to: nil), place, "\(name) moved the phone")
            try save(window.contentView!.superview!, "ask-\(name)")
        }
        call("observe")
        model.tellOutside(.checked(nil))
        try await until("looked") { self.model.outside.running?.id == id }
        model.tellOutside(.finished(id, grant: 1, AgentAnswer(.done([:], text: ""))))
        try await install("Basil-1.2-release.apk")
        try await shoot("install")
        model.tellOutside(.agree)
        try await shoot("installing")
        model.tellOutside(.humanInput)
        try await shoot("installing-taken-over")
        try Data().write(to: go)
        try await until("over") { self.model.outside.ask == nil }
        model.tellOutside(.goOn)
        try await install("a-very-long-name-of-a-build-with-everything-in-it-feature-branch-20261224-universal-debug.apk")
        try await shoot("install-long")
        let long = "com.bigbank.mobile." + (1...12).map { "component\($0)." }.joined() + "evil.example"
        model.outside.ask?.phase = .asking(AppOnPhone(name: "Big Bank", id: long, version: "2026.12.24-feature-branch.1234", replaces: true))
        try await shoot("install-long-id")
        model.tellOutside(.refuse)
        call("uninstall_app", ["name": "Basil"])
        try await until("card") { self.model.outside.asksYesOrNo }
        try await shoot("remove")
        model.tellOutside(.phone(id: "DROID-0001", problem: "away"))
        try await shoot("remove-while-the-phone-is-away")
        window.setContentSize(Metrics.windowMin)
        try await Task.sleep(for: .milliseconds(400))
        try save(window.contentView!.superview!, "ask-narrow")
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
    // MARK: The pictures of docs/iphone-setup.md, in the order of its steps

    private static let guide = CGSize(width: 820, height: 620)
    private static let alert = NSColor(white: 0.16, alpha: 1)

    /// Up to the first picture of the phone.
    func testIPhoneSetupConnecting() async throws {
        set("FAKE_IOS", "18.5"); set("FAKE_TRUST", "untrusted")
        source.autoFrame = nil
        try await launch("app", live: false, auto: false)
        let window = openWindow(Self.guide)
        try await until("listed") { self.model.selectedDevice != nil }
        func shoot(_ name: String, _ card: SetupCard) async throws {
            try await Task.sleep(for: .milliseconds(400))
            XCTAssertEqual(model.setupCard, card)
            try save(window.contentView!.superview!, "setup-\(name)")
        }
        try await shoot("1-trust", .trust(.untrusted, isWaiting: false))
        model.pair()
        try await until("asked") { self.model.selectedDevice?.trust == .pending }
        try await shoot("2-trust-waiting", .trust(.pending, isWaiting: true))
        model.devices[0].trust = .trusted
        model.wantsMirror = true
        model.capture = .waitingForDevice
        model.askingForCamera = true
        try await shoot("3-camera", .askingForCamera)
        model.askingForCamera = false
        model.capture = .failed(.cameraDenied)
        try await shoot("3-camera-denied", .cameraDenied)
        window.close()
    }
    /// From the first picture to working touch.
    func testIPhoneSetupTouch() async throws {
        set("FAKE_IOS", "18.5"); set("FAKE_CONTROL", "developer_mode_off")
        try await launch("app", live: false)
        let window = openWindow(Self.guide)
        try await until("banner") { self.model.bannerReason == .developerModeOff }
        source.onFrame?(Self.demoPicture(), CMTime(seconds: 1, preferredTimescale: 600))
        model.screen?.stillFrame = NSImage(data: try await model.pipeline.snapshotPNG())
        func shoot(_ name: String) async throws {
            try await Task.sleep(for: .milliseconds(400))
            try save(window.contentView!.superview!, "setup-\(name)")
        }
        try await shoot("4-developer-mode")
        model.adoptControl(.unavailable(.ddiMissing, detail: nil))
        try await shoot("5-image")
        model.asksForDownload = true
        try await until("question") { window.attachedSheet != nil }
        try await Task.sleep(for: .milliseconds(500))
        try save(window.attachedSheet!.contentView!, "setup-5-image-ask", over: Self.alert)
        model.asksForDownload = false
        try await until("closed") { window.attachedSheet == nil }
        for (name, setup) in [("downloading", .downloading(8_200_000)), ("installing", .installing)] as [(String, ImageSetup)] {
            model.imageSetup = setup
            try await shoot("5-image-\(name)")
        }
        model.imageSetup = nil
        model.adoptControl(.ready)
        try await shoot("6-ready")
        XCTAssertNil(model.bannerReason)
        window.close()
    }
    private static func demoPicture() -> CVPixelBuffer {
        var buffer: CVPixelBuffer?
        CVPixelBufferCreate(nil, SyntheticPhone.pixelWidth, SyntheticPhone.pixelHeight, kCVPixelFormatType_32BGRA,
                            [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary, &buffer)
        SyntheticPhone().draw(into: buffer!, offset: 0, highlight: nil, date: Date(timeIntervalSince1970: 0))
        return buffer!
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
