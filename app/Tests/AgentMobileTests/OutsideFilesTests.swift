import AVFoundation
import SwiftUI
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// Files, shell and recording: only as far as the person has set it.
final class OutsideFilesTests: OutsideCase {
    private var shared: URL!

    /// An Android phone, and a folder that the person has chosen in the menu.
    private func share() async throws {
        shared = try folder("work/share")
        try await start(android: true)
        model.pickFolder = { [shared] in shared }
        model.chooseSharedFolder()
        try await until("chosen") { self.model.sharedFolder != nil }
    }

    private func link(_ name: String, to place: String) throws {
        try FileManager.default.createSymbolicLink(atPath: shared.appendingPathComponent(name).path, withDestinationPath: place)
    }

    // MARK: Files

    func testWithoutAFolderNothingIsCopiedAndTheAgentLearnsWhereItIsSet() async throws {
        try await start(android: true)
        for (tool, args) in [("push_file", ["from": "a.txt", "to": "/sdcard/a.txt"]), ("pull_file", ["from": "/sdcard/a.txt", "to": "a.txt"])] as [(String, JSON)] {
            let refused = try await answer(tool, args)
            XCTAssertEqual(code(refused), "NOT_PERMITTED")
            XCTAssertTrue(message(refused).contains("Android > \(L("menu.agents")) > \(L("menu.agents.folder"))"), message(refused))
            XCTAssertEqual(sent(tool), [])
        }
    }

    func testFilesInTheFolderGoWithTheirRealPath() async throws {
        try await share()
        try write("x", "a.txt", in: shared)
        try write("x", "b.txt", in: try folder("work/share/sub"))
        try link("inner", to: "sub")
        let real = shared.path
        for (from, to) in [("a.txt", "/a.txt"), ("sub/../a.txt", "/a.txt"), ("inner/b.txt", "/sub/b.txt"), (real + "/a.txt", "/a.txt")] {
            let answer = try await answer("push_file", ["from": .string(from), "to": "/sdcard/a.txt"])
            XCTAssertNotNil(answer["ok"], "\(from) \(answer)")
            XCTAssertEqual(sent("push_file").last, ["from": .string(real + to), "to": "/sdcard/a.txt"])
        }
        for (to, place) in [("new.txt", "/new.txt"), ("inner/new.txt", "/sub/new.txt"), ("a.txt", "/a.txt")] {
            let answer = try await answer("pull_file", ["from": "/sdcard/a.txt", "to": .string(to)])
            XCTAssertNotNil(answer["ok"], "\(to) \(answer)")
            XCTAssertEqual(sent("pull_file").last, ["from": "/sdcard/a.txt", "to": .string(real + place)])
        }
        XCTAssertFalse(model.activity.plainText.contains("txt"), "no names in the log")
        XCTAssertEqual(steps.last, "Fetch a file from the phone")
    }

    func testNothingLeadsOutOfTheFolder() async throws {
        try await share()
        let outside = try folder("work/private")
        try write("secret", "key", in: outside)
        // It starts with the same letters.
        try write("secret", "key", in: try folder("work/share-not"))
        try link("out", to: "../private"); try link("key", to: outside.path + "/key"); try link("gone", to: "/nowhere")
        for from in ["../private/key", "out/key", "key", outside.path + "/key", "../share-not/key", "/etc/hosts", "sub/../../private/key"] {
            let refused = try await answer("push_file", ["from": .string(from), "to": "/sdcard/key"])
            XCTAssertTrue(["NOT_PERMITTED", "NOT_FOUND"].contains(code(refused) ?? ""), "\(from) \(refused)")
        }
        for from in ["", ".", "nothing.txt"] {
            let refused = try await answer("push_file", ["from": .string(from), "to": "/sdcard/key"])
            XCTAssertNotNil(refused["error"], from)
        }
        for to in ["../new", "out/new", "key", "gone", outside.path + "/new", "../share-not/new", "/etc/new", "", ".", "..", "no/such/new", "sub/", "out"] {
            let refused = try await answer("pull_file", ["from": "/sdcard/a", "to": .string(to)])
            XCTAssertNotNil(refused["error"], to)
        }
        XCTAssertEqual(sent("push_file") + sent("pull_file"), [])
        let named = try await answer("push_file", ["from": "../private/key", "to": "/sdcard/key"])
        XCTAssertTrue(message(named).contains(shared.path), "the agent learns which folder it is")
    }

    /// The chosen folder itself could be moved away and a link put in its place.
    func testAFolderThatBecameALinkIsNotTheOneThatWasChosen() async throws {
        try await share()
        let outside = try folder("work/private")
        try write("secret", "key", in: outside)
        try FileManager.default.removeItem(at: shared)
        try FileManager.default.createSymbolicLink(at: shared, withDestinationURL: outside)
        let refused = try await answer("push_file", ["from": "key", "to": "/sdcard/key"])
        XCTAssertEqual(code(refused), "NOT_PERMITTED")
    }

    // MARK: The menu

    /// The menu itself, with the items that a person clicks.
    func testTheMenuIsWhereBothAreSetAndShowsThatTheShellIsOn() async throws {
        for language in ["en", "zh-Hans"] {
            Strings.language = language
            model = nil
            shared = try folder("work/share")
            try await launch("app", live: false)
            model.pickFolder = { [shared] in shared }
            func items() throws -> (title: String, items: [NSMenuItem]) {
                let menu = NSHostingMenu(rootView: AgentAccessItems(model: model))
                menu.update()
                let outer = try XCTUnwrap(menu.items.first)
                outer.submenu?.update()
                return (outer.title, outer.submenu?.items ?? [])
            }
            func choose(_ key: String) throws {
                let item = try XCTUnwrap(try items().items.first { $0.title == L(key) }, key)
                item.menu?.performActionForItem(at: item.menu!.index(of: item))
            }
            XCTAssertEqual(try items().title, L("menu.agents"))
            try choose("menu.agents.shell")
            XCTAssertTrue(model.agentMayUseShell)
            XCTAssertEqual(try items().title, L("menu.agents.shellIsOn"))
            XCTAssertTrue(try items().title.contains("⚠︎"))
            XCTAssertEqual(try items().items.first { $0.title == L("menu.agents.shell") }?.state, .on)
            try choose("menu.agents.shell")
            XCTAssertFalse(model.agentMayUseShell)
            XCTAssertEqual(try items().title, L("menu.agents"))
            try choose("menu.agents.folder")
            try await until("chosen") { self.model.sharedFolder != nil }
            XCTAssertTrue(try items().items.contains { $0.title == L("menu.agents.folder.now", "share") })
            try choose("menu.agents.folder.none")
            XCTAssertNil(model.sharedFolder)
            await withCheckedContinuation { done in model.shutDown { done.resume() } }
        }
    }

    // MARK: Shell

    func testTheShellRunsOnlyWhileTheSwitchIsOn() async throws {
        try await start(android: true)
        let off = try await answer("shell", ["command": "id secret"])
        XCTAssertEqual(code(off), "NOT_PERMITTED")
        XCTAssertTrue(message(off).contains("Android > \(L("menu.agents")) > \(L("menu.agents.shell"))"), message(off))
        model.allowShell(true)
        let on = try await answer("shell", ["command": "id secret"])
        XCTAssertNotNil(on["ok"])
        agent.call("shell", #"{"command":"sleep 20","fake":"hold"}"#)
        try await until("runs") { self.model.outside.running?.tool == "shell" }
        model.allowShell(false)
        let ended = try await agent.next()
        XCTAssertEqual(code(ended), "NOT_PERMITTED")
        XCTAssertTrue(message(ended).contains("took back the permission"), message(ended))
        let again = try await answer("shell", ["command": "id"])
        XCTAssertEqual(code(again), "NOT_PERMITTED")
        XCTAssertEqual(sent("shell").count, 2)
        XCTAssertFalse(model.activity.plainText.contains("secret"))
    }

    func testTakingOverEndsTheShell() async throws {
        try await start(android: true)
        model.allowShell(true)
        agent.call("shell", #"{"command":"sleep 20","fake":"hold"}"#)
        try await until("runs") { self.model.outside.running?.tool == "shell" }
        touchPicture()
        let taken = try await agent.next()
        XCTAssertEqual(code(taken), "HUMAN_TAKEOVER")
        XCTAssertTrue(model.agentMayUseShell, "Continue brings everything back")
    }

    /// The helper carries out the steps by itself, so every step is looked at before.
    func testABatchGetsNoFurtherThanItsSteps() async throws {
        try await share()
        try write("x", "a.txt", in: shared)
        let tap: JSON = ["tool": "tap", "args": ["at": ["x": 0.5, "y": 0.5]]]
        func batch(_ step: JSON) async throws -> JSON { try await answer("batch", ["steps": [tap, step]]) }
        for (step, expected) in [(["tool": "shell", "args": ["command": "id"]], "NOT_PERMITTED"),
                                 (["tool": "push_file", "args": ["from": "../x", "to": "/sdcard/x"]], "NOT_FOUND"),
                                 (["tool": "push_file", "args": ["from": "/etc/hosts", "to": "/sdcard/x"]], "NOT_PERMITTED"),
                                 (["tool": "push_file", "from": "/etc/hosts", "to": "/sdcard/x"], "INVALID_ARGUMENT"),
                                 (["tool": "batch", "args": ["steps": [["tool": "shell", "args": ["command": "id"]]]]], "NOT_PERMITTED"),
                                 (["tool": "uninstall_app", "args": ["id": "com.example.basil"]], "INVALID_ARGUMENT"),
                                 (["tool": "install_app", "args": ["path": "/x.apk"]], "INVALID_ARGUMENT"),
                                 (["tool": "record_screen", "args": ["on": true]], "INVALID_ARGUMENT")] as [(JSON, String)] {
            let refused = try await batch(step)
            XCTAssertEqual(code(refused), expected, "\(step)")
            XCTAssertTrue(message(refused).hasPrefix("Step 2: ") && message(refused).hasSuffix("No step was done."), message(refused))
        }
        // Whatever else this app does with a call comes after that, such as finding a word again in the picture.
        let word: JSON = ["tool": "tap", "args": ["at": ["observation_id": "o1", "ref": "w1"]]]
        let withWord = try await answer("batch", ["steps": [word, ["tool": "shell", "args": ["command": "id"]]]])
        XCTAssertEqual(code(withWord), "NOT_PERMITTED")
        XCTAssertEqual(sent("batch"), [])
        let fine = try await batch(["tool": "push_file", "args": ["from": "a.txt", "to": "/sdcard/x"], "also": "this"])
        XCTAssertNotNil(fine["ok"])
        XCTAssertEqual(sent("batch"), [["steps": [tap, ["tool": "push_file", "args": ["from": .string(shared.path + "/a.txt"), "to": "/sdcard/x"]]]]])
        model.allowShell(true)
        agent.call("batch", #"{"steps":[{"tool":"shell","args":{"command":"id"}}],"fake":"hold"}"#)
        try await until("runs") { self.model.outside.running?.tool == "batch" }
        model.allowShell(false)
        let ended = try await agent.next()
        XCTAssertEqual(code(ended), "NOT_PERMITTED")
    }

    func testAnIPhoneHasNeither() async throws {
        try await start()
        model.allowShell(true)
        model.setSharedFolder(SharedFolder(try folder("work/share")))
        for (tool, args) in [("shell", ["command": "id"]), ("push_file", ["from": "a", "to": "/a"]), ("pull_file", ["from": "/a", "to": "a"])] as [(String, JSON)] {
            let refused = try await answer(tool, args)
            XCTAssertEqual(code(refused), "UNSUPPORTED", tool)
        }
    }

    /// Any program of this person can speak to the socket, and the helper has calls that are meant for this app alone.
    func testAToolThatNobodyKnowsStaysInTheApp() async throws {
        try await start()
        let before = commands()
        let args: JSON = ["path": "/tmp/Secret.ipa", "name": "Secret", "id": 1]
        for tool in ["inspect_app", "rest", "ready", "cancel", "something_new", "Tap", "tap ", ""] {
            let refused = try await answer(tool, args)
            XCTAssertEqual(code(refused), "UNSUPPORTED", "\(tool) \(refused)")
        }
        XCTAssertEqual(commands(), before, "nothing for the helper")
        XCTAssertEqual(model.outside.state, .active)
        let tap = try await answer("tap")
        XCTAssertNotNil(tap["ok"], "\(tap)")
    }

    func testABatchHasNoStepThatTheAppWouldNotDo() async throws {
        try await start()
        let tap: JSON = ["tool": "tap", "args": ["at": ["x": 0.5, "y": 0.5]]]
        for tool in ["inspect_app", "rest", "ready", "cancel", "something_new", "", "list_phones", "phone_status", "ask_human"] {
            let step: JSON = ["tool": .string(tool), "args": ["path": "/tmp/Secret.ipa", "reason": "x"]]
            for steps in [[tap, step], [tap, ["tool": "batch", "args": ["steps": [step]]]]] as [JSON] {
                let refused = try await answer("batch", ["steps": steps])
                XCTAssertEqual(code(refused), "INVALID_ARGUMENT", "\(tool) \(refused)")
                XCTAssertTrue(message(refused).hasPrefix("Step 2: ") && message(refused).hasSuffix("No step was done."), message(refused))
            }
        }
        for step in ["tap", ["args": [:]], ["tool": 3]] as [JSON] {
            let refused = try await answer("batch", ["steps": [step]])
            XCTAssertEqual(code(refused), "INVALID_ARGUMENT", "\(step) \(refused)")
        }
        XCTAssertEqual(sent("batch"), [])
        XCTAssertEqual(model.outside.state, .active, "nobody has to help")
    }

    func testViewOnlyGetsNoneOfIt() async throws {
        set("FAKE_ANDROID", "alone")
        try await start(android: true, .view)
        model.allowShell(true)
        for tool in ["shell", "push_file", "pull_file", "record_screen"] {
            let refused = try await answer(tool, ["on": true, "command": "id"])
            XCTAssertEqual(code(refused), "NOT_PERMITTED", tool)
        }
        XCTAssertFalse(model.isRecording)
    }

    /// An agent on this Mac can write preferences, so there is nothing to write.
    func testBothSettingsAreOffAfterARestartAndNoMessageReachesThem() async throws {
        try await share()
        model.allowShell(true)
        let stored = defaults.persistentDomain(forName: "agentmobile.tests.\(ProcessInfo.processInfo.processIdentifier)") ?? [:]
        XCTAssertFalse("\(stored)".contains("share") || "\(stored)".lowercased().contains("shell"), "\(stored)")
        await withCheckedContinuation { done in model.shutDown { done.resume() } }
        try await start(android: true)
        XCTAssertFalse(model.agentMayUseShell); XCTAssertNil(model.sharedFolder)
        for tool in ["allow_shell", "set_folder", "settings"] { _ = try await answer(tool, ["on": true, "path": "/", "shell": true]) }
        agent.send(#"{"t":"settings","shell":true,"folder":"/"}"#)
        let off = try await answer("shell", ["command": "id", "allowed": true])
        XCTAssertEqual(code(off), "NOT_PERMITTED")
        XCTAssertFalse(model.agentMayUseShell); XCTAssertNil(model.sharedFolder)
    }

    func testClosingThePanelChangesNothing() async throws {
        try await share()
        model.pickFolder = { nil }
        model.chooseSharedFolder()
        try await Task.sleep(for: .milliseconds(50))
        XCTAssertEqual(model.sharedFolder?.path, shared.path)
        model.setSharedFolder(nil)
        let off = try await answer("push_file", ["from": "a", "to": "/a"])
        XCTAssertEqual(code(off), "NOT_PERMITTED")
    }

    // MARK: Recording

    private func film(_ seconds: Double) async throws {
        let end = Date().addingTimeInterval(seconds)
        while Date() < end { source.frame(1170, 2532); try await Task.sleep(for: .milliseconds(30)) }
    }

    /// Path of a recording that plays.
    @discardableResult
    private func movie(_ answer: JSON) async throws -> URL {
        let path = try XCTUnwrap(answer["ok"]?["path"]?.string, "\(answer)")
        let seconds = try await AVURLAsset(url: URL(fileURLWithPath: path)).load(.duration).seconds
        XCTAssertEqual(try XCTUnwrap(answer["ok"]?["seconds"]?.number), seconds, accuracy: 0.06)
        let size = try FileManager.default.attributesOfItem(atPath: path)[.size] as? Double
        XCTAssertEqual(answer["ok"]?["bytes"]?.number, size)
        XCTAssertTrue(answer["text"]?.string?.contains(path) == true)
        return URL(fileURLWithPath: path)
    }

    func testRecordingGivesAFileWithItsLengthAndSize() async throws {
        try await start()
        let on = try await answer("record_screen", ["on": true])
        XCTAssertEqual(on["ok"], ["recording": true])
        XCTAssertTrue(model.isRecording)
        let twice = try await answer("record_screen", ["on": true])
        XCTAssertEqual(twice["ok"], ["recording": true])
        try await film(0.6)
        let off = try await answer("record_screen", ["on": false])
        XCTAssertFalse(model.isRecording)
        let file = try await movie(off)
        XCTAssertEqual(file.deletingLastPathComponent().path, files.path)
        XCTAssertGreaterThan(try XCTUnwrap(off["ok"]?["seconds"]?.number), 0.4)
        XCTAssertFalse(off["text"]?.string?.contains("had ended before") == true)
        let none = try await answer("record_screen", ["on": false])
        XCTAssertEqual(code(none), "INVALID_ARGUMENT")
        XCTAssertEqual(sent("record_screen"), [], "the app does it")
        XCTAssertEqual(steps.filter { $0.hasPrefix("Record the screen") }.count, 4)
        XCTAssertFalse(model.activity.plainText.contains(".mov"))
    }

    func testTheRecordingOfThePersonIsNotTheAgentsToStop() async throws {
        try await start()
        model.toggleRecording()
        let on = try await answer("record_screen", ["on": true])
        XCTAssertEqual(code(on), "DEVICE_BUSY")
        let off = try await answer("record_screen", ["on": false])
        XCTAssertEqual(code(off), "NOT_PERMITTED")
        XCTAssertTrue(model.isRecording)
        touchPicture()
        try await Task.sleep(for: .milliseconds(100))
        XCTAssertTrue(model.isRecording, "it does not end with the agent either")
        model.toggleRecording()
        try await until("saved") { self.model.toast?.file != nil }
        model.tellOutside(.goOn)
        let gone = try await answer("record_screen", ["on": false])
        XCTAssertEqual(code(gone), "INVALID_ARGUMENT", "nor does the agent hear where it is")
    }

    /// The agent can open the file, so it holds nothing from the time after that.
    func testARecordingEndsWhenTheAgentMayNotLookAndIsKeptForIt() async throws {
        try await start()
        let ends: [(String, () -> Void, () -> Void)] = [
            ("takeover", { self.touchPicture() }, { self.model.tellOutside(.goOn) }),
            ("standby", { self.passes(181) }, {}),
            ("the person", { self.model.toggleRecording() }, {}),
            ("help", { self.agent.call("ask_human", #"{"reason":"Unlock it"}"#) }, { self.model.tellOutside(.handoffDone) }),
        ]
        for (name, end, back) in ends {
            let on = try await answer("record_screen", ["on": true])
            XCTAssertTrue(on["text"]?.string?.contains("when you ask the person for help") == true, "\(on)")
            try await film(0.3)
            end()
            try await until("\(name) ends it") { !self.model.isRecording }
            back()
            if name == "help" { _ = try await agent.next() }
            let kept = try await answer("record_screen", ["on": false])
            try await movie(kept)
            XCTAssertTrue(kept["text"]?.string?.contains("had ended before") == true, "\(name) \(kept)")
            XCTAssertTrue(kept["text"]?.string?.contains("you asked the person for help") == true, "\(kept)")
        }
    }

    /// The app needs no phone to say where the file is, and nobody has to allow anything for that.
    func testTheFileIsToldWithoutAPhone() async throws {
        try await start()
        _ = try await answer("record_screen", ["on": true])
        try await film(0.3)
        model.disconnect()
        let other = try AgentClient(door)
        defer { other.hangUp() }
        other.hello("codex")
        _ = try await other.next()
        other.call("record_screen", #"{"on":false}"#)
        let stranger = try await other.next()
        XCTAssertEqual(code(stranger), "PHONE_NOT_READY", "it is not told that there is a file")
        let kept = try await answer("record_screen", ["on": false])
        try await movie(kept)
        XCTAssertTrue(kept["text"]?.string?.contains("had ended before") == true, "\(kept)")
        XCTAssertEqual(model.outside.state, .none, "no card")
        let again = try await answer("record_screen", ["on": false])
        XCTAssertEqual(code(again), "PHONE_NOT_READY", "it has heard of it")
        let on = try await answer("record_screen", ["on": true])
        XCTAssertEqual(code(on), "PHONE_NOT_READY")
    }

    /// Nobody got the answer, so the agent can ask for the file again.
    func testWhoCancelsThatCallCanAskAgain() async throws {
        try await start()
        _ = try await answer("record_screen", ["on": true])
        try await film(0.3)
        model.disconnect()
        let call = agent.call("record_screen", #"{"on":false}"#)
        agent.send(#"{"t":"cancel","id":\#(call)}"#)
        try await Task.sleep(for: .milliseconds(700))
        XCTAssertTrue(model.outsideCalls.isEmpty)
        let kept = try await answer("record_screen", ["on": false])
        XCTAssertEqual(kept["id"], .number(Double(call + 1)), "nothing in between")
        try await movie(kept)
        XCTAssertNil(model.agentRecording, "now it was told")
    }

    func testANewRecordingDoesNotMakeTheAgentForgetTheOneBefore() async throws {
        try await start()
        _ = try await answer("record_screen", ["on": true])
        try await film(0.3)
        touchPicture()
        model.tellOutside(.goOn)   // the file may still be open
        let again = try await answer("record_screen", ["on": true])
        XCTAssertEqual(again["ok"], ["recording": true])
        let told = again["text"]?.string ?? ""
        // The file of the new one is there as well.
        let first = try XCTUnwrap(movies().first { told.contains("The one before ended early and is at \(files.path)/\($0.lastPathComponent).") }, told)
        try await film(0.3)
        let second = try await movie(try await answer("record_screen", ["on": false]))
        XCTAssertNotEqual(second.lastPathComponent, first.lastPathComponent)
        XCTAssertEqual(movies().count, 2)
        let third = try await answer("record_screen", ["on": true])
        XCTAssertFalse(third["text"]?.string?.contains("The one before") == true, "the agent has heard of that one")
    }

    private func movies() -> [URL] {
        ((try? FileManager.default.contentsOfDirectory(at: files, includingPropertiesForKeys: nil)) ?? []).filter { $0.pathExtension == "mov" }
    }

    func testLosingThePhoneOrTheAgentEndsAndKeepsIt() async throws {
        for name in ["phone", "agent", "quit"] {
            try await start()
            _ = try await answer("record_screen", ["on": true])
            try await film(0.3)
            switch name {
            case "phone": model.disconnect()
            case "agent": agent.hangUp()
            default: await withCheckedContinuation { done in model.shutDown { done.resume() } }
            }
            try await until("\(name) ends it") { !self.model.isRecording }
            await model.finishRecording()
            let made = try XCTUnwrap(FileManager.default.contentsOfDirectory(at: files, includingPropertiesForKeys: nil).first { $0.pathExtension == "mov" }, name)
            let seconds = try await AVURLAsset(url: made).load(.duration).seconds
            XCTAssertGreaterThan(seconds, 0.2, name)
            try FileManager.default.removeItem(at: made)
            if name != "quit" { await withCheckedContinuation { done in model.shutDown { done.resume() } } }
        }
    }

    func testAnotherAgentDoesNotGetTheFile() async throws {
        try await start()
        _ = try await answer("record_screen", ["on": true])
        agent.hangUp()
        try await until("over") { !self.model.isRecording && self.model.agentRecording != nil }
        try await admit()
        let none = try await answer("record_screen", ["on": false])
        XCTAssertEqual(code(none), "INVALID_ARGUMENT")
    }

    func testARecordingThatCannotStartSaysSo() async throws {
        try await start()
        try FileManager.default.createDirectory(at: files.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data().write(to: files)   // a file where the folder should be
        let failed = try await answer("record_screen", ["on": true])
        XCTAssertEqual(code(failed), "PHONE_NOT_READY")
        XCTAssertFalse(model.isRecording)
    }
}
