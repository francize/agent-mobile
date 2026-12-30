import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// An agent, the app and the phone together: consent, takeover, standby, and what is left when one of them ends.
final class EndToEndTests: EndToEndCase {
    // MARK: Before anybody allowed anything

    func testPhonesAndTheirStateAreToldWithoutAsking() async throws {
        try await openApp()
        let agent = try await agent()
        let list = try await agent.call("list_phones")
        expect(list, says: "Demo iPhone", "mirrored, ready")
        let status = try await agent.call("phone_status")
        expect(status, says: "mirrored, ready", "You may look at it and act")
        for text in [list.text, status.text] { XCTAssertFalse(text.contains(try XCTUnwrap(model.selectedID)), text) }
        XCTAssertEqual(words(), "", "no card")
    }

    /// Both ends have a list of their own.
    func testTheAppKnowsEveryToolThatTheAgentSees() async throws {
        let tools = try await agent().tools()
        let names = tools.compactMap { $0["name"]?.string }
        XCTAssertEqual(names.count, 29)
        XCTAssertEqual(Set(names), Set(AgentTool.allCases.map(\.rawValue) + ["list_phones", "phone_status", "virtual_desktop"]))
        for tool in tools {
            guard let known = AgentTool(rawValue: tool["name"]?.string ?? "") else { continue }
            XCTAssertEqual(tool["annotations"]?["readOnlyHint"], .bool(known.onlyLooks), known.rawValue)
        }
    }

    // MARK: Consent

    func testAnAgentThatConnectsNeedsNobodyToAgree() async throws {
        try await openApp()
        let agent = try await agent()
        expect(try await agent.call("tap_text", ["text": "Demo"]), says: "Tapped “Demo” (button)", "Demo opened")
        XCTAssertTrue(words().contains("claude-code"), "the window says who has the phone")
        XCTAssertEqual(model.outside.glow, 0.4)
    }

    func testViewOnlyLooksAndDoesNotAct() async throws {
        try await openApp()
        let agent = try await agent()
        try await stopped(agent)
        let look = agent.begin("observe")
        try await until("card") { self.words().contains("“claude-code”") }
        XCTAssertTrue(words().contains(L("outside.card.detail")))
        XCTAssertFalse(agent.isAnswered(look))
        try await press(.viewOnly)
        expect(try await agent.answer(to: look), says: "Observation t", "button “Demo”")
        expect(try await agent.call("tap_text", ["text": "Demo"]), "NOT_PERMITTED", says: "Nothing was done")
        expect(try await agent.call("observe"), says: "the home screen")
        expect(try await agent.call("phone_status"), says: "You may look at it, not act")
        XCTAssertEqual(model.outside.glow, 0.4)
    }

    func testAPictureComesWithTheControls() async throws {
        try await openApp()
        let agent = try await admitted(.viewOnly)
        let plain = try await agent.call("observe")
        XCTAssertNil(plain.picture)
        let look = try await agent.call("observe", ["image": true])
        expect(look, says: "button “Demo”")
        XCTAssertEqual(look.picture?.pixelsHigh, 1600)
        XCTAssertEqual(try XCTUnwrap(look.picture).pixelsWide, 739, accuracy: 1)
    }

    func testRefusingHoldsForThisConnectionOnly() async throws {
        try await openApp()
        let first = try await agent()
        try await stopped(first)
        let look = first.begin("observe")
        try await press(.refuse)
        expect(try await first.answer(to: look), "CONSENT_DENIED")
        expect(try await first.call("tap_text", ["text": "Demo"]), "CONSENT_DENIED")
        XCTAssertEqual(words(), "", "no second card")
        let second = try await agent()
        expect(try await second.call("observe"), says: "Observation t")
    }

    /// The client gives up after 60 seconds, so nobody lets it wait that long.
    func testAnAgentAsksAgainUntilThePersonAnswers() async throws {
        try await openApp()
        let agent = try await agent()
        try await stopped(agent)
        let first = agent.begin("tap_text", ["text": "Demo"])
        try await until("card") { !self.words().isEmpty }
        pass(51)
        expect(try await agent.answer(to: first), "CONSENT_PENDING", says: "Call the same tool again")
        let second = agent.begin("tap_text", ["text": "Demo"])
        try await until("waits again") { self.model.outsideCalls.count == 1 }
        try await press(.act)
        expect(try await agent.answer(to: second), says: "Tapped “Demo”")
    }

    // MARK: Acting

    func testATapTellsWhatItHitAndWhatChanged() async throws {
        try await openApp()
        let agent = try await admitted()
        expect(try await agent.call("tap_text", ["text": "Demo"]), says: "Tapped “Demo” (button)", "Demo opened")
        expect(try await agent.call("tap_text", ["text": "Count"]), says: "Tapped “Count” (button)", "“Count: 0” became “Count: 1”")
        expect(try await agent.call("tap_text", ["text": "Count"]), says: "“Count: 1” became “Count: 2”")
        expect(try await agent.call("tap_text", ["text": "Nothing"]), says: "Nothing changed")
        let wrong = try await agent.call("tap_text", ["text": "Edit"])
        expect(wrong, "AMBIGUOUS", says: "3 controls", "candidates")
        expect(try await agent.call("tap_text", ["text": "Edit", "same_row_as": "Sounds"]), says: "Editing: Sounds")
    }

    func testAnAndroidPhoneIsUsedInTheSameWay() async throws {
        try await openApp("platform=android")
        let agent = try await admitted()
        try await inDemo(agent)
        expect(try await agent.call("tap_text", ["text": "Wi-Fi"]), says: "The switch next to “Wi-Fi” is on")
        expect(try await agent.call("press", ["key": "home"]), says: "Pressed home")
        expect(try await agent.call("observe"), says: "the home screen")
    }

    // MARK: The person takes over

    func testAClickStopsTheAgentAndIsTheClickOfThePerson() async throws {
        try await openApp()
        let agent = try await admitted()
        try await inDemo(agent)
        let count = try await agent.call("observe").place(of: "Count")
        let hold = try await holding(agent)
        XCTAssertEqual(model.outside.glow, 0.9)

        touch(count)
        XCTAssertFalse(agentTouches)
        XCTAssertEqual(model.outside.glow, 0)
        expect(try await agent.answer(to: hold), "HUMAN_TAKEOVER", says: "during swipe", "Do not retry")
        expect(try await agent.call("observe"), "HUMAN_TAKEOVER", says: "They press Continue")
        XCTAssertTrue(words().contains(L("outside.paused")))

        try await press(.goOn)
        expect(try await agent.call("observe"), says: "“Count: 1”")
    }

    func testStopEndsTheConsent() async throws {
        try await openApp()
        let agent = try await admitted()
        try await press(.stop)
        try await until("ended") { self.words().isEmpty }
        XCTAssertEqual(model.outside.glow, 0)
        expect(try await agent.call("observe"), "HUMAN_TAKEOVER", says: "pressed Stop")
        let again = agent.begin("observe")
        try await press(.viewOnly)
        expect(try await agent.answer(to: again), says: "Observation t")
    }

    func testDisconnectEndsAPausedConsent() async throws {
        try await openApp()
        let agent = try await admitted()
        touch()
        try await press(.disconnect)
        try await until("ended") { self.words().isEmpty }
        expect(try await agent.call("observe"), "HUMAN_TAKEOVER", says: "asks them whether you may use the phone again")
        XCTAssertEqual(words(), "", "no card for the call that only hears of it")
    }

    // MARK: Standby

    func testAfterThreeQuietMinutesItGoesOnByItself() async throws {
        try await openApp()
        let agent = try await admitted()
        try await inDemo(agent)
        pass(181)
        try await until("standby") { self.words().contains(L("outside.standby")) }
        XCTAssertEqual(model.outside.glow, 0)
        expect(try await agent.call("tap_text", ["text": "Count"]), says: "Count: 1")
        XCTAssertEqual(model.outside.glow, 0.4)
    }

    func testAfterThePersonUsedThePhoneMeanwhileItAsks() async throws {
        try await openApp()
        let agent = try await admitted()
        try await inDemo(agent)
        let count = try await agent.call("observe").place(of: "Count")
        pass(181)
        touch(count)
        XCTAssertFalse(model.showsPausedPill, "nothing comes up while the person uses the phone")
        let look = agent.begin("observe")
        try await until("asks") { self.words().contains(L("outside.asks")) }
        pass(51)
        expect(try await agent.answer(to: look), "CONSENT_PENDING", says: "whether you may go on")
        let again = agent.begin("observe")
        try await until("waits again") { self.model.outsideCalls.count == 1 }
        XCTAssertFalse(agent.isAnswered(again))
        try await press(.goOn)
        expect(try await agent.answer(to: again), says: "“Count: 1”")
    }

    // MARK: The agent asks for a hand

    func testThePersonHelpsAndTheAgentGoesOn() async throws {
        try await openApp()
        let agent = try await admitted()
        try await inDemo(agent)
        let list = try await agent.call("observe").place(of: "List")
        let ask = agent.begin("ask_human", ["reason": "Enter the passcode"])
        try await until("card") { self.words().contains("Enter the passcode") }
        pass(51)
        let waiting = try await agent.answer(to: ask)
        expect(waiting, says: "not done yet", "handoff_id “h1”")
        expect(try await agent.call("observe"), "CONSENT_PENDING", says: "handoff_id “h1”")
        touch(list)
        let goesOn = agent.begin("ask_human", ["handoff_id": "h1"])
        try await until("waits") { self.model.outsideCalls.count == 1 }
        try await press(.done)
        expect(try await agent.answer(to: goesOn), says: "it is done")
        expect(try await agent.call("observe"), says: "“Row 1”")
    }

    func testThePersonMayRefuseToHelp() async throws {
        try await openApp()
        let agent = try await admitted(.viewOnly)
        let ask = agent.begin("ask_human", ["reason": "Pay"])
        try await press(.refuse)
        expect(try await agent.answer(to: ask), says: "did not do it")
        expect(try await agent.call("observe"), says: "Observation t")
    }

    // MARK: Skydive

    func testSkydiveAndAnAgentNeverHaveThePhoneTogether() async throws {
        defaults.set(true, forKey: AppModel.consentKey)
        try await openApp()
        let agent = try await admitted()
        try await inDemo(agent)
        let hold = try await holding(agent)
        model.openAgent()
        expect(try await agent.answer(to: hold), "HUMAN_TAKEOVER", says: "may or may not have reached the phone")
        try await until("Skydive") { if case .ready = self.model.bar.state { true } else { false } }
        expect(try await agent.call("observe"), "DEVICE_BUSY", says: "Skydive")

        model.closeAgent()
        expect(try await agent.call("observe"), "HUMAN_TAKEOVER")
        try await press(.goOn)
        expect(try await agent.call("tap_text", ["text": "Count"]), says: "Count: 1")
    }

    func testAnAgentThatComesWhileSkydiveRunsGetsNoCard() async throws {
        defaults.set(true, forKey: AppModel.consentKey)
        try await openApp()
        model.openAgent()
        try await until("Skydive") { if case .ready = self.model.bar.state { true } else { false } }
        let agent = try await agent()
        expect(try await agent.call("observe"), "DEVICE_BUSY", says: "Skydive")
        expect(try await agent.call("phone_status"), says: "Skydive or another agent has it")
        XCTAssertEqual(words(), "")
    }

    // MARK: Two agents

    func testTheSecondAgentWaitsUntilTheFirstLeft() async throws {
        try await openApp()
        let first = try await admitted()
        let second = try await agent("codex")
        expect(try await second.call("observe"), "DEVICE_BUSY", says: "Another agent")
        XCTAssertTrue(words().contains("claude-code"))
        await first.quit()
        try await until("left") { self.words().isEmpty }
        expect(try await second.call("observe"), says: "Observation t")
        XCTAssertTrue(words().contains("codex"))
    }

    // MARK: When one of them ends

    func testAnAgentThatDiesLetsGoOfThePhone() async throws {
        try await openApp()
        let first = try await admitted()
        try await inDemo(first, "Drawing")
        _ = try await holding(first)
        first.die()
        try await until("lifted") { !self.agentTouches && self.words().isEmpty }

        let second = try await admitted(.act, "codex")
        // An iPhone cannot be told that a finger is called off, so it moves a little before it lifts: that is no tap.
        expect(try await second.call("tap_text", ["text": "Show strokes"]), says: "Stroke 1: 0.50 0.75 to 0.50 0.71")
    }

    func testTheCardGoesWithTheAgent() async throws {
        try await openApp()
        let agent = try await agent()
        try await stopped(agent)
        _ = agent.begin("observe")
        try await until("card") { !self.words().isEmpty }
        await agent.quit()
        try await until("no card") { self.words().isEmpty }
    }

    func testTheAgentOutlivesTheApp() async throws {
        try await openApp()
        let agent = try await admitted()
        try await inDemo(agent)
        let hold = try await holding(agent)
        await closeApp()
        expect(try await agent.answer(to: hold), "HUMAN_TAKEOVER", says: "quit AgentMobile or pressed Stop during swipe", "may or may not have reached the phone")
        for tool in ["observe", "phone_status"] {
            expect(try await agent.call(tool), "APP_NOT_RUNNING", says: "launch: true")
        }

        try await openApp()
        expect(try await agent.call("phone_status"), says: "mirrored, ready", "You may look at it and act")
        expect(try await agent.call("observe"), says: "Observation t")
    }

    func testTheAppStartsWhenTheAgentAsks() async throws {
        try FileManager.default.createDirectory(at: files, withIntermediateDirectories: true)
        let (opener, asked) = (files.appendingPathComponent("open"), files.appendingPathComponent("asked"))
        try "#!/bin/sh\ntouch '\(asked.path)'\n".write(to: opener, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: opener.path)
        set("AGENT_MOBILE_MCP_OPEN", opener.path)
        let agent = try await agent()
        let status = agent.begin("phone_status", ["launch": true])
        try await until("asked") { FileManager.default.fileExists(atPath: asked.path) }
        try await openApp()
        expect(try await agent.answer(to: status))
        expect(try await agent.call("phone_status"), says: "mirrored, ready")
    }

    func testAHelperThatDiesComesBackAndTheConsentStays() async throws {
        try await openApp()
        let agent = try await admitted()
        try await inDemo(agent)
        let hold = try await holding(agent)
        try killHelper()
        expect(try await agent.answer(to: hold), "UNKNOWN_OUTCOME", says: "Look at the screen")
        XCTAssertFalse(agentTouches)
        try await until("back") { self.model.control == .ready }
        expect(try await agent.call("observe"), says: "Observation t")
    }

    func testAnotherVersionOfTheAppIsNamed() async throws {
        try await openApp()
        // The app was updated while the agent kept its old `agent-mobile mcp`.
        model.closeAgentSocket()
        model.openAgentSocket(version: "9.9.9")
        let agent = try await agent()
        expect(try await agent.call("phone_status"), "VERSION_MISMATCH", says: "9.9.9", "restart this agent")
        XCTAssertEqual(words(), "")
    }

    // MARK: Trouble with the phone

    func testAPhoneThatThePersonDisconnectsCanBeUsedAgainOnceItIsBack() async throws {
        try await openApp()
        let agent = try await admitted()
        try await inDemo(agent)
        let hold = try await holding(agent)
        let phone = try XCTUnwrap(model.selectedID)
        model.disconnect()
        try await until("lifted") { !self.agentTouches }
        expect(try await agent.answer(to: hold), "UNKNOWN_OUTCOME", says: "Look at the screen")
        expect(try await agent.call("observe"), "PHONE_NOT_READY", says: "No phone is mirrored", "click Connect")
        expect(try await agent.call("phone_status"), says: "No phone is mirrored")
        XCTAssertEqual(words(), "", "no card")

        model.connect(phone)
        try await until("back") { self.model.control == .ready }
        expect(try await agent.call("observe"), says: "Observation t")
    }

    func testAnIPhoneWithoutTheRunnerGetsNoCard() async throws {
        for (word, code) in [("missing", "RUNNER_REQUIRED"), ("outdated", "RUNNER_OUTDATED"), ("failed", "RUNNER_FAILED")] {
            try await openApp("runner=\(word)")
            let agent = try await agent()
            expect(try await agent.call("observe", ["image": true]), code)
            expect(try await agent.call("phone_status"), says: "mirrored, not ready")
            XCTAssertEqual(words(), "", word)
            await closeApp()
        }
    }

    /// The first tap reaches the phone, and the finger of the second one goes down but not up.
    func testACableThatComesLooseDuringATapEndsNoConsent() async throws {
        try await openApp("link=drops_after:3")
        let agent = try await admitted()
        try await inDemo(agent)
        expect(try await agent.call("tap_text", ["text": "Count"]), "UNKNOWN_OUTCOME", says: "Look at the screen")
        try await until("back") { self.model.control == .ready }
        expect(try await agent.call("observe"), says: "Observation t")
        XCTAssertFalse(agentTouches)
    }

    /// The simulated picture has no words either.
    func testAControlTreeThatAnotherProgramHoldsIsNamed() async throws {
        try await openApp("platform=android,tree=busy")
        let agent = try await agent()
        expect(try await agent.call("observe"), says: "words recognized in the picture, because the controls could not be read (TREE_BUSY:")
    }
}
