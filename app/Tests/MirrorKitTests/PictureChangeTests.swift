import AppKit
import XCTest
@testable import MirrorKit

final class PictureChangeTests: XCTestCase {
    private let everything = CGRect(x: 0, y: 0, width: 1, height: 1)

    // MARK: Nothing happened

    func testAStillPictureDidNotChange() throws {
        let frame = try DrawnScreen.list().frame()
        XCTAssertEqual(PictureChange.between(frame, frame, in: [everything]), [false])
        XCTAssertEqual(PictureChange.between(frame, try DrawnScreen.list().frame(), in: [everything]), [false])
    }

    func testNoiseOfThePixelsIsNoChange() throws {
        let frame = try DrawnScreen.list().frame()
        for amplitude in [2.0, 6, 12] {
            let (before, after) = (try Noise.added(to: frame, amplitude: amplitude, seed: 1),
                                   try Noise.added(to: frame, amplitude: amplitude, seed: 2))
            XCTAssertEqual(PictureChange.between(before, after, in: [everything]), [false], "\(amplitude)")
        }
    }

    /// The codec goes on improving a picture for a while after a movement, and grain changes with each frame.
    func testNoiseOfTheVideoCodecIsNoChange() throws {
        let still = try DrawnScreen.list().frame()
        let grainy = try (0..<4).map { try Noise.added(to: still, amplitude: 2, seed: $0) }
        let scroll = try (1...10).reversed().map { try DrawnScreen.list(offset: 30 * CGFloat($0)).frame() }
        for (name, frames) in [("grainy", (0..<40).map { grainy[$0 % 4] }),
                               ("after a scroll", scroll + Array(repeating: still, count: 30))] {
            let seen = try streamed(frames)
            for early in [16, 30] {
                let changed = seen.indices.dropFirst(16).filter {
                    PictureChange.between(seen[early], seen[$0], in: [everything]) != [false]
                }
                XCTAssertEqual(changed, [], "\(name), compared with \(early)")
            }
        }
    }

    /// A page that has just appeared, in pictures of every size that arrives.
    func testNoiseOfTheVideoCodecOnEveryScreen() throws {
        for shape in ScreenShape.all {
            for points in [11.0, 15] {
                let page = try DrawnScreen.article(shape, points: points).frame()
                let seen = try streamed([DrawnScreen(shape).frame()] + Array(repeating: page, count: 20))
                let changed = seen.indices.dropFirst(7).filter {
                    PictureChange.between(seen[6], seen[$0], in: [everything]) != [false]
                }
                XCTAssertEqual(changed, [], "\(shape.name), \(points) points")
            }
        }
    }

    // MARK: Something happened

    /// A counter is often all that a tap changes, and the picture is not of the same width on every phone.
    func testACounterOnEveryScreen() throws {
        let looks = [("black", 17.0, NSColor.black), ("gray", 17, NSColor(white: 0.55, alpha: 1)), ("small", 13, .black)]
        for shape in ScreenShape.all {
            // Gray text with one pixel a point is so faint that the video loses a stroke of it now and then.
            for (look, points, color) in looks where look != "gray" || shape.scale > 1.5 {
                // All of them in one picture, each at another place within the cells.
                var (before, after) = (DrawnScreen(shape), DrawnScreen(shape))
                var areas: [CGRect] = []
                for digit in 0..<9 {
                    for shift in 0..<6 {
                        let at = CGPoint(x: (30 + 50 * CGFloat(shift)) * shape.scale + 1.37 * CGFloat(shift),
                                         y: (60 + 40 * CGFloat(digit)) * shape.scale + 0.83 * CGFloat(shift))
                        areas.append(before.text("数 \(digit)", at: at, points: points, color))
                        after.text("数 \(digit + 1)", at: at, points: points, color)
                    }
                }
                let seen = try streamed(Array(repeating: before.frame(), count: 5) + Array(repeating: after.frame(), count: 5))
                for (kind, old, new) in [("drawn", try before.frame(), try after.frame()), ("video", seen[4], seen[9])] {
                    let answers = PictureChange.between(old, new, in: areas)
                    let missed = answers.indices.filter { !answers[$0] }.map { "\($0 / 6) to \($0 / 6 + 1)" }
                    XCTAssertEqual(missed, [], "\(shape.name), \(look), \(kind)")
                }
            }
        }
    }

    func testWhatAPersonSeesIsAChange() throws {
        let area = CGRect(x: 0.1, y: 0.3, width: 0.8, height: 0.2)
        let gray = NSColor(white: 0.55, alpha: 1)
        func screen(_ draw: (inout DrawnScreen) -> Void) -> DrawnScreen {
            var screen = DrawnScreen()
            draw(&screen)
            return screen
        }
        let row = CGRect(x: 150, y: 1000, width: 980, height: 132)
        let knob = CGRect(x: 900, y: 1020, width: 90, height: 90)
        let cases: [(String, DrawnScreen, DrawnScreen)] = [
            ("a digit", screen { $0.text("数 5", at: CGPoint(x: 603, y: 1101)) }, screen { $0.text("数 6", at: CGPoint(x: 603, y: 1101)) }),
            ("a small gray digit", screen { $0.text("5", at: CGPoint(x: 603, y: 1101), points: 13, gray) },
             screen { $0.text("6", at: CGPoint(x: 603, y: 1101), points: 13, gray) }),
            ("a row that is held", screen { _ in }, screen { $0.fill(row, NSColor(white: 0.95, alpha: 1)) }),
            ("a switch", screen { $0.fill(knob, .lightGray) }, screen { $0.fill(knob.offsetBy(dx: 60, dy: 0), .lightGray) }),
            ("red and a green that is as bright", screen { $0.fill(knob, NSColor(srgbRed: 1, green: 0, blue: 0, alpha: 1)) },
             screen { $0.fill(knob, NSColor(srgbRed: 0, green: 0.545, blue: 0, alpha: 1)) }),
            ("the lightest thin line", screen { _ in }, screen { $0.fill(CGRect(x: 300, y: 1100, width: 600, height: 3), .lightGray) }),
            ("a drawn line", screen { _ in }, screen { $0.fill(CGRect(x: 300, y: 1100, width: 600, height: 4), .black) }),
            ("a cursor in a field", screen { _ in }, screen { $0.fill(CGRect(x: 300, y: 1050, width: 6, height: 66), .systemBlue) }),
            ("a list that moved a little", DrawnScreen.list(), DrawnScreen.list(offset: 4)),
        ]
        for (name, before, after) in cases {
            let (clean, changed) = (try before.frame(), try after.frame())
            XCTAssertEqual(PictureChange.between(clean, changed, in: [area]), [true], name)
            let noisy = (try Noise.added(to: clean, amplitude: 6, seed: 3), try Noise.added(to: changed, amplitude: 6, seed: 4))
            XCTAssertEqual(PictureChange.between(noisy.0, noisy.1, in: [area]), [true], "\(name), with noise")
            let video = try streamed(Array(repeating: clean, count: 5) + Array(repeating: changed, count: 5))
            XCTAssertEqual(PictureChange.between(video[4], video[9], in: [area]), [true], "\(name), as video")
        }
    }

    // MARK: Areas

    func testEachAreaHasItsOwnAnswer() throws {
        let before = DrawnScreen()
        var after = before
        after.fill(CGRect(x: 0, y: 1389, width: 642, height: 1389), .black)
        let quarters = [CGRect(x: 0, y: 0, width: 0.5, height: 0.5), CGRect(x: 0.5, y: 0, width: 0.5, height: 0.5),
                        CGRect(x: 0, y: 0.5, width: 0.5, height: 0.5), CGRect(x: 0.5, y: 0.5, width: 0.5, height: 0.5)]
        XCTAssertEqual(PictureChange.between(try before.frame(), try after.frame(), in: quarters + [everything]),
                       [false, false, true, false, true])
        XCTAssertEqual(PictureChange.between(try before.frame(), try after.frame(), in: []), [])
    }

    /// The next control may light up when it is tapped. That says nothing about the area beside it.
    func testAChangeRightNextToAnAreaIsNotInIt() throws {
        let before = DrawnScreen()
        for edge in 640...648 {
            var after = before
            after.fill(CGRect(x: 0, y: 1000, width: edge, height: 200), .black)
            let right = CGRect(x: Double(edge) / 1284, y: 0, width: 1 - Double(edge) / 1284, height: 1)
            let left = CGRect(x: 0, y: 0, width: Double(edge) / 1284, height: 1)
            XCTAssertEqual(PictureChange.between(try before.bgraFrame(), try after.bgraFrame(), in: [left, right]),
                           [true, false], "\(edge)")
        }
    }

    func testAreasOutsideThePictureAndTinyOnes() throws {
        let black = try DrawnScreen(background: .black).frame()
        let white = try DrawnScreen().frame()
        let areas = [CGRect(x: 0.5, y: 0.5, width: 0.001, height: 0.0005), CGRect(x: 0.999, y: 0.9999, width: 0.001, height: 0.0001),
                     CGRect(x: -2, y: -2, width: 9, height: 9), CGRect(x: 1.5, y: 0.5, width: 0.2, height: 0.2),
                     CGRect(x: 0.5, y: 0.5, width: 0, height: 0.2)]
        XCTAssertEqual(PictureChange.between(black, white, in: areas), [true, true, true, false, false])
    }

    // MARK: Frames

    func testATurnedPhoneChangedEverywhere() throws {
        let portrait = try DrawnScreen(size: CGSize(width: 600, height: 1300)).frame()
        let areas = [everything, CGRect(x: 0.4, y: 0.4, width: 0.1, height: 0.1)]
        for size in [CGSize(width: 1300, height: 600), CGSize(width: 600, height: 1280)] {
            XCTAssertEqual(PictureChange.between(portrait, try DrawnScreen(size: size).frame(), in: areas), [true, true])
        }
    }

    func testTheSimulatedPhoneIsComparedToo() throws {
        let frames = try [DrawnScreen.list(), DrawnScreen.list(), DrawnScreen.list(offset: 138)].map { try $0.bgraFrame() }
        XCTAssertEqual(PictureChange.between(frames[0], frames[1], in: [everything]), [false])
        XCTAssertEqual(PictureChange.between(frames[0], frames[2], in: [everything]), [true])
        XCTAssertEqual(PictureChange.between(frames[0], try DrawnScreen.list().frame(), in: [everything]), [true],
                       "two kinds of frames cannot be compared")
    }

    func testTinyFrames() throws {
        let size = CGSize(width: 16, height: 16)
        let (black, white) = (try DrawnScreen(size: size, background: .black).frame(), try DrawnScreen(size: size).frame())
        XCTAssertEqual(PictureChange.between(black, white, in: [everything]), [true])
        XCTAssertEqual(PictureChange.between(black, black, in: [everything]), [false])
        let dot = try DrawnScreen(size: CGSize(width: 14, height: 2000)).frame()
        XCTAssertEqual(PictureChange.between(dot, dot, in: [everything]), [true], "too small to compare")
    }

    /// It runs after every action on a screen without controls. Less than 10 ms is what a person's build has to reach.
    /// Without optimisation it takes 20 on an idle Mac, and there only a mistake in the order of growth can be found.
    func testAFullFrameIsFast() throws {
        try XCTSkipIf(ProcessInfo.processInfo.environment["CI"] != nil, "a shared machine says nothing about speed")
        #if DEBUG
        let limit = 200.0
        #else
        let limit = 10.0
        #endif
        let (before, after) = (try DrawnScreen.list().frame(), try DrawnScreen.list(offset: 60).frame())
        var best = Double.infinity
        // The best of many: other tests and builds compete for the processor.
        for _ in 0..<200 where best >= limit {
            let start = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)
            _ = PictureChange.between(before, after, in: [everything])
            best = min(best, Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - start) / 1e6)
        }
        XCTAssertLessThan(best, limit)
    }
}
