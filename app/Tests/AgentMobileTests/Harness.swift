import AppKit
import CoreMedia
import SwiftUI
import XCTest
import os
@testable import AgentMobile
@testable import MirrorKit

/// Frames on demand, with the order of start and stop recorded.
class FakeSource: FrameSource, @unchecked Sendable {
    var onFrame: (@Sendable (CVPixelBuffer, CMTime) -> Void)?
    var onState: (@Sendable (CaptureState) -> Void)?
    var calls: [String] = []
    var autoFrame: (Int, Int)? = (1170, 2532)
    var onCall: ((String) -> Void)?
    var holdStop: (() -> Void)?
    var delaysStop = false

    var names: [String?] = []

    func start(deviceID: String, name: String?) {
        calls.append("start \(deviceID)"); names.append(name); onCall?("capture.start")
        onState?(.waitingForDevice); onState?(.starting)
        if let (w, h) = autoFrame { frame(w, h) }
    }
    func stop(completion: (@Sendable () -> Void)?) {
        calls.append("stop"); onCall?("capture.stop"); onState?(.idle)
        if delaysStop { holdStop = { completion?() } } else { completion?() }
    }
    func noise(_ w: Int, _ h: Int) {
        frame(w, h) { buffer in
            CVPixelBufferLockBaseAddress(buffer, []); defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
            arc4random_buf(CVPixelBufferGetBaseAddressOfPlane(buffer, 0), CVPixelBufferGetBytesPerRowOfPlane(buffer, 0) * h)
        }
    }
    func frame(_ w: Int, _ h: Int, draw: (CVPixelBuffer) -> Void = { _ in }) {
        var buffer: CVPixelBuffer?
        CVPixelBufferCreate(nil, w, h, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
                            [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary, &buffer)
        draw(buffer!)
        onFrame?(buffer!, CMTime(seconds: CACurrentMediaTime(), preferredTimescale: 1_000_000))
        onState?(.live(width: w, height: h))
    }
}

/// An Android phone that shows what the test says.
final class FakeAndroid: FakeSource, AndroidSource, @unchecked Sendable {
    var send: (@Sendable (HelperCommand) -> Void)?
    var onTurn: (@Sendable (Int) -> Void)?
    var states: [AndroidScreenState] = []

    func handle(_ state: AndroidScreenState) { states.append(state) }
    func helperStarted() { calls.append("helper") }
    func frame(_ w: Int, _ h: Int, turn: Int) { frame(w, h); onTurn?(turn) }
}

/// The clock of the agent rules. The test moves it, and the queue of the socket reads it as well.
final class TestClock: Sendable {
    private let ahead = OSAllocatedUnfairLock<TimeInterval>(initialState: 0)
    var now: TimeInterval { uptime() + ahead.withLock { $0 } }
    func pass(_ seconds: TimeInterval) { ahead.withLock { $0 += seconds } }
}

@MainActor
class AppTestCase: XCTestCase {
    static let folder = URL(fileURLWithPath: #filePath).deletingLastPathComponent()
    var log: URL!
    let files = FileManager.default.temporaryDirectory.appendingPathComponent("agentmobile-\(UUID().uuidString)")
    /// Of what agents want to install.
    lazy var copies = files.appendingPathExtension("copies")
    var source = FakeSource()
    var android = FakeAndroid()
    var model: AppModel!
    var defaults: UserDefaults!
    /// Of this process alone, so that test classes can run side by side.
    private static let domain = "agentmobile.tests.\(ProcessInfo.processInfo.processIdentifier)"
    let clipboard = NSPasteboard(name: .init(domain))
    /// Short, because the path of a Unix socket holds 103 bytes.
    let door = FileManager.default.temporaryDirectory.appendingPathComponent("am-\(UUID().uuidString.prefix(8))").path
    let clock = TestClock()
    private var env: Set<String> = []

    override func setUp() async throws {
        continueAfterFailure = true
        _ = NSApplication.shared
        Strings.language = ProcessInfo.processInfo.environment["TEST_LANG"] ?? "en"
        log = FileManager.default.temporaryDirectory.appendingPathComponent("fake-\(UUID().uuidString).log")
        set("FAKE_LOG", log.path)
        set("AGENT_MOBILE_HELPER", Self.folder.appendingPathComponent("Fixtures/mirror-helper").path)
        set("FAKE_READY_AFTER", "0.05")
        // Never the socket of the app that the person has open.
        set("AGENT_MOBILE_MCP_SOCKET", door)
        source = FakeSource()
        android = FakeAndroid()
        android.autoFrame = (720, 1600)
        defaults = UserDefaults(suiteName: Self.domain)
        defaults.removePersistentDomain(forName: Self.domain)
    }

    override func tearDown() async throws {
        if let model { await withCheckedContinuation { done in model.isShuttingDown ? done.resume() : model.shutDown { done.resume() } } }
        model = nil
        defaults.removePersistentDomain(forName: Self.domain)
        env.forEach { unsetenv($0) }
        try? FileManager.default.removeItem(at: log)
        try? FileManager.default.removeItem(at: files)
        try? FileManager.default.removeItem(at: copies)
    }

    func set(_ key: String, _ value: String) { setenv(key, value, 1); env.insert(key) }

    /// Every phone the fake helpers know may start by itself, unless the test is about the Connect button.
    static let phones = ["DEMO-0001", "DEMO-0002", "emu-1", "DROID-0001", "demo-iphone"]

    func launch(_ arguments: String..., live: Bool = true, auto: Bool = true) async throws {
        if auto { defaults.set(Dictionary(uniqueKeysWithValues: Self.phones.map { ($0, true) }), forKey: AppModel.autoMirrorKey) }
        model = AppModel(options: LaunchOptions(arguments: ["app"] + arguments), source: source, defaults: defaults, clipboard: clipboard, output: OutputFolder(folder: files), android: android)
        model.macOSRunsSkydive = { true }
        model.appIsInFront = { true }
        model.outsideClock = { [clock] in clock.now }
        // The real one keeps the Mac busy for up to a minute when it is used for the first time.
        model.words = ScreenText(limit: 5) { _, _ in [] }
        model.callPerson = { _, _ in XCTFail("a real notification") }
        model.pickFolder = { XCTFail("a real panel"); return nil }
        model.copies = PrivateCopies(folder: copies)
        source.onCall = { [log] call in
            // The picture may stop just after its test ended and took the log away.
            guard let h = try? FileHandle(forWritingTo: log!) else { return }
            h.seekToEndOfFile(); h.write(Data("{\"t\":\"\(call)\"}\n".utf8)); try! h.close()
        }
        android.onCall = source.onCall
        FileManager.default.createFile(atPath: log.path, contents: nil)
        model.startHelper()
        if live { try await until("ready") { self.model.control == .ready } }
    }

    func until(_ what: String, _ seconds: Double = 8, _ condition: @escaping @MainActor () -> Bool) async throws {
        let end = Date().addingTimeInterval(seconds)
        while !condition() {
            if Date() > end { XCTFail("timeout: \(what); capture=\(String(describing: model?.capture)) control=\(String(describing: model?.control)) bar=\(String(describing: model?.bar.state)) log=\(commands())"); throw CancellationError() }
            try await Task.sleep(for: .milliseconds(10))
        }
    }

    /// Lines the helper received, e.g. "touch.down", "key.4.true". Without the readings of the allowance, which `limitReads` counts.
    func commands() -> [String] { received().filter { $0 != "skydive.limits" } }
    func limitReads() -> Int { received().count { $0 == "skydive.limits" } }
    private func received() -> [String] {
        let text = (try? String(contentsOf: log, encoding: .utf8)) ?? ""
        return text.split(separator: "\n").compactMap { line in
            guard let o = try? JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any], let t = o["t"] as? String else { return nil }
            switch t {
            case "touch": return "touch.\(o["phase"]!)"
            case "key": return "key.\(o["usage"]!).\((o["down"] as! Bool) ? "down" : "up")"
            case "button": return "button.\(o["name"]!)"
            case "text", "skydive.text": return "\(t).\(o["text"]!)"
            case "skydive.mic": return "mic.\((o["on"] as! Bool) ? "on" : "off")"
            case "skydive.start", "skydive.resize", "geometry": return "\(t).\(o["w"]!)x\(o["h"]!)"
            case "screen.geometry": return "\(t).\(o["w"]!)x\(o["h"]!)@\(o["turn"]!)"
            case "video": return "video.\(o["n"]!)"
            case "agent.start": return "\(t).\(o["grant"]!).\(o["level"]!)"
            case "agent.call": return "\(t).\(o["tool"]!).\(o["grant"]!)"
            case "proxy": return "proxy.\(o["value"]!)"
            default: return t
            }
        }
    }
    func touches() -> [[String: Any]] {
        ((try? String(contentsOf: log, encoding: .utf8)) ?? "").split(separator: "\n")
            .compactMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] }.filter { $0["t"] as? String == "touch" }
    }
    /// Waits until everything sent so far has been read by the helper.
    func flush() async throws -> [String] {
        let mark = "mark-\(UUID().uuidString)"
        model.send(.text(mark))
        try await until("flush") { self.commands().contains("text.\(mark)") }
        return commands().filter { !$0.hasPrefix("text.mark-") }
    }
    /// The middle of the picture, through the window. This process is never the active app, so it is always a "first" click.
    func clickPicture(in window: NSWindow) throws {
        let screen = try XCTUnwrap(model.screen)
        let middle = screen.convert(NSPoint(x: screen.bounds.midX, y: screen.bounds.midY), to: nil)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            window.sendEvent(NSEvent.mouseEvent(with: type, location: middle, modifierFlags: [], timestamp: uptime(), windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!)
        }
    }
    func openWindow(_ size: CGSize = Metrics.window) -> NSWindow {
        let window = KeyWindow(contentRect: CGRect(origin: .zero, size: size), styleMask: [.titled, .closable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        // The animation of opening keeps a dispatch thread for good. After 64 windows Vision gets none and hangs.
        window.animationBehavior = .none
        window.appearance = NSAppearance(named: .darkAqua)
        window.contentView = NSHostingView(rootView: RootView().environment(model).background(WindowSetup(model: model)))
        window.setContentSize(size)
        window.setFrameOrigin(NSPoint(x: -6000, y: 0))
        window.orderBack(nil)
        window.contentView?.layoutSubtreeIfNeeded()
        return window
    }
}

/// Behaves like the key window although the test process is never active.
final class KeyWindow: NSWindow {
    override var isKeyWindow: Bool { true }
    override var canBecomeKey: Bool { true }
    var drags = 0
    override func performDrag(with event: NSEvent) { drags += 1 }
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
}
