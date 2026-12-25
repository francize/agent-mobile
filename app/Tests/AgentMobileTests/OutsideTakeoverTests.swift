import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// The helper takes the phone from the agent when something of the person gets there, and at no other time. So the window
/// says "paused" then and only then.
final class OutsideTakeoverTests: OutsideCase {
    private static let middle = CGPoint(x: 0.5, y: 0.5)

    private func scroll(_ phase: ScrollGesture.Phase, _ dy: Double = 0, in view: CGSize = CGSize(width: 300, height: 600)) {
        model.scroll(phase, dx: 0, dy: dy, anchor: Self.middle, viewSize: view)
    }

    private func paste(_ text: String?) {
        clipboard.clearContents()
        if let text { clipboard.setString(text, forType: .string) }
        model.pasteToPhone()
    }

    /// `takes_over` in crates/mirror-input/src/queue.rs, which the scripted helper follows as well.
    private func takesOver(_ command: String) -> Bool {
        let parts = command.split(separator: ".")
        if parts.first == "key" { return parts.last == "down" && (UInt16(parts[1]) ?? 0) < 0xE0 }
        return ["button", "text"].contains(parts.first) || command == "touch.down"
    }

    private var inputs: [(name: String, act: () -> Void)] {
        [
            ("click", { self.touchPicture() }),
            ("move without a finger", { self.model.humanMove(to: Self.middle); self.model.humanUp(at: Self.middle) }),
            ("letter", { self.model.keyDown(4); self.model.keyUp(4) }),
            ("return", { self.model.keyDown(0x28); self.model.keyUp(0x28) }),
            ("modifier alone", { self.model.keyDown(0xE1); self.model.keyUp(0xE1) }),
            ("shortcut", { self.model.chord([0xE3], 4) }),
            ("shortcut without modifier", { self.model.chord([], 0x28) }),
            ("paste", { self.paste("hello") }),
            ("paste of nothing", { self.paste(nil) }),
            ("paste of an empty text", { self.paste("") }),
            ("paste of too much", { self.paste(String(repeating: "a", count: AppModel.longestPaste + 1)) }),
            ("home button", { self.model.press(.home) }),
            ("volume button", { self.model.press(.volumeUp) }),
            ("resting palm", { self.scroll(.began, 1); self.scroll(.changed, 2); self.scroll(.ended) }),
            ("scroll too short for a finger", { self.scroll(.began, 1); self.scroll(.changed, 3); self.scroll(.changed, 2); self.scroll(.ended) }),
            ("the same, broken off", { self.scroll(.began, 6); self.scroll(.cancelled) }),
            ("scroll that began elsewhere", { self.scroll(.changed, 40); self.scroll(.ended) }),
            ("scroll in a view without a size", { self.scroll(.began, 0, in: .zero); self.scroll(.changed, 40, in: .zero); self.scroll(.ended, in: .zero) }),
            ("scroll", { self.scroll(.began, 1); self.scroll(.changed, 30); self.scroll(.ended) }),
            ("slow scroll", { self.scroll(.began); (0..<10).forEach { _ in self.scroll(.changed, 1) }; self.scroll(.ended) }),
            ("a few steps of a wheel", { (0..<4).forEach { _ in self.scroll(.wheel, 1.6) } }),
            ("wheel", { (0..<8).forEach { _ in self.scroll(.wheel, 1.6) } }),
        ]
    }

    private func assertBothSaySo(line: UInt = #line) async throws -> [String] {
        var taking: [String] = []
        for (name, act) in inputs {
            // Without what is left of the wheel before.
            model.cancelInput()
            let before = try await flush().count
            XCTAssertEqual(model.outside.state, .active, name, line: line)
            act()
            let isPaused = model.outside.state == .paused(asked: false)
            let heard = try await flush().dropFirst(before).filter(takesOver)
            XCTAssertEqual(isPaused, !heard.isEmpty, "\(name): the helper heard \(heard)", line: line)
            if isPaused { taking.append(name) }
            model.tellOutside(.goOn)
        }
        return taking
    }

    func testTheWindowSaysPausedExactlyWhenTheHelperHeardThePerson() async throws {
        try await start()
        let taking = try await assertBothSaySo()
        XCTAssertEqual(taking, ["click", "letter", "return", "shortcut", "shortcut without modifier", "paste", "home button", "volume button",
                                "scroll", "slow scroll", "wheel"])
    }

    func testTheSameWithAnAndroidPhone() async throws {
        try await start(android: true)
        let taking = try await assertBothSaySo()
        XCTAssertEqual(taking, ["click", "return", "shortcut without modifier", "paste", "home button", "volume button", "scroll", "slow scroll", "wheel"])
    }

    /// The call of the agent goes on until a finger of the person lands.
    func testAShortScrollLeavesTheRunningCallAlone() async throws {
        try await start()
        agent.call("tap", #"{"fake":"hold"}"#)
        try await until("runs") { self.model.outside.glow == 0.9 }
        scroll(.began); scroll(.changed, 6)
        _ = try await flush()
        XCTAssertEqual(model.outside.running?.tool, "tap")
        scroll(.changed, 6)
        XCTAssertEqual(model.outside.state, .paused(asked: false))
        let taken = try await agent.next()
        XCTAssertEqual(code(taken), "HUMAN_TAKEOVER")
        scroll(.ended)
        let touches = try await flush().filter { $0.hasPrefix("touch") }
        XCTAssertEqual(touches, ["touch.down", "touch.move", "touch.up"], "and the scroll is the one of the person")
    }

    /// Skydive goes by the same rule.
    func testAShortScrollLeavesSkydiveAlone() async throws {
        set("FAKE_AGENT", "acting")
        try await launch("--demo-ai")
        try await until("acting") { if case .acting = self.model.bar.state { true } else { false } }
        scroll(.began); scroll(.changed, 6); scroll(.ended)
        if case .acting = model.bar.state {} else { XCTFail("\(model.bar.state)") }
        scroll(.began); scroll(.changed, 8)
        XCTAssertEqual(model.bar.state, .paused)
        scroll(.ended)
        let commands = try await flush()
        XCTAssertLessThan(try XCTUnwrap(commands.firstIndex(of: "skydive.pause")), try XCTUnwrap(commands.firstIndex(of: "touch.down")))
    }

    /// In standby too, or the person would be asked for something they did not do.
    func testAShortScrollDuringStandbyDoesNotAskThePerson() async throws {
        try await start()
        passes(181)
        XCTAssertEqual(model.outside.state, .standby(touched: false))
        scroll(.began); scroll(.changed, 6); scroll(.ended)
        XCTAssertEqual(model.outside.state, .standby(touched: false))
        scroll(.began); scroll(.changed, 12); scroll(.ended)
        XCTAssertEqual(model.outside.state, .standby(touched: true))
    }
}
