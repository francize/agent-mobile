import CoreGraphics
import Foundation
import Testing
@testable import MirrorKit

/// A gesture over a 300 x 600 view, so the slop is 7.5 pt. Records everything it emits.
private struct Scroll {
    var gesture = ScrollGesture()
    var now: TimeInterval = 10
    var anchor = CGPoint(x: 0.5, y: 0.5)
    var viewSize = CGSize(width: 300, height: 600)
    var samples: [TouchSample] = []

    @discardableResult
    mutating func send(_ phase: ScrollGesture.Phase, dx: Double = 0, dy: Double = 0) -> [TouchSample] {
        let new = gesture.handle(phase, dx: dx, dy: dy, anchor: anchor, viewSize: viewSize, now: now)
        samples += new
        return new
    }

    @discardableResult
    mutating func wait(_ seconds: TimeInterval) -> [TouchSample] {
        now += seconds
        let new = gesture.tick(now: now)
        samples += new
        return new
    }

    var phases: [TouchPhase] { samples.map(\.phase) }

    /// From each `down` to its lift.
    var strokes: [[TouchSample]] {
        samples.reduce(into: []) { strokes, sample in
            if sample.phase == .down { strokes.append([]) }
            strokes[strokes.count - 1].append(sample)
        }
    }

    /// Total finger travel in points of the view.
    var travel: CGVector {
        strokes.reduce(into: CGVector.zero) { sum, stroke in
            sum.dx += (stroke.last!.x - stroke[0].x) * viewSize.width
            sum.dy += (stroke.last!.y - stroke[0].y) * viewSize.height
        }
    }
}

private func near(_ a: Double, _ b: Double, _ tolerance: Double = 1e-9) -> Bool { abs(a - b) <= tolerance }

@Suite struct ScrollGestureTests {
    // MARK: Trackpad

    @Test func contentFollowsTheFingers() {
        var scroll = Scroll()
        scroll.send(.began)
        scroll.send(.changed, dy: 60)
        #expect(scroll.samples == [
            TouchSample(phase: .down, x: 0.5, y: 0.5),
            TouchSample(phase: .move, x: 0.5, y: 0.6),
        ])
        #expect(scroll.gesture.isActive)
        scroll.send(.changed, dx: -30, dy: -60)
        #expect(near(scroll.samples.last!.x, 0.4) && near(scroll.samples.last!.y, 0.5))
    }

    @Test func liftsTheMomentTheFingersDo() {
        var scroll = Scroll()
        scroll.send(.began)
        scroll.send(.changed, dy: 60)
        #expect(scroll.gesture.nextDeadline == nil, "resting fingers keep holding")
        #expect(scroll.wait(5) == [])
        #expect(scroll.send(.ended) == [TouchSample(phase: .up, x: 0.5, y: 0.6)])
        #expect(!scroll.gesture.isActive)
    }

    @Test func cancelledLiftsWithoutMeaningIt() {
        var scroll = Scroll()
        scroll.send(.began)
        scroll.send(.changed, dy: 60)
        #expect(scroll.send(.cancelled).map(\.phase) == [.cancel])
        #expect(scroll.send(.changed, dy: 60) == [], "the rest of a cancelled scroll is dead")
        #expect(!scroll.gesture.isActive)
    }

    @Test func aRestingHandDoesNothing() {
        var scroll = Scroll()
        scroll.send(.began)
        scroll.send(.changed)
        scroll.send(.changed, dy: 3)
        scroll.send(.changed, dx: 2, dy: 3)
        scroll.send(.ended)
        #expect(scroll.samples == [])
    }

    @Test func theSlopIsNotLost() {
        var scroll = Scroll()
        scroll.send(.began, dy: 4)
        scroll.send(.changed, dy: 4)
        #expect(scroll.phases == [.down, .move])
        #expect(near(scroll.travel.dy, 8, 1e-6))
    }

    @Test func slopDoesNotCarryOverToTheNextScroll() {
        var scroll = Scroll()
        for _ in 0..<5 {
            scroll.send(.began, dy: 6)
            scroll.send(.ended)
        }
        #expect(scroll.samples == [])
    }

    @Test func aZeroDeltaWhileHoldingEmitsNothing() {
        var scroll = Scroll()
        scroll.send(.began, dy: 60)
        #expect(scroll.send(.changed) == [])
    }

    @Test func endingWithoutAScrollIsHarmless() {
        var scroll = Scroll()
        scroll.send(.ended)
        scroll.send(.cancelled)
        scroll.send(.changed, dy: 100)
        #expect(scroll.samples == [])
    }

    @Test func aNewScrollLiftsAForgottenFinger() {
        var scroll = Scroll()
        scroll.send(.began, dy: 60)
        scroll.send(.began, dy: 60)
        #expect(scroll.phases == [.down, .move, .up, .down, .move])
    }

    // MARK: Wheel

    @Test func theWheelLifts140msAfterTheLastTick() {
        var scroll = Scroll()
        scroll.send(.wheel, dy: 30)
        #expect(scroll.phases == [.down, .move])
        #expect(near(scroll.gesture.nextDeadline!, scroll.now + 0.14))
        #expect(scroll.wait(0.1) == [])
        scroll.send(.wheel, dy: 30)
        #expect(scroll.wait(0.13) == [])
        #expect(scroll.wait(0.02).map(\.phase) == [.up])
        #expect(near(scroll.samples.last!.y, 0.6))
        #expect(scroll.gesture.nextDeadline == nil)
        #expect(scroll.wait(1) == [])
    }

    @Test func slowSmallTicksAddUp() {
        var scroll = Scroll()
        for _ in 0..<3 {
            scroll.send(.wheel, dy: -3)
            scroll.wait(1)
        }
        #expect(scroll.phases == [.down, .move, .up])
        #expect(near(scroll.travel.dy, -9, 1e-6))
    }

    @Test func anEmptyTickDoesNotKeepTheFingerDown() {
        var scroll = Scroll()
        scroll.send(.wheel, dy: 30)
        scroll.now += 0.1
        scroll.send(.wheel)
        #expect(scroll.wait(0.05).map(\.phase) == [.up])
    }

    @Test func theWheelWaitsForTheTrackpad() {
        var scroll = Scroll()
        scroll.send(.began, dy: 60)
        #expect(scroll.send(.wheel, dy: 60) == [])
        #expect(scroll.gesture.nextDeadline == nil)
    }

    @Test func aTrackpadScrollTakesOverFromTheWheel() {
        var scroll = Scroll()
        scroll.send(.wheel, dy: 30)
        #expect(scroll.send(.began).map(\.phase) == [.up])
        #expect(scroll.gesture.nextDeadline == nil)
    }

    // MARK: Edges

    @Test func theFingerTurnsAroundAtTheMargin() {
        var scroll = Scroll()
        scroll.send(.began)
        for _ in 0..<10 { scroll.send(.changed, dy: -60) }
        #expect(scroll.strokes.count == 3, "228 pt each way from the middle")
        let end = scroll.strokes[0].last!
        #expect(end.phase == .cancel && near(end.y, 0.12))
        #expect(scroll.strokes[1][0] == TouchSample(phase: .down, x: 0.5, y: 0.5))
        #expect(near(scroll.travel.dy, -600, 1e-6), "nothing is lost")
    }

    @Test func liftAndLandingAreOneBatch() {
        var scroll = Scroll()
        scroll.send(.began)
        for _ in 0..<200 {
            let batch = scroll.send(.changed, dy: 37)
            guard let lifted = batch.firstIndex(where: { $0.phase == .cancel }) else { continue }
            #expect(batch[(lifted + 1)...].map(\.phase).starts(with: [.down, .move]))
        }
        #expect(scroll.strokes.count > 10)
    }

    @Test func aSlowScrollRestsAtTheMarginBeforeItTurnsAround() {
        var scroll = Scroll()
        scroll.send(.began, dy: -228)
        #expect(near(scroll.samples.last!.y, 0.12))
        for _ in 0..<7 { #expect(scroll.send(.changed, dy: -1) == []) }
        #expect(scroll.send(.changed, dy: -1).map(\.phase) == [.cancel, .down, .move])
        #expect(near(scroll.travel.dy, -236, 1e-6))
    }

    @Test func endingAtTheMarginIsAPlainLift() {
        var scroll = Scroll()
        scroll.send(.began, dy: -230)
        #expect(scroll.send(.ended).map(\.phase) == [.up])
        #expect(scroll.strokes.count == 1)
    }

    @Test func turningBackAtTheMarginKeepsTheStroke() {
        var scroll = Scroll()
        scroll.send(.began, dy: -230)
        scroll.send(.changed, dy: 62)
        #expect(scroll.strokes.count == 1)
        #expect(near(scroll.samples.last!.y, 0.22))
    }

    @Test func aHugeDeltaIsOneScreenAtMost() {
        var scroll = Scroll()
        scroll.send(.wheel, dy: 1e9)
        #expect(near(scroll.travel.dy, 600, 1e-6))
        #expect(scroll.samples.count < 20)
    }

    @Test(arguments: [0, 0.03, 0.12, 0.13, 0.2, 0.5, 0.8, 0.87, 0.97, 1], [-1.0, 1.0])
    func everyStrokeIsSafeFromAnyAnchor(_ position: Double, _ direction: Double) {
        for horizontal in [false, true] {
            var scroll = Scroll()
            scroll.anchor = horizontal ? CGPoint(x: position, y: 0.5) : CGPoint(x: 0.5, y: position)
            scroll.send(.began)
            for _ in 0..<150 {
                scroll.send(.changed, dx: horizontal ? 9 * direction : 0, dy: horizontal ? 0 : 9 * direction)
            }
            scroll.send(.ended)

            #expect(!scroll.gesture.isActive)
            let travel = horizontal ? scroll.travel.dx : scroll.travel.dy
            #expect(near(travel, 1350 * direction, 7.5), "at most the last bit below the slop is lost")
            for sample in scroll.samples {
                #expect((0...1).contains(sample.x) && (0...1).contains(sample.y))
            }
            for stroke in scroll.strokes {
                let down = stroke[0], up = stroke.last!
                #expect((0.12...0.88).contains(down.x) && (0.12...0.88).contains(down.y),
                        "nearer to the edge iOS starts its own gestures")
                #expect(hypot((up.x - down.x) * 300, (up.y - down.y) * 600) >= 7.4, "shorter would be a tap")
                #expect(stroke.filter { $0.phase == .down }.count == 1)
                #expect(up.phase == .up || up.phase == .cancel)
            }
        }
    }

    @Test func aDiagonalScrollKeepsItsDirection() {
        var scroll = Scroll()
        scroll.send(.began)
        for _ in 0..<100 { scroll.send(.changed, dx: 5, dy: 10) }
        scroll.send(.ended)
        #expect(near(scroll.travel.dx * 2, scroll.travel.dy, 16))
        #expect(near(scroll.travel.dy, 1000, 7.5))
    }

    @Test func aViewWithoutSizeStillLifts() {
        var scroll = Scroll()
        scroll.send(.began, dy: 60)
        scroll.viewSize = .zero
        #expect(scroll.send(.changed, dy: 60) == [])
        #expect(scroll.send(.ended).map(\.phase) == [.up])
    }
}
