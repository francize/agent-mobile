import AVFoundation
import XCTest
@testable import AgentMobile
@testable import MirrorKit

final class AgentTests: AppTestCase {
    private func open(_ agent: String = "ready") async throws {
        set("FAKE_AGENT", agent)
        try await launch("--demo-ai")
        try await until("bar ready") { if case .ready = self.model.bar.state { true } else { false } }
        // The source is static; frames repeat from the encoder.
        try await until("video") { self.commands().contains("video.1") }
    }
    func testStartCarriesTheEncoderSizeAndComesBeforeVideo() async throws {
        try await open()
        let c = commands()
        let start = c.firstIndex { $0.hasPrefix("skydive.start.") }!
        XCTAssertLessThan(start, c.firstIndex(of: "video.1")!)
        let size = c[start].dropFirst("skydive.start.".count).split(separator: "x").map { Int($0)! }
        XCTAssertEqual(size.max(), 1056)
        XCTAssertEqual(model.focus, .bar)
    }
    func testHumanTouchPausesBeforeTheTouchAndStopsVideo() async throws {
        try await open("acting")
        try await until("acting") { if case .acting = self.model.bar.state { true } else { false } }
        XCTAssertEqual(model.bar.glow, 0.9)
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5)))
        XCTAssertEqual(model.bar.state, .paused)
        XCTAssertEqual(model.bar.glow, 0)
        XCTAssertFalse(model.isEncoding)
        let c = try await flush()
        XCTAssertEqual(c.firstIndex(of: "skydive.pause")! + 1, c.firstIndex(of: "touch.down")!)
        model.openAgent()
        XCTAssertTrue(model.isEncoding)
        try await until("resize") { self.commands().contains { $0.hasPrefix("skydive.resize") } }
        XCTAssertLessThan(commands().firstIndex(of: "skydive.resume")!, commands().firstIndex { $0.hasPrefix("skydive.resize") }!)
        XCTAssertEqual(commands().filter { $0.hasPrefix("skydive.start") }.count, 1)
    }
    /// While Skydive works the person often reads something in another app.
    func testTheFirstClickFromAnotherAppTakesOverWhileTheAIActs() async throws {
        try await open("acting")
        let window = openWindow()
        defer { window.close() }
        try await until("screen") { (self.model.screen?.bounds.width ?? 0) > 100 && self.model.agentIsBusy }
        try clickPicture(in: window)
        XCTAssertEqual(model.bar.state, .paused)
        let c = try await flush()
        XCTAssertEqual(c.suffix(3), ["skydive.pause", "touch.down", "touch.up"])
    }
    func testSubmitSendsTrimmedTextOnceAndLogsIt() async throws {
        try await open()
        model.prompt = "  "
        model.submitPrompt()
        XCTAssertEqual(model.prompt, "  ")
        model.prompt = " open Settings "
        model.submitPrompt()
        XCTAssertEqual(model.prompt, "")
        XCTAssertEqual(model.bar.state, .working)
        try await until("done") { self.model.bar.state == .ready(.done) }
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("skydive.text") }, ["skydive.text.open Settings"])
        let kinds = model.activity.entries.map(\.kind)
        XCTAssertEqual(kinds, [.connected, .prompt("open Settings"), .action(.scrollDown, .done), .action(.stop, .done)])
    }
    func testCloseStopsEverything() async throws {
        try await open()
        model.closeAgent()
        XCTAssertEqual(model.bar.state, .closed)
        XCTAssertFalse(model.isEncoding)
        let c = try await flush()
        XCTAssertEqual(c.last, "skydive.stop")
        XCTAssertEqual(model.focus, .none)
    }
    func testEscape() async throws {
        try await open()
        model.prompt = "x"
        XCTAssertTrue(model.escape()); XCTAssertEqual(model.prompt, ""); XCTAssertEqual(model.bar.state, .ready(nil))
        model.agent(.submit("go"))
        XCTAssertTrue(model.escape()); XCTAssertEqual(model.bar.state, .ready(nil))
        let c = try await flush()
        XCTAssertTrue(c.contains("skydive.halt"))
        XCTAssertTrue(model.escape()); XCTAssertEqual(model.bar.state, .closed)
        XCTAssertFalse(model.escape(), "closed bar leaves Esc alone")
    }
    func testMicClickTogglesAndHoldIsPushToTalk() async throws {
        try await open()
        model.micPressed(); model.micReleased()
        try await until("listening") { self.model.bar.state == .listening }
        model.micPressed(); model.micReleased()
        try await until("off") { self.model.bar.state == .ready(nil) }
        model.micPressed()
        try await until("talking") { self.model.bar.state == .listening }
        try await Task.sleep(for: .milliseconds(300))
        model.micReleased()
        try await until("released") { self.model.bar.state == .ready(nil) }
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("mic") }, ["mic.on", "mic.off", "mic.on", "mic.off"])
    }
    func testServiceErrorAndRetry() async throws {
        set("FAKE_AGENT", "error:network")
        try await launch("--demo-ai")
        try await until("failed") { if case .failed(let e) = self.model.bar.state { e.code == .network } else { false } }
        XCTAssertFalse(model.isEncoding)
        model.fixAgentError(AgentError(code: .network, message: ""))
        XCTAssertEqual(model.bar.state, .connecting)
        try await until("second start") { self.commands().filter { $0.hasPrefix("skydive.start") }.count == 2 }
    }
    /// Stop, then do it by hand: a passcode typed now must not be uploaded.
    func testATouchAfterStopEndsTheUpload() async throws {
        try await open("acting")
        try await until("acting") { if case .acting = self.model.bar.state { true } else { false } }
        XCTAssertTrue(model.escape())
        XCTAssertEqual(model.bar.state, .ready(nil)); XCTAssertTrue(model.isEncoding)
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5))); model.humanUp(at: .init(x: 0.5, y: 0.5))
        XCTAssertEqual(model.bar.state, .paused)
        XCTAssertFalse(model.isEncoding); XCTAssertEqual(model.bar.glow, 0)
        let c = try await flush()
        XCTAssertEqual(c.suffix(3), ["skydive.pause", "touch.down", "touch.up"])
    }
    /// The picture is on its way before the bar is ready.
    func testATouchWhileConnectingEndsTheUpload() async throws {
        set("FAKE_AGENT", "streaming")
        try await launch("--demo-ai")
        try await until("uploading") { self.model.bar.isStreaming }
        XCTAssertEqual(model.bar.state, .connecting)
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5))); model.humanUp(at: .init(x: 0.5, y: 0.5))
        XCTAssertEqual(model.bar.state, .paused)
        XCTAssertFalse(model.isEncoding); XCTAssertEqual(model.bar.glow, 0)
        let c = try await flush()
        XCTAssertEqual(c.suffix(3), ["skydive.pause", "touch.down", "touch.up"])
    }
    /// Between two steps of the AI the bar looks idle. Everything the user does on the phone still stops it.
    func testEveryKeyButtonAndPasteStopsAnIdleSession() async throws {
        try await open()
        clipboard.clearContents(); clipboard.setString("hi", forType: .string)
        let inputs: [(String, () -> Void)] = [
            ("key.4.down", { self.model.keyDown(4); self.model.keyUp(4) }), ("key.227.down", { self.model.chord([0xE3], 4) }),
            ("text.hi", { self.model.pasteToPhone() }), ("button.home", { self.model.press(.home) }),
        ]
        for (command, input) in inputs {
            input()
            XCTAssertEqual(model.bar.state, .paused, command)
            let c = try await flush()
            XCTAssertEqual(c.firstIndex(of: command).map { $0 - 1 }, c.lastIndex(of: "skydive.pause"), "\(command) comes after the pause")
            model.openAgent()
            try await until("ready again") { self.model.bar.state == .ready(nil) }
        }
    }
    /// ⌥ belongs to ⌥Space and to ⌥ scroll. Pressed alone it is no takeover.
    func testAModifierAloneDoesNotPauseTheAI() async throws {
        try await open("acting")
        try await until("acting") { if case .acting = self.model.bar.state { true } else { false } }
        for modifier in [0xE0, 0xE1, 0xE2] as [UInt16] { model.keyDown(modifier); model.keyUp(modifier) }
        if case .acting = model.bar.state {} else { XCTFail("\(model.bar.state)") }
        model.keyDown(0xE1); model.keyDown(4)
        XCTAssertEqual(model.bar.state, .paused, "a letter takes over")
        let c = try await flush().filter { $0.hasPrefix("key") }
        XCTAssertEqual(c.suffix(2), ["key.225.down", "key.4.down"])
    }
    /// A Mac mini without a microphone, permission granted.
    func testAMissingMicrophoneKeepsTheSessionAndNeverStartsAnother() async throws {
        set("FAKE_MIC", "missing")
        try await open()
        model.prompt = "typed before"
        model.toggleMic()
        try await until("hint") { self.model.bar.state == .ready(.noMicrophone) }
        XCTAssertTrue(model.isEncoding)
        model.appBecameActive(); model.appBecameActive()
        XCTAssertEqual(model.prompt, "typed before")
        try await until("hint gone", 5) { self.model.bar.state == .ready(nil) }
        model.submitPrompt()
        XCTAssertEqual(model.bar.state, .working)
        let c = try await flush()
        XCTAssertEqual(c.filter { $0.hasPrefix("skydive.start") }.count, 1)
        XCTAssertFalse(c.contains("skydive.stop"))
    }
    func testADeniedMicrophoneStartsAgainOnceItIsAllowed() async throws {
        try await open()
        var status = AVAuthorizationStatus.denied
        model.microphoneStatus = { status }
        model.toggleMic()
        guard case .failed(let error) = model.bar.state else { return XCTFail("\(model.bar.state)") }
        XCTAssertEqual(error.code, .microphone)
        XCTAssertFalse(model.isEncoding)
        model.appBecameActive()
        XCTAssertEqual(model.bar.state, .failed(error), "still denied")
        status = .authorized
        model.appBecameActive()
        XCTAssertEqual(model.bar.state, .connecting)
    }
    /// The picture is shared only on a click. Switching apps is none.
    func testAMicrophoneErrorOfTheServiceIsNotRetriedOnItsOwn() async throws {
        try await open()
        model.microphoneStatus = { .authorized }
        model.agent(.session(.closed(AgentError(code: .microphone, message: "x"))))
        model.appBecameActive()
        XCTAssertEqual(model.bar.state, .failed(AgentError(code: .microphone, message: "x")))
        XCTAssertFalse(model.isEncoding)
    }
    /// Smooth mice send many small steps and no phase.
    func testSmallWheelStepsAddUpToATakeover() async throws {
        try await open("acting")
        try await until("acting") { if case .acting = self.model.bar.state { true } else { false } }
        func step(_ dy: Double) { model.scroll(.wheel, dx: 0, dy: dy, anchor: CGPoint(x: 0.5, y: 0.5), viewSize: CGSize(width: 300, height: 650)) }
        for _ in 0..<4 { step(1.6); model.lastWheel -= 2 }
        XCTAssertNotEqual(model.bar.state, .paused, "steps far apart are no scroll")
        for _ in 0..<4 { step(1.6) }
        XCTAssertNotEqual(model.bar.state, .paused)
        step(1.6)
        XCTAssertEqual(model.bar.state, .paused, "far enough for a finger")
        for _ in 0..<5 { step(1.6) }
        let c = try await flush()
        XCTAssertLessThan(try XCTUnwrap(c.firstIndex(of: "skydive.pause")), try XCTUnwrap(c.firstIndex(of: "touch.down")), "the list follows")
    }
    func testScrollPalmDoesNotPauseButARealScrollDoes() async throws {
        try await open("acting")
        try await until("acting") { if case .acting = self.model.bar.state { true } else { false } }
        let view = CGSize(width: 300, height: 650), at = CGPoint(x: 0.5, y: 0.5)
        model.scroll(.began, dx: 0, dy: 0, anchor: at, viewSize: view)
        model.scroll(.changed, dx: 0, dy: 7, anchor: at, viewSize: view)
        XCTAssertNotEqual(model.bar.state, .paused)
        model.scroll(.ended, dx: 0, dy: 0, anchor: at, viewSize: view)
        XCTAssertNotEqual(model.bar.state, .paused, "the palm lifts")
        model.scroll(.began, dx: 0, dy: 0, anchor: at, viewSize: view)
        model.scroll(.changed, dx: 0, dy: 8, anchor: at, viewSize: view)
        XCTAssertEqual(model.bar.state, .paused, "far enough for a finger")
        for _ in 0..<5 { model.scroll(.changed, dx: 0, dy: 10, anchor: at, viewSize: view) }
        XCTAssertEqual(model.bar.state, .paused)
        model.scroll(.ended, dx: 0, dy: 0, anchor: at, viewSize: view)
        let c = try await flush()
        XCTAssertLessThan(c.firstIndex(of: "skydive.pause")!, c.firstIndex(of: "touch.down")!)
        XCTAssertEqual(c.last, "touch.up")
    }
    // MARK: Gates
    func testGateOrderTouchSignInConsent() async throws {
        set("FAKE_ACCOUNT", "0"); set("FAKE_CONTROL", "ddi_missing")
        try await launch("--demo", live: false)
        try await until("view only") { self.model.status == .viewOnly(.ddiMissing) }
        model.openAgent()
        XCTAssertEqual(model.gate, .touch)
        model.controlChanged(.ready)
        model.openAgent()
        XCTAssertEqual(model.gate, .signIn)
        try await until("consent after sign-in") { self.model.gate == .consent }
        XCTAssertEqual(model.bar.state, .closed)
        XCTAssertFalse(commands().contains { $0.hasPrefix("skydive.start") })
        model.giveConsent()
        XCTAssertNil(model.gate)
        XCTAssertEqual(model.bar.state, .connecting)
        model.closeAgent()
        model.openAgent()
        XCTAssertNil(model.gate, "consent is asked once")
        XCTAssertEqual(model.bar.state, .connecting)
    }
    /// On macOS 15 everything except the AI works. Nothing is asked before the version is known to be enough.
    func testAnOldMacOSIsToldToUpgradeAndStillMirrors() async throws {
        set("FAKE_ACCOUNT", "0")
        try await launch("--demo")
        model.macOSRunsSkydive = { false }
        model.openAgent()
        XCTAssertEqual(model.gate, .macOS)
        XCTAssertEqual(model.bar.state, .closed)
        model.gate = nil
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5))); model.humanUp(at: .init(x: 0.5, y: 0.5))
        let c = try await flush()
        XCTAssertEqual(c.suffix(2), ["touch.down", "touch.up"])
        XCTAssertFalse(c.contains { $0.hasPrefix("skydive") }, "no sign-in and no session")
        XCTAssertFalse(SkydiveRequirement.isMet(.init(majorVersion: 15, minorVersion: 7, patchVersion: 0)))
    }
    /// Only touch that is unavailable has a message above the phone. While it connects, waiting is enough.
    func testTheTouchGateSaysWhatIsTrueAndGoesAway() async throws {
        set("FAKE_CONTROL", "connecting")
        try await launch("--demo", live: false)
        try await until("live") { self.model.isLive && self.model.control == .connecting }
        model.openAgent()
        XCTAssertEqual(model.gate, .touch)
        XCTAssertNil(model.bannerReason)
        XCTAssertEqual(model.touchGateText.detail, L("gate.touch.connecting"))
        model.controlChanged(.ready)
        XCTAssertNil(model.gate)
        model.controlChanged(.unavailable(.ddiMissing, detail: nil))
        model.openAgent()
        XCTAssertEqual(model.gate, .touch)
        XCTAssertEqual(model.bannerReason, .ddiMissing)
        XCTAssertEqual(model.touchGateText.detail, L("gate.touch.detail"))
    }
    func testFailedAndCancelledSignIn() async throws {
        set("FAKE_ACCOUNT", "0"); set("FAKE_LOGIN", "fail")
        try await launch("--demo")
        model.openAgent()
        try await until("failed") { self.model.signIn == .failed("fake") }
        XCTAssertEqual(model.signInText, L("signin.failed"), "the raw text of the helper is only a tooltip")
        XCTAssertEqual(model.signInDiagnosis, "fake")
        model.cancelSignIn()
        XCTAssertNil(model.gate)
        let c = try await flush()
        XCTAssertEqual(c.last, "skydive.login_cancel")
    }

    // MARK: Proxy
    private func launchBehindProxy(_ argument: String) async throws {
        for name in ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"] { unsetenv(name); unsetenv(name.lowercased()) }
        set("FAKE_LOG_PROXY", "1")
        try await launch(argument)
        model.systemProxy = { ["HTTPSEnable": 1, "HTTPSProxy": "10.1.1.1", "HTTPSPort": 8888] }
    }
    /// The user turns the proxy on after the app was opened.
    func testSignInUsesTheProxyOfNow() async throws {
        set("FAKE_ACCOUNT", "0")
        try await launchBehindProxy("--demo")
        model.openAgent()
        XCTAssertEqual(model.gate, .touch, "touch comes back first")
        XCTAssertEqual(model.touchGateText.detail, L("gate.touch.connecting"))
        try await until("connected again") { self.commands().filter { $0 == "connect" }.count == 2 && self.model.control == .ready }
        XCTAssertNil(model.gate)
        model.openAgent()
        try await until("signed in") { self.model.gate == .consent }
        let c = commands()
        XCTAssertEqual(c.last { $0.hasPrefix("proxy") }, "proxy.http://10.1.1.1:8888")
        XCTAssertEqual(c.filter { $0.hasPrefix("proxy") }.count, 2, "no restart without a change")
        XCTAssertLessThan(c.lastIndex { $0.hasPrefix("proxy") }!, c.firstIndex(of: "skydive.login")!)
    }
    /// From the bar, where the session failed as signed out.
    func testASignInDuringTheRestartIsNotLost() async throws {
        try await launchBehindProxy("--demo")
        model.startSignIn()
        XCTAssertEqual(model.signIn, .opening)
        try await until("login") { self.commands().contains("skydive.login") }
        let c = commands()
        XCTAssertEqual(c.last { $0.hasPrefix("proxy") }, "proxy.http://10.1.1.1:8888")
        XCTAssertEqual(c.filter { $0 == "skydive.login" }.count, 1)
    }
    func testRetryAfterTurningOnAProxyUsesIt() async throws {
        set("FAKE_AGENT", "error:network")
        try await launchBehindProxy("--demo-ai")
        try await until("failed") { if case .failed = self.model.bar.state { true } else { false } }
        model.fixAgentError(AgentError(code: .network, message: ""))
        XCTAssertEqual(model.gate, .touch)
        try await until("started again", 10) { self.commands().filter { $0.hasPrefix("skydive.start") }.count == 2 }
        let c = commands()
        XCTAssertLessThan(c.lastIndex(of: "proxy.http://10.1.1.1:8888")!, c.lastIndex { $0.hasPrefix("skydive.start") }!)
    }
}
