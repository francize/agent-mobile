import AppKit
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// An agent at the real socket, the real app model, and a scripted helper.
final class OutsideTests: AppTestCase {
    private var agent: AgentClient!

    override func tearDown() async throws {
        agent?.hangUp(); agent = nil
        try await super.tearDown()
    }

    private func start(_ arguments: String..., live: Bool = true) async throws {
        try await launch(arguments.first ?? "--demo", live: live)
        agent = try await connect("claude-code")
    }

    private func connect(_ name: String) async throws -> AgentClient {
        var found: AgentClient?
        // The file is there a moment before anybody listens.
        try await until("socket") { found = try? AgentClient(self.door); return found != nil }
        let client = try XCTUnwrap(found)
        client.hello(name)
        let hello = try await client.next()
        XCTAssertEqual(hello["t"], "hello")
        return client
    }

    /// Lets the agent in, and swallows the answer of the call that asked.
    private func admit(_ level: AgentLevel = .act) async throws {
        if level == .view { model.wasStopped() }
        agent.call("observe")
        if level == .view {
            try await until("card") { self.model.outside.state == .asking }
            model.tellOutside(.allow(level))
        }
        let answer = try await agent.next()
        XCTAssertNotNil(answer["ok"])
    }

    private func answer(_ tool: String, _ args: String = "{}") async throws -> JSON {
        agent.call(tool, args)
        return try await agent.next()
    }

    private func passes(_ seconds: TimeInterval) {
        clock.pass(seconds)
        model.tellOutside(.tick)
    }

    private func agentCommands() -> [String] { commands().filter { $0.hasPrefix("agent.") } }

    /// With what the helper was told to rest.
    private func rests() -> [JSON] {
        let lines = ((try? String(contentsOf: log, encoding: .utf8)) ?? "").split(separator: "\n")
        return lines.compactMap { line in
            guard let line = try? JSONDecoder().decode(JSON.self, from: Data(line.utf8)), line["tool"] == "rest" else { return nil }
            return line["args"]
        }
    }

    /// The picture of an answer.
    private func image(_ answer: JSON) throws -> NSBitmapImageRep {
        XCTAssertEqual(answer["image"]?["mime"], "image/jpeg")
        let data = try XCTUnwrap(Data(base64Encoded: answer["image"]?["data"]?.string ?? ""))
        XCTAssertEqual([UInt8](data.prefix(3)), [0xFF, 0xD8, 0xFF])
        return try XCTUnwrap(NSBitmapImageRep(data: data))
    }

    private var steps: [ActivityLog.Kind] {
        model.activity.entries.map(\.kind).filter { if case .step = $0 { true } else { false } }
    }

    private var notes: [OutsideAgent.Note] {
        model.activity.entries.compactMap { if case .outside(let note, _) = $0.kind { note } else { nil } }
    }

    // MARK: Phones

    func testPhonesAreListedWithoutConsentAndWithoutIDs() async throws {
        set("FAKE_ANDROID", "both")
        try await start()
        let list = try await answer("list_phones")
        XCTAssertEqual(list["ok"]?.array?.count, 2)
        XCTAssertEqual(list["ok"]?.array?.first, ["name": "Demo iPhone", "model": "iPhone 14 Plus", "platform": "ios",
                                                  "os_version": "27.3", "mirrored": true, "ready": true])
        let other = try XCTUnwrap(list["ok"]?.array?.last)
        XCTAssertEqual(other["platform"], "android"); XCTAssertEqual(other["mirrored"], false); XCTAssertEqual(other["ready"], false)
        XCTAssertEqual(list["text"], .string("Demo iPhone (iPhone 14 Plus, iOS 27.3): mirrored, ready\nDemo Android (Example Phone, Android 13): not mirrored"))
        let status = try await answer("phone_status")
        XCTAssertEqual(status["ok"]?["ready"], true)
        XCTAssertEqual(status["ok"]?["access"], "act")
        for answer in [list, status] {
            let text = String(decoding: try JSONEncoder().encode(answer), as: UTF8.self)
            XCTAssertFalse(text.contains("DEMO-0001") || text.contains("DROID-0001"), text)
        }
        XCTAssertEqual(model.outside.state, .none)
        XCTAssertEqual(agentCommands(), [], "the helper has nothing to do with it")
    }

    func testStatusSaysWhyAPhoneIsNotReady() async throws {
        set("FAKE_CONTROL", "ddi_missing")
        try await start(live: false)
        try await until("view only") { if case .unavailable = self.model.control { true } else { false } }
        let status = try await answer("phone_status")
        XCTAssertEqual(status["ok"]?["mirrored"], true); XCTAssertEqual(status["ok"]?["ready"], false)
        XCTAssertTrue(status["text"]?.string?.contains("cannot be controlled") == true)
        let refusal = try await answer("observe")
        XCTAssertEqual(refusal["error"]?["code"], "PHONE_NOT_READY")
        XCTAssertEqual(refusal["error"]?["message"], status["ok"]?["problem"])
        XCTAssertEqual(model.outside.state, .none, "no card")
    }

    func testWithoutAMirroredPhoneThereIsNoCard() async throws {
        set("FAKE_NODEV", "1")
        try await start(live: false)
        let list = try await answer("list_phones")
        XCTAssertEqual(list["ok"], [])
        let refusal = try await answer("tap")
        XCTAssertEqual(refusal["error"]?["code"], "PHONE_NOT_READY")
        XCTAssertTrue(refusal["error"]?["message"]?.string?.contains("click \(L("menu.connect"))") == true)
        XCTAssertEqual(model.outside.state, .none)
    }

    /// They repeat them to the person. Also run with TEST_LANG=zh-Hans.
    func testAgentsReadTheButtonsAsTheWindowCallsThem() async throws {
        try await start()
        try await admit(.view)
        let refused = try await answer("tap")
        XCTAssertTrue(refused["error"]?["message"]?.string?.contains("press \(L("bar.stop")) or \(L("menu.disconnect"))") == true, "\(refused)")
        _ = model.humanDown(at: .init(x: 0.5, y: 0.5)); model.humanUp(at: .init(x: 0.5, y: 0.5))
        let taken = try await answer("observe")
        XCTAssertTrue(taken["error"]?["message"]?.string?.contains("press \(L("outside.continue"))") == true, "\(taken)")
        let paused = try await answer("phone_status")
        XCTAssertTrue(paused["text"]?.string?.contains("press \(L("outside.continue"))") == true, "\(paused)")
        model.disconnect()
        let gone = try await answer("phone_status")
        XCTAssertTrue(gone["text"]?.string?.contains("click \(L("menu.connect"))") == true, "\(gone)")
        let list = try await answer("list_phones")
        XCTAssertTrue(list["ok"]?.array?.first?["problem"]?.string?.contains("click \(L("menu.connect"))") == true, "\(list)")
        model.helperStatus = .failed(.crashed)
        XCTAssertTrue(model.outsideProblem?.contains("click \(L("card.restart"))") == true)
    }

    // MARK: Consent

    func testAnIPhoneWithoutTheRunnerGetsNoCard() async throws {
        for code in ["RUNNER_REQUIRED", "RUNNER_OUTDATED", "UNSUPPORTED", "HUMAN_TAKEOVER"] {
            set("FAKE_RUNNER", code)
            try await start()
            let refusal = try await answer("observe")
            XCTAssertEqual(refusal["error"]?["code"], .string(code.hasPrefix("RUNNER") ? code : "RUNNER_REQUIRED"))
            XCTAssertEqual(model.outside.state, .none)
            XCTAssertEqual(agentCommands(), ["agent.call.ready.0"])
            await withCheckedContinuation { done in model.shutDown { done.resume() } }
        }
    }

    func testAndroidFollowsVisibleDisplayWithoutAnotherPrompt() async throws {
        set("FAKE_ANDROID", "alone")
        try await start("app")
        model.pictureTurned(1)
        try await admit()
        model.changeDisplay("virtual")
        XCTAssertTrue(model.switchingDisplay)
        XCTAssertFalse(model.outside.isAdmitted)
        let blocked = try await answer("observe")
        XCTAssertNotNil(blocked["error"])
        model.pictureTurned(0x600002)
        let status = try await answer("phone_status")
        XCTAssertEqual(status["ok"]?["display"], "virtual")
        try await admit()
        XCTAssertTrue(commands().contains("agent.virtual"))
        let page = try await answer("virtual_desktop", #"{"action":"next"}"#)
        XCTAssertNotNil(page["ok"])
        let global = try await answer("batch", #"{"steps":[{"tool":"shell","args":{"command":"pwd"}}]}"#)
        XCTAssertEqual(global["error"]?["code"], "UNSUPPORTED")
        XCTAssertFalse(commands().contains { $0.hasPrefix("agent.call.batch") })
        model.changeDisplay("main")
        XCTAssertFalse(model.outside.isAdmitted)
        model.pictureTurned(0x040003)
        try await admit()
        XCTAssertEqual(commands().filter { $0.hasPrefix("agent.start.") }.count, 2)
    }

    func testAnAndroidPhoneNeedsNoRunner() async throws {
        set("FAKE_ANDROID", "alone"); set("FAKE_RUNNER", "UNSUPPORTED")
        try await start()
        let look = try await answer("observe")
        XCTAssertNotNil(look["ok"])
    }

    func testAllowingGivesThePictureAndTheControls() async throws {
        try await start()
        model.wasStopped()
        agent.call("observe", #"{"image":true}"#)
        try await until("card") { self.model.outside.state == .asking }
        XCTAssertEqual(model.outside.client?.name, "claude-code")
        XCTAssertEqual(model.outside.client?.launcher, "Terminal")
        XCTAssertEqual(model.outside.glow, 0)
        model.tellOutside(.allow(.view))
        let answer = try await agent.next()
        XCTAssertEqual(answer["ok"]?["observation_id"], "t1")
        XCTAssertEqual(answer["text"], "e1 \"Wi-Fi\" switch on (0.5, 0.2)")
        let picture = try image(answer)
        XCTAssertEqual(picture.pixelsHigh, 1600, "the long side of 1170 × 2532")
        XCTAssertEqual(picture.pixelsWide, 739, accuracy: 1)
        XCTAssertEqual(model.outside.glow, 0.4)
        XCTAssertEqual(agentCommands(), ["agent.call.ready.0", "agent.start.1.view", "agent.call.observe.1"])
        XCTAssertFalse(try String(contentsOf: log, encoding: .utf8).contains("\"image\""), "the helper takes no pictures")
        XCTAssertEqual(notes, [.connected(.view)])
        XCTAssertEqual(model.inspectorTab, .activity)
    }

    func testASmallPictureIsNotMadeLarger() async throws {
        set("FAKE_ANDROID", "alone")
        try await start()
        try await admit(.view)
        let picture = try image(try await answer("observe", #"{"image":true}"#))
        XCTAssertEqual([picture.pixelsWide, picture.pixelsHigh], [720, 1600])
        let plain = try await answer("observe")
        XCTAssertNil(plain["image"])
    }

    func testNobodyAnswersFor50SecondsAndThenSomebodyDoes() async throws {
        try await start()
        model.wasStopped()
        agent.call("tap")
        try await until("card") { self.model.outside.state == .asking }
        passes(51)
        let pending = try await agent.next()
        XCTAssertEqual(pending["error"]?["code"], "CONSENT_PENDING")
        agent.call("tap")
        try await until("waits again") { self.model.outsideCalls.count == 1 }
        XCTAssertEqual(model.outside.state, .asking)
        model.tellOutside(.allow(.act))
        let answer = try await agent.next()
        XCTAssertEqual(answer["ok"]?["sent"], true)
        XCTAssertEqual(agentCommands().filter { $0.contains("ready") }.count, 1)
    }

    /// The client gives up on both after the same 60 seconds.
    func testASecondCallInLineDoesNotWaitAnother50Seconds() async throws {
        try await start()
        model.wasStopped()
        agent.call("tap"); agent.call("observe")
        try await until("card") { self.model.outside.state == .asking }
        _ = try await connect("codex")   // by now the socket has read both
        passes(51)
        for id in 1...2 {
            let pending = try await agent.next(2)
            XCTAssertEqual(pending["id"], .number(Double(id)))
            XCTAssertEqual(pending["error"]?["code"], "CONSENT_PENDING")
        }
        XCTAssertEqual(model.outside.state, .asking)
    }

    func testViewOnlyRefusesActions() async throws {
        try await start()
        try await admit(.view)
        let refusal = try await answer("tap")
        XCTAssertEqual(refusal["error"]?["code"], "NOT_PERMITTED")
        XCTAssertFalse(agentCommands().contains { $0.contains(".tap.") })
        XCTAssertEqual(steps.count, 1, "nothing was done, so the log says nothing")
    }

    func testRefusingHoldsForThisConnectionAndNotForTheNext() async throws {
        try await start()
        model.wasStopped()
        agent.call("observe")
        try await until("card") { self.model.outside.state == .asking }
        model.tellOutside(.refuse)
        let refused = try await agent.next()
        XCTAssertEqual(refused["error"]?["code"], "CONSENT_DENIED")
        let again = try await answer("observe")
        XCTAssertEqual(again["error"]?["code"], "CONSENT_DENIED")
        XCTAssertEqual(model.outside.state, .none)
        agent.hangUp()
        agent = try await connect("claude-code")
        let next = try await answer("observe")
        XCTAssertNotNil(next["ok"])
    }

    private func esc(in window: NSWindow, isHeld: Bool = false) -> NSEvent {
        NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: uptime(), windowNumber: window.windowNumber, context: nil, characters: "\u{1B}", charactersIgnoringModifiers: "\u{1B}", isARepeat: isHeld, keyCode: 53)!
    }

    func testEscRefusesWhereverTheKeyboardIs() async throws {
        try await start()
        let window = openWindow()
        defer { window.close() }
        let keys = KeyMonitor(model: model)
        try await until("window") { self.model.screen?.window != nil && self.model.window != nil }
        for isPhone in [true, false] {
            if isPhone { model.focusPhone() } else { window.makeFirstResponder(nil) }
            XCTAssertEqual(model.focus == .phone, isPhone)
            XCTAssertFalse(keys.swallows(esc(in: window)), "without a card it belongs to the phone")
            if !isPhone { agent.hangUp(); agent = try await connect("codex") }
            model.wasStopped()
            agent.call("observe")
            try await until("card") { self.model.outside.state == .asking }
            // Whoever has the keyboard on the phone may have read the card only after a moment.
            if isPhone { try await Task.sleep(for: .seconds(AgreeButton.grace)) }
            XCTAssertTrue(keys.swallows(esc(in: window)))
            let refused = try await agent.next()
            XCTAssertEqual(refused["error"]?["code"], "CONSENT_DENIED")
            XCTAssertFalse(keys.swallows(esc(in: window)))
        }
    }

    /// On an Android phone it means Back. One that was on its way when the card came up refuses nothing.
    func testAnEscThatIsMeantForThePhoneDoesNotRefuse() async throws {
        try await start()
        let window = openWindow()
        defer { window.close() }
        let keys = KeyMonitor(model: model)
        try await until("window") { self.model.screen?.window != nil && self.model.window != nil }
        model.focusPhone()
        model.wasStopped()
        agent.call("observe")
        try await until("card") { self.model.outside.state == .asking }
        XCTAssertFalse(keys.swallows(esc(in: window)), "just pressed")
        XCTAssertEqual(model.outside.state, .asking)
        try await Task.sleep(for: .seconds(AgreeButton.grace))
        for _ in 1...3 { XCTAssertFalse(keys.swallows(esc(in: window, isHeld: true)), "held since before the card") }
        XCTAssertEqual(model.outside.state, .asking)
        // Also when it is held to close a panel, wherever the keyboard is.
        window.makeFirstResponder(nil)
        model.showsMcp = true
        XCTAssertTrue(keys.swallows(esc(in: window)))
        XCTAssertFalse(model.showsMcp)
        _ = keys.swallows(esc(in: window, isHeld: true))
        XCTAssertEqual(model.outside.state, .asking)
        XCTAssertTrue(keys.swallows(esc(in: window)), "pressed anew it does")
        let refused = try await agent.next()
        XCTAssertEqual(refused["error"]?["code"], "CONSENT_DENIED")
    }

    func testASecondAgentHasToWaitUntilTheFirstLeft() async throws {
        try await start()
        try await admit()
        let first = agent!
        agent = try await connect("codex")
        let busy = try await answer("observe")
        XCTAssertEqual(busy["error"]?["code"], "DEVICE_BUSY")
        XCTAssertEqual(model.outside.client?.name, "claude-code")
        let status = try await answer("phone_status")
        XCTAssertEqual(status["ok"]?["access"], "busy", "this one is always answered")
        first.hangUp()
        try await until("left") { self.model.outside.state == .none }
        XCTAssertEqual(agentCommands().last, "agent.stop")
        let look = try await answer("observe")
        XCTAssertNotNil(look["ok"])
        XCTAssertEqual(model.outside.client?.name, "codex")
        XCTAssertEqual(model.agentClients.count, 1)
    }

    func testARefusalOfTheSecondAgentLeavesTheRowOfTheFirstAlone() async throws {
        try await start()
        try await admit()
        agent.call("tap", #"{"fake":"late"}"#)
        try await until("running") { self.model.outside.running != nil }
        let other = try await connect("codex")
        other.call("tap")
        let busy = try await other.next()
        XCTAssertEqual(busy["error"]?["code"], "DEVICE_BUSY")
        XCTAssertEqual(steps.map(\.text), ["Look at the screen", "Tap"])
        XCTAssertEqual(steps.last, .step(OutsideStep(tool: "tap", args: [:]), .running))
        let done = try await agent.next()
        XCTAssertNotNil(done["ok"])
        XCTAssertEqual(steps.last, .step(OutsideStep(tool: "tap", args: [:]), .done))
    }

    func testAPhoneThatIsNoLongerMirroredEndsIt() async throws {
        try await start()
        try await admit()
        agent.call("tap", #"{"fake":"hold"}"#)
        try await until("running") { self.model.outside.running != nil }
        model.disconnect()
        let gone = try await agent.next()
        XCTAssertEqual(gone["error"]?["code"], "UNKNOWN_OUTCOME", "the tap may have happened")
        XCTAssertEqual(model.outside.state, .none)
        try await until("told") { self.commands().contains("disconnect") }
        let c = commands()
        XCTAssertLessThan(c.lastIndex(of: "agent.stop")!, c.lastIndex(of: "disconnect")!)
        model.connect("DEMO-0001")
        try await until("back") { self.model.control == .ready }
        let look = try await answer("observe")
        XCTAssertNotNil(look["ok"])
    }

    /// "The connection is coming back" would make the agent try again and again.
    func testLookingWhileThePersonDisconnectsSaysThatThePersonDidIt() async throws {
        try await start()
        try await admit()
        agent.call("observe", #"{"fake":"hold"}"#)
        try await until("running") { self.model.outside.running != nil }
        model.disconnect()
        let gone = try await agent.next()
        XCTAssertEqual(gone["error"]?["code"], "PHONE_NOT_READY")
        XCTAssertTrue(gone["error"]?["message"]?.string?.contains("The person ended mirroring") == true, "\(gone)")
    }

    func testAPhoneThatWasUnpluggedIsNoLongerOnItsWay() async throws {
        try await start()
        try await admit()
        model.devicesChanged([])
        source.onState?(.reconnecting)
        try await until("given up", 5) { !self.model.wantsMirror }
        let refusal = try await answer("observe")
        XCTAssertEqual(refusal["error"]?["code"], "PHONE_NOT_READY")
        XCTAssertTrue(refusal["error"]?["message"]?.string?.contains("No phone is mirrored") == true, "\(refusal)")
    }

    func testAnotherPhoneIsStartedAnew() async throws {
        set("FAKE_ANDROID", "both")
        try await start()
        try await admit()
        model.connect("DROID-0001")
        XCTAssertEqual(model.outside.state, .none)
        try await until("other phone") { self.model.control == .ready && self.model.isAndroid }
        let look = try await answer("observe")
        XCTAssertNotNil(look["ok"])
    }

    func testStopEndsItAtOnce() async throws {
        try await start()
        try await admit()
        agent.call("tap", #"{"fake":"hold"}"#)
        try await until("running") { self.model.outside.running != nil }
        model.tellOutside(.stop)
        XCTAssertEqual(model.outside.glow, 0)
        XCTAssertFalse(model.outside.isAdmitted)
        let stopped = try await agent.next()
        XCTAssertEqual(stopped["error"]?["code"], "HUMAN_TAKEOVER")
        XCTAssertTrue(stopped["error"]?["message"]?.string?.contains("may or may not have reached the phone") == true)
        try await until("told") { self.agentCommands().last == "agent.stop" }
        XCTAssertEqual(notes.last, .stopped)
    }

    // MARK: Takeover

    func testAClickTakesOverAndIsTheClickOfThePerson() async throws {
        try await start()
        try await admit()
        agent.call("tap", #"{"fake":"hold"}"#)
        try await until("running") { self.model.outside.running != nil }
        XCTAssertEqual(model.outside.glow, 0.9)
        XCTAssertEqual(model.outsideStatus, "Tapping…")
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5)))
        XCTAssertEqual(model.outside.state, .paused(asked: false), "without waiting for the helper")
        XCTAssertEqual(model.outside.glow, 0)
        XCTAssertTrue(model.showsPausedPill)
        model.humanUp(at: .init(x: 0.5, y: 0.5))
        let taken = try await agent.next()
        XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
        let c = try await flush()
        XCTAssertEqual(c.suffix(2), ["touch.down", "touch.up"])
        XCTAssertFalse(c.contains("agent.stop"), "the Runner of an iPhone goes on")
        let after = try await answer("observe")
        XCTAssertEqual(after["error"]?["code"], "HUMAN_TAKEOVER")
        model.tellOutside(.goOn)
        let back = try await answer("observe")
        XCTAssertNotNil(back["ok"])
        XCTAssertEqual(agentCommands().suffix(2), ["agent.start.2.act", "agent.call.observe.2"])
        XCTAssertEqual(notes, [.connected(.act), .paused, .resumed])
    }

    func testABatchThatThePersonEndsSaysHowFarItGot() async throws {
        try await start()
        try await admit()
        for (data, words) in [(#"{"step":3,"steps":4}"#, "It was at step 3 of 4"), ("null", "cannot know which of its steps")] {
            agent.call("batch", #"{"fake":"hold","data":\#(data)}"#)
            try await until("running") { self.model.outside.running != nil }
            _ = model.humanDown(at: .init(x: 0.5, y: 0.5)); model.humanUp(at: .init(x: 0.5, y: 0.5))
            XCTAssertEqual(model.outside.state, .paused(asked: false), "without waiting for the helper")
            XCTAssertNil(model.outside.running)
            let taken = try await agent.next()
            XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
            XCTAssertTrue(taken["error"]?["message"]?.string?.contains(words) == true, "\(taken)")
            XCTAssertNil(taken["error"]?["data"])
            model.tellOutside(.goOn)
        }
        guard case .step(_, .interrupted)? = steps.last else { return XCTFail("\(steps)") }
        let next = try await answer("observe")
        XCTAssertNotNil(next["ok"])
    }

    /// The app hears of these without an input of the person, so it tells the helper, which answers a moment later.
    func testABatchThatEndsWithTheConsentSaysHowFarItGot() async throws {
        try await start()
        defaults.set(true, forKey: AppModel.consentKey)
        let ends: [(String, String, () -> Void)] = [
            ("HUMAN_TAKEOVER", "pressed \(L("bar.stop")) during batch", { self.model.tellOutside(.stop) }),
            ("HUMAN_TAKEOVER", "took over the phone during batch", { self.model.openAgent() }),
            ("UNKNOWN_OUTCOME", "broke during batch", { self.model.disconnect() }),
        ]
        for (code, words, end) in ends {
            try await admit()
            agent.call("batch", #"{"fake":"hold","data":{"step":3,"steps":4}}"#)
            try await until("running") { self.model.outside.running != nil }
            end()
            XCTAssertNil(model.outside.running, "without waiting for the helper")
            let ended = try await agent.next()
            XCTAssertEqual(ended["error"]?["code"]?.string, code, "\(ended)")
            let message = try XCTUnwrap(ended["error"]?["message"]?.string)
            XCTAssertTrue(message.contains(words) && message.contains("It was at step 3 of 4"), message)
            XCTAssertNotEqual(steps.last, .step(OutsideStep(tool: "batch", args: [:]), .running))
            model.closeAgent()
            model.tellOutside(.stop)
            agent.hangUp()
            try await until("left") { self.model.agentClients.isEmpty }
            agent = try await connect("claude-code")
        }
    }

    /// The person sits in the terminal of the agent, so this window is not the active one. The first click must do
    /// more than activate it.
    func testTheFirstClickFromAnotherAppTakesOverAndCounts() async throws {
        try await start()
        let window = openWindow()
        defer { window.close() }
        try await until("screen") { (self.model.screen?.bounds.width ?? 0) > 100 }
        try clickPicture(in: window)
        var c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("touch") }, [], "without an agent it only brings the window to the front")
        try await admit(.view)
        agent.call("observe", #"{"fake":"hold"}"#)
        try await until("running") { self.model.outside.running != nil }
        try clickPicture(in: window)
        XCTAssertEqual(model.outside.state, .paused(asked: false))
        let taken = try await agent.next()
        XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
        c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("touch") }, ["touch.down", "touch.up"])
        try clickPicture(in: window)
        c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("touch") }.count, 2, "nobody has the phone any more")
    }

    func testEveryInputOfThePersonTakesOverButNotAModifierAlone() async throws {
        try await start()
        try await admit()
        clipboard.clearContents(); clipboard.setString("hello", forType: .string)
        model.keyDown(0xE1); model.keyUp(0xE1)
        model.scroll(.began, dx: 0, dy: 1, anchor: .init(x: 0.5, y: 0.5), viewSize: .init(width: 300, height: 600))
        model.scroll(.changed, dx: 0, dy: 2, anchor: .init(x: 0.5, y: 0.5), viewSize: .init(width: 300, height: 600))
        XCTAssertEqual(model.outside.state, .active, "a palm on the trackpad")
        model.scroll(.cancelled, dx: 0, dy: 0, anchor: .init(x: 0.5, y: 0.5), viewSize: .init(width: 300, height: 600))
        let inputs: [(String, () -> Void)] = [
            ("click", { _ = self.model.humanDown(at: .init(x: 0.1, y: 0.1)); self.model.humanUp(at: .init(x: 0.1, y: 0.1)) }),
            ("key", { self.model.keyDown(4); self.model.keyUp(4) }),
            ("shortcut", { self.model.chord([0xE3], 4) }),
            ("paste", { self.model.pasteToPhone() }),
            ("button", { self.model.press(.home) }),
            ("scroll", {
                self.model.scroll(.began, dx: 0, dy: 1, anchor: .init(x: 0.5, y: 0.5), viewSize: .init(width: 300, height: 600))
                self.model.scroll(.changed, dx: 0, dy: 30, anchor: .init(x: 0.5, y: 0.5), viewSize: .init(width: 300, height: 600))
                self.model.scroll(.ended, dx: 0, dy: 0, anchor: .init(x: 0.5, y: 0.5), viewSize: .init(width: 300, height: 600))
            }),
        ]
        for (name, input) in inputs {
            let before = commands().count
            input()
            XCTAssertEqual(model.outside.state, .paused(asked: false), name)
            try await until("\(name) arrived") { self.commands().count > before }
            model.tellOutside(.goOn)
            XCTAssertEqual(model.outside.state, .active, name)
        }
    }

    func testAResultThatIsAlreadyOnItsWayIsNotSent() async throws {
        try await start()
        try await admit()
        agent.call("observe", #"{"fake":"late"}"#)
        try await until("running") { self.commands().last == "agent.call.observe.1" }
        _ = model.humanDown(at: .init(x: 0.5, y: 0.5)); model.humanUp(at: .init(x: 0.5, y: 0.5))
        let taken = try await agent.next()
        XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
        model.tellOutside(.goOn)
        try await Task.sleep(for: .milliseconds(400))
        let next = try await answer("phone_status")
        XCTAssertEqual(next["id"], 3, "nothing in between")
        XCTAssertFalse("\(next)".contains("SECRET"))
    }

    /// The picture is encoded beside the main thread. A click in that moment still keeps it here.
    func testAPictureThatIsAlreadyTakenIsNotSent() async throws {
        try await start()
        try await admit()
        source.noise(1170, 2532)
        agent.call("observe", #"{"image":true}"#)
        try await until("running") { self.model.outside.running != nil }
        let id = try XCTUnwrap(model.outside.running?.id)
        model.outsideResult(id, 1, .done([:], text: "SECRET"))
        XCTAssertNotNil(model.outside.running, "the picture is not ready yet")
        _ = model.humanDown(at: .init(x: 0.5, y: 0.5)); model.humanUp(at: .init(x: 0.5, y: 0.5))
        let taken = try await agent.next()
        XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
        XCTAssertNil(taken["image"])
        try await Task.sleep(for: .milliseconds(300))
        let next = try await answer("phone_status")
        XCTAssertEqual(next["id"], 3)
    }

    func testCancellingEndsTheActionWithItsNumber() async throws {
        try await start()
        try await admit()
        let id = agent.call("tap", #"{"fake":"hold"}"#)
        try await until("running") { self.model.outside.running != nil }
        agent.send(#"{"t":"cancel","id":\#(id)}"#)
        let next = try await answer("observe")
        XCTAssertEqual(next["id"], .number(Double(id + 1)))
        XCTAssertEqual(agentCommands().suffix(2), ["agent.start.2.act", "agent.call.observe.2"])
        XCTAssertEqual(steps.first?.text, "Look at the screen")
        XCTAssertTrue(steps.contains { $0.text == "Tap — interrupted" }, "\(steps.map(\.text))")
        XCTAssertEqual(model.outsideCalls.count, 0)
    }

    func testTheFingerOfTheAgentIsDrawnAndLeavesWithTheClick() async throws {
        try await start()
        let window = openWindow()
        defer { window.close() }
        try await until("screen") { (self.model.screen?.bounds.width ?? 0) > 100 }
        try await admit()
        let answer = try await answer("tap", #"{"at":{"x":0.25,"y":0.75}}"#)
        XCTAssertEqual(answer["ok"]?["changed"], true)
        let finger = try XCTUnwrap(model.screen?.layer?.sublayers?.first?.sublayers?.compactMap { $0 as? FingerLayer }.first)
        let picture = try XCTUnwrap(model.screen).bounds.insetBy(dx: 6, dy: 6)
        XCTAssertEqual(finger.position.x, picture.width * 0.25, accuracy: 1)
        XCTAssertEqual(finger.position.y, picture.height * 0.75, accuracy: 1)
    }

    // MARK: Standby

    func testAfterThreeMinutesItDoesNotLookAndComesBackByItself() async throws {
        try await start()
        try await admit()
        passes(181)
        XCTAssertEqual(model.outside.state, .standby(touched: false))
        XCTAssertEqual(model.outside.glow, 0)
        XCTAssertTrue(model.outside.isAdmitted)
        try await until("rests") { self.agentCommands().last == "agent.call.rest.1" }
        XCTAssertEqual(rests(), [[:]], "what the agent has seen still counts")
        let back = try await answer("tap")
        XCTAssertEqual(back["ok"]?["sent"], true)
        XCTAssertEqual(agentCommands().suffix(2), ["agent.start.2.act", "agent.call.tap.2"])
        XCTAssertEqual(notes, [.connected(.act), .standby, .resumed])
    }

    func testAPhoneThatWasUsedMeanwhileAsksThePersonFirst() async throws {
        try await start()
        try await admit()
        passes(181)
        _ = model.humanDown(at: .init(x: 0.5, y: 0.5)); model.humanUp(at: .init(x: 0.5, y: 0.5))
        XCTAssertFalse(model.showsPausedPill, "nothing shows while it stands by")
        XCTAssertEqual(model.outside.state, .standby(touched: true))
        var called: [String] = []
        model.appIsInFront = { false }
        model.callPerson = { title, _ in called.append(title) }
        agent.call("observe")
        try await until("asks") { self.model.outside.state == .paused(asked: true) }
        XCTAssertEqual(called, ["“claude-code” wants to go on"])
        XCTAssertTrue(model.showsPausedPill)
        let before = agentCommands().count
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertEqual(agentCommands().count, before, "nothing is read before the person says so")
        model.tellOutside(.goOn)
        let answer = try await agent.next()
        XCTAssertNotNil(answer["ok"])
    }

    // MARK: Skydive

    func testOpeningSkydivePausesTheAgentAndKeepsItOut() async throws {
        try await start()
        try await admit()
        agent.call("tap", #"{"fake":"hold"}"#)
        try await until("running") { self.model.outside.running != nil }
        defaults.set(true, forKey: AppModel.consentKey)
        model.openAgent()
        XCTAssertNotEqual(model.bar.state, .closed)
        XCTAssertEqual(model.outside.state, .paused(asked: false))
        let cutShort = try await agent.next()
        XCTAssertEqual(cutShort["error"]?["code"], "HUMAN_TAKEOVER")
        XCTAssertTrue(cutShort["error"]?["message"]?.string?.contains("may or may not have reached the phone") == true)
        XCTAssertEqual(steps.last?.text, "Tap — interrupted")
        try await until("starts") { self.commands().contains { $0.hasPrefix("skydive.start") } }
        let c = commands()
        XCTAssertLessThan(c.lastIndex(of: "agent.stop")!, c.lastIndex { $0.hasPrefix("skydive.start") }!)
        let still = try await answer("observe")
        XCTAssertEqual(still["error"]?["code"], "DEVICE_BUSY")
        model.closeAgent()
        let paused = try await answer("observe")
        XCTAssertEqual(paused["error"]?["code"], "HUMAN_TAKEOVER")
        model.tellOutside(.goOn)
        let back = try await answer("observe")
        XCTAssertNotNil(back["ok"])
    }

    /// The strip stands where the Skydive button was, and what is missing is shown at that place.
    func testSkydiveSaysWhatIsMissingWhileAnAgentIsThere() async throws {
        try await start()
        let window = openWindow()
        defer { window.close() }
        try await until("screen") { (self.model.screen?.bounds.width ?? 0) > 100 }
        try await admit()
        func popovers() -> Int { NSApp.windows.count { $0.isVisible && String(describing: type(of: $0)).contains("Popover") } }
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertEqual(popovers(), 0)
        model.macOSRunsSkydive = { false }
        model.openAgent()
        XCTAssertEqual(model.gate, .macOS)
        try await until("explains") { popovers() == 1 }
        XCTAssertEqual(model.outside.state, .active, "Skydive did not start, so nothing changed for the agent")
        model.gate = nil
        try await until("gone") { popovers() == 0 }
    }

    // MARK: ask_human

    func testThePersonHelpsAndTheAgentGoesOn() async throws {
        try await start()
        try await admit(.view)
        var called: [String] = []
        model.appIsInFront = { false }
        model.callPerson = { title, detail in called.append("\(title): \(detail)") }
        agent.call("ask_human", #"{"reason":"Enter the passcode"}"#)
        try await until("card") { if case .handedOver = self.model.outside.state { true } else { false } }
        XCTAssertEqual(called, ["“claude-code” needs you: Enter the passcode"])
        try await until("rests") { self.rests() == [["handed_over": true]] }
        XCTAssertEqual(model.outside.glow, 0)
        passes(51)
        let waiting = try await agent.next()
        XCTAssertEqual(waiting["ok"]?["state"], "waiting")
        let id = try XCTUnwrap(waiting["ok"]?["handoff_id"]?.string)
        let look = try await answer("observe")
        XCTAssertEqual(look["error"]?["code"], "CONSENT_PENDING")
        _ = model.humanDown(at: .init(x: 0.5, y: 0.5)); model.humanUp(at: .init(x: 0.5, y: 0.5))
        guard case .handedOver = model.outside.state else { return XCTFail("that was no takeover") }
        agent.call("ask_human", #"{"handoff_id":"\#(id)"}"#)
        try await until("waits") { self.model.outsideCalls.count == 1 }
        model.tellOutside(.handoffDone)
        let done = try await agent.next()
        XCTAssertEqual(done["ok"], ["state": "done", "handoff_id": .string(id)])
        let after = try await answer("observe")
        XCTAssertNotNil(after["ok"])
        XCTAssertEqual(notes, [.connected(.view), .askedForHelp, .helpDone])
    }

    /// How much of the picture takes no click because something lies over it.
    private func covered(_ window: NSWindow) throws -> Double {
        window.contentView!.layoutSubtreeIfNeeded()
        let screen = try XCTUnwrap(model.screen)
        let picture = screen.bounds.insetBy(dx: PhoneScreenNSView.slop, dy: PhoneScreenNSView.slop)
        let free = (0..<200).filter { row in
            let place = CGPoint(x: picture.midX, y: picture.minY + picture.height * (Double(row) + 0.5) / 200)
            return window.contentView?.hitTest(screen.convert(place, to: nil)) === screen
        }
        return 1 - Double(free.count) / 200
    }

    /// What the person has to do may lie below the card.
    func testTheHelpCardMakesRoomWithTheFirstClick() async throws {
        try await start()
        let window = openWindow(Metrics.windowMin)
        defer { window.close() }
        try await until("screen") { (self.model.screen?.bounds.width ?? 0) > 100 }
        try await admit()
        let args = #"{"reason":"\#(String(repeating: "Enter the passcode of the phone. ", count: 9))"}"#
        struct NoCard: Error {}
        func handoff() throws -> OutsideAgent.Handoff {
            guard case .handedOver(let handoff) = model.outside.state else { throw NoCard() }
            return handoff
        }
        func click() { _ = model.humanDown(at: .init(x: 0.5, y: 0.9)); model.humanUp(at: .init(x: 0.5, y: 0.9)) }
        agent.call("ask_human", args)
        try await until("card") { (try? handoff()) != nil }
        try await until("open") { try! self.covered(window) > 0.4 }
        click()
        try await until("one line") { try! self.covered(window) < 0.15 }
        XCTAssertGreaterThan(try covered(window), 0.03, "it is still there")
        model.foldOrUnfold(try handoff())
        try await until("open again") { try! self.covered(window) > 0.4 }
        click()
        try await Task.sleep(for: .milliseconds(400))
        XCTAssertGreaterThan(try covered(window), 0.4, "the person wants to read it")
        model.foldOrUnfold(try handoff())
        try await until("one line again") { try! self.covered(window) < 0.15 }
        model.tellOutside(.handoffDone)
        _ = try await agent.next()
        agent.call("ask_human", args)
        try await until("another card") { (try? handoff()) != nil }
        try await until("open for the new one") { try! self.covered(window) > 0.4 }
        model.foldOrUnfold(try handoff())
        try await until("before the first click") { try! self.covered(window) < 0.15 }
        XCTAssertFalse(try handoff().touched)
    }

    // MARK: Trouble

    func testAHelperThatDiesDuringAnActionIsReportedAndTheConsentStays() async throws {
        try await start()
        try await admit()
        agent.call("tap", #"{"fake":"crash"}"#)
        let unknown = try await agent.next()
        XCTAssertEqual(unknown["error"]?["code"], "UNKNOWN_OUTCOME")
        let meanwhile = try await answer("observe")
        XCTAssertTrue(meanwhile["ok"] != nil || meanwhile["error"]?["code"] == "PHONE_NOT_READY", "\(meanwhile)")
        try await until("back") { self.model.control == .ready }
        XCTAssertEqual(model.outside.state, .active)
        let back = try await answer("observe")
        XCTAssertNotNil(back["ok"])
    }

    /// The helper says `agent.revoked`, the result and `control closed`, in this order. Nobody touched anything.
    func testATouchConnectionThatDropsIsNotThePerson() async throws {
        try await start()
        try await admit()
        for (round, (tool, code)) in [("tap", "UNKNOWN_OUTCOME"), ("observe", "PHONE_NOT_READY")].enumerated() {
            let answer = try await answer(tool, #"{"fake":"cut"}"#)
            XCTAssertEqual(answer["error"]?["code"], .string(code))
            try await until("noticed") { self.model.control != .ready }
            XCTAssertEqual(model.outside.state, .active)
            XCTAssertEqual(model.outside.glow, 0)
            XCTAssertFalse(model.showsPausedPill)
            try await until("back") { self.model.control == .ready }
            let back = try await self.answer("observe")
            XCTAssertNotNil(back["ok"])
            XCTAssertEqual(agentCommands().suffix(2), ["agent.start.\(round + 2).act", "agent.call.observe.\(round + 2)"])
        }
        XCTAssertEqual(notes, [.connected(.act)])
    }

    func testTheFingerOfTheAgentGoesWithTheHelper() async throws {
        try await start()
        let window = openWindow()
        defer { window.close() }
        try await until("screen") { (self.model.screen?.bounds.width ?? 0) > 100 }
        try await admit()
        let finger = try XCTUnwrap(model.screen?.layer?.sublayers?.first?.sublayers?.compactMap { $0 as? FingerLayer }.first)
        agent.call("swipe", #"{"fake":"drag"}"#)
        try await until("pressed") { finger.opacity == 1 }
        let unknown = try await agent.next()
        XCTAssertEqual(unknown["error"]?["code"], "UNKNOWN_OUTCOME")
        try await until("back") { self.model.control == .ready }
        XCTAssertEqual(finger.opacity, 0, "nothing presses on the phone any more")
    }

    /// The agent would try again and again if the phone counted as ready.
    func testTheStatusRemembersWhatIsWrongWithTheRunner() async throws {
        set("FAKE_RUNNER", "RUNNER_REQUIRED")
        try await start()
        let refusal = try await answer("observe")
        XCTAssertEqual(refusal["error"]?["code"], "RUNNER_REQUIRED")
        let status = try await answer("phone_status")
        XCTAssertEqual(status["ok"]?["mirrored"], true); XCTAssertEqual(status["ok"]?["ready"], false)
        XCTAssertTrue(status["ok"]?["problem"]?.string?.contains("fake RUNNER_REQUIRED") == true, "\(status)")
        XCTAssertTrue(status["text"]?.string?.contains("not ready. fake RUNNER_REQUIRED") == true, "\(status)")
        let list = try await answer("list_phones")
        XCTAssertEqual(list["ok"]?.array?.first?["ready"], false)
        let before = agentCommands().count
        _ = try await answer("observe")
        XCTAssertEqual(agentCommands().count, before + 1, "asks the helper again")
        model.disconnect()
        model.connect("DEMO-0001")
        try await until("back") { self.model.control == .ready }
        let anew = try await answer("phone_status")
        XCTAssertEqual(anew["ok"]?["ready"], true, "nobody knows it of this connection yet")
    }

    func testAnswersOfTheHelperCorrectTheStatus() async throws {
        try await start()
        try await admit()
        _ = try await answer("observe", #"{"fake":"RUNNER_FAILED"}"#)
        let broken = try await answer("phone_status")
        XCTAssertEqual(broken["ok"]?["ready"], false)
        _ = try await answer("tap", #"{"fake":"NOT_FOUND"}"#)
        let still = try await answer("phone_status")
        XCTAssertEqual(still["ok"]?["ready"], false)
        _ = try await answer("observe")
        let fine = try await answer("phone_status")
        XCTAssertEqual(fine["ok"]?["ready"], true)
    }

    /// Lists, logs and crash reports come over another way, so they say nothing about the Runner.
    func testOnlyALookAtTheScreenShowsThatTheRunnerWorksAgain() async throws {
        try await start()
        try await admit()
        func isReady() async throws -> JSON? { try await answer("phone_status")["ok"]?["ready"] }
        let blind = [("list_apps", "{}"), ("read_logs", #"{"app":"Shop"}"#), ("crash_logs", "{}"),
                     ("batch", #"{"steps":[{"tool":"list_apps","args":{}}]}"#)]
        // As `finished` in flow/batch.rs writes it: without `screen` nobody could read it.
        let batch = #"{"steps":[{"tool":"list_apps","args":{}}],"fake":"step","answer":{"ok":{"steps":[],"screen":{}},"text":"Done."}}"#
        for (tool, args) in [("observe", "{}"), ("stop_app", #"{"name":"Shop"}"#), ("batch", batch)] {
            _ = try await answer("observe", #"{"fake":"RUNNER_FAILED"}"#)
            for (tool, args) in blind {
                let done = try await answer(tool, args)
                XCTAssertNotNil(done["ok"], "\(done)")
                let ready = try await isReady()
                XCTAssertEqual(ready, false, tool)
            }
            let before = agentCommands().count
            agent.call(tool, args)
            try await until("sent") { self.agentCommands().count == before + 1 }
            if tool == "batch" { model.send(.text("mark-next")) }
            let done = try await agent.next()
            XCTAssertNotNil(done["ok"], "\(done)")
            let ready = try await isReady()
            XCTAssertEqual(ready, true, tool)
        }
    }

    /// The question before the card only finds out whether the Runner is installed.
    func testANewCardSaysNothingAboutARunnerThatDoesNotStart() async throws {
        try await start()
        try await admit()
        for (code, isReady) in [("RUNNER_FAILED", false), ("RUNNER_REQUIRED", true), ("RUNNER_OUTDATED", true)] {
            _ = try await answer("observe", #"{"fake":"\#(code)"}"#)
            model.tellOutside(.stop)
            _ = try await answer("observe")
            let other = try await connect("codex")
            agent.call("observe")
            try await until("card") { self.model.outside.state == .asking }
            other.call("phone_status")
            let status = try await other.next()
            XCTAssertEqual(status["ok"]?["ready"], .bool(isReady), "\(code) \(status)")
            other.hangUp()
            model.tellOutside(.allow(.act))
            _ = try await agent.next()
            let fine = try await answer("phone_status")
            XCTAssertEqual(fine["ok"]?["ready"], true, "\(code) \(fine)")
        }
    }

    func testABrokenHelperDoesNotCloseTheDoor() async throws {
        set("FAKE_PROTOCOL", "2")
        try await start(live: false)
        let status = try await answer("phone_status")
        XCTAssertEqual(status["ok"]?["ready"], false)
        XCTAssertTrue(status["text"]?.string?.contains("Restart") == true)
    }

    func testQuittingHangsUpAndLiftsWhatTheAgentHolds() async throws {
        try await start()
        try await admit()
        agent.call("tap", #"{"fake":"hold"}"#)
        try await until("running") { self.model.outside.running != nil }
        await withCheckedContinuation { done in model.shutDown { done.resume() } }
        XCTAssertFalse(FileManager.default.fileExists(atPath: door))
        let isHungUp = await agent.isHungUp()
        XCTAssertTrue(isHungUp)
        let c = commands()
        XCTAssertLessThan(c.lastIndex(of: "agent.stop")!, c.lastIndex(of: "EOF")!)
        XCTAssertThrowsError(try AgentClient(door))
    }

    func testABatchIsAnsweredBeforeTheAppIsGone() async throws {
        try await start()
        try await admit()
        agent.call("batch", #"{"fake":"hold","data":{"step":3,"steps":4}}"#)
        try await until("running") { self.model.outside.running != nil }
        await withCheckedContinuation { done in model.shutDown { done.resume() } }
        let quit = try await agent.next()
        XCTAssertEqual(quit["error"]?["code"], "HUMAN_TAKEOVER", "\(quit)")
        XCTAssertTrue(quit["error"]?["message"]?.string?.contains("quit AgentMobile or pressed \(L("bar.stop")) during batch") == true, "\(quit)")
    }

    func testADemoStaysAwayFromTheRealSocket() async throws {
        unsetenv("AGENT_MOBILE_MCP_SOCKET")
        try await launch("--demo")
        XCTAssertNil(model.agentSocket)
    }

    // MARK: Words

    func testTheLogNamesActionsAndNeverWhatIsOnTheScreen() async throws {
        try await start()
        try await admit()
        let calls = [("tap_text", #"{"text":"Private Label"}"#), ("type_text", #"{"text":"hunter2","secret":true}"#),
                     ("open_url", #"{"url":"https://user:pw@example.com/token?x=1"}"#), ("open_url", #"{"url":"weixin://dl/chat?secret"}"#),
                     ("open_url", #"{"url":"no link at all"}"#), ("press", #"{"key":"home"}"#), ("scroll", #"{"show":"above"}"#),
                     ("batch", #"{"steps":[{"tool":"tap_text","args":{"text":"Private Label"}},{"tool":"type_text","text":"hunter2"}]}"#),
                     ("swipe", #"{"fake":"NOT_FOUND"}"#), ("something_new", #"{"text":"hunter2"}"#)]
        for (tool, args) in calls { _ = try await answer(tool, args) }
        XCTAssertEqual(steps.dropFirst().map(\.text), ["Tap", "Type text", "Open a link: example.com", "Open a link: weixin:", "Open a link",
                                                       "Home", "Scroll up", "Several steps: Tap, Type text", "Swipe — failed", "Another tool — failed"])
        XCTAssertEqual(steps.map(\.isProblem).filter { $0 }.count, 2)
        let text = model.activity.plainText
        for secret in ["Private", "hunter2", "pw", "token", "chat"] { XCTAssertFalse(text.contains(secret), text) }
        for entry in model.activity.entries { XCTAssertNotNil(NSImage(systemSymbolName: entry.kind.symbol, accessibilityDescription: nil), entry.kind.symbol) }
    }

    /// The row is the only place where a person sees them.
    func testALongBatchNamesEverySiteThatItOpensAndSaysHowMuchIsMissing() {
        func title(_ steps: [JSON]) -> String { OutsideStep(tool: "batch", args: ["steps": .array(steps)]).finishedTitle }
        func open(_ site: String) -> JSON { ["tool": "open_url", "args": ["url": .string("https://\(site)/secret")]] }
        let key: JSON = ["tool": "press", "args": ["key": "volume_up"]]
        let (press, link) = ("Press key", { (site: String) in "Open a link: \(site)" })
        let ten = Array(repeating: press, count: 10)
        func row(_ parts: [String]) -> String { "Several steps: " + parts.joined(separator: ", ") }
        XCTAssertEqual(title([]), "Several steps")
        XCTAssertEqual(title([key]), row([press]))
        XCTAssertEqual(title(Array(repeating: key, count: 10)), row(ten))
        XCTAssertEqual(title(Array(repeating: key, count: 11)), row(ten + ["+1"]))
        XCTAssertEqual(title(Array(repeating: key, count: 10) + [open("pay.example")]), row(ten + [link("pay.example")]))
        XCTAssertEqual(title(Array(repeating: key, count: 12) + [open("pay.example"), key, open("b.example"), key]),
                       row(ten + [link("pay.example"), link("b.example"), "+4"]))
        XCTAssertEqual(title([open("a.example")] + Array(repeating: key, count: 9) + [["tool": "open_url", "url": "https://b.example/x"]]),
                       row([link("a.example")] + ten.dropLast() + [link("b.example")]), "a step without `args`")
        XCTAssertEqual(title(Array(repeating: open("a.example"), count: 500)), row(Array(repeating: link("a.example"), count: 10) + ["+490"]),
                       "the same site once more says nothing new")
    }

    /// The row is made on the main thread, also for an agent that nobody has allowed anything yet. One line on the socket
    /// has room for 20,000 links.
    func testABatchOfAnyLengthFillsAShortRowInAShortTime() {
        func open(_ number: Int) -> JSON { ["tool": "open_url", "args": ["url": .string("https://\(number).example/x")]] }
        func batch(_ steps: [JSON]) -> JSON { ["tool": "batch", "args": ["steps": .array(steps)]] }
        func title(_ steps: [JSON]) -> String { OutsideStep(tool: "batch", args: ["steps": .array(steps)]).finishedTitle }
        func row(_ count: Int) -> String { "Several steps: " + (0..<count).map { "Open a link: \($0).example" }.joined(separator: ", ") }
        XCTAssertEqual(title((0..<100).map(open)), row(100))
        XCTAssertEqual(title((0..<101).map(open)), row(100) + ", +1")
        let many = (0..<20_000).map(open)
        let start = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)
        XCTAssertEqual(title(many), row(100) + ", +19900")
        XCTAssertLessThan(Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - start) / 1e9, 2)
        let nested = batch(Array(repeating: batch(Array(many.prefix(100))), count: 10))
        XCTAssertEqual(title([nested, open(1)]), "Several steps: Several steps, Open a link: 1.example", "the helper refuses a batch in a batch")
    }

    /// Nobody was asked before it, so this is where the person sees which site it was. What browsers make of these links
    /// was read off the URL parser of node.
    func testTheLogNamesTheSiteThatABrowserOpens() {
        let long = String(repeating: "good.example.", count: 8) + "evil.example"
        let sites = [
            "https:/evil.example/x": "evil.example", "https:evil.example/x": "evil.example", #"https:\\evil.example/x"#: "evil.example",
            "https:///evil.example": "evil.example", #"https://evil.example\.good.example/"#: "evil.example",
            #"https://evil.example\@good.example/x"#: "evil.example", "https://good.example@evil.example/": "evil.example",
            "https://a@b@evil.example:8443/x": "evil.example", "HTTPS://Evil.Example?a@good.example": "evil.example",
            "https://evil.example#@good.example": "evil.example", "https://%65vil.example/": "evil.example",
            "https://[::1]:80/x": "[::1]", "https:foo:": "foo", "https://": "https:", "http:": "http:", "https://%": "%",
            "weixin://dl/chat": "weixin:", "my-app+1:secret": "my-app+1:",
            "https://\(long)/x": "…" + long.suffix(59),
        ]
        for (link, site) in sites {
            XCTAssertEqual(OutsideStep(tool: "open_url", args: ["url": .string(link)]).finishedTitle, L("outside.detail", L("outside.done.open_url"), site), link)
        }
        for link in ["my secret: 1234", "no link", ":", "", "密码:1234"] {
            XCTAssertEqual(OutsideStep(tool: "open_url", args: ["url": .string(link)]).finishedTitle, L("outside.done.open_url"), link)
        }
    }

    func testLookingAgainAndAgainFillsOneRow() async throws {
        try await start()
        try await admit()
        for _ in 0..<5 { _ = try await answer("observe") }
        _ = try await answer("tap")
        _ = try await answer("observe")
        XCTAssertEqual(steps.map(\.text), ["Look at the screen", "Tap", "Look at the screen"])
    }
}
