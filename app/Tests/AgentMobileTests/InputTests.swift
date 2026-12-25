import AppKit
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// Real NSEvents through the real window.
final class InputTests: AppTestCase {
    private var window: NSWindow!

    /// The test process is never the active app, so every click would be a "first" click. The app drops those.
    private static let firstMouse = class_getInstanceMethod(PhoneScreenNSView.self, #selector(NSView.acceptsFirstMouse(for:)))!
    private static let original = method_getImplementation(firstMouse)

    override class func setUp() {
        _ = original
        method_setImplementation(firstMouse, imp_implementationWithBlock({ _, _ in true } as @convention(block) (AnyObject, NSEvent?) -> Bool))
    }
    /// Other classes test what the view itself says.
    override class func tearDown() { method_setImplementation(firstMouse, original) }

    private func start(_ arguments: String...) async throws {
        try await launch(arguments.first ?? "--demo")
        window = openWindow()
        try await until("screen view") { (self.model.screen?.bounds.width ?? 0) > 100 }
        try await Task.sleep(for: .milliseconds(100))
    }
    override func tearDown() async throws {
        window?.close(); window = nil
        try await super.tearDown()
    }
    /// 0...1 of the picture to window coordinates.
    private func place(_ x: Double, _ y: Double) -> NSPoint {
        let view = model.screen!, r = view.bounds.insetBy(dx: 6, dy: 6)
        return view.convert(NSPoint(x: r.minX + x * r.width, y: r.minY + y * r.height), to: nil)
    }
    private func mouse(_ type: NSEvent.EventType, _ p: NSPoint) {
        window.sendEvent(NSEvent.mouseEvent(with: type, location: p, modifierFlags: [], timestamp: uptime(), windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!)
    }
    private func key(_ type: NSEvent.EventType, _ code: UInt16, _ chars: String = "", _ flags: NSEvent.ModifierFlags = [], repeats: Bool = false) -> NSEvent {
        NSEvent.keyEvent(with: type, location: .zero, modifierFlags: flags, timestamp: uptime(), windowNumber: window.windowNumber, context: nil, characters: chars, charactersIgnoringModifiers: chars, isARepeat: repeats, keyCode: code)!
    }
    func testPressDragReleaseAreOneToOneAndClamped() async throws {
        try await start()
        mouse(.leftMouseDown, place(0.5, 0.5))
        XCTAssertEqual(model.focus, .phone)
        for i in 1...10 { mouse(.leftMouseDragged, place(0.5, 0.5 - Double(i) * 0.02)) }
        mouse(.leftMouseDragged, place(0.5, -0.4))
        mouse(.leftMouseUp, NSPoint(x: -500, y: 5000))
        let c = try await flush()
        guard touches().count == 13 else { return XCTFail("\(c)") }
        XCTAssertEqual(c.suffix(13).first, "touch.down")
        XCTAssertEqual(c.filter { $0 == "touch.move" }.count, 11)
        XCTAssertEqual(c.last, "touch.up")
        let t = touches()
        XCTAssertEqual(t[0]["x"] as! Double, 0.5, accuracy: 0.003)
        XCTAssertEqual(t[0]["y"] as! Double, 0.5, accuracy: 0.003)
        XCTAssertEqual(t[5]["y"] as! Double, 0.4, accuracy: 0.003)
        XCTAssertEqual(t[11]["y"] as! Double, 0)
        XCTAssertEqual(t[12]["x"] as! Double, 0); XCTAssertEqual(t[12]["y"] as! Double, 0)
    }
    /// The question of an agent lies over the picture. A click beside its buttons must not tap what is below.
    func testTheCardOfAnAgentTakesTheClicksAndThePausedPillLetsThemThrough() async throws {
        try await start()
        let client = OutsideAgent.Client(id: 1, name: "claude-code", launcher: "Terminal")
        model.wasStopped(1)
        model.tellOutside(.call(OutsideAgent.Call(id: 500, client: client, tool: "observe"), at: uptime()))
        model.tellOutside(.checked(nil))
        try await Task.sleep(for: .milliseconds(400))
        for y in [0.03, 0.08, 0.13] { mouse(.leftMouseDown, place(0.5, y)); mouse(.leftMouseUp, place(0.5, y)) }
        var c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("touch") }, [])
        mouse(.leftMouseDown, place(0.5, 0.9)); mouse(.leftMouseUp, place(0.5, 0.9))
        XCTAssertEqual(model.outside.state, .asking, "the phone goes on working below the card")
        model.tellOutside(.allow(.act))
        mouse(.leftMouseDown, place(0.5, 0.9)); mouse(.leftMouseUp, place(0.5, 0.9))
        XCTAssertTrue(model.showsPausedPill)
        try await Task.sleep(for: .milliseconds(400))
        mouse(.leftMouseDown, place(0.5, 0.03)); mouse(.leftMouseUp, place(0.5, 0.03))
        c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("touch") }, ["touch.down", "touch.up", "touch.down", "touch.up", "touch.down", "touch.up"])
    }
    func testSlopCountsAndBezelDoesNot() async throws {
        try await start()
        let r = model.screen!.bounds.insetBy(dx: 6, dy: 6)
        mouse(.leftMouseDown, place(-5 / r.width, 0.5)); mouse(.leftMouseUp, place(0, 0.5))
        mouse(.leftMouseDown, place(-9 / r.width, 0.5)); mouse(.leftMouseUp, place(-9 / r.width, 0.5))
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("touch") }, ["touch.down", "touch.up"])
        XCTAssertEqual(touches().first?["x"] as? Double, 0)
    }
    func testWindowLosingKeyCancelsAndTheRestOfTheDragIsIgnored() async throws {
        try await start()
        mouse(.leftMouseDown, place(0.5, 0.5))
        window.sendEvent(key(.keyDown, 0, "a"))
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: window)
        mouse(.leftMouseDragged, place(0.5, 0.4)); mouse(.leftMouseUp, place(0.5, 0.4))
        window.sendEvent(key(.keyUp, 0, "a"))
        let c = try await flush()
        XCTAssertEqual(Array(c.suffix(4)), ["touch.down", "key.4.down", "touch.cancel", "key.4.up"])
    }
    func testClickBeforeTouchIsReadyShowsTheHint() async throws {
        set("FAKE_CONTROL", "connecting")
        model = nil
        try await launch("--demo", live: false)
        try await until("live") { self.model.isLive }
        window = openWindow()
        try await until("screen view") { (self.model.screen?.bounds.width ?? 0) > 100 }
        mouse(.leftMouseDown, place(0.5, 0.5)); mouse(.leftMouseUp, place(0.5, 0.5))
        XCTAssertTrue(model.showsTouchHint)
        try await until("hint gone", 2.5) { !self.model.showsTouchHint }
        XCTAssertTrue(commands().filter { $0.hasPrefix("touch") }.isEmpty)
    }
    /// Trackpad with a phase in pixels, a clicky wheel without one in lines.
    private func wheel(_ p: NSPoint, phase: Int64? = nil, _ dy: Double, _ flags: CGEventFlags = []) {
        let e = CGEvent(scrollWheelEvent2Source: nil, units: phase == nil ? .line : .pixel, wheelCount: 1, wheel1: phase == nil ? 1 : Int32(dy), wheel2: 0, wheel3: 0)!
        if let phase { e.setIntegerValueField(.scrollWheelEventScrollPhase, value: phase) } else { e.setDoubleValueField(.scrollWheelEventFixedPtDeltaAxis1, value: dy) }
        e.flags = flags
        e.location = CGPoint(x: p.x, y: NSScreen.screens[0].frame.height - p.y)
        window.sendEvent(NSEvent(cgEvent: e)!)
    }
    private func touchPhases() async throws -> [String] { try await flush().filter { $0.hasPrefix("touch") } }
    private func fieldHasTheKeyboard() async throws { try await until("field") { self.window.firstResponder is NSTextView } }

    func testKeysGoToThePhoneOnlyWhileItIsFocused() async throws {
        try await start()
        window.sendEvent(key(.keyDown, 0, "a"))
        mouse(.leftMouseDown, place(0.5, 0.5)); mouse(.leftMouseUp, place(0.5, 0.5))
        window.sendEvent(key(.keyDown, 0, "a")); window.sendEvent(key(.keyDown, 0, "a", repeats: true)); window.sendEvent(key(.keyUp, 0, "a"))
        window.sendEvent(key(.flagsChanged, 56, "", .shift)); window.sendEvent(key(.keyDown, 1, "S", .shift))
        window.sendEvent(key(.keyUp, 1, "S", .shift)); window.sendEvent(key(.flagsChanged, 56, "", []))
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("key") }, ["key.4.down", "key.4.up", "key.225.down", "key.22.down", "key.22.up", "key.225.up"])
    }
    func testCommandKeys() async throws {
        try await start()
        clipboard.clearContents(); clipboard.setString("clip 你好", forType: .string)
        XCTAssertFalse(model.screen!.performKeyEquivalent(with: key(.keyDown, 0, "a", .command)), "not focused")
        model.focusPhone()
        for (code, c) in [(0, "a"), (8, "c"), (7, "x"), (6, "z")] as [(UInt16, String)] {
            XCTAssertTrue(window.performKeyEquivalent(with: key(.keyDown, code, c, .command)), c)
        }
        XCTAssertTrue(window.performKeyEquivalent(with: key(.keyDown, 9, "v", .command)))
        for (code, c) in [(12, "q"), (13, "w"), (4, "h"), (46, "m"), (43, ","), (40, "k")] as [(UInt16, String)] {
            XCTAssertFalse(model.screen!.performKeyEquivalent(with: key(.keyDown, code, c, .command)), c)
        }
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("key") }, [4, 6, 27, 29].flatMap { ["key.227.down", "key.\($0).down", "key.\($0).up", "key.227.up"] })
        XCTAssertTrue(c.contains("text.clip 你好"))
    }
    /// The field asks for the keyboard a moment before it gets it. In between the person may have clicked on the phone.
    func testTheFieldDoesNotTakeTheKeyboardBackFromThePhone() async throws {
        try await start("--demo-ai")
        try await until("ready") { self.model.bar.state == .ready(nil) }
        try await fieldHasTheKeyboard()
        func field(in view: NSView) -> PromptTextField? { view as? PromptTextField ?? view.subviews.lazy.compactMap(field).first }
        let prompt = try XCTUnwrap(field(in: window.contentView!))
        window.makeFirstResponder(nil)
        prompt.takeFocus()
        model.focusPhone()
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertIdentical(window.firstResponder, model.screen)
        XCTAssertEqual(model.focus, .phone)
    }
    /// The helper refuses more than 8192 bytes. The user must learn why nothing arrives.
    func testATextTooLongToPasteIsRefusedWithAMessage() async throws {
        try await start("--demo-ai")
        try await until("ready") { self.model.bar.state == .ready(nil) }
        try await fieldHasTheKeyboard() // it takes it a moment after the bar is ready
        clipboard.clearContents(); clipboard.setString(String(repeating: "长", count: 2731), forType: .string) // 8193 bytes
        model.focusPhone()
        XCTAssertTrue(window.performKeyEquivalent(with: key(.keyDown, 9, "v", .command)))
        XCTAssertEqual(model.toast, Toast(message: L("toast.paste.tooLong"), isError: true))
        XCTAssertEqual(model.bar.state, .ready(nil), "nothing was done on the phone")
        var c = try await flush()
        XCTAssertFalse(c.contains { $0.hasPrefix("text") })
        let longest = String(repeating: "a", count: 8192)
        clipboard.clearContents(); clipboard.setString(longest, forType: .string)
        XCTAssertTrue(window.performKeyEquivalent(with: key(.keyDown, 9, "v", .command)))
        c = try await flush()
        XCTAssertTrue(c.contains("text.\(longest)"))
    }
    /// ⌘W, ⌘, and the like must not close a tab on the phone, whatever the menu does with them.
    func testMacShortcutsAreNeverTypedOnThePhone() async throws {
        try await start()
        model.focusPhone()
        for (code, c) in [(12, "q"), (13, "w"), (4, "h"), (46, "m"), (43, ","), (40, "k")] as [(UInt16, String)] {
            window.sendEvent(key(.keyDown, code, c, .command))
        }
        window.sendEvent(key(.keyDown, 3, "f", .command))
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("key") }, ["key.227.down", "key.9.down", "key.9.up", "key.227.up"], "only ⌘F")
    }
    /// macOS sends no key up while Command is held, and the phone repeats a held key by itself.
    func testAKeyHeldWhenCommandGoesDownIsReleased() async throws {
        try await start()
        model.focusPhone()
        window.sendEvent(key(.flagsChanged, 56, "", .shift))
        window.sendEvent(key(.keyDown, 14, "E", .shift))
        window.sendEvent(key(.flagsChanged, 55, "", [.command, .shift]))
        var c = try await flush().filter { $0.hasPrefix("key") }
        XCTAssertEqual(c, ["key.225.down", "key.8.down", "key.8.up"], "Shift is still held")
        window.sendEvent(key(.flagsChanged, 55, "", []))
        window.sendEvent(key(.keyUp, 14, "e"))
        window.sendEvent(key(.keyDown, 14, "e")); window.sendEvent(key(.keyUp, 14, "e"))
        c = try await flush().filter { $0.hasPrefix("key") }
        XCTAssertEqual(c.suffix(3), ["key.225.up", "key.8.down", "key.8.up"], "the next press works")
    }
    /// The bar has no text field yet, but what is typed now is meant for the AI, not for an open chat.
    func testNothingIsTypedOnThePhoneWhileTheBarConnects() async throws {
        set("FAKE_AGENT", "connecting")
        try await start("--demo-ai")
        XCTAssertEqual(model.bar.state, .connecting)
        mouse(.leftMouseDown, place(0.5, 0.5)); mouse(.leftMouseUp, place(0.5, 0.5))
        window.sendEvent(key(.keyDown, 0, "a"))
        model.openAgent()
        XCTAssertEqual(model.focus, .bar)
        window.sendEvent(key(.keyDown, 1, "s")); window.sendEvent(key(.keyDown, 36, "\r"))
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("key") }, ["key.4.down", "key.4.up"])
    }
    func testNothingIsTypedOnThePhoneWhileTheBarListens() async throws {
        set("FAKE_AGENT", "listening")
        try await start("--demo-ai")
        try await until("listening") { self.model.bar.state == .listening }
        mouse(.leftMouseDown, place(0.5, 0.5)); mouse(.leftMouseUp, place(0.5, 0.5))
        XCTAssertEqual(model.bar.state, .paused)
        model.openAgent()
        window.sendEvent(key(.keyDown, 0, "a"))
        try await until("listening again") { self.model.bar.state == .listening }
        model.focusPhone(); model.togglePhoneFocus()
        window.sendEvent(key(.keyDown, 0, "a"))
        let c = try await flush()
        XCTAssertFalse(c.contains { $0.hasPrefix("key") })
    }
    /// A click on the phone pauses an idle bar too. Every way back takes one step.
    func testAnIdleBarIsPausedByAClickAndGoesOnEasily() async throws {
        try await start("--demo-ai")
        try await until("ready") { self.model.bar.state == .ready(nil) }
        try await fieldHasTheKeyboard()
        try await Task.sleep(for: .milliseconds(400))
        let ways: [(String, () async throws -> Void)] = [
            ("click on the bar", { try await self.click(600, top: 764) }),
            ("Command K", { self.model.openAgent() }),
            ("Resume", { try await self.click(665, top: 764) }),
        ]
        for (way, goOn) in ways {
            mouse(.leftMouseDown, place(0.5, 0.5)); mouse(.leftMouseUp, place(0.5, 0.5))
            XCTAssertEqual(model.bar.state, .paused, way)
            XCTAssertFalse(model.isEncoding, "the upload ends")
            try await Task.sleep(for: .milliseconds(200))
            try await goOn()
            try await until(way) { if case .ready = self.model.bar.state { self.model.isEncoding } else { false } }
            try await fieldHasTheKeyboard()
            let editor = window.firstResponder as! NSTextView
            editor.insertText(way, replacementRange: NSRange(location: NSNotFound, length: 0))
            editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
            try await until("\(way) done") { self.model.bar.state == .ready(.done) }
        }
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("skydive.text") }, ways.map { "skydive.text.\($0.0)" })
        XCTAssertEqual(c.filter { $0 == "skydive.pause" || $0 == "skydive.resume" }, ["pause", "resume", "pause", "resume", "pause", "resume"].map { "skydive.\($0)" })
    }
    /// The + key without Shift, as in other Mac apps. With or without the phone focused, and never on the phone.
    func testCommandPlusZoomsInWithoutShift() async throws {
        try await start()
        let monitor = KeyMonitor(model: model)
        for focused in [false, true] {
            if focused { model.focusPhone() }
            let before = model.currentScale
            XCTAssertTrue(monitor.swallows(key(.keyDown, 24, "=", .command)))
            XCTAssertGreaterThan(model.currentScale, before)
        }
        XCTAssertFalse(monitor.swallows(key(.keyDown, 24, "=")), "a plain = is typed")
        XCTAssertFalse(monitor.swallows(key(.keyDown, 24, "+", [.command, .shift])), "the menu has it")
    }
    func testBarAndPhoneShareNoKeystrokes() async throws {
        try await start("--demo-ai")
        try await until("field focused") { self.window.firstResponder is NSTextView }
        (window.firstResponder as! NSTextView).insertText("open", replacementRange: NSRange(location: NSNotFound, length: 0))
        XCTAssertEqual(model.prompt, "open")
        mouse(.leftMouseDown, place(0.5, 0.5)); mouse(.leftMouseUp, place(0.5, 0.5))
        XCTAssertEqual(model.focus, .phone)
        window.sendEvent(key(.keyDown, 0, "a")); window.sendEvent(key(.keyUp, 0, "a"))
        XCTAssertEqual(model.prompt, "open")
        model.openAgent()
        try await until("field focused again") { self.window.firstResponder is NSTextView }
        XCTAssertEqual((window.firstResponder as! NSTextView).string, "open")
    }
    func testReturnDuringCompositionDoesNotSubmit() async throws {
        try await start("--demo-ai")
        try await until("ready + field") { if case .ready = self.model.bar.state { self.window.firstResponder is NSTextView } else { false } }
        let editor = window.firstResponder as! NSTextView
        editor.setMarkedText("ni hao", selectedRange: NSRange(location: 6, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        XCTAssertTrue(editor.hasMarkedText())
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        XCTAssertTrue(editor.hasMarkedText(), "Return is swallowed while composing")
        model.agent(.tick)
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(editor.hasMarkedText(), "a view update must not end the composition")
        editor.insertText("你好", replacementRange: editor.markedRange())
        XCTAssertEqual(model.prompt, "你好")
        if case .ready = model.bar.state {} else { XCTFail("submitted too early") }
        editor.doCommand(by: #selector(NSResponder.insertNewline(_:)))
        XCTAssertEqual(model.bar.state, .working)
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("skydive.text") }, ["skydive.text.你好"])
    }
    private func click(_ x: Double, top y: Double) async throws {
        let p = NSPoint(x: x, y: window.contentView!.bounds.height - y)
        mouse(.leftMouseDown, p); mouse(.leftMouseUp, p)
        try await Task.sleep(for: .milliseconds(120))
    }
    func testEscClosesAPanelBeforeItReachesThePhoneOrTheAI() async throws {
        try await start("--demo-ai")
        try await until("ready") { self.model.bar.state == .ready(nil) }
        let monitor = KeyMonitor(model: model)
        for focus in [AppModel.KeyFocus.phone, .none] {
            model.focus = focus
            model.showsLimits = true
            XCTAssertTrue(monitor.swallows(key(.keyDown, 53, "\u{1b}")))
            XCTAssertFalse(model.showsLimits)
            model.showsMcp = true
            XCTAssertTrue(monitor.swallows(key(.keyDown, 53, "\u{1b}")))
            XCTAssertFalse(model.showsMcp)
            XCTAssertEqual(model.bar.state, .ready(nil), "the AI bar stays open")
        }
        model.focus = .phone
        XCTAssertFalse(monitor.swallows(key(.keyDown, 53, "\u{1b}")), "closed, so the phone gets it")
    }
    /// Chooses `title` in the next menu that opens, and closes it. The menu runs its own loop, so a timer has to do it.
    private func choose(_ title: String) -> (stop: () -> Void, offered: () -> [String]) {
        var menu: NSMenu?, offered: [String] = []
        let opening = NotificationCenter.default.addObserver(forName: NSMenu.didBeginTrackingNotification, object: nil, queue: nil) { note in
            nonisolated(unsafe) let opened = note.object as? NSMenu
            MainActor.assumeIsolated { menu = opened }
        }
        let timer = Timer(timeInterval: 0.02, repeats: true) { _ in
            MainActor.assumeIsolated {
                guard let menu else { return }
                menu.cancelTrackingWithoutAnimation()
                guard offered.isEmpty else { return }
                offered = menu.items.map(\.title)
                if let index = offered.firstIndex(of: title) { menu.performActionForItem(at: index) }
            }
        }
        [.common, .eventTracking].forEach { RunLoop.main.add(timer, forMode: $0) }
        return ({ timer.invalidate(); NotificationCenter.default.removeObserver(opening) }, { offered })
    }
    /// In the smallest window, where MCP has no capsule of its own while touch is connecting.
    func testTheMoreMenuOpensThePanelForAgents() async throws {
        try await start()
        window.setContentSize(Metrics.windowMin)
        model.control = .connecting
        try await Task.sleep(for: .milliseconds(300))
        let choice = choose(L("mcp.menu"))
        defer { choice.stop() }
        try await click(582, top: 524)
        try await until("menu") { !choice.offered().isEmpty }
        XCTAssertEqual(choice.offered().last, L("mcp.menu"))
        XCTAssertTrue(model.showsMcp)
        try await until("panel") { NSApp.windows.contains { $0.isVisible && $0.className.contains("Popover") } }
    }
    /// Positions as in the default 1120 x 800 snapshot.
    func testEveryButtonOfTheWindowIsClickable() async throws {
        try await start()
        try await until("limits") { self.model.tightestLimit != nil }
        try await click(1047, top: 26); XCTAssertEqual(model.inspectorTab, .activity)
        try await click(932, top: 26); XCTAssertEqual(model.inspectorTab, .info)
        try await click(1047, top: 26)
        try await click(737, top: 26); XCTAssertTrue(model.showsLimits)
        XCTAssertEqual(model.inspectorTab, .activity, "the chip leaves the inspector alone")
        try await Task.sleep(for: .milliseconds(400))
        try await click(737, top: 26); XCTAssertFalse(model.showsLimits, "the second click closes it")
        try await Task.sleep(for: .milliseconds(400))
        try await click(932, top: 26); XCTAssertEqual(model.inspectorTab, .info)
        try await click(829, top: 328); XCTAssertEqual(model.focus, .phone)
        try await click(829, top: 358); XCTAssertFalse(model.showsBezel)
        try await click(829, top: 406); XCTAssertNotNil(model.zoom)
        let bigger = model.zoom!
        try await click(829, top: 466); XCTAssertLessThan(model.zoom!, bigger)
        try await click(829, top: 436); XCTAssertNil(model.zoom)
        try await click(829, top: 358); XCTAssertTrue(model.showsBezel)
        try await click(401, top: 764); try await click(437, top: 764)
        try await click(491, top: 764)
        try await until("screenshot") { self.model.toast?.file != nil }
        try await click(527, top: 764); XCTAssertTrue(model.isRecording)
        try await Task.sleep(for: .milliseconds(300))
        // The time in the first capsule moves the others to the right.
        try await click(540, top: 764)
        try await until("recording") { self.model.toast?.file?.pathExtension == "mov" }
        try await Task.sleep(for: .milliseconds(300))
        try await click(639, top: 764); XCTAssertTrue(model.showsMcp)
        try await Task.sleep(for: .milliseconds(400))
        try await click(639, top: 764); XCTAssertFalse(model.showsMcp, "the second click closes it")
        try await Task.sleep(for: .milliseconds(400))
        try await click(194, top: 26); XCTAssertFalse(model.showsSidebar)
        try await Task.sleep(for: .milliseconds(300))
        try await click(110, top: 26); XCTAssertTrue(model.showsSidebar)
        try await Task.sleep(for: .milliseconds(300))
        try await click(830, top: 26); XCTAssertFalse(model.showsInspector)
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("button") }, ["button.home", "button.app_switcher"])
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: files.path).map { String($0.suffix(3)) }.sorted(), ["mov", "png"])
    }
    /// The Connect button lies on top of its row: each has its own click.
    func testTheRowAndItsConnectButtonAreClickedApart() async throws {
        set("FAKE_ANDROID", "both")
        try await launch("--demo", live: false, auto: false)
        window = openWindow()
        try await until("listed") { self.model.devices.count == 2 && self.model.selectedID == "DEMO-0001" }
        try await Task.sleep(for: .milliseconds(300))
        let rows = [(top: 103.0, id: "DEMO-0001"), (top: 187, id: "DROID-0001")]
        for row in rows.reversed() {
            XCTAssertTrue(model.freshIDs.contains(row.id))
            try await click(60, top: row.top)
            XCTAssertEqual(model.selectedID, row.id)
            XCTAssertFalse(model.freshIDs.contains(row.id))
            XCTAssertNil(model.connectQuestion)
        }
        try await click(185, top: rows[1].top)
        XCTAssertEqual(model.connectQuestion?.id, "DROID-0001")
        XCTAssertEqual(model.selectedID, "DEMO-0001", "nothing changes before the answer")
        model.connectQuestion = nil
    }
    func testTheEyeInTheInspectorHidesTheDetails() async throws {
        try await start()
        try await click(1090, top: 26); XCTAssertTrue(model.masksDetails)
        try await click(1090, top: 26); XCTAssertFalse(model.masksDetails)
    }
    func testHeaderMovesTheWindow() async throws {
        try await start()
        try await until("limits") { self.model.tightestLimit != nil }
        for (x, drags) in [(300.0, true), (560, true), (130, true), (866, true), (932, false), (737, false)] {
            (window as! KeyWindow).drags = 0
            try await click(x, top: 26)
            XCTAssertEqual((window as! KeyWindow).drags, drags ? 1 : 0, "\(x)")
        }
    }
    func testTheSkydiveButtonOpensTheConsentGate() async throws {
        try await start()
        try await click(697, top: 764)
        XCTAssertEqual(model.gate, .consent)
    }
    func testTheSkydiveButtonSaysWhatIsMissing() async throws {
        set("FAKE_CONTROL", "ddi_missing")
        try await launch("--demo", live: false)
        window = openWindow()
        try await until("view only") { if case .unavailable = self.model.control { self.model.isLive } else { false } }
        try await Task.sleep(for: .milliseconds(300))
        try await click(702, top: 764)
        XCTAssertEqual(model.gate, .touch)
    }
    func testTheLogOpensFromTheBar() async throws {
        try await start("--demo-ai")
        try await until("ready") { self.model.bar.state == .ready(nil) }
        try await Task.sleep(for: .milliseconds(600))
        model.inspectorTab = .info
        try await click(762, top: 764)
        XCTAssertEqual(model.inspectorTab, .activity)
    }
    func testMicButtonOfTheBar() async throws {
        try await start("--demo-ai")
        try await until("ready") { self.model.bar.state == .ready(nil) }
        try await Task.sleep(for: .milliseconds(600))
        let mic = NSPoint(x: 675, y: window.contentView!.bounds.height - 764)
        mouse(.leftMouseDown, mic)
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertNotNil(model.micPress)
        try await until("listening") { self.model.bar.state == .listening }
        mouse(.leftMouseUp, mic)
        model.micReleased() // KeyMonitor does this in the app
        try await until("off") { self.model.bar.state == .ready(nil) }
        // Close button at the top left corner of the bar.
        try await click(362, top: 747)
        XCTAssertEqual(model.bar.state, .closed)
    }
    /// macOS reports a slow notch as 0.1 lines. It must move the list at every zoom.
    func testOneSlowNotchOfAWheelScrolls() async throws {
        try await start()
        for zoom in [nil, 0.5, 2] as [CGFloat?] {
            model.zoom = zoom
            try await Task.sleep(for: .milliseconds(100))
            let before = touches().count
            wheel(place(0.5, 0.5), -0.1)
            try await until("lifted") { self.touches().dropFirst(before).last?["phase"] as? String == "up" }
            let stroke = touches().dropFirst(before)
            XCTAssertEqual(stroke.map { $0["phase"] as! String }, ["down", "move", "up"])
            // About 20 points of a phone that is 390 wide. iOS uses up the first 10 to tell a scroll from a tap.
            let points = (stroke.first!["y"] as! Double - (stroke.last!["y"] as! Double)) * 844
            XCTAssertEqual(points, 20, accuracy: 3, "\(String(describing: zoom))")
        }
    }
    /// AppKit gives the end of a scroll to whatever is under the pointer then.
    func testAScrollEndsWhenThePointerLeavesThePhone() async throws {
        try await start()
        let screen = model.screen!, inside = place(0.5, 0.5), outside = place(1.2, 0.5)
        wheel(inside, phase: 1, 0); wheel(inside, phase: 2, 30)
        var t = try await touchPhases()
        XCTAssertEqual(t, ["touch.down", "touch.move"])
        // Only the window server makes exit events, so this one goes to the owner of the tracking area by hand.
        let area = try XCTUnwrap(screen.trackingAreas.first { $0.options.isSuperset(of: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect]) })
        let exit = NSEvent.enterExitEvent(with: .mouseExited, location: outside, modifierFlags: [], timestamp: uptime(), windowNumber: window.windowNumber, context: nil, eventNumber: 0, trackingNumber: 0, userData: nil)!
        (area.owner as! NSResponder).mouseExited(with: exit)
        wheel(outside, phase: 2, 30); wheel(inside, phase: 2, 30); wheel(outside, phase: 4, 0)
        t = try await touchPhases()
        XCTAssertEqual(t, ["touch.down", "touch.move", "touch.up"])
        wheel(inside, phase: 1, 0); wheel(inside, phase: 2, 30); wheel(inside, phase: 4, 0)
        t = try await touchPhases()
        XCTAssertEqual(t.suffix(3), ["touch.down", "touch.move", "touch.up"], "the next scroll works")
        // Leaving with a pressed mouse button is a drag and goes on.
        mouse(.leftMouseDown, inside)
        screen.mouseExited(with: exit)
        mouse(.leftMouseDragged, outside); mouse(.leftMouseUp, outside)
        t = try await touchPhases()
        XCTAssertEqual(t.suffix(3), ["touch.down", "touch.move", "touch.up"])
        XCTAssertEqual(touches().last!["x"] as! Double, 1)
    }
    /// At 200 % no canvas is left to scroll on.
    func testOptionScrollMovesTheEnlargedPhone() async throws {
        try await start()
        model.zoom = 2
        try await until("zoomed") { self.model.screen!.bounds.width > 700 }
        let canvas = try XCTUnwrap(model.screen!.enclosingScrollView?.contentView)
        let middle = NSPoint(x: 540, y: 400), before = canvas.bounds.origin.y, document = canvas.documentRect.height
        func pan(_ dy: Double) { wheel(middle, phase: 1, 0, .maskAlternate); wheel(middle, phase: 2, dy, .maskAlternate); wheel(middle, phase: 4, 0, .maskAlternate) }
        pan(60)
        XCTAssertEqual(canvas.bounds.origin.y, before - 60, accuracy: 1)
        model.focusPhone()
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(canvas.bounds.origin.y, before - 60, accuracy: 1, "stays there when the view updates")
        (0..<40).forEach { _ in pan(100) }
        XCTAssertLessThanOrEqual(canvas.bounds.minY, 0, "the top of the phone can be reached")
        (0..<40).forEach { _ in pan(-100) }
        XCTAssertGreaterThanOrEqual(canvas.bounds.maxY, document, "and the bottom")
        var t = try await touchPhases()
        XCTAssertEqual(t, [], "the phone does not scroll")
        // Option in the middle of a scroll on the phone must not swallow its end.
        wheel(middle, phase: 1, 0); wheel(middle, phase: 2, 60); wheel(middle, phase: 4, 0, .maskAlternate)
        t = try await touchPhases()
        XCTAssertEqual(t.last, "touch.up")
        // When everything fits there is nothing to move.
        model.zoom = nil
        try await until("fits") { self.model.screen!.bounds.width < 400 }
        let fitted = canvas.bounds.origin
        pan(60)
        XCTAssertEqual(canvas.bounds.origin, fitted)
    }
    /// ⌥ is often let go before the fingers.
    func testAScrollKeepsItsTargetWhenOptionChanges() async throws {
        set("FAKE_AGENT", "acting")
        try await start("--demo-ai")
        try await until("acting") { if case .acting = self.model.bar.state { true } else { false } }
        model.zoom = 2
        try await until("zoomed") { self.model.screen!.bounds.width > 700 }
        let middle = NSPoint(x: 540, y: 400)
        wheel(middle, phase: 1, 0, .maskAlternate); wheel(middle, phase: 2, 40, .maskAlternate)
        wheel(middle, phase: 2, 40); wheel(middle, phase: 2, 40); wheel(middle, phase: 4, 0)
        var t = try await touchPhases()
        XCTAssertEqual(t, [], "a pan stays a pan")
        if case .acting = model.bar.state {} else { XCTFail("looking around paused the AI: \(model.bar.state)") }
        // The other way round the phone gets the end of its scroll, and the next one works.
        wheel(middle, phase: 1, 0); wheel(middle, phase: 2, 2); wheel(middle, phase: 4, 0, .maskAlternate)
        wheel(middle, phase: 1, 0); wheel(middle, phase: 2, 60); wheel(middle, phase: 4, 0)
        t = try await touchPhases()
        XCTAssertEqual(t, ["touch.down", "touch.move", "touch.up"])
    }
    func testScrollWheelBecomesOneFinger() async throws {
        try await start()
        func wheel(_ phase: Int64, _ dy: Int32, momentum: Int64 = 0) {
            let e = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: dy, wheel2: 0, wheel3: 0)!
            e.setIntegerValueField(.scrollWheelEventScrollPhase, value: phase)
            e.setIntegerValueField(.scrollWheelEventMomentumPhase, value: momentum)
            e.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
            e.location = CGPoint(x: -20_000, y: -20_000)
            model.screen!.scrollWheel(with: NSEvent(cgEvent: e)!)
        }
        // Outside the picture, so nothing may happen. Without a place it would be where the mouse is now.
        wheel(1, 0); wheel(2, 20); wheel(4, 0)
        var c = try await flush()
        XCTAssertTrue(c.filter { $0.hasPrefix("touch") }.isEmpty)
        let size = CGSize(width: 298, height: 645), at = CGPoint(x: 0.5, y: 0.5)
        model.scroll(.began, dx: 0, dy: 0, anchor: at, viewSize: size)
        for _ in 0..<5 { model.scroll(.changed, dx: 0, dy: -12, anchor: at, viewSize: size) }
        model.scroll(.ended, dx: 0, dy: 0, anchor: at, viewSize: size)
        c = try await flush()
        let t = c.filter { $0.hasPrefix("touch") }
        XCTAssertEqual(t.first, "touch.down"); XCTAssertEqual(t.last, "touch.up")
        XCTAssertEqual(t.filter { $0 == "touch.down" }.count, 1)
        XCTAssertLessThan(touches().last!["y"] as! Double, 0.5)
    }
}
