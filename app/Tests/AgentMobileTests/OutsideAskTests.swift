import AppKit
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// `install_app` and `uninstall_app`: the person says yes or no each time.
final class OutsideAskTests: OutsideCase {
    private var app: URL!
    private var go: URL!

    /// An app file that installs as its first word says.
    private func begin(_ words: String = "ok first", android: Bool = false) async throws {
        app = try write(words, "Basil-release.apk", in: try folder("work"))
        go = files.appendingPathComponent("go")
        set("FAKE_GO", go.path)
        try await start(android: android)
    }

    private func finishInstallation() throws { try Data().write(to: go) }

    private func install(_ more: JSON = [:]) {
        var args = more
        args["path"] = .string(app.path)
        agent.call("install_app", text(args))
    }

    private var question: AppOnPhone? {
        if case .asking(let app) = model.outside.ask?.phase { app } else { nil }
    }

    private func card() async throws { try await until("card") { self.question != nil } }

    private func theCopy() throws -> URL { try XCTUnwrap(model.askWork?.copy?.file) }

    /// Until the helper has it.
    private func agree() async throws {
        model.tellOutside(.agree)
        try await until("installs") { !self.sent("install_app").isEmpty }
    }

    private func copiesLeft() -> [String] { (try? FileManager.default.contentsOfDirectory(atPath: copies.path)) ?? [] }

    /// Nobody waits for that.
    private func nothingIsLeft() async throws { try await until("tidied up") { self.copiesLeft() == [] } }

    func testThePersonIsAskedAndThenItIsInstalled() async throws {
        try await begin()
        install()
        try await card()
        XCTAssertEqual(question, AppOnPhone(name: "Basil", id: "com.example.basil", version: "1.2", replaces: false))
        XCTAssertEqual(try theCopy().lastPathComponent, "Basil-release.apk")
        XCTAssertEqual(model.outsideStatus, "Waiting for you")
        XCTAssertEqual(sent("install_app"), [], "nothing before the person said yes")
        model.tellOutside(.agree)
        let done = try await agent.next()
        XCTAssertEqual(done["ok"], ["handoff_id": "h1", "state": "done"])
        XCTAssertEqual(done["text"], "Installed <ok first>.")
        XCTAssertNil(model.outside.ask)
        try await nothingIsLeft()
        XCTAssertEqual(steps, ["Look at the screen", "Install an app"])
        XCTAssertFalse(model.activity.plainText.contains("asil"), "no names in the log")
    }

    func testTheCardSaysWhetherAnAppIsReplaced() async throws {
        set("FAKE_REPLACES", "1")
        try await begin()
        install()
        try await card()
        XCTAssertEqual(question?.replaces, true)
    }

    /// A build that runs while the person reads the card must not get in under the old question.
    func testWhatThePersonAgreedToIsInstalledAndAReplacedFileAsksAnew() async throws {
        try await begin("ok agreed")
        install()
        try await card()
        try "ok swapped".write(to: app, atomically: true, encoding: .utf8)
        model.tellOutside(.agree)
        let done = try await agent.next()
        XCTAssertEqual(done["text"], "Installed <ok agreed>.")
        install()
        try await card()
        XCTAssertEqual(sent("install_app").count, 1, "the new file needs a new answer")
        model.tellOutside(.agree)
        let second = try await agent.next()
        XCTAssertEqual(second["text"], "Installed <ok swapped>.")
        XCTAssertEqual(second["ok"]?["handoff_id"], "h2")
    }

    func testTheAgentGetsANumberAfter50SecondsAndOtherToolsGoOn() async throws {
        try await begin("wait first")
        install()
        try await card()
        passes(51)
        let waiting = try await agent.next()
        XCTAssertEqual(waiting["ok"], ["handoff_id": "h1", "state": "waiting"])
        XCTAssertTrue(waiting["text"]?.string?.contains("has not answered yet") == true)
        let look = try await answer("observe")
        XCTAssertNotNil(look["ok"], "the card keeps nobody from looking")
        try await agree()
        install(["handoff_id": "h1"])
        try await until("waits") { self.model.outsideCalls.count == 1 }
        passes(51)
        let phone = try await agent.next()
        XCTAssertEqual(phone["ok"]?["state"], "waiting")
        XCTAssertTrue(phone["text"]?.string?.contains("tap Install on the phone") == true)
        let tap = try await answer("tap")
        XCTAssertEqual(tap["ok"]?["sent"], true, "the phone asks, and other calls go on")
        try finishInstallation()
        try await until("over") { self.model.outside.ask == nil }
        for _ in 1...2 {
            let done = try await answer("install_app", ["path": .string(app.path), "handoff_id": "h1"])
            XCTAssertEqual(done["ok"]?["state"], "done", "kept for whoever asks again")
        }
        passes(601)
        let old = try await answer("install_app", ["path": .string(app.path), "handoff_id": "h1"])
        XCTAssertEqual(code(old), "INVALID_ARGUMENT")
        XCTAssertEqual(sent("inspect_app").count, 1)
    }

    /// Whoever taps "Install" in the picture takes over.
    func testConfirmingOnThePhoneTakesOverAndTheInstallationGoesOn() async throws {
        try await begin("wait first")
        install()
        try await card()
        try await agree()
        touchPicture()
        XCTAssertEqual(model.outside.state, .paused(asked: false))
        passes(51)
        let waiting = try await agent.next()
        XCTAssertEqual(waiting["ok"]?["state"], "waiting")
        XCTAssertTrue(waiting["text"]?.string?.contains("The person took over the phone") == true, "\(waiting)")
        XCTAssertFalse(waiting["text"]?.string?.contains("You can use other tools") == true, "nothing else works now")
        install(["handoff_id": "h1"])
        try await until("waits") { self.model.outsideCalls.count == 1 }
        try finishInstallation()
        let done = try await agent.next()
        XCTAssertEqual(done["ok"]?["state"], "done")
        XCTAssertTrue(done["text"]?.string?.contains("Installed <wait first>. The person took over the phone meanwhile.") == true)
        let look = try await answer("observe")
        XCTAssertEqual(code(look), "HUMAN_TAKEOVER", "that is still so")
    }

    func testAgreeingAfterATakeoverDoesNotGiveThePhoneBack() async throws {
        try await begin()
        install()
        try await card()
        touchPicture()
        XCTAssertNotNil(question, "the question has nothing to do with the screen")
        model.tellOutside(.agree)
        let done = try await agent.next()
        XCTAssertEqual(done["ok"]?["state"], "done")
        XCTAssertEqual(model.outside.state, .paused(asked: false))
        XCTAssertEqual(commands().filter { $0.hasPrefix("agent.") }.suffix(3), ["agent.start.2.act", "agent.call.install_app.2", "agent.call.rest.2"])
        XCTAssertEqual(model.outside.glow, 0)
    }

    func testRefusing() async throws {
        try await begin()
        install()
        try await card()
        model.tellOutside(.refuse)
        let refused = try await agent.next()
        XCTAssertEqual(refused["ok"], ["handoff_id": "h1", "state": "refused"])
        XCTAssertTrue(refused["text"]?.string?.contains("nothing was installed") == true)
        XCTAssertEqual(steps.last, "Install an app — refused")
        try await nothingIsLeft()
        let look = try await answer("observe")
        XCTAssertNotNil(look["ok"], "only the installation was refused")
        XCTAssertEqual(sent("install_app"), [])
    }

    func testEscRefuses() async throws {
        try await begin()
        let window = openWindow()
        defer { window.close() }
        let keys = KeyMonitor(model: model)
        let esc = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: uptime(), windowNumber: window.windowNumber, context: nil, characters: "\u{1B}", charactersIgnoringModifiers: "\u{1B}", isARepeat: false, keyCode: 53)!
        try await until("window") { self.model.window != nil }
        install()
        try await card()
        XCTAssertTrue(keys.swallows(esc))
        let refused = try await agent.next()
        XCTAssertEqual(refused["ok"]?["state"], "refused")
    }

    func testNobodyAnswersFor10Minutes() async throws {
        try await begin()
        install()
        try await card()
        passes(51)
        _ = try await agent.next()
        passes(600)
        XCTAssertNil(model.outside.ask)
        try await nothingIsLeft()
        let late = try await answer("install_app", ["path": .string(app.path), "handoff_id": "h1"])
        XCTAssertEqual(code(late), "TIMEOUT")
    }

    func testStopEndsTheInstallation() async throws {
        try await begin("wait first")
        install()
        try await card()
        try await agree()
        model.tellOutside(.stop)
        let stopped = try await agent.next()
        XCTAssertEqual(code(stopped), "HUMAN_TAKEOVER")
        XCTAssertTrue(message(stopped).contains("pressed Stop during install_app. It may or may not have reached the phone"), message(stopped))
        try await until("cancelled") { !self.sent("cancel").isEmpty }
        XCTAssertEqual(steps.last, "Install an app — interrupted")
        try await nothingIsLeft()
    }

    func testAnAgentThatLeavesTakesItsQuestionWithIt() async throws {
        for underWay in [false, true] {
            try await begin("wait first")
            install()
            try await card()
            if underWay { try await agree() }
            agent.hangUp()
            try await until("gone") { self.model.outside.state == .none }
            XCTAssertNil(model.outside.ask)
            try await nothingIsLeft()
            _ = try await flush()
            XCTAssertEqual(sent("cancel").count, underWay ? 1 : 0)
            await withCheckedContinuation { done in model.shutDown { done.resume() } }
        }
    }

    func testAnotherPhoneEndsIt() async throws {
        for underWay in [false, true] {
            try await begin("wait first")
            install()
            try await card()
            if underWay { try await agree() }
            model.disconnect()
            let gone = try await agent.next()
            XCTAssertEqual(code(gone), underWay ? "UNKNOWN_OUTCOME" : "PHONE_NOT_READY")
            XCTAssertNil(model.outside.ask)
            let again = try await answer("install_app", ["path": .string(app.path), "handoff_id": "h1"])
            XCTAssertEqual(code(again), underWay ? "UNKNOWN_OUTCOME" : "PHONE_NOT_READY", "and nobody is asked anew")
            await withCheckedContinuation { done in model.shutDown { done.resume() } }
        }
    }

    func testAHelperThatDiesDuringTheInstallation() async throws {
        try await begin("wait first")
        install()
        try await card()
        try await agree()
        model.send(.outsideCall(id: 9999, grant: 1, tool: "tap", args: ["fake": "crash"]))
        let unknown = try await agent.next()
        XCTAssertEqual(code(unknown), "UNKNOWN_OUTCOME")
        try await until("back") { self.model.control == .ready }
        XCTAssertEqual(model.outside.state, .active)
    }

    func testWhatThePhoneSaysReachesTheAgent() async throws {
        try await begin("INSTALL_FAILED")
        install()
        try await card()
        model.tellOutside(.agree)
        let failed = try await agent.next()
        XCTAssertEqual(message(failed), "fake INSTALL_FAILED")
        XCTAssertEqual(steps.last, "Install an app — failed")
    }

    func testAnAppThatCannotBeInstalledAsksNobody() async throws {
        set("FAKE_INSPECT", "INVALID_ARGUMENT")
        try await begin()
        let wrong = try await answer("install_app", ["path": .string(app.path)])
        XCTAssertEqual(message(wrong), "fake INVALID_ARGUMENT")
        try await nothingIsLeft()
        let secrets = try folder("work/Documents")
        let links = try folder("work/Bad.app")
        try FileManager.default.createSymbolicLink(at: links.appendingPathComponent("out"), withDestinationURL: secrets)
        for (path, expected) in [("Basil-release.apk", "INVALID_ARGUMENT"), (app.path + ".gone", "NOT_FOUND"),
                                 (secrets.path, "INVALID_ARGUMENT"), (links.path, "INVALID_ARGUMENT"), ("/dev/null", "INVALID_ARGUMENT")] {
            let refused = try await answer("install_app", ["path": .string(path)])
            XCTAssertEqual(code(refused), expected, path)
            XCTAssertNil(model.outside.ask)
        }
        XCTAssertEqual(sent("inspect_app").count, 1, "the helper never saw the others")
        try await nothingIsLeft()
    }

    func testAnAppFolderAndALinkToOne() async throws {
        try await begin()
        let bundle = try folder("work/Basil.app")
        try write("ok", "Info.plist", in: bundle)
        let link = files.appendingPathComponent("work/latest")
        try FileManager.default.createSymbolicLink(at: link, withDestinationURL: bundle)
        agent.call("install_app", text(["path": .string(link.path)]))
        try await card()
        let copy = try theCopy()
        XCTAssertEqual(copy.lastPathComponent, "Basil.app", "what it really is")
        XCTAssertEqual(RealPath.kind(copy.path), .folder)
        XCTAssertEqual(try String(contentsOf: copy.appendingPathComponent("Info.plist"), encoding: .utf8), "ok")
        XCTAssertEqual(sent("inspect_app"), [["path": .string(copy.path)]], "the person sees what is in the copy")
    }

    // MARK: Another grant meanwhile

    /// All in one moment, while the copy is made or the helper reads it: the answer that it takes longer, and another call
    /// that the agent gives up. That brings a new grant.
    private func renewTheGrant() throws {
        let client = try XCTUnwrap(model.outside.client)
        let before = try XCTUnwrap(model.outside.grant)
        passes(51)
        model.tellOutside(.call(.init(id: 901, client: client, tool: "tap", args: ["fake": "hold"]), at: model.outsideClock()))
        XCTAssertEqual(model.outside.running?.tool, "tap")
        model.tellOutside(.cancelled(901))
        XCTAssertEqual(model.outside.grant, before + 1)
        XCTAssertEqual(model.outside.ask?.phase, .checking)
    }

    func testANewGrantWhileTheCopyIsMadeDoesNotEndTheQuestion() async throws {
        try await begin()
        let client = try XCTUnwrap(model.outside.client)
        model.tellOutside(.call(.init(id: 900, client: client, tool: "install_app", args: ["path": .string(app.path)]), at: model.outsideClock()))
        try renewTheGrant()
        try await card()
        XCTAssertEqual(sent("inspect_app").count, 1)
        model.tellOutside(.agree)
        try await until("installed") { self.model.outside.ask == nil }
        XCTAssertEqual(steps.first { $0.hasPrefix("Install") }, "Install an app")
    }

    /// The helper ends whatever it does for the grant before.
    func testANewGrantWhileTheHelperReadsAsksItOnceMore() async throws {
        set("FAKE_INSPECT", "mute")
        try await begin()
        for (tool, args) in [("install_app", ["path": .string(app.path)]), ("uninstall_app", ["name": "Basil"])] as [(String, JSON)] {
            let before = sent("inspect_app").count
            agent.call(tool, text(args))
            try await until("reads") { self.sent("inspect_app").count == before + 1 }
            let (first, grant) = (try XCTUnwrap(model.askWork?.call), try XCTUnwrap(model.outside.grant))
            try renewTheGrant()
            let waiting = try await agent.next()
            XCTAssertEqual(waiting["ok"]?["state"], "waiting", "\(waiting)")
            let taken = ToolResult.failed(ToolError(code: "HUMAN_TAKEOVER", message: "The grant is over."))
            model.outsideResult(first, grant, taken)
            XCTAssertEqual(model.outside.ask?.phase, .checking, tool)
            _ = try await flush()
            XCTAssertEqual(sent("inspect_app").count, before + 2)
            XCTAssertEqual(sent("inspect_app").last, sent("inspect_app")[before], "about the same copy")
            XCTAssertEqual(commands().last { $0.hasPrefix("agent.call.inspect_app") }, "agent.call.inspect_app.\(grant + 1)")
            // With the grant of now it means what it says.
            model.outsideResult(try XCTUnwrap(model.askWork?.call), grant + 1, taken)
            XCTAssertNil(model.outside.ask)
            XCTAssertEqual(sent("inspect_app").count, before + 2)
        }
    }

    // MARK: The copy

    private func lock(_ file: URL, _ isLocked: Bool = true) {
        XCTAssertEqual(lchflags(file.path, isLocked ? UInt32(UF_IMMUTABLE) : 0), 0)
    }

    func testWhatACrashLeftIsGoneAtStart() async throws {
        let left = copies.appendingPathComponent("h1/Basil.app")
        try FileManager.default.createDirectory(at: left, withIntermediateDirectories: true)
        try write("ok", "locked", in: left)
        lock(left.appendingPathComponent("locked"))
        chmod(left.path, 0o555)
        try await begin()
        try await nothingIsLeft()
    }

    /// Every other program of this person can put a link there. What it leads to may be all their documents.
    func testALinkInPlaceOfTheFolderCostsThePersonNoFile() async throws {
        let theirs = try folder("Documents")
        try write("ok", "letter.txt", in: theirs)
        try write("ok", "beach.jpg", in: try folder("Documents/Photos"))
        func names() -> [String] { (try? FileManager.default.subpathsOfDirectory(atPath: theirs.path).sorted()) ?? [] }
        let before = names()
        try FileManager.default.createSymbolicLink(at: copies, withDestinationURL: theirs)
        try await begin()
        try await until("tidied up") { RealPath.kind(self.copies.path) == nil || names() != before }
        XCTAssertEqual(names(), before)
        install()
        try await card()
        XCTAssertEqual(names(), before)
        XCTAssertEqual(copiesLeft().count, 1)
    }

    /// The deletion runs beside the main thread, and a first installation may make the folder in the meantime.
    func testAFolderThatIsNotThereYetIsNotDeleted() {
        XCTAssertEqual(PrivateCopies(folder: copies).leftBehind(), [])
    }

    /// Two can be open at once, for example a build from another folder. Neither knows of the socket of the other.
    func testTheCopiesOfAnotherAgentMobileThatIsOpenStay() async throws {
        let gone = Process()
        gone.executableURL = URL(fileURLWithPath: "/usr/bin/true")
        try gone.run()
        gone.waitUntilExit()
        let own = ProcessInfo.processInfo.processIdentifier
        for number in [getppid(), gone.processIdentifier, own] {
            let place = copies.appendingPathComponent("\(number)-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: place, withIntermediateDirectories: true)
            try write("ok", "Basil.apk", in: place)
        }
        try await begin()
        try await until("tidied up") { self.copiesLeft().count == 1 }
        XCTAssertTrue(copiesLeft()[0].hasPrefix("\(getppid())-"), "\(copiesLeft())")
        install()
        try await card()
        XCTAssertEqual(copiesLeft().filter { $0.hasPrefix("\(own)-") }.count, 1, "\(copiesLeft())")
        model.tellOutside(.refuse)
        _ = try await agent.next()
        try await until("tidied up") { self.copiesLeft().count == 1 }
        XCTAssertTrue(copiesLeft()[0].hasPrefix("\(getppid())-"), "\(copiesLeft())")
    }

    /// It takes a while, and the window and the picture have to go on.
    func testALargeAppIsNotDeletedWhileTheWindowWaits() async throws {
        try await begin()
        let bundle = try folder("work/Basil.app")
        try write("ok", "Info.plist", in: bundle)
        for number in 1...1000 { try Data().write(to: bundle.appendingPathComponent("\(number)")) }
        agent.call("install_app", text(["path": .string(bundle.path)]))
        try await card()
        model.tellOutside(.refuse)
        XCTAssertEqual(copiesLeft().count, 1, "it was deleted before anything else could happen")
        try await nothingIsLeft()
    }

    /// "Locked" in the Finder. The copy is locked as well.
    func testALockedFileLeavesNothingBehindAndCanBeInstalledAgain() async throws {
        try await begin()
        lock(app)
        defer { lock(app, false) }
        for _ in 1...2 {
            install()
            try await card()
            model.tellOutside(.agree)
            let done = try await agent.next()
            XCTAssertEqual(done["text"], "Installed <ok first>.")
            try await nothingIsLeft()
        }
        await withCheckedContinuation { done in model.shutDown { done.resume() } }
        XCTAssertTrue(FileManager.default.fileExists(atPath: app.path))
    }

    /// As `xcodebuild` makes them for a framework that was read-only.
    func testAnAppWithAReadOnlyFolderLeavesNothingBehind() async throws {
        try await begin()
        let bundle = try folder("work/Basil.app"), inner = try folder("work/Basil.app/Frameworks")
        try write("ok", "Info.plist", in: bundle)
        try write("code", "Basil", in: inner)
        chmod(inner.path, 0o555)
        defer { chmod(inner.path, 0o755) }
        agent.call("install_app", text(["path": .string(bundle.path)]))
        try await card()
        model.tellOutside(.refuse)
        _ = try await agent.next()
        try await nothingIsLeft()
        XCTAssertTrue(FileManager.default.fileExists(atPath: inner.appendingPathComponent("Basil").path))
    }

    /// Some programs forbid everybody to delete what they save.
    func testAnAppThatNobodyMayDeleteLeavesNothingBehind() async throws {
        try await begin()
        XCTAssertEqual(protect(app, "deny delete"), 0)
        defer { XCTAssertEqual(protect(app, nil), 0) }
        install()
        try await card()
        model.tellOutside(.refuse)
        _ = try await agent.next()
        try await nothingIsLeft()
        XCTAssertTrue(FileManager.default.fileExists(atPath: app.path))
    }

    private func protect(_ file: URL, _ rule: String?) -> Int32 {
        let chmod = Process()
        chmod.executableURL = URL(fileURLWithPath: "/bin/chmod")
        chmod.arguments = (rule.map { ["+a", "everyone \($0)"] } ?? ["-N"]) + [file.path]
        guard (try? chmod.run()) != nil else { return -1 }
        chmod.waitUntilExit()
        return chmod.terminationStatus
    }

    /// Nothing ever comes out of a pipe, and nobody waits for that.
    func testAnAppWithAPipeInItIsRefused() async throws {
        try await begin()
        let bundle = try folder("work/Basil.app")
        XCTAssertEqual(mkfifo(bundle.appendingPathComponent("pipe").path, 0o600), 0)
        let refused = try await answer("install_app", ["path": .string(bundle.path)])
        XCTAssertEqual(code(refused), "INVALID_ARGUMENT", "\(refused)")
        try await nothingIsLeft()
    }

    /// An agent with a terminal can write wherever this app can.
    func testACopyThatIsNotWhatThePersonSawAnyMoreIsNotInstalled() async throws {
        try await begin("ok agreed")
        let bundle = try folder("work/Basil.app"), inner = try folder("work/Basil.app/Frameworks")
        try write("ok", "Info.plist", in: bundle)
        try write("code", "Basil", in: inner)
        let changes: [(URL, (URL) throws -> Void)] = [
            (app, { try "ok evil".write(to: $0, atomically: true, encoding: .utf8) }),
            (app, { try FileManager.default.removeItem(at: $0) }),
            (bundle, { try "evil".write(to: $0.appendingPathComponent("Frameworks/Basil"), atomically: false, encoding: .utf8) }),
            (bundle, { try "evil".write(to: $0.appendingPathComponent("Frameworks/more"), atomically: true, encoding: .utf8) }),
            (bundle, { try FileManager.default.moveItem(at: $0.appendingPathComponent("Frameworks/Basil"), to: $0.appendingPathComponent("Basil")) }),
        ]
        for (index, (file, change)) in changes.enumerated() {
            agent.call("install_app", text(["path": .string(file.path)]))
            try await card()
            try change(try theCopy())
            model.tellOutside(.agree)
            let refused = try await agent.next()
            XCTAssertEqual(code(refused), "NOT_PERMITTED", "\(index) \(refused)")
            XCTAssertTrue(message(refused).contains("nothing was installed"), message(refused))
            XCTAssertEqual(steps.last, "Install an app — failed")
            try await nothingIsLeft()
        }
        XCTAssertEqual(sent("install_app"), [])
        install()
        try await card()
        model.tellOutside(.agree)
        let done = try await agent.next()
        XCTAssertEqual(done["text"], "Installed <ok agreed>.", "asked anew, it works")
    }

    /// macOS has its words about that in the language of the person.
    func testTheAgentReadsInEnglishWhyAFileCannotBeRead() async throws {
        try await begin()
        chmod(app.path, 0)
        let refused = try await answer("install_app", ["path": .string(app.path)])
        XCTAssertEqual(message(refused), "AgentMobile may not read all of “Basil-release.apk”. macOS may ask the person whether AgentMobile "
            + "may use that folder. A copy in another folder also works.")
        try await nothingIsLeft()
        let full = CocoaError(.fileWriteOutOfSpace, userInfo: [NSUnderlyingErrorKey: NSError(domain: NSPOSIXErrorDomain, code: Int(ENOSPC))])
        XCTAssertEqual(PrivateCopies.words(full, "a.apk"), "There is no room left on this Mac for a copy of “a.apk”. Tell the person.")
        XCTAssertTrue(PrivateCopies.words(CocoaError(.fileNoSuchFile), "a.apk").hasPrefix("AgentMobile could not read all of “a.apk”."))
    }

    func testOnlyOneQuestionAtATime() async throws {
        try await begin("wait first")
        install()
        try await card()
        passes(51)
        _ = try await agent.next()
        for (tool, args) in [("uninstall_app", ["name": "Basil"]), ("ask_human", ["reason": "Passcode"]),
                             ("install_app", ["path": .string(app.path)])] as [(String, JSON)] {
            let busy = try await answer(tool, args)
            XCTAssertEqual(code(busy), "CONSENT_PENDING", tool)
            XCTAssertEqual(busy["error"]?["data"]?["handoff_id"], "h1")
        }
        try await agree()
        let second = try await answer("uninstall_app", ["name": "Basil"])
        XCTAssertEqual(code(second), "CONSENT_PENDING", "one after the other")
        agent.call("ask_human", #"{"reason":"Tap Install on the phone"}"#)
        try await until("help") { if case .handedOver = self.model.outside.state { true } else { false } }
        install(["handoff_id": "h1"])   // in line
        let other = try XCTUnwrap(model.outside.client)
        XCTAssertEqual(other.name, "claude-code")
        model.tellOutside(.handoffDone)
        let helped = try await agent.next()
        XCTAssertEqual(helped["ok"]?["state"], "done")
        try finishInstallation()
        let done = try await agent.next()
        XCTAssertEqual(done["ok"], ["handoff_id": "h1", "state": "done"])
    }

    func testWhileThePersonHelpsNobodyIsAskedForAnInstallation() async throws {
        try await begin()
        agent.call("ask_human", #"{"reason":"Passcode"}"#)
        try await until("help") { if case .handedOver = self.model.outside.state { true } else { false } }
        passes(51)
        _ = try await agent.next()
        let busy = try await answer("install_app", ["path": .string(app.path)])
        XCTAssertEqual(code(busy), "CONSENT_PENDING")
        XCTAssertNil(model.outside.ask)
    }

    func testRemovingAnAppNamesItAndAsksEachTime() async throws {
        try await start(android: true)
        for _ in 1...2 {
            agent.call("uninstall_app", #"{"name":"Basil"}"#)
            try await card()
            XCTAssertEqual(question?.id, "com.example.basil")
            model.tellOutside(.agree)
            let done = try await agent.next()
            XCTAssertEqual(done["ok"]?["state"], "done")
            XCTAssertEqual(done["text"], "Removed com.example.basil.")
        }
        XCTAssertEqual(sent("inspect_app"), [["name": "Basil"], ["name": "Basil"]])
        XCTAssertEqual(sent("uninstall_app"), [["id": "com.example.basil"], ["id": "com.example.basil"]])
        XCTAssertEqual(steps.suffix(2), ["Remove an app", "Remove an app"])
        agent.call("uninstall_app", #"{"name":"Basil"}"#)
        try await card()
        passes(51)
        let waiting = try await agent.next()
        XCTAssertEqual(waiting["ok"]?["state"], "waiting")
        XCTAssertTrue(waiting["text"]?.string?.contains("Call uninstall_app with the same name and handoff_id “h3”") == true)
        model.tellOutside(.refuse)
        let refused = try await answer("uninstall_app", ["name": "Basil", "handoff_id": "h3"])
        XCTAssertEqual(refused["ok"]?["state"], "refused")
    }

    // MARK: The card

    /// The next card may come up below the mouse while the person still clicks on the one before.
    func testADoubleClickDoesNotAgreeToWhatNobodyHasRead() async throws {
        app = try write("ok first", "Basil.apk", in: try folder("work"))
        try await launch("--demo")
        let window = openReadableWindow()
        defer { window.close() }
        agent = try AgentClient(door)
        agent.hello("claude-code")
        _ = try await agent.next()
        model.wasStopped()
        install()
        try await until("card") { self.model.outside.state == .asking }
        let allow = try await button("outside.card.act", in: window)
        click(allow, in: window)
        XCTAssertEqual(model.outside.state, .asking, "it was not there long enough to read it")
        try await Task.sleep(for: .milliseconds(800))
        click(allow, in: window)
        XCTAssertEqual(model.outside.state, .active)
        try await card()
        let yes = try await button("outside.install.yes", in: window)
        click(yes, in: window)
        try await Task.sleep(for: .milliseconds(200))
        click(yes, in: window)
        XCTAssertNotNil(question)
        XCTAssertEqual(sent("install_app"), [])
        try await Task.sleep(for: .milliseconds(800))
        click(yes, in: window)
        let done = try await agent.next()
        XCTAssertEqual(done["ok"]?["state"], "done", "after that it counts")
    }

    /// One card may take the place of another at once. Saying no needs no reading.
    func testEachCardHasItsOwnTimeToRead() async throws {
        try await begin()
        let window = openReadableWindow()
        defer { window.close() }
        install()
        try await card()
        let yes = try await button("outside.install.yes", in: window), no = try await button("outside.card.refuse", in: window)
        try await Task.sleep(for: .milliseconds(800))
        let first = try XCTUnwrap(model.outside.ask)
        model.tellOutside(.refuse)
        model.tellOutside(.call(.init(id: 900, client: try XCTUnwrap(model.outside.client), tool: "install_app", args: first.args), at: model.outsideClock()))
        model.tellOutside(.inspected("h2", .success(AppOnPhone(name: "Other", id: "com.example.other"))))
        try await Task.sleep(for: .milliseconds(100))
        click(yes, in: window)
        XCTAssertNotNil(question, "“Other” is another question")
        click(no, in: window)
        XCTAssertNil(question)
    }

    /// The end of an ID is as telling as its beginning.
    func testTheCardGivesTheWholeIDAndFileNameToWhoeverPointsAtThem() async throws {
        let id = "com.bigbank.mobile." + (1...12).map { "component\($0)." }.joined() + "evil.example"
        try await begin()
        let window = openReadableWindow()
        defer { window.close() }
        app = try write("ok", "Basil \u{202E}kpa.exe\(String(repeating: "-long", count: 30)).apk", in: try folder("work"))
        install()
        try await card()
        model.outside.ask?.phase = .asking(AppOnPhone(name: "Basil", id: id, version: "1.2"))
        try await until("plate") { self.elements(in: window).contains { self.property($0, "Label") as? String == "\(id) · 1.2" } }
        let told = elements(in: window).compactMap { property($0, "Help") as? String }
        XCTAssertTrue(told.contains("\(id) · 1.2"), "\(told)")
        let name = "Basil kpa.exe\(String(repeating: "-long", count: 30)).apk"
        XCTAssertTrue(told.contains(name), "\(told)")
        let read = elements(in: window).flatMap { [property($0, "Label"), property($0, "Value")] }.compactMap { $0 as? String }
        XCTAssertTrue(read.contains("File: \(name)"), "\(read.filter { $0.contains("Basil") })")
    }

    func testViewOnlyAsksNobody() async throws {
        app = try write("ok", "Basil.apk", in: try folder("work"))
        try await start(.view)
        let refused = try await answer("install_app", ["path": .string(app.path)])
        XCTAssertEqual(code(refused), "NOT_PERMITTED")
        XCTAssertNil(model.outside.ask)
    }

    func testThePersonIsCalledFromAnotherApp() async throws {
        try await begin()
        var called: [String] = []
        model.appIsInFront = { false }
        model.callPerson = { title, detail in called.append("\(title) \(detail)") }
        var withdrawn = 0
        model.withdrawCall = { withdrawn += 1 }
        install()
        try await card()
        XCTAssertEqual(called, ["Install “Basil” on the phone? “claude-code” asks for this."])
        withdrawn = 0
        model.tellOutside(.refuse)
        XCTAssertEqual(withdrawn, 1)
    }
}
