import AppKit
import CoreMedia
import XCTest
import os
@testable import AgentMobile
@testable import MirrorKit

/// Drawn pictures in the real app model, with an agent at the real socket and a scripted helper that knows no picture.
class OutsideEyesTestCase: AppTestCase {
    fileprivate var agent: AgentClient!

    override func tearDown() async throws {
        agent?.hangUp(); agent = nil
        try await super.tearDown()
    }

    /// An agent that is let in and has asked for nothing yet but one tree.
    fileprivate func begin(_ level: AgentLevel = .act, words: ScreenText? = nil) async throws {
        try await launch("--demo")
        if let words { model.words = words }
        try await letIn(level)
    }

    fileprivate func letIn(_ level: AgentLevel = .act) async throws {
        var found: AgentClient?
        try await until("socket") { found = try? AgentClient(self.door); return found != nil }
        agent = try XCTUnwrap(found)
        agent.hello()
        _ = try await agent.next()
        if level == .view { model.wasStopped() }
        agent.call("list_apps")
        if level == .view {
            try await until("card") { self.model.outside.state == .asking }
            model.tellOutside(.allow(level))
        }
        _ = try await agent.next()
    }

    fileprivate func answer(_ tool: String, _ args: String = "{}", _ seconds: Double = 5) async throws -> JSON {
        agent.call(tool, args)
        return try await agent.next(seconds)
    }

    fileprivate func show(_ screen: DrawnScreen) throws { show(try screen.frame()) }

    fileprivate func show(_ frame: CVPixelBuffer) {
        source.onFrame?(frame, CMTime(seconds: CACurrentMediaTime(), preferredTimescale: 1_000_000))
    }

    /// One frame after the other, from the first again after the last, until the task is cancelled.
    fileprivate func play(_ frames: [CVPixelBuffer]) -> Task<Void, Error> {
        Task { @MainActor in
            for index in 0... {
                self.show(frames[index % frames.count])
                try await Task.sleep(for: .milliseconds(40))
            }
        }
    }

    /// So long that nothing before it counts as movement.
    fileprivate func rest() async throws { try await Task.sleep(for: .milliseconds(1600)) }

    /// The arguments of the calls that the helper got, without the questions of the app itself.
    fileprivate func helperCalls() throws -> [(tool: String, args: JSON)] {
        try String(contentsOf: log, encoding: .utf8).split(separator: "\n").compactMap { line in
            // The harness writes into the same file, and a line can get lost that way.
            guard let line = try? JSONDecoder().decode(JSON.self, from: Data(line.utf8)), line["t"] == "agent.call",
                  let tool = line["tool"]?.string, let args = line["args"], !["ready", "rest", "list_apps"].contains(tool) else { return nil }
            return (tool, args)
        }
    }

    /// The rows of the activity page.
    fileprivate var steps: [String] {
        model.activity.entries.compactMap { if case .step = $0.kind { $0.kind.text } else { nil } }
    }

    fileprivate func click() {
        _ = model.humanDown(at: .init(x: 0.5, y: 0.5)); model.humanUp(at: .init(x: 0.5, y: 0.5))
    }
}

/// Finds what the test says, and waits when the test wants it to.
final class FakeReader: Sendable {
    private let state = OSAllocatedUnfairLock(initialState: (lines: [TextLine](), sizes: [Int](), isHeld: false))
    var sizes: [Int] { state.withLock { $0.sizes } }

    func find(_ words: [String]) {
        let lines = words.enumerated().map { index, word in
            TextLine(text: word, box: CGRect(x: 0.2, y: 0.2 + 0.1 * Double(index), width: 0.2, height: 0.02))
        }
        state.withLock { $0.lines = lines }
    }
    func hold(_ isHeld: Bool) { state.withLock { $0.isHeld = isHeld } }

    func read(_ request: Any, _ frame: CVPixelBuffer) throws -> [TextLine] {
        let width = CVPixelBufferGetWidth(frame)
        state.withLock { $0.sizes.append(width) }
        while state.withLock({ $0.isHeld }) { Thread.sleep(forTimeInterval: 0.005) }
        return state.withLock { $0.lines }
    }

    func text(limit: TimeInterval = 5) -> ScreenText { ScreenText(limit: limit) { [self] in try read($0, $1) } }
}

// MARK: - observe

final class OutsideWordsTests: OutsideEyesTestCase {
    private let reader = FakeReader()

    /// Nothing is made up here but the picture.
    func testAGameIsReadInChineseAndEnglish() async throws {
        try await begin(.view, words: ScreenText(limit: 180))
        var game = DrawnScreen(background: NSColor(white: 0.1, alpha: 1))
        let start = game.text("开始游戏", at: CGPoint(x: 480, y: 1200), points: 28, .white)
        game.text("Continue", at: CGPoint(x: 480, y: 1500), points: 28, .white)
        try show(game)
        let seen = try await answer("observe", #"{"source":"ocr"}"#, 180)
        XCTAssertEqual(seen["ok"]?["source"], "ocr", "\(seen)")
        XCTAssertEqual(seen["ok"]?["elements"]?.array?.map { $0["label"] }, ["开始游戏", "Continue"])
        let point = try XCTUnwrap(seen["ok"]?["elements"]?.array?.first?["tap_point"]?.array)
        XCTAssertEqual(point[0].number ?? 0, start.midX, accuracy: 0.01)
        XCTAssertEqual(point[1].number ?? 0, start.midY, accuracy: 0.005)
        XCTAssertTrue(seen["text"]?.string?.contains("words recognized in the picture. ") == true, "\(seen)")
        XCTAssertTrue(seen["text"]?.string?.contains("e2 “Continue” (") == true, "\(seen)")
        XCTAssertNil(seen["image"])
        XCTAssertEqual(try helperCalls().count, 0, "it takes no part in this")
    }

    func testAScreenWithoutControlsIsReadFromThePicture() async throws {
        reader.find(["开始"])
        try await begin(words: reader.text())
        let seen = try await answer("observe", #"{"fake":"empty"}"#)
        XCTAssertEqual(seen["ok"]?["source"], "ocr")
        XCTAssertEqual(seen["ok"]?["observation_id"], "o1")
        XCTAssertEqual(seen["ok"]?["elements"]?.array?.count, 1)
        XCTAssertNil(seen["ok"]?["app"], "not mixed with what the tree said")
        XCTAssertTrue(seen["text"]?.string?.hasPrefix("Observation o1: portrait, 1170 x 2532, words recognized in the picture, "
            + "because Block Game has no controls that can be read. ") == true, "\(seen)")
    }

    func testATreeThatCannotBeReadIsReplacedAndTheAnswerSaysWhy() async throws {
        reader.find(["开始"])
        try await begin(words: reader.text())
        for code in ["TREE_BUSY", "APP_NOT_RESPONDING", "UNSUPPORTED", "PHONE_NOT_READY"] {
            let seen = try await answer("observe", #"{"fake":"\#(code)"}"#)
            XCTAssertEqual(seen["ok"]?["source"], "ocr", code)
            XCTAssertTrue(seen["text"]?.string?.contains("because the controls could not be read (\(code): fake \(code)).") == true, "\(seen)")
        }
        XCTAssertEqual(try helperCalls().count, 4)
    }

    /// A person has to do something about the Runner, and words in the picture would hide that.
    func testTroubleWithTheRunnerIsNotHidden() async throws {
        reader.find(["开始"])
        try await begin(words: reader.text())
        for code in ["RUNNER_REQUIRED", "RUNNER_OUTDATED", "RUNNER_FAILED"] {
            for args in [#"{"fake":"\#(code)"}"#, #"{"fake":"\#(code)","image":true}"#] {
                let refusal = try await answer("observe", args)
                XCTAssertEqual(refusal["error"]?["code"], .string(code))
            }
        }
        XCTAssertFalse(reader.sizes.contains(1170), "the picture was not even read")
    }

    func testWithoutTheRunnerNobodyIsAskedForWordsEither() async throws {
        set("FAKE_RUNNER", "RUNNER_REQUIRED")
        try await launch("--demo")
        var found: AgentClient?
        try await until("socket") { found = try? AgentClient(self.door); return found != nil }
        agent = try XCTUnwrap(found)
        agent.hello(); _ = try await agent.next()
        let refusal = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(refusal["error"]?["code"], "RUNNER_REQUIRED")
        XCTAssertEqual(model.outside.state, .none)
    }

    func testControlsThatCanBeReadStayAsTheyAre() async throws {
        reader.find(["开始"])
        try await begin(words: reader.text())
        for args in ["{}", #"{"source":"tree"}"#] {
            let seen = try await answer("observe", args)
            XCTAssertEqual(seen["ok"]?["source"], "tree")
            XCTAssertEqual(seen["ok"]?["observation_id"], "t1")
        }
        let areas = #"{"fake":"step","answer":{"ok":{"elements":[{"ref":"e1"}],"uncovered":[[0,0.5,1,1]]},"text":"t"}}"#
        agent.call("observe", areas)
        try await until("asked") { try! self.helperCalls().count == 3 }
        model.send(.text("mark-next"))
        let seen = try await agent.next()
        XCTAssertEqual(seen["ok"]?["uncovered"], [[0, 0.5, 1, 1]], "the agent decides what to do about it")
        XCTAssertFalse(reader.sizes.contains(1170))
    }

    // MARK: With a picture

    private func image(_ answer: JSON) throws -> NSBitmapImageRep {
        XCTAssertEqual(answer["image"]?["mime"], "image/jpeg")
        return try XCTUnwrap(NSBitmapImageRep(data: Data(base64Encoded: answer["image"]?["data"]?.string ?? "") ?? Data()))
    }

    func testAPictureComesWithEitherSource() async throws {
        reader.find(["开始"])
        try await begin(.view, words: reader.text())
        for (args, source) in [(#"{"image":true}"#, "tree"), (#"{"source":"ocr","image":true}"#, "ocr"),
                               (#"{"fake":"empty","image":true}"#, "ocr"), (#"{"fake":"UNSUPPORTED","image":true}"#, "ocr")] {
            let seen = try await answer("observe", args)
            XCTAssertEqual(seen["ok"]?["source"], .string(source), args)
            XCTAssertEqual(try image(seen).pixelsHigh, 1600, args)
        }
        XCTAssertFalse(try String(contentsOf: log, encoding: .utf8).contains("\"image\""))
    }

    /// The usual answer for a game without text. The agent has the picture already, and learns how to point at it.
    func testAPictureWithoutWordsCanStillBeTapped() async throws {
        try await begin(words: reader.text())
        for args in [#"{"source":"ocr","image":true}"#, #"{"fake":"empty","image":true}"#, #"{"fake":"TREE_BUSY","image":true}"#] {
            let seen = try await answer("observe", args)
            _ = try image(seen)
            let text = try XCTUnwrap(seen["text"]?.string)
            XCTAssertTrue(text.hasSuffix("There were none. With this observation_id you can tap a point of the attached picture. Points "
                + "are fractions of it, 0,0 is its left top corner and 1,1 its right bottom corner."), text)
            XCTAssertFalse(text.contains("Call observe"), text)
            let id = try XCTUnwrap(seen["ok"]?["observation_id"]?.string)
            let tap = try await answer("tap", #"{"at":{"observation_id":"\#(id)","x":0.3,"y":0.4}}"#)
            XCTAssertNotNil(tap["ok"])
        }
        let words = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertTrue(words["text"]?.string?.hasSuffix("There were none. Call observe with image true to look at it yourself.") == true, "\(words)")
    }

    /// The picture is the one that was read, whatever has come since.
    func testThePictureAndTheWordsAreOfTheSameFrame() async throws {
        reader.find(["开始"])
        try await begin(words: reader.text())
        show(Frame.gray(1284, 2778, luma: 20))
        reader.hold(true)
        agent.call("observe", #"{"source":"ocr","image":true}"#)
        try await until("reads") { self.reader.sizes.contains(1284) }
        show(Frame.gray(2778, 1284, luma: 230))
        reader.hold(false)
        let seen = try await agent.next()
        let picture = try image(seen)
        XCTAssertLessThan(picture.pixelsWide, picture.pixelsHigh)
        XCTAssertEqual(seen["ok"]?["screen"]?["orientation"], "portrait")
    }

    // MARK: Without an answer in time

    func testWordsThatCannotBeRecognizedTakeNothingAway() async throws {
        reader.hold(true)
        defer { reader.hold(false) }
        try await begin(words: reader.text(limit: 0.1))
        let asked = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(asked["error"]?["code"], "TIMEOUT")
        XCTAssertTrue(asked["error"]?["message"]?.string?.contains("The very first time takes up to a minute") == true)
        let empty = try await answer("observe", #"{"fake":"empty"}"#)
        XCTAssertEqual(empty["ok"]?["observation_id"], "t2", "the empty tree is still true")
        XCTAssertTrue(empty["text"]?.string?.contains("0 controls\nThe words in the picture were not recognized within") == true, "\(empty)")
        let busy = try await answer("observe", #"{"fake":"TREE_BUSY"}"#)
        XCTAssertEqual(busy["error"]?["code"], "TREE_BUSY")
        XCTAssertTrue(busy["error"]?["message"]?.string?.hasPrefix("fake TREE_BUSY The words in the picture were not") == true, "\(busy)")
    }

    /// And the agent can point at something in it.
    func testThenThereIsStillThePicture() async throws {
        reader.hold(true)
        defer { reader.hold(false) }
        try await begin(words: reader.text(limit: 0.1))
        let busy = try await answer("observe", #"{"fake":"TREE_BUSY","image":true}"#)
        _ = try image(busy)
        XCTAssertEqual(busy["ok"], ["observation_id": "o1", "screen": ["width": 1170, "height": 2532, "orientation": "portrait"]])
        XCTAssertTrue(busy["text"]?.string?.hasPrefix("Observation o1: portrait, 1170 x 2532, only a picture, because the controls "
            + "could not be read (TREE_BUSY: fake TREE_BUSY). The words in the picture were not recognized in time. "
            + "With this observation_id you can tap a point of the attached picture. ") == true, "\(busy)")
        let tap = try await answer("tap", #"{"at":{"observation_id":"o1","x":0.3,"y":0.4}}"#)
        XCTAssertNotNil(tap["ok"])
        let empty = try await answer("observe", #"{"fake":"empty","image":true}"#)
        XCTAssertEqual(empty["ok"]?["observation_id"], "t2")
        _ = try image(empty)
    }

    /// Nothing waits for it but the call itself.
    func testTheFirstUseIsPreparedWhenAPersonAllowsIt() async throws {
        reader.hold(true)
        defer { reader.hold(false) }
        try await begin(words: reader.text(limit: 0.1))
        try await until("prepares") { !self.reader.sizes.isEmpty }
        XCTAssertEqual(reader.sizes, [64], "with an empty picture, and not with that of the person")
        let early = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(early["error"]?["code"], "TIMEOUT")
        let tree = try await answer("observe")
        XCTAssertNotNil(tree["ok"], "everything else goes on")
        reader.find(["开始"])
        reader.hold(false)
        let seen = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(seen["ok"]?["elements"]?.array?.count, 1)
        click(); model.tellOutside(.goOn)
        _ = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(reader.sizes.filter { $0 == 64 }.count, 1, "once is enough")
    }

    // MARK: The person

    func testAPersonWhoTakesOverMeanwhileKeepsTheWords() async throws {
        reader.find(["SECRET"])
        try await begin(words: reader.text())
        try await until("prepared") { !self.reader.sizes.isEmpty }
        for args in [#"{"source":"ocr"}"#, #"{"fake":"empty","image":true}"#] {
            let before = reader.sizes.count
            reader.hold(true)
            agent.call("observe", args)
            try await until("reads") { self.reader.sizes.count > before }
            click()
            let taken = try await agent.next()
            XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
            XCTAssertNil(taken["image"])
            reader.hold(false)
            try await Task.sleep(for: .milliseconds(200))
            XCTAssertEqual(model.outsideCalls.count, 0)
            model.tellOutside(.goOn)
        }
        let next = try await answer("phone_status")
        XCTAssertEqual(next["id"], 4, "nothing in between")
        XCTAssertFalse("\(next)".contains("SECRET"))
    }

    func testACancelledReadingIsForgotten() async throws {
        reader.find(["开始"])
        try await begin(words: reader.text())
        try await until("prepared") { !self.reader.sizes.isEmpty }
        reader.hold(true)
        let id = agent.call("observe", #"{"source":"ocr"}"#)
        try await until("reads") { self.reader.sizes.count == 2 }
        agent.send(#"{"t":"cancel","id":\#(id)}"#)
        try await until("cancelled") { self.model.outsideCalls.isEmpty }
        reader.hold(false)
        let next = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(next["id"], .number(Double(id + 1)))
        XCTAssertEqual(next["ok"]?["observation_id"], "o1", "the other one never came to be")
    }
}

// MARK: - Refs and points

final class OutsidePlacesTests: OutsideEyesTestCase {
    private let reader = FakeReader()

    /// Two words at (0.3, 0.21) and (0.3, 0.31), read from this list.
    private func observed(_ level: AgentLevel = .act) async throws {
        reader.find(["蓝牙", "Edit"])
        try await begin(level, words: reader.text())
        try show(.list())
        let seen = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(seen["ok"]?["observation_id"], "o1")
    }

    private static let edit = #"{"observation_id":"o1","ref":"e2"}"#
    private static let editPoint: JSON = ["observation_id": "o1", "x": 0.3, "y": 0.31]

    private func assertIsEdit(_ place: JSON?, _ name: String, line: UInt = #line) {
        XCTAssertEqual(place?["observation_id"], "o1", name, line: line)
        XCTAssertEqual(place?["x"]?.number ?? 0, 0.3, accuracy: 1e-9, name, line: line)
        XCTAssertEqual(place?["y"]?.number ?? 0, 0.31, accuracy: 1e-9, name, line: line)
        XCTAssertNil(place?["ref"], name, line: line)
    }

    func testARefWorksInEveryToolThatTakesAPlace() async throws {
        try await observed()
        let edit = Self.edit
        for (tool, args, place) in [
            ("tap", #"{"at":\#(edit)}"#, "at"), ("double_tap", #"{"at":\#(edit)}"#, "at"),
            ("long_press", #"{"at":\#(edit),"hold_ms":900}"#, "at"), ("type_text", #"{"text":"o1","into":\#(edit)}"#, "into"),
            ("swipe", #"{"from":\#(edit),"to":{"label":"Trash"}}"#, "from"), ("swipe", #"{"from":{"label":"Mail"},"to":\#(edit)}"#, "to"),
        ] {
            let done = try await answer(tool, args)
            XCTAssertNotNil(done["ok"], "\(tool): \(done)")
            let call = try XCTUnwrap(helperCalls().last)
            XCTAssertEqual(call.tool, tool)
            assertIsEdit(call.args[place], "\(tool) \(place)")
        }
        XCTAssertEqual(try helperCalls().map(\.tool), ["tap", "double_tap", "long_press", "observe", "type_text", "swipe", "swipe"])
        let calls = try helperCalls().filter { $0.tool != "observe" }
        XCTAssertEqual(calls[2].args["hold_ms"], 900)
        XCTAssertEqual(calls[3].args["text"], "o1")
        XCTAssertEqual(calls[4].args["to"], ["label": "Trash"])
        XCTAssertEqual(calls.count, 6)
    }

    /// They are compared again and again until the finger lands. For a point only the size of the picture counts.
    func testManyPointsCostNoMoreThanAFew() async throws {
        let words = reader.text()
        let size = CGSize(width: 2048, height: 2732)
        let (frame, turned) = (try DrawnScreen(size: size).frame(), try DrawnScreen(size: CGSize(width: 2732, height: 2048)).frame())
        let seen = try await words.observe(frame)
        let tap: JSON = ["tool": "tap", "args": ["at": ["observation_id": .string(seen.id), "x": 0.5, "y": 0.5]]]
        let args: JSON = ["steps": .array(Array(repeating: tap, count: 1000))]
        let start = Date()
        XCTAssertEqual(try PicturePlaces(words: words, frame: frame).located(args), args)
        XCTAssertLessThan(Date().timeIntervalSince(start), 0.5)
        XCTAssertThrowsError(try PicturePlaces(words: words, frame: turned).located(args)) { XCTAssertEqual(($0 as? ToolError)?.code, "STALE_REF") }
    }

    func testARefInTheFirstStepOfABatch() async throws {
        try await observed()
        let done = try await answer("batch", #"{"steps":[{"tool":"tap","args":{"at":\#(Self.edit)}},{"tool":"tap_text","args":{"text":"OK"}}]}"#)
        assertIsEdit(try helperCalls().last?.args["steps"]?.array?.first?["args"]?["at"], "first")
        XCTAssertEqual(try helperCalls().last?.args["steps"]?.array?.last, ["tool": "tap_text", "args": ["text": "OK"]])
        XCTAssertEqual(done["text"], "Tapped.")
    }

    /// The steps before it may turn the page, and nobody compares the picture between two steps. A point is the choice
    /// of the agent, for a drawn keypad for example.
    func testNoRefInALaterStep() async throws {
        try await observed()
        let tap = #"{"tool":"tap","args":{"at":\#(Self.edit)}}"#
        let steps = [("\(tap),\(tap)", 2), (#"{"tool":"wait_for","args":{"target":{"label":"OK"}}},\#(tap)"#, 2),
                     (#"{"tool":"tap_text","args":{"text":"OK"}},{"tool":"press","args":{"key":"home"}},{"tool":"swipe","args":{"from":{"label":"A"},"to":\#(Self.edit)}}"#, 3)]
        for (steps, late) in steps {
            let refusal = try await answer("batch", #"{"steps":[\#(steps)]}"#)
            XCTAssertEqual(refusal["error"]?["code"], "INVALID_ARGUMENT", steps)
            let message = try XCTUnwrap(refusal["error"]?["message"]?.string)
            XCTAssertTrue(message.hasPrefix("Step \(late) names words in the picture by their ref, "), message)
            XCTAssertTrue(message.contains("nothing was done. Make that step a call of its own, or give it x and y"), message)
        }
        XCTAssertEqual(try helperCalls().count, 0)
        let keypad = try await answer("batch", #"{"steps":[\#(tap),{"tool":"tap","args":{"at":{"observation_id":"o1","x":0.3,"y":0.31}}}]}"#)
        XCTAssertEqual(keypad["text"], "Tapped.")
        XCTAssertEqual(try helperCalls().last?.args["steps"]?.array?.last?["args"]?["at"], Self.editPoint)
    }

    func testAnotherPictureMakesTheRefsWorthlessButNotThePoints() async throws {
        try await observed()
        try show(.list(offset: 138))
        for args in [#"{"at":\#(Self.edit)}"#, #"{"steps":[{"tool":"tap","args":{"at":\#(Self.edit)}}]}"#] {
            let stale = try await answer(args.contains("steps") ? "batch" : "tap", args)
            XCTAssertEqual(stale["error"]?["code"], "STALE_REF")
            XCTAssertTrue(stale["error"]?["message"]?.string?.contains("nothing was done") == true)
        }
        XCTAssertEqual(try helperCalls().count, 0, "the phone never heard of it")
        XCTAssertEqual(model.activity.entries.last?.kind.text, "Several steps: Tap — failed")
        let point = try await answer("tap", #"{"at":{"observation_id":"o1","x":0.3,"y":0.31}}"#)
        XCTAssertNotNil(point["ok"])
        XCTAssertEqual(try helperCalls().last?.args["at"], Self.editPoint)
        try show(.list())
        let back = try await answer("tap", #"{"at":\#(Self.edit)}"#)
        XCTAssertNotNil(back["ok"], "the same picture again")
    }

    /// The tool says that the text is in no answer. The helper sees to that for the controls, and it does not know the picture.
    func testASecretIsNotReadOffThePicture() async throws {
        try await observed()
        reader.find(["Password: hunter2-Zebra", "Code 482913", "Edit"])
        let before = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertTrue(before["text"]?.string?.contains("hunter2-Zebra") == true, "nobody has typed it yet")
        _ = try await answer("type_text", #"{"text":"hunter2-Zebra","secret":true}"#)
        _ = try await answer("batch", #"{"steps":[{"tool":"press","args":{"key":"home"}},{"tool":"type_text","args":{"text":"482913","secret":true}}]}"#)
        _ = try await answer("type_text", #"{"text":"Edit"}"#)
        let seen = [try await answer("observe", #"{"source":"ocr"}"#), try await answer("observe", #"{"fake":"empty"}"#)]
        click()
        model.tellOutside(.goOn)
        let later = try await answer("observe", #"{"source":"ocr"}"#)
        for seen in seen + [later] {
            XCTAssertEqual(seen["ok"]?["elements"]?.array?.map { $0["label"] }, ["Password: •••", "Code •••", "Edit"])
            XCTAssertFalse("\(seen)".contains("hunter2") || "\(seen)".contains("482913"), "\(seen)")
        }
        let id = try XCTUnwrap(later["ok"]?["observation_id"]?.string)
        let still = try await answer("wait_for", #"{"target":{"observation_id":"\#(id)","ref":"e1"},"gone":true,"timeout_s":0}"#)
        XCTAssertTrue(still["error"]?["message"]?.string?.hasPrefix("“Password: •••” is still in the picture") == true, "\(still)")
        let tapped = try await answer("tap", #"{"at":{"observation_id":"\#(id)","ref":"e1"}}"#)
        XCTAssertNotNil(tapped["ok"], "\(tapped)")
    }

    /// An earlier observation still has the words as they were.
    func testASecretThatWasReadBeforeItWasTyped() async throws {
        try await observed()
        _ = try await answer("type_text", #"{"text":"Edit","secret":true}"#)
        let still = try await answer("wait_for", #"{"target":\#(Self.edit),"timeout_s":0}"#)
        XCTAssertFalse("\(still)".contains("Edit"), "\(still)")
    }

    func testTheSecretsAreForgottenWithTheConsent() async throws {
        try await observed()
        _ = try await answer("type_text", #"{"text":"Edit","secret":true}"#)
        model.tellOutside(.stop)
        _ = try await answer("list_apps")
        agent.call("observe", #"{"source":"ocr"}"#)
        try await until("card") { self.model.outside.state == .asking }
        model.tellOutside(.allow(.view))
        let seen = try await agent.next()
        XCTAssertEqual(seen["ok"]?["elements"]?.array?.last?["label"], "Edit")
    }

    /// The helper has the call, and nothing happens on the phone yet: it reads the screen, for seconds when an app hangs.
    private func called(_ tool: String, _ args: String) async throws {
        let count = { try! self.helperCalls().count { $0.tool == tool } }
        let before = count()
        agent.call(tool, args)
        try await until("called") { count() == before + 1 }
        try await Task.sleep(for: .milliseconds(150))
        XCTAssertEqual(model.outsideCalls.count, 1, "the picture is still the same")
    }

    func testAPictureThatChangesBeforeTheFingerLandsStopsTheCall() async throws {
        try await observed()
        let edit = Self.edit
        for (tool, args) in [
            ("tap", #"{"fake":"hold","at":\#(edit)}"#), ("swipe", #"{"fake":"hold","from":{"label":"Mail"},"to":\#(edit)}"#),
            ("batch", #"{"fake":"hold","steps":[{"tool":"tap","args":{"at":\#(edit)}},{"tool":"press","args":{"key":"home"}}]}"#),
        ] {
            try await called(tool, args)
            try show(.list(offset: 138))
            let stale = try await agent.next()
            XCTAssertEqual(stale["error"]?["code"], "STALE_REF", "\(tool) \(stale)")
            XCTAssertTrue(stale["error"]?["message"]?.string?.contains("nothing was done") == true, "\(stale)")
            XCTAssertEqual(try helperCalls().last?.tool, "cancel")
            XCTAssertEqual(model.outside.state, .active)
            try show(.list())
        }
        let again = try await answer("tap", #"{"at":\#(edit)}"#)
        XCTAssertNotNil(again["ok"], "the same picture again")
    }

    /// A text may go in without a finger, so its own work looks like a picture that changed. The app compares after the
    /// slow part, which is the first reading of the helper.
    func testATextIsNotTypedOnAPictureThatChangedWhileThePhoneWasRead() async throws {
        set("FAKE_READING", "0.4")
        try await observed()
        let text = #"{"text":"hunter2-Zebra","secret":true,"submit":true,"into":\#(Self.edit)}"#
        for (tool, args) in [("type_text", text), ("batch", #"{"steps":[{"tool":"type_text","args":\#(text)},{"tool":"press","args":{"key":"home"}}]}"#)] {
            let before = try helperCalls().count
            agent.call(tool, args)
            try await until("reading") { try! self.helperCalls().count == before + 1 }
            XCTAssertEqual(try helperCalls().last?.tool, "observe")
            try show(.list(offset: 138))
            let stale = try await agent.next()
            XCTAssertEqual(stale["error"]?["code"], "STALE_REF", "\(tool) \(stale)")
            XCTAssertTrue(stale["error"]?["message"]?.string?.contains("nothing was done") == true, "\(stale)")
            XCTAssertEqual(model.outside.state, .active)
            try show(.list())
            let again = try await answer(tool, args)
            XCTAssertEqual(again["text"], "Tapped.", "the same picture again, and not a word of what was read")
        }
        XCTAssertEqual(try helperCalls().map(\.tool), ["observe", "observe", "type_text", "observe", "observe", "batch"])
        XCTAssertEqual(steps.count, 6, "the readings of the app are no steps of the agent: \(steps)")
    }

    /// What the person takes back while the app is still busy with the picture is not used any more.
    func testAPermissionThatIsTakenBackDuringThatReadingIsGone() async throws {
        set("FAKE_ANDROID", "alone"); set("FAKE_READING", "0.4")
        reader.find(["蓝牙", "Edit"])
        try await launch("app")
        model.words = reader.text()
        try await letIn()
        let folders = try ["one", "two"].map { name in
            let folder = files.appendingPathComponent(name)
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try "x".write(to: folder.appendingPathComponent("a.txt"), atomically: true, encoding: .utf8)
            return try XCTUnwrap(SharedFolder(folder))
        }
        let seen = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(seen["ok"]?["observation_id"], "o1", "\(seen)")
        let (shell, push) = (#"{"tool":"shell","args":{"command":"id"}}"#, #"{"tool":"push_file","args":{"from":"a.txt","to":"/sdcard/a.txt"}}"#)
        let cases: [(name: String, step: String, change: () -> Void, isFine: Bool)] = [
            ("shell off", shell, { self.model.allowShell(false) }, false), ("no folder", push, { self.model.setSharedFolder(nil) }, false),
            ("another folder", push, { self.model.setSharedFolder(folders[1]) }, false),
            ("nothing", shell, {}, true), ("nothing about it", push, { self.model.allowShell(false) }, true),
        ]
        for (name, step, change, isFine) in cases {
            model.allowShell(true); model.setSharedFolder(folders[0])
            let before = try helperCalls().count
            agent.call("batch", #"{"steps":[{"tool":"type_text","args":{"text":"a","into":\#(Self.edit)}},\#(step)]}"#)
            try await until("reading") { try! self.helperCalls().count == before + 1 }
            change()
            let answer = try await agent.next()
            let sent = try helperCalls().dropFirst(before).filter { $0.tool == "batch" }
            XCTAssertEqual(answer["error"]?["code"], isFine ? nil : "NOT_PERMITTED", "\(name) \(answer)")
            XCTAssertEqual(sent.count, isFine ? 1 : 0, name)
            XCTAssertEqual(model.outside.state, .active, name)
            guard !isFine else { continue }
            XCTAssertTrue(answer["error"]?["message"]?.string?.hasSuffix("No step was done.") == true, "\(name) \(answer)")
        }
    }

    func testAPersonWhoTakesOverDuringThatReadingEndsTheText() async throws {
        set("FAKE_READING", "0.4")
        try await observed()
        agent.call("type_text", #"{"text":"a","into":\#(Self.edit)}"#)
        try await until("reading") { try! self.helperCalls().last?.tool == "observe" }
        click()
        let taken = try await agent.next()
        XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertFalse(try helperCalls().contains { $0.tool == "type_text" })
    }

    /// With the number of a grant that is over, the helper could only say that somebody took the phone.
    func testAPhoneThatIsGoneDuringThatReadingWasNotTouched() async throws {
        set("FAKE_READING", "cut")
        try await observed()
        let gone = try await answer("type_text", #"{"text":"a","into":\#(Self.edit)}"#)
        XCTAssertEqual(gone["error"]?["code"], "PHONE_NOT_READY", "\(gone)")
        XCTAssertFalse(try helperCalls().contains { $0.tool == "type_text" })
    }

    func testAPictureThatChangesWhileTheFingerLandsLeavesItOpen() async throws {
        try await observed()
        try await called("tap", #"{"fake":"landing","at":\#(Self.edit)}"#)
        try show(.list(offset: 138))
        let unknown = try await agent.next()
        XCTAssertEqual(unknown["error"]?["code"], "UNKNOWN_OUTCOME", "\(unknown)")
        XCTAssertTrue(unknown["error"]?["message"]?.string?.contains("may have hit something else") == true, "\(unknown)")
    }

    /// The next call of the agent is there already when it gives one up, and that finger may land just then.
    func testALateFingerOfACancelledCallIsNotTheOneOfTheNext() async throws {
        try await observed()
        let id = agent.call("tap", #"{"fake":"landing","at":{"observation_id":"o1","x":0.3,"y":0.31}}"#)
        agent.call("tap", #"{"fake":"hold","at":\#(Self.edit)}"#)
        try await until("called") { try! self.helperCalls().count == 1 }
        agent.send(#"{"t":"cancel","id":\#(id)}"#)
        try await until("called again") { try! self.helperCalls().count == 2 }
        try await Task.sleep(for: .milliseconds(150))
        try show(.list(offset: 138))
        let stale = try await agent.next()
        XCTAssertEqual(stale["error"]?["code"], "STALE_REF", "\(stale)")
    }

    func testWhatTheActionItselfChangesDoesNotStopIt() async throws {
        try await observed()
        let still = #""fake":"step","answer":{"ok":{"sent":true,"changed":true},"text":"Done."}"#
        // A text needs no finger on Android, and a point is the choice of the agent.
        for (tool, args, lands) in [("tap", #"{"at":\#(Self.edit),\#(still)}"#, true), ("type_text", #"{"text":"a","into":\#(Self.edit),\#(still)}"#, false),
                                    ("double_tap", #"{"from":{"observation_id":"o1","x":0.3,"y":0.31},\#(still)}"#, false)] {
            try await called(tool, args)
            if lands { model.send(.text("mark-next")); try await until("finger") { self.model.outsideCalls.values.first?.hasTouched == true } }
            try show(.list(offset: 138))
            try await Task.sleep(for: .milliseconds(200))
            model.send(.text("mark-next"))
            let done = try await agent.next()
            XCTAssertEqual(done["text"], "Done.", "\(tool) \(done)")
            try show(.list())
        }
        XCTAssertFalse(try helperCalls().contains { $0.tool == "cancel" })
    }

    func testAfterTurningThePhoneThePointsAreWorthlessToo() async throws {
        try await observed()
        try show(DrawnScreen(size: CGSize(width: 2778, height: 1284)))
        for place in [Self.edit, #"{"observation_id":"o1","x":0.3,"y":0.31}"#] {
            let turned = try await answer("tap", #"{"at":\#(place)}"#)
            XCTAssertEqual(turned["error"]?["code"], "STALE_REF")
        }
        XCTAssertEqual(try helperCalls().count, 0)
    }

    func testAPersonWhoHadThePhoneMakesEverythingWorthless() async throws {
        try await observed()
        click()
        model.tellOutside(.goOn)
        for place in [Self.edit, #"{"observation_id":"o1","x":0.3,"y":0.31}"#] {
            let old = try await answer("tap", #"{"at":\#(place)}"#)
            XCTAssertEqual(old["error"]?["code"], "STALE_REF")
        }
        let seen = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(seen["ok"]?["observation_id"], "o2", "never the same number for something else")
    }

    /// The state of the agent stays the same, but a person may have used the phone by hand meanwhile.
    func testAPhoneThatWasAwayMakesEverythingWorthless() async throws {
        try await observed()
        for lost in ["picture", "touch"] {
            let seen = try await answer("observe", #"{"source":"ocr"}"#)
            let id = try XCTUnwrap(seen["ok"]?["observation_id"]?.string)
            if lost == "picture" { source.onState?(.reconnecting) } else { _ = try await answer("tap", #"{"fake":"cut"}"#) }
            try await until("away") { self.model.outside.problem != nil }
            if lost == "picture" { source.onState?(.live(width: 1284, height: 2778)) }
            try await until("back") { self.model.outside.problem == nil }
            XCTAssertEqual(model.outside.state, .active)
            for place in [#""ref":"e2""#, #""x":0.3,"y":0.31"#] {
                let old = try await answer("tap", #"{"at":{"observation_id":"\#(id)",\#(place)}}"#)
                XCTAssertEqual(old["error"]?["code"], "STALE_REF", "\(lost) \(place): \(old)")
            }
        }
        XCTAssertFalse(try helperCalls().contains { $0.args["at"] != nil }, "the phone never heard of it")
    }

    func testStandingByKeepsThem() async throws {
        try await observed()
        clock.pass(181)
        model.tellOutside(.tick)
        XCTAssertEqual(model.outside.state, .standby(touched: false))
        let done = try await answer("tap", #"{"at":\#(Self.edit)}"#)
        XCTAssertNotNil(done["ok"])
    }

    func testAClickBetweenTheCheckAndTheActionStopsIt() async throws {
        try await observed()
        agent.call("tap", #"{"at":\#(Self.edit)}"#)
        while model.outside.running == nil { await Task.yield() }
        click()
        let taken = try await agent.next()
        XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
        try await Task.sleep(for: .milliseconds(300))
        _ = try await flush()
        XCTAssertEqual(try helperCalls().count, 0)
    }

    func testPlacesThatNeverWere() async throws {
        try await observed()
        for (place, words) in [(#"{"observation_id":"o1","ref":"e9"}"#, "no ref e9"), (#"{"observation_id":"o7","ref":"e1"}"#, "no observation o7"),
                               (#"{"observation_id":"o7","x":0.5,"y":0.5}"#, "no observation o7")] {
            let refusal = try await answer("tap", #"{"at":\#(place)}"#)
            XCTAssertEqual(refusal["error"]?["code"], "INVALID_ARGUMENT")
            XCTAssertTrue(refusal["error"]?["message"]?.string?.contains(words) == true, "\(refusal)")
        }
    }

    func testPlacesOfTheTreeAreNotTouched() async throws {
        try await observed()
        let args = #"{"at":{"observation_id":"t5","ref":"e2"}}"#
        _ = try await answer("tap", args)
        XCTAssertEqual(try helperCalls().last?.args, ["at": ["observation_id": "t5", "ref": "e2"]])
    }

    // MARK: Waiting for words

    func testWaitingUntilAWordIsGone() async throws {
        try await observed(.view)
        agent.call("wait_for", #"{"target":\#(Self.edit),"gone":true}"#)
        try await until("looks") { self.reader.sizes.filter { $0 == 1284 }.count == 2 }
        reader.find(["蓝牙"])
        try show(.list(offset: 138))
        let gone = try await agent.next()
        XCTAssertEqual(gone["ok"]?["source"], "ocr")
        XCTAssertEqual(gone["ok"]?["elements"]?.array?.count, 1)
        let missing = try await answer("wait_for", #"{"target":\#(Self.edit),"timeout_s":0}"#)
        XCTAssertEqual(missing["error"]?["code"], "TIMEOUT")
        XCTAssertTrue(missing["error"]?["message"]?.string?.hasPrefix("“Edit” did not come into the picture") == true, "\(missing)")
        XCTAssertEqual(try helperCalls().count, 0)
    }

    /// The agent knows its own observation only, and goes on with that however often the app looked in between.
    func testALongWaitTakesNothingAway() async throws {
        reader.find(["Loading", "Cancel"])
        try await begin(words: reader.text())
        // The same picture arrives again and again.
        let page = try (1...2).map { _ in try DrawnScreen.list().frame() }
        show(page[0])
        let seen = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(seen["ok"]?["observation_id"], "o1")
        let video = play(page)
        defer { video.cancel() }
        for seconds in ["4", "1.5"] {
            let wait = #"{"target":{"observation_id":"o1","ref":"e1"},"gone":true,"timeout_s":\#(seconds)}"#
            let still = try await answer("wait_for", wait, 8)
            XCTAssertEqual(still["error"]?["code"], "TIMEOUT", "\(still)")
            XCTAssertTrue(still["error"]?["message"]?.string?.contains("after \(seconds) s.") == true, "\(still)")
        }
        XCTAssertGreaterThan(reader.sizes.filter { $0 == 1284 }.count, 9)
        for place in [#""ref":"e2""#, #""x":0.3,"y":0.31"#] {
            let tap = try await answer("tap", #"{"at":{"observation_id":"o1",\#(place)}}"#)
            XCTAssertNotNil(tap["ok"], "\(tap)")
        }
        reader.find(["Cancel"])
        let gone = try await answer("wait_for", #"{"target":{"observation_id":"o1","ref":"e1"},"gone":true}"#)
        XCTAssertEqual(gone["ok"]?["observation_id"], "o2", "only what the agent gets has a number")
        let tap = try await answer("tap", #"{"at":{"observation_id":"o2","ref":"e1"}}"#)
        XCTAssertNotNil(tap["ok"], "\(tap)")
    }

    /// It is not the picture that is another one.
    func testAnObservationFromLongAgo() async throws {
        try await observed()
        for _ in 1...8 { _ = try await answer("observe", #"{"source":"ocr"}"#) }
        for place in [Self.edit, #"{"observation_id":"o1","x":0.3,"y":0.31}"#] {
            let old = try await answer("tap", #"{"at":\#(place)}"#)
            XCTAssertEqual(old["error"]?["code"], "STALE_REF")
            XCTAssertTrue(old["error"]?["message"]?.string?.hasPrefix("Observation o1 is not remembered any more") == true, "\(old)")
        }
        XCTAssertEqual(try helperCalls().count, 0)
    }

    /// A Mac that is busy, or a picture that Vision stumbles over, says nothing about the word.
    func testAWaitGoesOnAfterAReadingThatFailed() async throws {
        for isSlow in [false, true] {
            let readings = OSAllocatedUnfairLock(initialState: 0)
            let (word, other) = (TextLine(text: "Loading", box: CGRect(x: 0.2, y: 0.2, width: 0.2, height: 0.02)),
                                 TextLine(text: "Welcome", box: CGRect(x: 0.2, y: 0.2, width: 0.2, height: 0.02)))
            // The first is the `observe`. The third fails, and from the fifth on there is another word.
            let words = ScreenText(limit: 0.5) { _, frame in
                guard CVPixelBufferGetWidth(frame) == 1284 else { return [] }
                let number = readings.withLock { $0 += 1; return $0 }
                if number == 3, isSlow { Thread.sleep(forTimeInterval: 0.8) }
                if number == 3, !isSlow { throw CancellationError() }
                return number < 5 ? [word] : [other]
            }
            try await begin(words: words)
            let page = try (1...2).map { _ in try DrawnScreen.list().frame() }
            show(page[0])
            let seen = try await answer("observe", #"{"source":"ocr"}"#)
            XCTAssertEqual(seen["ok"]?["observation_id"], "o1", "\(seen)")
            let video = play(page)
            let gone = try await answer("wait_for", #"{"target":{"observation_id":"o1","ref":"e1"},"gone":true,"timeout_s":10}"#, 12)
            video.cancel()
            XCTAssertEqual(gone["ok"]?["elements"]?.array?.map { $0["label"] }, ["Welcome"], "slow: \(isSlow) \(gone)")
            XCTAssertEqual(readings.withLock { $0 }, 5)
            agent.hangUp()
            await withCheckedContinuation { done in model.shutDown { done.resume() } }
        }
    }

    /// The picture that could not be read is not one that was looked at.
    func testAStillPictureIsReadAgainAfterAFailure() async throws {
        let fails = OSAllocatedUnfairLock(initialState: 0)
        let word = TextLine(text: "Loading", box: CGRect(x: 0.2, y: 0.2, width: 0.2, height: 0.02))
        try await begin(words: ScreenText(limit: 5) { _, frame in
            guard CVPixelBufferGetWidth(frame) == 1284, fails.withLock({ $0 -= 1; return $0 >= 0 }) else { return [word] }
            throw CancellationError()
        })
        try show(.list())
        _ = try await answer("observe", #"{"source":"ocr"}"#)
        fails.withLock { $0 = 2 }
        let found = try await answer("wait_for", #"{"target":{"observation_id":"o1","ref":"e1"},"timeout_s":10}"#)
        XCTAssertEqual(found["ok"]?["elements"]?.array?.count, 1, "\(found)")
        // It never worked, so nobody knows whether the word is there.
        fails.withLock { $0 = 1000 }
        let start = Date()
        let never = try await answer("wait_for", #"{"target":{"observation_id":"o1","ref":"e1"},"timeout_s":1}"#)
        XCTAssertEqual(never["error"]?["code"], "UNSUPPORTED", "\(never)")
        XCTAssertGreaterThan(Date().timeIntervalSince(start), 0.9)
    }

    func testAClickEndsTheWaiting() async throws {
        try await observed()
        agent.call("wait_for", #"{"target":\#(Self.edit),"gone":true}"#)
        try await until("looks") { self.reader.sizes.filter { $0 == 1284 }.count == 2 }
        click()
        let taken = try await agent.next()
        XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
        try show(.list(offset: 138))
        try await Task.sleep(for: .milliseconds(700))
        XCTAssertEqual(reader.sizes.filter { $0 == 1284 }.count, 2, "nobody looks any more")
    }

    /// The helper looks for these among the controls, where they are not.
    func testWordsAreNoAimForTheHelper() async throws {
        try await observed()
        for (tool, args) in [("scroll", #"{"show":"below","until":\#(Self.edit)}"#),
                             ("batch", #"{"steps":[{"tool":"wait_for","args":{"target":\#(Self.edit)}}]}"#)] {
            let refusal = try await answer(tool, args)
            XCTAssertEqual(refusal["error"]?["code"], "INVALID_ARGUMENT", tool)
        }
        XCTAssertEqual(try helperCalls().count, 0)
    }
}

// MARK: - What changed

/// The helper goes on when the test says so, so each frame comes at a known moment of the action.
final class OutsideChangeTests: OutsideEyesTestCase {
    /// Below the title, as the helper gives it for a canvas.
    private static let area = "[0,0.16,1,0.9]"
    private static let still = #""answer":{"ok":{"sent":true,"changed":false,"uncovered":[\#(area)]},"text":"Tapped (0.5, 0.5). No control changed."}"#

    private func canvas(_ ball: CGFloat? = nil, clock: String = "9:41") -> DrawnScreen {
        var screen = DrawnScreen()
        screen.text(clock, at: CGPoint(x: 130, y: 96))
        if let ball { screen.fill(CGRect(x: 300, y: ball, width: 200, height: 200), .systemRed) }
        return screen
    }

    /// A ball that is lower in each frame.
    private func falling(_ count: Int) throws -> [CVPixelBuffer] { try (0..<count).map { try canvas(400 + 40 * CGFloat($0)).frame() } }

    private func go() async throws { model.send(.text("mark-next")); _ = try await flush() }

    /// The helper has the call and still reads the screen.
    private func call(_ tool: String, _ args: String) async throws {
        let before = try helperCalls().count
        agent.call(tool, args)
        try await until("called") { try! self.helperCalls().count == before + 1 }
    }

    private func fingerDown() async throws {
        try await go()
        try await until("finger") { self.model.outsideCalls.values.first?.hasTouched == true }
    }

    private func finish() async throws -> JSON {
        try await go()
        return try await agent.next()
    }

    func testAChangeInThePictureIsTheAnswer() async throws {
        try await begin()
        try show(canvas(600))
        try await rest()
        try await call("tap", #"{"fake":"step","at":{},\#(Self.still)}"#)
        try await fingerDown()
        try show(canvas(1400))
        let done = try await finish()
        XCTAssertEqual(done["ok"], ["sent": true, "changed": true, "what": ["The picture changed in (0, 0.16, 1, 0.9)"]])
        XCTAssertEqual(done["text"], "Tapped (0.5, 0.5). No control changed. The picture did change where there are no controls: (0, 0.16, 1, 0.9).")
    }

    func testNothingChanged() async throws {
        try await begin()
        try show(canvas(600))
        try await rest()
        try await call("tap", #"{"fake":"step","at":{},\#(Self.still)}"#)
        try await fingerDown()
        // A new frame with the same picture, but for the time of day.
        try show(canvas(600, clock: "9:42"))
        let done = try await finish()
        XCTAssertEqual(done["ok"], ["sent": true, "changed": false])
        XCTAssertEqual(done["text"], "Tapped (0.5, 0.5). No control changed. The picture did not change where there are no controls.")
    }

    /// The helper reads the screen first, and what happens in that time is not the work of the agent.
    func testWhatChangedBeforeTheFingerCameDownDoesNotCount() async throws {
        try await begin()
        try show(canvas(600))
        try await rest()
        try await call("tap", #"{"fake":"step","at":{},\#(Self.still)}"#)
        try show(canvas(1400))
        try await rest()
        try await fingerDown()
        let done = try await finish()
        XCTAssertEqual(done["ok"], ["sent": true, "changed": false])
        XCTAssertTrue(done["text"]?.string?.hasSuffix("The picture did not change where there are no controls.") == true, "\(done)")
    }

    func testAVideoMovesByItself() async throws {
        try await begin()
        // No picture comes twice within the test.
        let video = play(try falling(40))
        defer { video.cancel() }
        try await rest()
        try await call("tap", #"{"fake":"step","at":{},\#(Self.still)}"#)
        try await fingerDown()
        try await Task.sleep(for: .milliseconds(130))
        let done = try await finish()
        XCTAssertEqual(done["ok"], ["sent": true, "changed": false])
        XCTAssertTrue(done["text"]?.string?.contains("The picture was moving before that already in (0, 0.16, 1, 0.9)") == true, "\(done)")
    }

    /// It stands still for most of the time, also when the finger comes down.
    func testACountdown() async throws {
        try await begin()
        func shows(_ number: Int) throws {
            var screen = canvas()
            screen.text("\(number)", at: CGPoint(x: 600, y: 1200), points: 40)
            try show(screen)
        }
        try shows(12)
        try await Task.sleep(for: .seconds(1))
        try shows(11)
        try await Task.sleep(for: .milliseconds(500))
        try await call("tap", #"{"fake":"step","at":{},\#(Self.still)}"#)
        try await Task.sleep(for: .milliseconds(200))
        try await fingerDown()
        try shows(10)
        let done = try await finish()
        XCTAssertEqual(done["ok"], ["sent": true, "changed": false])
        XCTAssertTrue(done["text"]?.string?.contains("The picture was moving before that already") == true, "\(done)")
    }

    /// An agent may send several calls at once.
    func testTheWorkOfTheActionBeforeIsNoMovement() async throws {
        try await begin()
        try show(canvas(600))
        try await rest()
        for ball in [1000.0, 1400, 1800] {
            try await call("tap", #"{"fake":"step","at":{},\#(Self.still)}"#)
            try await fingerDown()
            try show(canvas(ball))
            let done = try await finish()
            XCTAssertEqual(done["ok"]?["changed"], true, "\(done)")
        }
    }

    // MARK: The first call after a while

    /// It goes out the moment the agent may look again, and nothing of the movement may be missing by then.
    private func assertTheVideoIsNoAnswer(line: UInt = #line, _ begin: () throws -> Void) async throws {
        let before = try helperCalls().count
        try begin()
        try await until("called") { try! self.helperCalls().count == before + 1 }
        try await Task.sleep(for: .milliseconds(130))
        let done = try await finish()
        XCTAssertEqual(done["ok"], ["sent": true, "changed": false], "\(done)", line: line)
        XCTAssertTrue(done["text"]?.string?.contains("The picture was moving before that already") == true, "\(done)", line: line)
    }

    private static let press = #"{"key":"volume_up","fake":"step",\#(still)}"#

    func testAVideoBeforeTheFirstCallAfterAQuietTime() async throws {
        try await begin()
        let video = play(try falling(40))
        defer { video.cancel() }
        clock.pass(181)
        model.tellOutside(.tick)
        XCTAssertEqual(model.outside.state, .standby(touched: false))
        try await rest()
        try await assertTheVideoIsNoAnswer { agent.call("press", Self.press) }

        clock.pass(181)
        model.tellOutside(.tick)
        click()
        agent.call("press", Self.press)
        try await until("asks") { self.model.outside.state == .paused(asked: true) }
        try await rest()
        try await assertTheVideoIsNoAnswer { model.tellOutside(.goOn) }
    }

    func testAVideoBeforeTheVeryFirstCall() async throws {
        try await launch("--demo")
        let video = play(try falling(40))
        defer { video.cancel() }
        var found: AgentClient?
        try await until("socket") { found = try? AgentClient(self.door); return found != nil }
        agent = try XCTUnwrap(found)
        agent.hello(); _ = try await agent.next()
        model.wasStopped()
        agent.call("press", Self.press)
        try await until("card") { self.model.outside.state == .asking }
        try await rest()
        try await assertTheVideoIsNoAnswer { model.tellOutside(.allow(.act)) }
    }

    // MARK: Next to it

    /// The other area counts all the same.
    func testNextToAVideo() async throws {
        try await begin()
        let answer = Self.still.replacingOccurrences(of: Self.area, with: "[0,0.16,1,0.5],[0,0.6,1,0.9]")
        func frame(_ video: CGFloat, _ ball: CGFloat) throws -> DrawnScreen {
            var screen = canvas(video)
            screen.fill(CGRect(x: 700, y: ball, width: 200, height: 200), .systemBlue)
            return screen
        }
        try show(frame(600, 1800))
        try await rest()
        try await call("tap", #"{"fake":"step","at":{},\#(answer)}"#)
        try show(frame(900, 1800))
        try await fingerDown()
        try show(frame(700, 2100))
        let done = try await finish()
        XCTAssertEqual(done["ok"]?["changed"], true)
        XCTAssertEqual(done["ok"]?["what"], ["The picture changed in (0, 0.6, 1, 0.9)"])
    }

    /// The window is slow for a moment, and the phone is not.
    func testABusyMainThreadDoesNotMissTheMomentBefore() async throws {
        try await begin()
        try show(canvas(600))
        try await rest()
        try await call("tap", #"{"fake":"step","at":{},\#(Self.still)}"#)
        let (next, onFrame) = (FrameMoment(now: try canvas(1400).frame(), gone: []), source.onFrame)
        model.send(.text("mark-next"))
        DispatchQueue.global().asyncAfter(deadline: .now() + 0.3) {
            onFrame?(next.now, CMTime(seconds: CACurrentMediaTime(), preferredTimescale: 1_000_000))
        }
        holdMainThread(0.6)
        let done = try await finish()
        XCTAssertEqual(done["ok"]?["changed"], true)
    }

    private func holdMainThread(_ seconds: TimeInterval) { Thread.sleep(forTimeInterval: seconds) }

    /// No finger tells when, so it is the picture at the moment when the helper got the call.
    func testAnActionWithoutAFinger() async throws {
        try await begin()
        try show(canvas(600))
        try await rest()
        try await call("press", #"{"key":"volume_up","fake":"step",\#(Self.still)}"#)
        try show(canvas(1400))
        let done = try await finish()
        XCTAssertEqual(done["ok"]?["changed"], true)
    }

    func testABatchSaysItOnceForAllSteps() async throws {
        try await begin()
        let step = #"{"sent":true,"changed":false,"uncovered":[\#(Self.area)]}"#
        for shape in ["[\(step),\(step)]", #"{"steps":[\#(step),\#(step)]}"#] {
            try show(canvas(600))
            try await rest()
            try await call("batch", #"{"steps":[],"fake":"step","at":{},"answer":{"ok":\#(shape),"text":"1. Tapped.\n2. Tapped."}}"#)
            try await fingerDown()
            try show(canvas(1400))
            let done = try await finish()
            let steps = done["ok"]?.array ?? done["ok"]?["steps"]?.array
            XCTAssertEqual(steps, [["sent": true, "changed": false], ["sent": true, "changed": false]], "nobody knows which one it was")
            XCTAssertEqual(done["text"], "1. Tapped.\n2. Tapped.\nOver the whole batch: The picture did change where there are no controls: (0, 0.16, 1, 0.9). It does not tell which step did it.")
        }
        try await rest()
        // As `stopped` in flow/batch.rs writes it. `done` is only for this app.
        let error = #"{"code":"NOT_FOUND","message":"Step 2 failed.","data":{"candidates":[],"step":2,"steps":3,"done":[\#(step)]}}"#
        try await call("batch", #"{"steps":[],"fake":"step","at":{},"answer":{"error":\#(error)}}"#)
        try await fingerDown()
        let failed = try await finish()
        XCTAssertEqual(failed["error"], ["code": "NOT_FOUND", "message": "Step 2 failed.\nOver the whole batch: The picture did not change where there are no controls.",
                                         "data": ["candidates": [], "step": 2, "steps": 3]])
    }

    func testTheResultsOfTheStepsAreNotForTheAgent() async throws {
        try await begin()
        let error = #"{"code":"NOT_FOUND","message":"Step 2 failed.","data":{"step":2,"steps":3,"done":[{"sent":true,"changed":true}]}}"#
        try await call("batch", #"{"steps":[],"fake":"step","answer":{"error":\#(error)}}"#)
        let failed = try await finish()
        XCTAssertEqual(failed["error"], ["code": "NOT_FOUND", "message": "Step 2 failed.", "data": ["step": 2, "steps": 3]])
    }

    /// The first finger of a batch comes after the key that turned the page, or after a text for a field that had the
    /// keyboard already. Most fields of an Android phone never need a finger.
    func testABatchThatBeginsWithAKeyOrAText() async throws {
        try await begin()
        let step = #"{"sent":true,"changed":false,"uncovered":[\#(Self.area)]}"#
        for first in [#"{"tool":"press","args":{"key":"volume_up"}}"#, #"{"tool":"type_text","args":{"text":"a","into":{"label":"Name"}}}"#] {
            try show(canvas(600))
            try await rest()
            try await call("batch", #"{"steps":[\#(first),{"tool":"tap","args":{}}],"fake":"step","at":{},"answer":{"ok":[\#(step)],"text":"Done."}}"#)
            try show(canvas(1400))
            try await rest()
            try await fingerDown()
            let done = try await finish()
            XCTAssertEqual(done["text"], "Done.\nOver the whole batch: The picture did change where there are no controls: (0, 0.16, 1, 0.9). It does not tell which step did it.", first)
        }
    }

    func testWhichFrameIsTheOneBefore() {
        func begins(_ steps: JSON) -> Bool { PictureNews.beginsWithFinger(["steps": steps]) }
        XCTAssertTrue(PictureNews.beginsWithFinger(["at": ["x": 0.5, "y": 0.5]]))
        XCTAssertTrue(begins([["tool": "wait_for", "args": [:]], ["tool": "tap_text", "args": [:]]]))
        XCTAssertTrue(PictureNews.beginsWithFinger(["text": "a", "into": ["label": "Name"]]), "its own finger, if there is one")
        XCTAssertFalse(begins([["tool": "type_text", "args": ["text": "a", "into": ["label": "Name"]]], ["tool": "tap", "args": [:]]]))
        XCTAssertFalse(begins([["tool": "type_text", "args": ["text": "a"]], ["tool": "tap", "args": [:]]]))
        XCTAssertFalse(begins([["tool": "open_app", "args": [:]], ["tool": "tap", "args": [:]]]))
    }

    func testThePastIsKeptOnlyWhileAnAgentHasThePhone() async throws {
        try await launch("--demo")
        XCTAssertFalse(model.pipeline.remembers)
        try await letIn()
        XCTAssertTrue(model.pipeline.remembers)
        model.tellOutside(.stop)
        XCTAssertFalse(model.pipeline.remembers)
    }

    func testAPersonWhoTakesOverMeanwhile() async throws {
        try await begin()
        try show(canvas(600))
        try await call("tap", #"{"fake":"step","at":{},\#(Self.still)}"#)
        try await fingerDown()
        click()
        let taken = try await agent.next()
        XCTAssertEqual(taken["error"]?["code"], "HUMAN_TAKEOVER")
        try await go()
        let next = try await answer("phone_status")
        XCTAssertEqual(next["id"], 3, "nothing in between")
    }

    func testWithoutAPictureItSaysSo() {
        let result = ToolResult.done(["sent": true, "changed": false, "uncovered": [[0, 0, 1, 1]]], text: "Tapped.")
        XCTAssertEqual(PictureNews.told(in: result, before: nil, after: nil),
                       .done(["sent": true, "changed": false], text: "Tapped. There was no picture to compare."))
    }

    /// The screen at the end of a batch keeps its own areas, for the agent.
    func testTheResultOfABatchAsTheHelperGivesIt() {
        func result(_ step: JSON, _ text: String) -> ToolResult {
            .done(["steps": [["tool": "tap", "ok": step]], "screen": ["observation_id": "t4", "uncovered": [[0, 0, 1, 1]]]], text: text)
        }
        let batch = result(["sent": true, "changed": false, "uncovered": [[0, 0.16, 1, 0.9]]], "1. tap: Tapped.\ne9 button “OK” (0.5, 0.9)")
        XCTAssertTrue(batch.hasUncovered)
        let told = PictureNews.told(in: batch, before: nil, after: nil)
        XCTAssertFalse(told.hasUncovered)
        XCTAssertEqual(told, result(["sent": true, "changed": false], "1. tap: Tapped.\ne9 button “OK” (0.5, 0.9)\n"
            + "Over the whole batch: There was no picture to compare."))
    }
}

// MARK: - With the real helper

/// Its simulated phone has a page with a canvas, where the tree never changes. The pictures are still ours.
final class OutsideEyesFlowTests: OutsideEyesTestCase {
    private func begin(_ phone: String, words: ScreenText) async throws {
        let helper = ProcessInfo.processInfo.environment["REAL_HELPER"]
            ?? Self.folder.appendingPathComponent("../../../target/debug/mirror-helper").standardizedFileURL.path
        try XCTSkipUnless(FileManager.default.isExecutableFile(atPath: helper), "run `make helper` first")
        set("AGENT_MOBILE_HELPER", helper)
        set("AGENT_MOBILE_SIM", phone)
        try await begin(words: words)
    }

    func testATapOnACanvas() async throws {
        try await begin("", words: FakeReader().text())
        try show(.list())
        for name in ["Demo", "Drawing"] {
            let opened = try await answer("tap_text", #"{"text":"\#(name)"}"#)
            XCTAssertEqual(opened["ok"]?["changed"], true, "\(opened)")
            XCTAssertNil(opened["ok"]?["uncovered"])
        }
        try await rest()
        let page = try await answer("observe")
        let id = try XCTUnwrap(page["ok"]?["observation_id"]?.string)
        XCTAssertNotEqual(page["ok"]?["uncovered"], [], "\(page)")
        let args = #"{"at":{"observation_id":"\#(id)","x":0.5,"y":0.5}}"#
        let still = try await answer("tap", args)
        XCTAssertEqual(still["ok"]?["changed"], false, "\(still)")
        XCTAssertTrue(still["text"]?.string?.hasSuffix("No control changed. The picture did not change where there are no controls.") == true, "\(still)")
        agent.call("tap", args)
        try await until("finger") { self.model.outsideCalls.values.first?.hasTouched == true }
        try show(.list(offset: 138))
        let changed = try await agent.next()
        XCTAssertEqual(changed["ok"]?["changed"], true, "\(changed)")
        XCTAssertNil(changed["ok"]?["uncovered"])
    }

    /// An app that hangs keeps the helper reading, and by the time it goes on, its picture may be another one.
    func testAWordThatGoesAwayWhileTheAppHangsIsNotTapped() async throws {
        let reader = FakeReader()
        reader.find(["Delete", "Demo"])
        try await begin("platform=android", words: reader.text())
        try show(.list())
        let opened = try await answer("open_app", #"{"name":"Shop"}"#, 10)
        XCTAssertNotNil(opened["ok"], "\(opened)")
        let seen = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(seen["ok"]?["observation_id"], "o1", "\(seen)")
        _ = try await answer("tap_text", #"{"text":"Freeze"}"#, 10)
        agent.call("tap", #"{"at":{"observation_id":"o1","ref":"e1"}}"#)
        try await Task.sleep(for: .milliseconds(700))
        XCTAssertEqual(model.outsideCalls.values.first?.hasTouched, false)
        try show(.list(offset: 138))
        let stale = try await agent.next(10)
        XCTAssertEqual(stale["error"]?["code"], "STALE_REF", "\(stale)")
        try await Task.sleep(for: .seconds(3))
        let after = try await answer("observe", "{}", 10)
        XCTAssertNotNil(after["ok"], "\(after)")
    }

    /// The first call after the consent waits for the Runner of an iPhone, and a text has no finger to compare until.
    func testATextForAWordThatGoesAwayWhileTheRunnerStartsIsNotTyped() async throws {
        let name = TextLine(text: "Name", box: CGRect(x: 0.4, y: 0.135, width: 0.2, height: 0.02))
        try await begin("runner=slow", words: ScreenText(limit: 5) { _, _ in [name] })
        try show(.list())
        for page in ["Demo", "Fields"] {
            let opened = try await answer("tap_text", #"{"text":"\#(page)"}"#)
            XCTAssertNotNil(opened["ok"], "\(opened)")
        }
        agent.hangUp()
        try await until("left") { self.model.outside.state == .none }
        try await letIn()
        let text = #"{"into":{"observation_id":"o1","ref":"e1"},"text":"hunter2-Zebra","secret":true}"#
        let seen = try await answer("observe", #"{"source":"ocr"}"#)
        XCTAssertEqual(seen["ok"]?["observation_id"], "o1", "\(seen)")
        agent.call("type_text", text)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(model.outsideCalls.count, 1, "the Runner takes a second")
        try show(.list(offset: 138))
        let stale = try await agent.next()
        XCTAssertEqual(stale["error"]?["code"], "STALE_REF", "\(stale)")
        let empty = try await answer("observe")
        XCTAssertTrue(empty["text"]?.string?.contains("“Name”") == true && !"\(empty)".contains("•••"), "\(empty)")
        try show(.list())
        let typed = try await answer("type_text", text)
        XCTAssertEqual(typed["ok"]?["verified"], true, "\(typed)")
    }

    func testAWordOnAPhoneThatCannotBeRead() async throws {
        let reader = FakeReader()
        reader.find(["蓝牙", "Demo"])
        try await begin("tree=busy", words: reader.text())
        try show(.list())
        try await rest()
        let seen = try await answer("observe")
        XCTAssertEqual(seen["ok"]?["source"], "ocr")
        XCTAssertTrue(seen["text"]?.string?.contains("because the controls could not be read (TREE_BUSY: ") == true, "\(seen)")
        agent.call("tap", #"{"at":{"observation_id":"o1","ref":"e1"}}"#)
        try await until("finger") { self.model.outsideCalls.values.first?.hasTouched == true }
        try show(.list(offset: 138))
        let done = try await agent.next()
        XCTAssertEqual(done["ok"]?["hit"]?["at"], [0.3, 0.21], "\(done)")
        XCTAssertEqual(done["ok"]?["changed"], true, "\(done)")
        let stale = try await answer("tap", #"{"at":{"observation_id":"o1","ref":"e2"}}"#)
        XCTAssertEqual(stale["error"]?["code"], "STALE_REF")
    }
}

private enum Frame {
    /// As the capture delivers it.
    static func gray(_ width: Int, _ height: Int, luma: UInt8) -> CVPixelBuffer {
        var created: CVPixelBuffer?
        CVPixelBufferCreate(nil, width, height, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
                            [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary, &created)
        let buffer = created!
        CVPixelBufferLockBaseAddress(buffer, [])
        for (plane, value) in [(0, Int32(luma)), (1, 128)] {
            memset(CVPixelBufferGetBaseAddressOfPlane(buffer, plane)!, value,
                   CVPixelBufferGetBytesPerRowOfPlane(buffer, plane) * CVPixelBufferGetHeightOfPlane(buffer, plane))
        }
        CVPixelBufferUnlockBaseAddress(buffer, [])
        return buffer
    }
}
