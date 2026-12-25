import AVFoundation
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// The tools that EndToEndScenesTests has no use for, or not every side of.
final class EndToEndToolsTests: EndToEndCase {
    // MARK: Buttons and turning

    func testTheButtonsOfAnIPhone() async throws {
        try await openApp(.iPhone)
        let agent = try await admitted()
        try await inDemo(agent)
        expect(try await agent.call("press", ["key": "back"]), "UNSUPPORTED", says: "no Back button", "Tap the back button on the screen")
        let switcher = try await agent.call("press", ["key": "app_switcher"])
        expect(switcher, says: "Pressed app_switcher. Demo is not in front any more.")
        XCTAssertFalse(switcher.text.contains("closed"), switcher.text)
        expect(try await agent.call("tap_text", ["text": "Demo"]), says: "Demo opened")
        expect(try await agent.call("press", ["key": "home"]), says: "Pressed home")
        expect(try await agent.call("press", ["key": "lock"]), says: "locked", "Ask the person to unlock it")
        expect(try await agent.call("observe"), says: "“Locked”")
    }

    func testTheButtonsOfAnAndroidPhone() async throws {
        try await openApp(.android)
        let agent = try await admitted()
        try await inDemo(agent, "List")
        expect(try await agent.call("press", ["key": "back"]), says: "Pressed back", "“Count” appeared")
        expect(try await agent.call("press", ["key": "back"]), says: "Pressed back")
        expect(try await agent.call("observe"), says: "the home screen")
        let lock = try await agent.call("press", ["key": "lock"])
        expect(lock, says: "locked", "Ask the person to unlock it")
        XCTAssertFalse(lock.text.contains("iPhone"), lock.text)
    }

    func testAnIPhoneTurnsWithItsPicture() async throws { try await turn(.iPhone) }
    func testAnAndroidPhoneTurnsWithItsPicture() async throws { try await turn(.android) }

    private func turn(_ phone: Phone) async throws {
        try await openApp(phone)
        let agent = try await admitted()
        try await inDemo(agent)
        let upright = try await agent.call("observe")
        let count = try upright.place(of: "Count")
        try await turn(agent, landscape: true)
        expect(try await agent.call("tap", ["at": upright.spot(count.x, count.y)]), "STALE_REF", says: "turned", "Call observe again")
        let wide = try await agent.call("observe")
        expect(wide, says: "landscape, \(Int(phone.size.height)) x \(Int(phone.size.width))")
        expect(try await agent.call("tap", ["at": wide.ref("button", "“Count”")]), says: "“Count: 0” became “Count: 1”")
        try await turn(agent, landscape: false)
        expect(try await agent.call("tap_text", ["text": "Count"]), says: "“Count: 1” became “Count: 2”")
    }

    /// The picture follows the phone, as it does with a real one.
    private func turn(_ agent: McpAgent, landscape: Bool) async throws {
        let to = landscape ? "landscape" : "portrait"
        let turn = agent.begin("set_orientation", ["to": .string(to)])
        try await until("turns") { self.model.outside.running?.tool == "set_orientation" }
        turnPicture(landscape: landscape)
        let turned = try await agent.answer(to: turn)
        expect(turned, says: "The phone is in \(to) now")
        XCTAssertFalse(turned.text.contains("has not turned yet"), turned.text)
    }

    // MARK: Fingers

    func testThingsAreTappedTwiceHeldAndDragged() async throws {
        try await openApp(.iPhone)
        let agent = try await admitted()
        try await inDemo(agent, "Gestures")
        let page = try await agent.call("observe")
        let photo: JSON = ["at": try page.ref("image", "“Photo”")]
        expect(try await agent.call("double_tap", ["at": page.ref("Double tap here")]), says: "“Double taps: 0” became “Double taps: 1”")
        expect(try await agent.call("long_press", photo), "STALE_REF", says: "Call observe again")
        let now = try await agent.call("observe")
        expect(try await agent.call("long_press", ["at": now.ref("image", "“Photo”")]), says: "Held “Photo”", "“Delete” appeared")
        expect(try await agent.call("tap_text", ["text": "Copy"]), says: "became “Photo: copied”")
        expect(try await agent.call("swipe", ["from": "Parcel", "to": "Box", "hold_ms": 600]), says: "Dragged from “Parcel”", "became “Box: parcel”")
    }

    // MARK: Several steps

    /// The picture shows a word where the phone has its button.
    func testABatchBeginsWithAWordInThePicture() async throws {
        try await openApp(.iPhone)
        let agent = try await admitted()
        try await inDemo(agent)
        try await words("Count", at: agent.call("observe").place(of: "Count"))
        let seen = try await agent.call("observe", ["source": "ocr"])
        expect(seen, says: "words recognized in the picture")
        let word: JSON = ["tool": "tap", "args": ["at": try seen.ref("“Count”")]]
        let done = try await agent.call("batch", ["steps": [
            word,
            ["tool": "tap", "args": ["at": ["id": "count"]]],
            ["tool": "tap_text", "args": ["text": "List"]],
            ["tool": "wait_for", "args": ["target": "Fields", "gone": true]],
        ]])
        expect(done, says: "1. tap: ", "“Count: 0” became “Count: 1”", "2. tap: Tapped “Count”", "“Count: 1” became “Count: 2”",
               "3. tap_text: Tapped “List”", "4. wait_for: It is gone", "cell “Row 7”")
        // What the last answer shows can be used at once.
        expect(try await agent.call("tap", ["at": done.ref("“Row 7”")]), says: "became “Chosen: Row 7”")

        let late = try await agent.call("batch", ["steps": [["tool": "tap_text", "args": ["text": "Back"]], word]])
        expect(late, "INVALID_ARGUMENT", says: "Step 2", "nothing was done")
        expect(try await agent.call("observe"), says: "“Chosen: Row 7”")
    }

    /// Draws them, and finds them there. The real reading of a picture has its own tests.
    private func words(_ text: String, at place: CGPoint) throws {
        try show { $0.text(text, at: CGPoint(x: (place.x - 0.05) * phone.size.width, y: place.y * phone.size.height)) }
        let line = TextLine(text: text, box: CGRect(x: place.x - 0.05, y: place.y - 0.01, width: 0.1, height: 0.02))
        model.words = ScreenText(limit: 5) { _, _ in [line] }
    }

    func testABatchStopsWhereItFailsAndSaysWhatIsDone() async throws {
        try await openApp(.android)
        let agent = try await admitted()
        try await inDemo(agent)
        let failed = try await agent.call("batch", ["steps": [
            ["tool": "tap_text", "args": ["text": "Count"]],
            ["tool": "tap_text", "args": ["text": "Edit"]],
            ["tool": "press", "args": ["key": "home"]],
        ]])
        expect(failed, "AMBIGUOUS", says: "step 2 of 3", "1. tap_text: Tapped “Count”", #""beside":"Sounds""#)
        expect(try await agent.call("batch", ["steps": [["tool": "tap_text", "args": ["text": "Edit", "same_row_as": "Sounds"]]]]), says: "Editing: Sounds")
        expect(try await agent.call("wait_for", ["target": "Loaded", "timeout_s": 0]), "TIMEOUT", says: "“Loaded” did not come")
    }

    // MARK: Text

    func testAFieldThatTakesNoSuchTextSaysSo() async throws {
        try await openApp(.android)
        let agent = try await admitted()
        try await inDemo(agent, "Fields")
        expect(try await agent.call("type_text", ["text": "twelve", "into": "Amount"]), "FIELD_REFUSED", says: "only takes digits")
        expect(try await agent.call("type_text", ["text": "Ada", "into": "Account"]), "FIELD_REFUSED", says: "disabled")
        expect(try await agent.call("type_text", ["text": "Alexandrina", "into": "Nickname"]), says: "But the field says “Alexandrin”")
        expect(try await agent.call("type_text", ["text": "Vic", "into": "Nickname", "clear": true]), says: "exactly this text", "“Vic”")
    }

    /// The agent picked a field that everybody can read, or the app shows what was typed.
    func testASecretStaysOneWhereTheAppShowsIt() async throws {
        try await openApp(.iPhone)
        let agent = try await admitted()
        try await inDemo(agent, "Fields")
        let secret = "opensesame9"
        expect(try await agent.call("type_text", ["text": .string(secret), "into": "Name", "secret": true]), says: "Typed into “Name”")
        expect(try await agent.call("type_text", ["text": "!", "into": "Name", "submit": true]), says: "“Submits: 1”")
        expect(try await agent.call("observe"), says: "“Name”")
        // The agent looks for it itself.
        expect(try await agent.call("tap_text", ["text": .string(secret)]), "NOT_FOUND", says: "Nothing on the screen says “•••”")
        XCTAssertFalse(agent.hasRead(secret))
        XCTAssertFalse(model.activity.plainText.contains(secret))
    }

    // MARK: Apps

    func testALinkOpensInAnApp() async throws {
        for phone in [Phone.iPhone, .android] {
            try await openApp(phone)
            let agent = try await admitted()
            var link: JSON = ["url": "shop://basket/7"]
            if phone == .iPhone {
                expect(try await agent.call("open_url", link), "INVALID_ARGUMENT", says: "Call open_url again with `app`")
                link["app"] = "Shop"
            }
            expect(try await agent.call("open_url", link), says: "Opened the link", "Shop opened")
            expect(try await agent.call("observe"), says: "“Link: shop://basket/7”")
            XCTAssertFalse(model.activity.plainText.contains("basket"), "only the scheme is shown")
            expect(try await agent.call("stop_app", ["name": "Shop"]), says: "Stopped “Shop”")
            expect(try await agent.call("observe"), says: "the home screen")
            await closeApp()
        }
    }

    func testAnAppIsRemovedWhenThePersonAgrees() async throws {
        try await openApp(.iPhone)
        let agent = try await admitted()
        expect(try await agent.call("uninstall_app", ["name": "Settings"]), "INVALID_ARGUMENT", says: "came with the phone")
        XCTAssertEqual(model.outside.ask?.id, nil, "nobody is asked for that")
        expect(try await agent.call("uninstall_app", ["name": "shop"]), "NOT_FOUND", says: "\"name\":\"Shop\"")
        let removal = agent.begin("uninstall_app", ["name": "Shop"])
        try await until("card") { self.words().contains("Remove “Shop” from the phone?") && self.words().contains("com.example.shop") }
        try await press(.remove)
        expect(try await agent.answer(to: removal), says: "“Shop”")
        let left = try await agent.call("list_apps")
        expect(left, says: "2 apps")
        XCTAssertFalse(left.text.contains("Shop"))
        expect(try await agent.call("open_app", ["name": "Shop"]), "NOT_FOUND", says: "Call list_apps")
    }

    /// The phone asks too, and whoever answers there in the picture takes over.
    func testThePhoneAsksAsWellBeforeItInstalls() async throws {
        try await openApp(.android, "install=ask")
        let agent = try await admitted()
        let path = JSON.string(try package("Basil", "name=Basil\nid=com.example.basil", for: .android))
        let install = agent.begin("install_app", ["path": path])
        try await press(.install)
        try await until("phone asks") { self.model.outside.ask?.isUnderWay == true }
        pass(51)
        let waiting = try await agent.answer(to: install)
        expect(waiting, says: "tell the person to tap Install on the phone")
        let phone = try await agent.call("wait_for", ["target": "Install Basil?"])
        touch(try phone.place(of: "Install"))
        let done = try await agent.call("install_app", ["path": path, "handoff_id": try waiting.handoff()])
        expect(done, says: "Installed “Basil”", "The person took over the phone meanwhile")
        expect(try await agent.call("open_app", ["name": "Basil"]), "HUMAN_TAKEOVER", says: "Do not retry")
        try await press(.goOn)
        expect(try await agent.call("list_apps"), says: "Basil (com.example.basil)")
    }

    // MARK: Recording

    func testARecordingIsAFileOnThisMac() async throws {
        try await openApp(.iPhone)
        let agent = try await admitted()
        let video = playVideo()
        defer { video.cancel() }
        expect(try await agent.call("record_screen", ["on": true]), says: "Recording.")
        try await inDemo(agent)
        let saved = try await agent.call("record_screen", ["on": false])
        expect(saved, says: "Saved ")
        let file = URL(fileURLWithPath: try saved.found("/.*mov"))
        let seconds = try await AVURLAsset(url: file).load(.duration).seconds
        XCTAssertEqual(seconds, try XCTUnwrap(Double(try saved.found("(?<=Saved )[0-9.]+"))), accuracy: 0.06)
        XCTAssertGreaterThan(seconds, 0.2)
        expect(try await agent.call("record_screen", ["on": false]), "INVALID_ARGUMENT", says: "Nothing is being recorded")
    }

    // MARK: Files and shell

    func testFilesAndShellFollowTheSwitchesOfThePerson() async throws {
        try await openApp(.android)
        let agent = try await admitted()
        let push: JSON = ["from": "notes.txt", "to": "/sdcard/notes.txt"], pull: JSON = ["from": "/sdcard/notes.txt", "to": "back.txt"]
        for (tool, args) in [("push_file", push), ("pull_file", pull), ("shell", ["command": "echo hi"])] as [(String, JSON)] {
            expect(try await agent.call(tool, args), "NOT_PERMITTED", says: "Only they can", "Android > \(L("menu.agents"))")
        }

        let folder = files.appendingPathComponent("shared")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try "Käse 🧀".write(to: folder.appendingPathComponent("notes.txt"), atomically: true, encoding: .utf8)
        model.pickFolder = { folder }
        model.chooseSharedFolder()
        model.allowShell(true)
        try await until("chosen") { self.model.sharedFolder != nil }
        expect(try await agent.call("push_file", push), says: "/sdcard/notes.txt", "10 bytes")
        expect(try await agent.call("pull_file", pull), says: "10 bytes")
        XCTAssertEqual(try String(contentsOf: folder.appendingPathComponent("back.txt"), encoding: .utf8), "Käse 🧀")
        expect(try await agent.call("pull_file", ["from": "/sdcard/none", "to": "back.txt"]), "INVALID_ARGUMENT", says: "no such file")
        expect(try await agent.call("push_file", ["from": "/etc/hosts", "to": "/sdcard/x"]), "NOT_PERMITTED", says: folder.lastPathComponent)
        expect(try await agent.call("shell", ["command": "echo hi"]), says: "Exit code 0", "hi")
        expect(try await agent.call("shell", ["command": "nonsense"]), says: "Exit code 127", "not found")

        // The person takes it back while it runs.
        let long = agent.begin("shell", ["command": "sleep 9"])
        try await until("runs") { self.model.outside.running?.tool == "shell" }
        model.allowShell(false)
        model.setSharedFolder(nil)
        expect(try await agent.answer(to: long, within: 2), "NOT_PERMITTED", says: "took back the permission")
        expect(try await agent.call("shell", ["command": "echo hi"]), "NOT_PERMITTED")
        expect(try await agent.call("push_file", push), "NOT_PERMITTED")
        XCTAssertFalse(model.activity.plainText.contains("notes"))
    }

    func testAnIPhoneHasNoFilesAndNoShell() async throws {
        try await openApp(.iPhone)
        let agent = try await admitted()
        model.allowShell(true)
        for (tool, args) in [("push_file", ["from": "a", "to": "/a"]), ("pull_file", ["from": "/a", "to": "a"]), ("shell", ["command": "echo hi"])] as [(String, JSON)] {
            expect(try await agent.call(tool, args), "UNSUPPORTED", says: "only with Android phones")
        }
    }
}
