import AppKit
import XCTest
@testable import MirrorKit

final class ScreenTextTests: XCTestCase {
    /// With time for the first use on a Mac, when macOS prepares the models.
    private let screen = ScreenText(limit: 180)

    // MARK: Reading

    func testChineseAndEnglishWithTheirPlaces() async throws {
        var drawn = DrawnScreen(background: NSColor(white: 0.95, alpha: 1))
        var places: [String: CGRect] = [:]
        for (index, name) in ["开始游戏", "Continue", "Privacy & Security", "屏幕使用时间", "取消", "Sign In", "得分1280"].enumerated() {
            places[name] = drawn.text(name, at: CGPoint(x: 120 + 90 * CGFloat(index), y: 400 + 300 * CGFloat(index)))
        }
        let seen = try await screen.observe(try drawn.frame())
        XCTAssertEqual(Set(seen.pieces.map(\.label)), Set(places.keys))
        XCTAssertEqual([seen.width, seen.height], [1284, 2778])
        for piece in seen.pieces {
            let place = try XCTUnwrap(places[piece.label])
            XCTAssertEqual(piece.tapPoint.x, place.midX, accuracy: 0.01, piece.label)
            XCTAssertEqual(piece.tapPoint.y, place.midY, accuracy: 0.005, piece.label)
            XCTAssertEqual(piece.box.width, place.width, accuracy: 0.03, piece.label)
            XCTAssertTrue(place.contains(piece.tapPoint))
        }
    }

    func testTheSimulatedPhoneAndLandscape() async throws {
        var drawn = DrawnScreen(size: CGSize(width: 2340, height: 1080), background: .black)
        drawn.text("暂停", at: CGPoint(x: 2000, y: 120), .white)
        let seen = try await screen.observe(try drawn.bgraFrame())
        XCTAssertEqual(seen.pieces.map(\.label), ["暂停"])
        guard case .done(let ok, let text) = seen.result() else { return XCTFail("no observation") }
        XCTAssertEqual(ok["screen"], ["width": 2340, "height": 1080, "orientation": "landscape"])
        XCTAssertTrue(text.contains("landscape, 2340 x 1080"))
    }

    func testRowsAreReadFromTheTopAndEachFromTheLeft() async throws {
        var drawn = DrawnScreen()
        drawn.text("右边", at: CGPoint(x: 1000, y: 596))        // a little higher than the left one
        drawn.text("Bottom", at: CGPoint(x: 100, y: 2600))
        drawn.text("标题", at: CGPoint(x: 100, y: 300), points: 34)
        drawn.text("左边", at: CGPoint(x: 100, y: 600))
        drawn.text("第二行", at: CGPoint(x: 100, y: 740))
        let seen = try await screen.observe(try drawn.frame())
        XCTAssertEqual(seen.pieces.map(\.label), ["标题", "左边", "右边", "第二行", "Bottom"])
        XCTAssertEqual(seen.pieces.map(\.ref), ["e1", "e2", "e3", "e4", "e5"])
    }

    // MARK: What the agent gets

    func testTheObservation() async throws {
        let lines = [TextLine(text: "蓝牙", box: CGRect(x: 0.125, y: 0.25, width: 0.25, height: 0.0625)),
                     TextLine(text: "Wi-Fi", box: CGRect(x: 0.1, y: 0.1, width: 0.12345, height: 0.02))]
        let screen = ScreenText(limit: 5) { _, _ in lines }
        let seen = try await screen.observe(Frame.solid(1284, 2778))
        XCTAssertEqual(seen.result(), .done([
            "observation_id": "o1", "source": "ocr", "complete": true,
            "screen": ["width": 1284, "height": 2778, "orientation": "portrait"],
            "elements": [["ref": "e1", "label": "Wi-Fi", "box": [0.1, 0.1, 0.223, 0.12], "tap_point": [0.162, 0.11]],
                         ["ref": "e2", "label": "蓝牙", "box": [0.125, 0.25, 0.375, 0.313], "tap_point": [0.25, 0.281]]],
            "uncovered": [],
        ], text: """
            Observation o1: portrait, 1284 x 2778, words recognized in the picture. Some may be wrong or missing. Each \
            piece with its ref and the point to tap:
            e1 “Wi-Fi” (0.162, 0.11)
            e2 “蓝牙” (0.25, 0.281)
            """))
        let next = try await screen.observe(Frame.solid(1284, 2778))
        XCTAssertEqual(next.id, "o2", "an id is never used twice")
    }

    func testTheReasonStandsInTheFirstLine() {
        let seen = TextObservation(id: "o4", width: 1284, height: 2778, lines: [])
        guard case .done(_, let text) = seen.result(because: "Basil has no controls that can be read") else { return XCTFail("no observation") }
        XCTAssertTrue(text.hasPrefix("Observation o4: portrait, 1284 x 2778, words recognized in the picture, because Basil has "
            + "no controls that can be read. There were none."), text)
    }

    func testAPictureWithoutWords() async throws {
        let seen = try await screen.observe(Frame.solid(1284, 2778))
        XCTAssertEqual(seen.pieces, [])
        guard case .done(let ok, let text) = seen.result() else { return XCTFail("no observation") }
        XCTAssertEqual(ok["elements"], [])
        XCTAssertEqual(text, "Observation o1: portrait, 1284 x 2778, words recognized in the picture. There were none. Call "
            + "observe with image true to look at it yourself.")
        guard case .done(_, let text) = seen.result(hasImage: true) else { return XCTFail("no observation") }
        XCTAssertEqual(text, "Observation o1: portrait, 1284 x 2778, words recognized in the picture. There were none. With this "
            + "observation_id you can tap a point of the attached picture. Points are fractions of it, 0,0 is its left top "
            + "corner and 1,1 its right bottom corner.")
    }
}

// MARK: - Refs

final class ScreenTextRefTests: XCTestCase {
    /// Finds the same words in every picture, and knows where they are.
    private let screen = ScreenText(limit: 5) { _, _ in
        [TextLine(text: "9:41", box: CGRect(x: 0.1, y: 0.025, width: 0.08, height: 0.02)),
         TextLine(text: "蓝牙", box: CGRect(x: 0.14, y: 0.215, width: 0.08, height: 0.02))]
    }

    private func observed(_ drawn: DrawnScreen = .list()) async throws -> CVPixelBuffer {
        let frame = try drawn.frame()
        _ = try await screen.observe(frame)
        return frame
    }

    private func code(_ ref: String, of id: String = "o1", on frame: CVPixelBuffer) -> String {
        do {
            _ = try screen.point(ref, of: id, on: frame)
            return "OK"
        } catch let error as ToolError {
            XCTAssertTrue(error.message.contains("bserv"), "it says what to look at next: \(error.message)")
            return error.code
        } catch {
            return "\(error)"
        }
    }

    func testARefIsTheMiddleOfItsWords() async throws {
        let frame = try await observed()
        let point = try screen.point("e2", of: "o1", on: frame)
        XCTAssertEqual(point.x, 0.18, accuracy: 1e-9)
        XCTAssertEqual(point.y, 0.225, accuracy: 1e-9)
    }

    func testNoiseIsNoChange() async throws {
        let frame = try await observed()
        XCTAssertEqual(code("e2", on: try Noise.added(to: frame, amplitude: 8, seed: 1)), "OK")
        let video = try streamed(Array(repeating: frame, count: 40))
        _ = try await screen.observe(video[3])
        XCTAssertEqual(video.indices.filter { code("e2", of: "o2", on: video[$0]) != "OK" }, [])
    }

    /// Each time on Android. An iPhone shows 9:41 all the time while it is mirrored.
    func testTheClockInTheStatusBarMayGoOn() async throws {
        _ = try await observed()
        for clock in ["9:42", "10:00", "23:59"] {
            XCTAssertEqual(code("e2", on: try DrawnScreen.list(clock: clock).frame()), "OK", clock)
        }
        XCTAssertEqual(code("e1", on: try DrawnScreen.list(clock: "10:00").frame()), "STALE_REF", "the ref is the clock")
    }

    func testABlinkingCursorIsNoChange() async throws {
        // iPhone, then Android, at every position within a cell, in a field that was read with and without its cursor.
        for (width, height, color) in [(6.0, 63.0, NSColor.systemBlue), (9, 72, .systemBlue), (5, 60, .black)] {
            for shift in 0..<8 {
                var field = DrawnScreen.list(clock: "9:41")
                let bare = try field.frame()
                field.fill(CGRect(x: 603 + CGFloat(shift), y: 700 + CGFloat(shift), width: width, height: height), color)
                let blinking = try field.frame()
                for (before, after) in [(bare, blinking), (blinking, bare)] {
                    let id = try await screen.observe(before).id
                    XCTAssertEqual(code("e2", of: id, on: after), "OK", "\(width) x \(height) at \(shift)")
                }
            }
        }
    }

    /// 16 points is the cursor of small text, 40 that of a title. Its width in pixels is no whole number on
    /// Android.
    func testABlinkingCursorOnEveryScreen() async throws {
        for shape in ScreenShape.all {
            let bare = try DrawnScreen.form(shape).frame()
            for height in [16.0, 20, 40] {
                for shift in 0..<4 {
                    var form = DrawnScreen.form(shape)
                    let at = CGPoint(x: 150 * shape.scale + 0.93 * CGFloat(shift), y: 190 * shape.scale + 1.31 * CGFloat(shift))
                    form.fill(CGRect(origin: at, size: CGSize(width: 2 * shape.scale, height: height * shape.scale)), .systemBlue)
                    let blinking = try form.frame()
                    for (before, after) in [(bare, blinking), (blinking, bare)] {
                        let id = try await screen.observe(before).id
                        XCTAssertEqual(code("e2", of: id, on: after), "OK", "\(shape.name), \(height) points at \(shift)")
                    }
                }
            }
        }
    }

    /// The usual place of a cursor is right behind the words or between two letters, which it may touch.
    func testABlinkingCursorRightAtTheWords() async throws {
        let bare = try DrawnScreen.list().frame()
        for (x, y) in [(170.0, 585.0), (282, 585), (282, 600), (240, 570)] {
            var field = DrawnScreen.list()
            field.fill(CGRect(x: x, y: y, width: 6, height: 63), .systemBlue)
            let id = try await screen.observe(bare).id
            XCTAssertEqual(code("e2", of: id, on: try field.frame()), "OK", "at \(x), \(y)")
        }
    }

    func testABlinkingCursorInTheVideoOfEveryScreen() async throws {
        for shape in ScreenShape.all {
            let bare = try DrawnScreen.form(shape).frame()
            var form = DrawnScreen.form(shape)
            form.fill(CGRect(x: 150 * shape.scale + 1, y: 190 * shape.scale + 1, width: 2 * shape.scale, height: 20 * shape.scale),
                      .systemBlue)
            let video = try streamed(Array(repeating: bare, count: 8) + Array(repeating: form.frame(), count: 8))
            let id = try await screen.observe(video[6]).id
            XCTAssertEqual(video.suffix(6).map { code("e2", of: id, on: $0) }, Array(repeating: "OK", count: 6), shape.name)
        }
    }

    /// Parts of some digits are upright bars, and so is most of a 1.
    func testNoNewDigitIsTakenForACursor() async throws {
        for scale in [1.04, 1.75, 2, 3] {
            let shape = ScreenShape("\(scale) pixels a point", 240 * scale, 420 * scale, scale)
            for points in [13.0, 17, 34] {
                let pictures = try ([""] + (0...9).map(String.init)).map { digit in
                    var form = DrawnScreen.form(shape)
                    form.text(digit, at: CGPoint(x: 150 * shape.scale + 0.7, y: 200 * shape.scale + 0.3), points: points)
                    return try form.frame()
                }
                for (old, before) in pictures.enumerated() {
                    let id = try await screen.observe(before).id
                    for (new, after) in pictures.enumerated() where new != old {
                        XCTAssertEqual(code("e2", of: id, on: after), "STALE_REF",
                                       "\(shape.name), \(points) points, picture \(old) to \(new)")
                    }
                }
            }
        }
    }

    func testTheClockAndTheCursorAtOnce() async throws {
        _ = try await observed()
        var later = DrawnScreen.list(clock: "9:42")
        later.fill(CGRect(x: 700, y: 1500, width: 6, height: 66), .systemBlue)
        XCTAssertEqual(code("e2", on: try later.frame()), "OK")
    }

    func testEverythingElseIsAChange() async throws {
        _ = try await observed()
        var renamed = DrawnScreen.names
        renamed.swapAt(3, 4)
        var popup = DrawnScreen.list()
        popup.fill(CGRect(x: 200, y: 2690, width: 884, height: 70), .darkGray)
        var twoBars = DrawnScreen.list()
        for x in [600.0, 660] { twoBars.fill(CGRect(x: x, y: 700, width: 6, height: 66), .black) }
        var letter = DrawnScreen.list()
        letter.text("1", at: CGPoint(x: 900, y: 618))
        let cases: [(String, DrawnScreen)] = [
            ("a list that moved by a row", .list(offset: 138)), ("a list that moved a little", .list(offset: 6)),
            ("two rows changed places", .list(names: renamed)), ("a message at the bottom", popup),
            ("a cursor that moved", twoBars), ("a new digit, as thin as a cursor", letter), ("another page", DrawnScreen()),
        ]
        for (name, after) in cases { XCTAssertEqual(code("e2", on: try after.frame()), "STALE_REF", name) }
        XCTAssertEqual(code("e2", on: try DrawnScreen.list().frame()), "OK", "and back")
    }

    func testWhatWasForgottenDoesNotComeBack() async throws {
        let frame = try await observed()
        screen.forget()
        XCTAssertEqual(code("e2", on: frame), "STALE_REF")
        XCTAssertThrowsError(try screen.checkDirection(of: "o1", on: frame))
        let next = try await screen.observe(frame)
        XCTAssertEqual(next.id, "o2")
        XCTAssertEqual(code("e2", of: "o2", on: frame), "OK")
    }

    /// An agent goes on using the ids that it had before the app was started again.
    func testIdsOfAnEarlierRunOfTheAppAreOld() async throws {
        let later = ScreenText(limit: 5, after: 70) { _, _ in [TextLine(text: "A", box: CGRect(x: 0, y: 0.5, width: 1, height: 0.1))] }
        let frame = try DrawnScreen.list().frame()
        let seen = try await later.observe(frame)
        XCTAssertEqual(seen.id, "o71")
        XCTAssertThrowsError(try later.point("e1", of: "o3", on: frame)) { XCTAssertEqual(($0 as? ToolError)?.code, "STALE_REF") }
        XCTAssertNotNil(try? later.point("e1", of: "o71", on: frame))
    }

    func testAPictureWithoutReadingItHasPointsButNoRefs() async throws {
        let frame = try DrawnScreen.list().frame()
        let kept = try await screen.keep(frame)
        XCTAssertEqual(kept.id, "o1")
        XCTAssertEqual(kept.title, "Observation o1: portrait, 1284 x 2778")
        XCTAssertNoThrow(try screen.checkDirection(of: "o1", on: frame))
        XCTAssertEqual(code("e1", on: frame), "INVALID_ARGUMENT")
    }

    func testTheSameWordsHoweverTheyAreWritten() async throws {
        let frame = try await observed()
        XCTAssertEqual(try screen.label("e2", of: "o1"), "蓝牙")
        for (words, areThere) in [("蓝 牙", true), ("９:41", true), ("蓝", false)] {
            let (there, gone) = (try await screen.observe(frame, once: words, areGone: false, next: { nil }),
                                 try await screen.observe(frame, once: words, areGone: true, next: { nil }))
            XCTAssertEqual(there != nil, areThere, words)
            XCTAssertEqual(gone != nil, !areThere, words)
        }
    }

    /// Somebody who waits looks far more often than the agent, who goes on pointing at what it saw before.
    func testLookingAgainAndAgainPushesNothingOut() async throws {
        let frame = try await observed()
        for _ in 1...20 {
            let notYet = try await screen.observe(frame, once: "蓝牙", areGone: true, next: { nil })
            XCTAssertNil(notYet)
        }
        XCTAssertEqual(code("e2", on: frame), "OK")
        let found = try await screen.observe(frame, once: "蓝牙", areGone: false, next: { nil })
        XCTAssertEqual(found?.id, "o2")
        XCTAssertEqual(found?.pieces.count, 2)
        XCTAssertEqual(code("e2", of: "o2", on: frame), "OK")
    }

    /// Between two scenes of a game the picture is black for a moment, and one reading may find nothing.
    func testABlankPictureIsNoProofThatTheWordsAreGone() async throws {
        let (loading, ready) = (TextLine(text: "Loading", box: .init(x: 0.1, y: 0.5, width: 0.2, height: 0.02)),
                                TextLine(text: "Start", box: .init(x: 0.1, y: 0.5, width: 0.2, height: 0.02)))
        let cases: [(String, [[TextLine]], [String]?)] = [
            ("black, and back again", [[], [loading]], nil), ("black, and then the next scene", [[], [ready]], ["Start"]),
            ("a scene without words", [[], []], []), ("the next scene at once", [[ready]], ["Start"]), ("still there", [[loading]], nil),
        ]
        for (name, readings, expected) in cases {
            let left = Log<[TextLine]>()
            let screen = ScreenText(limit: 5) { _, _ in
                left.add([])
                return left.all.count <= readings.count ? readings[left.all.count - 1] : []
            }
            let (frame, next) = (Frame.solid(300, 600), Frame.solid(300, 640))
            let seen = try await screen.observe(frame, once: "Loading", areGone: true, next: { next })
            XCTAssertEqual(seen?.pieces.map(\.label), expected, name)
            XCTAssertEqual(left.all.count, readings.count, name)
            if readings.count == 2 { XCTAssertEqual(seen?.height ?? 640, 640, "it is about the later picture") }
        }
        let blank = ScreenText(limit: 5) { _, _ in [] }
        let there = try await blank.observe(Frame.solid(300, 600), once: "Loading", areGone: false, next: { XCTFail("no need"); return nil })
        XCTAssertNil(there)
    }

    func testATurnedPhone() async throws {
        let portrait = try await observed()
        let landscape = Frame.solid(2778, 1284)
        XCTAssertEqual(code("e2", on: landscape), "STALE_REF")
        // A bare point stays good in every other case.
        XCTAssertNoThrow(try screen.checkDirection(of: "o1", on: portrait))
        XCTAssertNoThrow(try screen.checkDirection(of: "o1", on: try DrawnScreen.list(offset: 138).frame()))
        XCTAssertThrowsError(try screen.checkDirection(of: "o1", on: landscape)) {
            XCTAssertEqual(($0 as? ToolError)?.code, "STALE_REF")
        }
        XCTAssertThrowsError(try screen.checkDirection(of: "o7", on: portrait)) {
            XCTAssertEqual(($0 as? ToolError)?.code, "INVALID_ARGUMENT")
        }
    }

    func testOnlyTheLastFewAreRemembered() async throws {
        let frame = Frame.solid(1284, 2778)
        XCTAssertEqual(code("e1", on: frame), "INVALID_ARGUMENT", "before the first")
        for _ in 1...9 { _ = try await screen.observe(frame) }
        XCTAssertEqual(["o1", "o2", "o9"].map { code("e1", of: $0, on: frame) }, ["STALE_REF", "OK", "OK"])
        XCTAssertThrowsError(try screen.checkDirection(of: "o1", on: frame)) {
            XCTAssertTrue(($0 as? ToolError)?.message.hasPrefix("Observation o1 is not remembered any more") == true, "\($0)")
        }
    }

    func testNamesThatNeverExisted() async throws {
        let frame = try await observed()
        for id in ["", "o", "o0", "o2", "o-1", "o+1", "o01", "t1", "1", "蓝牙"] {
            XCTAssertEqual(code("e1", of: id, on: frame), "INVALID_ARGUMENT", id)
        }
        for ref in ["", "e0", "e3", "2", "蓝牙"] { XCTAssertEqual(code(ref, on: frame), "INVALID_ARGUMENT", ref) }
    }
}

// MARK: - Waiting

final class ScreenTextWaitingTests: XCTestCase {
    private let frame = Frame.solid(300, 600)

    /// A slow Vision that says when it begins and ends.
    private func slow(_ seconds: TimeInterval, limit: TimeInterval = 5) -> (ScreenText, Log<String>) {
        let log = Log<String>()
        return (ScreenText(limit: limit) { _, _ in
            log.add("begin")
            Thread.sleep(forTimeInterval: seconds)
            log.add("end")
            return []
        }, log)
    }

    func testNeverTwoAtATime() async throws {
        let (first, log) = slow(0.05)
        let second = ScreenText(limit: 5) { _, _ in
            log.add("begin")
            Thread.sleep(forTimeInterval: 0.05)
            log.add("end")
            return []
        }
        try await withThrowingTaskGroup(of: Void.self) { group in
            for screen in [first, second, first, second] { group.addTask { [frame] in _ = try await screen.observe(frame) } }
            try await group.waitForAll()
        }
        XCTAssertEqual(log.all, Array(repeating: ["begin", "end"], count: 4).flatMap { $0 })
    }

    func testTheLimitIncludesWaitingForAnother() async throws {
        let (screen, log) = slow(0.6, limit: 0.2)
        let began = Date()
        await withTaskGroup(of: String?.self) { group in
            for _ in 0..<2 {
                group.addTask { [frame] in
                    do { _ = try await screen.observe(frame) } catch { return (error as? ToolError)?.code }
                    return nil
                }
            }
            for await code in group { XCTAssertEqual(code, "TIMEOUT") }
        }
        XCTAssertLessThan(Date().timeIntervalSince(began), 0.55, "nobody waits for the slow one")
        try await Task.sleep(for: .milliseconds(700))
        XCTAssertEqual(log.all, ["begin", "end"], "the second was never begun")
    }

    func testACancelledCallEndsAtOnceAndGivesNothing() async throws {
        let (screen, log) = slow(0.6)
        let running = Task { [frame] in try await screen.observe(frame) }
        while log.all.isEmpty { try await Task.sleep(for: .milliseconds(5)) }
        let waiting = Task { [frame] in try await screen.observe(frame) }
        try await Task.sleep(for: .milliseconds(20))
        let began = Date()
        for task in [waiting, running] {
            task.cancel()
            do {
                _ = try await task.value
                XCTFail("a cancelled call has no answer")
            } catch {
                XCTAssertTrue(error is CancellationError, "\(error)")
            }
        }
        XCTAssertLessThan(Date().timeIntervalSince(began), 0.4)
        XCTAssertThrowsError(try screen.point("e1", of: "o1", on: frame), "nothing was kept") {
            XCTAssertEqual(($0 as? ToolError)?.code, "INVALID_ARGUMENT")
        }
        let next = try await screen.observe(frame)
        XCTAssertEqual(next.id, "o1")
        XCTAssertEqual(log.all, ["begin", "end", "begin", "end"], "the one that waited was never begun")
    }

    func testCancelledBeforeItBegan() async throws {
        let (screen, log) = slow(0)
        let task = Task { [frame] in
            while !Task.isCancelled { await Task.yield() }
            return try await screen.observe(frame)
        }
        task.cancel()
        do {
            _ = try await task.value
            XCTFail("a cancelled call has no answer")
        } catch {
            XCTAssertTrue(error is CancellationError, "\(error)")
        }
        XCTAssertEqual(log.all, [])
    }

    /// The real one, which has to let go of the work too.
    func testVisionIsCancelled() async throws {
        let screen = ScreenText(limit: 180)
        let page = try DrawnScreen.list().frame()
        _ = try await screen.observe(page)   // loads the models
        let task = Task { try await screen.observe(page) }
        try await Task.sleep(for: .milliseconds(30))
        let began = Date()
        task.cancel()
        let result = await task.result
        XCTAssertLessThan(Date().timeIntervalSince(began), 0.1)
        XCTAssertThrowsError(try result.get()) { XCTAssertTrue($0 is CancellationError, "\($0)") }
        let next = try await screen.observe(page)
        XCTAssertGreaterThan(next.pieces.count, DrawnScreen.names.count - 2, "the next call works as before")
    }

    func testAFailureOfVisionSaysWhatToDoNext() async throws {
        let screen = ScreenText(limit: 5) { _, _ in throw CocoaError(.featureUnsupported) }
        do {
            _ = try await screen.observe(frame)
            XCTFail("did not throw")
        } catch {
            XCTAssertEqual((error as? ToolError)?.code, "UNSUPPORTED")
            XCTAssertEqual((error as? ToolError)?.message.contains("image true"), true)
        }
    }
}
