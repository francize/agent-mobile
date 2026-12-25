import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// What people let agents do, from the first look to the last, as far as a simulated phone can show it. Everything that
/// the agent sends comes from an answer that it has read, or from what the person asked for.
final class EndToEndScenesTests: EndToEndCase {
    // MARK: Draw a picture

    func testAPictureIsDrawnOnAnIPhone() async throws { try await drawAPicture(.iPhone) }
    func testAPictureIsDrawnOnAnAndroidPhone() async throws { try await drawAPicture(.android) }

    private func drawAPicture(_ phone: Phone) async throws {
        try await openApp(phone)
        try show()
        let agent = try await admitted()
        try await inDemo(agent)
        expect(try await agent.call("tap_text", ["text": "Drawing"]), says: "“Show strokes” appeared")
        let page = try await agent.call("observe", ["image": true])
        XCTAssertNotNil(page.picture)

        // A roof and a floor in the middle of the paper, as large as they are on the screen.
        let (paper, screen) = (try page.uncovered(), try page.size())
        let place = paper.insetBy(dx: paper.width * 0.4, dy: paper.height * 0.42)
        let (wide, high) = ((place.width * screen.width).rounded(), (place.height * screen.height).rounded())
        let draw = agent.begin("draw", [
            "path": .string("M 0 \(high / 2) L \(wide / 2) 0 L \(wide) \(high / 2) M 0 \(high) H \(wide)"),
            "view_box": [0, 0, .number(wide), .number(high)],
            "frame": [.number(place.minX), .number(place.minY), .number(place.maxX), .number(place.maxY)],
        ])
        try await until("finger") { self.agentTouches }
        try show { $0.fill(CGRect(x: place.minX * screen.width, y: place.maxY * screen.height, width: wide, height: 20), .black) }
        let drawn = try await agent.answer(to: draw)
        expect(drawn, says: "Drew 2 strokes", "The picture did change where there are no controls")
        XCTAssertFalse(drawn.text.contains("stretched"), drawn.text)

        let seen = try await agent.call("observe", ["image": true])
        let look = try XCTUnwrap(seen.picture)
        let color = look.colorAt(x: look.pixelsWide / 2, y: Int(place.maxY * CGFloat(look.pixelsHigh)) + 5)
        XCTAssertLessThan(try XCTUnwrap(color).brightnessComponent, 0.3, "the agent sees its line")

        expect(try await agent.call("tap_text", ["text": "Show strokes"]), says: "Stroke 2")
        let strokes = try await agent.call("observe")
        for (stroke, top, bottom) in [("Stroke 1", place.minY, place.midY), ("Stroke 2", place.maxY, place.maxY)] {
            let around = McpAgent.Answer.numbers(in: try strokes.found("(?<=within )[0-9. ]+", in: strokes.line(stroke)))
            XCTAssertEqual(around.count, 4, "\(around)")
            for (side, asked) in zip(around, [place.minX, top, place.maxX, bottom]) {
                XCTAssertEqual(side, asked, accuracy: 0.011, "\(stroke) in \(strokes.text)")
            }
        }
    }

    // MARK: Look at the requests of an app

    func testAnAppIsUsedWhileItsRequestsAreWatchedOnAnIPhone() async throws { try await causeRequests(.iPhone) }
    func testAnAppIsUsedWhileItsRequestsAreWatchedOnAnAndroidPhone() async throws { try await causeRequests(.android) }

    /// The requests are seen on the Mac. The phone has to say which tap has caused which one.
    private func causeRequests(_ phone: Phone) async throws {
        try await openApp(phone)
        let agent = try await admitted()
        try await inDemo(agent)
        expect(try await agent.call("tap_text", ["text": "Load"]), says: "Tapped “Load” (button)", "“Loaded: 1” appeared")
        expect(try await agent.call("tap_text", ["text": "Count"]), says: "“Count: 0” became “Count: 1”")
        expect(try await agent.call("read_logs", ["app": "Demo", "since_s": 60]), says: "2 lines", "I started", "D count is 1")
        expect(try await agent.call("tap_text", ["text": "Fields"]), says: "“Amount” appeared")
        expect(try await agent.call("type_text", ["text": "250", "into": "Amount", "submit": true]),
               says: "exactly this text", "Return was pressed once", "“Submits: 0” became “Submits: 1”")
        // Only one of them has a button for that.
        let back = phone == .iPhone ? try await agent.call("tap_text", ["text": "Back"]) : try await agent.call("press", ["key": "back"])
        expect(back, says: "“Count” appeared")
        expect(try await agent.call("observe"), says: "“Loaded: 1”", "“Count: 1”")
    }

    // MARK: Install what was just built

    func testABuildIsInstalledAndLookedAtOnAnIPhone() async throws { try await installABuild(.iPhone) }
    func testABuildIsInstalledAndLookedAtOnAnAndroidPhone() async throws { try await installABuild(.android) }

    private func installABuild(_ phone: Phone) async throws {
        try await openApp(phone)
        let agent = try await admitted()
        let path = try build("1.2", for: phone)
        let first = agent.begin("install_app", ["path": path])
        try await until("card") { self.words().contains("Install “Basil” on the phone?") }
        for line in ["com.example.basil · 1.2", "File: Basil.\(phone.package)", L("outside.install.new"), "“claude-code”"] {
            XCTAssertTrue(words().contains(line), "\(line) is not in \(words())")
        }
        // The person reads for a while.
        pass(51)
        let waiting = try await agent.answer(to: first)
        expect(waiting, says: "The person has not answered yet", "with the same path and handoff_id")
        expect(try await agent.call("list_apps"), says: "3 apps")
        let again = agent.begin("install_app", ["path": path, "handoff_id": try waiting.handoff()])
        try await press(.install)
        expect(try await agent.answer(to: again), says: "Installed “Basil”")

        expect(try await agent.call("open_app", ["name": "Basil"]), says: "Opened “Basil”")
        expect(try await agent.call("observe"), says: "Basil (com.example.basil)", "“Version 1.2”")

        // The agent changes something and builds again. The person is asked again.
        try build("1.3", for: phone)
        let second = agent.begin("install_app", ["path": path])
        try await until("card") { self.words().contains("com.example.basil · 1.3") }
        XCTAssertTrue(words().contains(L("outside.install.replaces")))
        try await press(.install)
        expect(try await agent.answer(to: second), says: "Installed “Basil”")
        expect(try await agent.call("observe"), says: "the home screen")
        expect(try await agent.call("tap_text", ["text": "Basil"]), says: "Basil opened")
        expect(try await agent.call("observe"), says: "“Version 1.3”")
    }

    /// Where the file is.
    @discardableResult
    private func build(_ version: String, for phone: Phone) throws -> JSON {
        try .string(package("Basil", "name=Basil\nid=com.example.basil\nversion=\(version)", for: phone))
    }

    // MARK: Go through a sign-up form

    func testSomebodySignsUpOnAnIPhone() async throws { try await signUp(.iPhone) }
    func testSomebodySignsUpOnAnAndroidPhone() async throws { try await signUp(.android) }

    private func signUp(_ phone: Phone) async throws {
        try await openApp(phone)
        let agent = try await admitted()
        try await inDemo(agent)
        expect(try await agent.call("tap_text", ["text": "Sign up"]), says: "“Email” appeared", "“New password” appeared")
        expect(try await agent.call("type_text", ["text": "ada@example.com", "into": "Email"]), says: "exactly this text")
        let secret = "correcthorse7"
        expect(try await agent.call("type_text", ["text": .string(secret), "into": "New password", "secret": true]),
               says: "Typed into “New password”", "could not be read back")
        expect(try await agent.call("observe"), says: "“Email” = “ada@example.com”", "“New password” password")
        expect(try await agent.call("tap_text", ["text": "Next"]), says: "“Your profile”")
        // Chinese and an emoji, which no keyboard has.
        expect(try await agent.call("type_text", ["text": "小爱 🌱", "into": "Display name"]), says: "exactly this text")
        expect(try await agent.call("tap_text", ["text": "Create account"]), "INVALID_ARGUMENT", says: "disabled", "nothing was done")
        let form = try await agent.call("observe")
        expect(form, says: "checkbox “I agree” off")

        // Only a person may agree to that.
        let ask = agent.begin("ask_human", ["reason": "Please read the terms and tick “I agree”."])
        try await until("card") { self.words().contains("tick “I agree”") }
        touch(try form.place(of: "I agree"))
        try await press(.done)
        expect(try await agent.answer(to: ask), says: "it is done")
        expect(try await agent.call("observe"), says: "checkbox “I agree” on", "“小爱 🌱”")
        expect(try await agent.call("tap_text", ["text": "Create account"]), says: "“Welcome, 小爱 🌱” appeared")

        XCTAssertFalse(agent.hasRead(secret))
        XCTAssertFalse(model.activity.plainText.contains(secret))
    }

    // MARK: Find the reason of a crash

    func testTheReasonOfACrashIsFoundOnAnIPhone() async throws { try await findACrash(.iPhone) }
    func testTheReasonOfACrashIsFoundOnAnAndroidPhone() async throws { try await findACrash(.android) }

    private func findACrash(_ phone: Phone) async throws {
        try await openApp(phone)
        let agent = try await admitted()
        expect(try await agent.call("crash_logs", ["app": "Shop"]), says: "“Shop” has no crash report")
        expect(try await agent.call("tap_text", ["text": "Shop"]), says: "Shop opened")
        expect(try await agent.call("tap_text", ["text": "Crash"]), says: "Shop is not in front any more")
        // Both at once, as clients do with tools that only look.
        let (crashes, logs) = (agent.begin("crash_logs", ["app": "Shop"]), agent.begin("read_logs", ["app": "com.example.shop"]))
        let crash = try await agent.answer(to: crashes)
        expect(crash, says: "1 crash report", "IllegalState: the basket is empty", "Basket.checkout:42")
        // The log has the same moment, and what came before it.
        let time = try crash.found(#"[\d:.]+(?= IllegalState)"#)
        expect(try await agent.answer(to: logs), says: "\(time) E IllegalState: the basket is empty", "started")
        expect(try await agent.call("read_logs", ["app": "Demo"]), says: "“Demo” wrote nothing")
    }

    // MARK: Watch a video and write about it

    func testAVideoIsWatchedAndCommentedOnAnIPhone() async throws { try await comment(.iPhone) }
    func testAVideoIsWatchedAndCommentedOnAnAndroidPhone() async throws { try await comment(.android) }

    private func comment(_ phone: Phone) async throws {
        try await openApp(phone)
        let agent = try await admitted()
        try await inDemo(agent)
        expect(try await agent.call("tap_text", ["text": "List"]), says: "“Row 9” appeared")
        expect(try await agent.call("scroll", ["show": "below", "until": "Row 17"]), says: "“Row 17” (cell) is on the screen")
        expect(try await agent.call("tap_text", ["text": "Row 17"]), says: "“Chosen: nothing” became “Chosen: Row 17”")
        expect(try await agent.call("tap_text", ["text": "Back"]))

        // The player says how far it is, and its picture never stands still.
        expect(try await agent.call("tap_text", ["text": "Stopwatch"]))
        let video = playVideo()
        defer { video.cancel() }
        let player = try await agent.call("observe")
        let seconds = try XCTUnwrap(Double(try player.found(#"[\d.]+(?= s”)"#)))
        expect(try await agent.call("wait_for", ["target": .string("\(Int(seconds) + 1).")]), says: "\(Int(seconds) + 1).")
        expect(try await agent.call("tap_text", ["text": "Nothing"]), says: "also changes by itself", "was moving before that already")
        video.cancel()
        expect(try await agent.call("tap_text", ["text": "Back"]))

        expect(try await agent.call("tap_text", ["text": "Fields"]))
        expect(try await agent.call("type_text", ["text": "第 17 个最好看 👍", "into": "Notes", "submit": true]),
               says: "exactly this text", "“Submits: 0” became “Submits: 1”")
    }
}
