import CoreGraphics
import Foundation

public struct TouchSample: Equatable, Sendable {
    public var phase: TouchPhase
    public var x: Double
    public var y: Double

    public init(phase: TouchPhase, x: Double, y: Double) {
        self.phase = phase
        self.x = x
        self.y = y
    }
}

/// Turns a trackpad or wheel scroll into a finger drag. `dx` and `dy` are the points the content
/// should move, as in `NSEvent.scrollingDeltaX/Y`; the caller scales line-based wheel deltas.
/// Do not pass momentum events: iOS adds its own inertia after the lift.
public struct ScrollGesture: Sendable {
    public enum Phase: Sendable { case began, changed, ended, cancelled, wheel }

    /// Of the short side, about 10 pt on the phone. iOS would take a shorter drag for a tap.
    private static let slop = 0.025
    private static let wheelLift = 0.14

    private var finger: Finger?
    /// Movement the phone has not seen, in parts of the screen.
    private var pending = SIMD2<Double>.zero
    /// Between `began` and `ended`.
    private var tracking = false
    /// When a wheel drag lifts. Call `tick` then.
    public private(set) var nextDeadline: TimeInterval?

    public init() {}

    /// The finger is on the glass.
    public var isActive: Bool { finger != nil }

    public mutating func handle(_ phase: Phase, dx: Double, dy: Double, anchor: CGPoint,
                                viewSize: CGSize, now: TimeInterval) -> [TouchSample] {
        switch phase {
        case .began:
            let previous = lift(.up)
            tracking = true
            return previous + drag(dx, dy, anchor, viewSize)
        case .changed:
            return tracking ? drag(dx, dy, anchor, viewSize) : []
        case .ended:
            return lift(.up)
        case .cancelled:
            return lift(.cancel)
        case .wheel:
            guard !tracking, dx != 0 || dy != 0 else { return [] }
            let samples = drag(dx, dy, anchor, viewSize)
            if isActive { nextDeadline = now + Self.wheelLift }
            return samples
        }
    }

    public mutating func tick(now: TimeInterval) -> [TouchSample] {
        guard let nextDeadline, now >= nextDeadline else { return [] }
        return lift(.up)
    }

    /// At the end of its reach the finger rests until a new stroke is worth it. Then it lifts and
    /// lands in one batch, so the phone has no time to fling, and no stroke is short enough to tap.
    private mutating func drag(_ dx: Double, _ dy: Double, _ anchor: CGPoint, _ viewSize: CGSize) -> [TouchSample] {
        guard viewSize.width > 0, viewSize.height > 0 else { return [] }
        let size = SIMD2<Double>(viewSize.width, viewSize.height)
        // At most one screen per event.
        pending += (SIMD2(dx, dy) / size).clamped(lowerBound: -.one, upperBound: .one)

        var samples = follow()
        while (pending * size * pending * size).sum().squareRoot() >= Self.slop * size.min() {
            if let finger { samples.append(finger.sample(.cancel)) }
            let landed = Finger(anchor: SIMD2(anchor.x, anchor.y))
            finger = landed
            samples.append(landed.sample(.down))
            samples += follow()
        }
        return samples
    }

    private mutating func follow() -> [TouchSample] {
        guard var finger else { return [] }
        let start = finger.at
        pending = finger.move(by: pending)
        self.finger = finger
        return finger.at == start ? [] : [finger.sample(.move)]
    }

    private mutating func lift(_ phase: TouchPhase) -> [TouchSample] {
        let samples = finger.map { [$0.sample(phase)] } ?? []
        self = ScrollGesture()
        return samples
    }
}

/// One stroke.
private struct Finger {
    /// Nearer to the edge iOS starts its own gestures: Home, Notification Center, back.
    private static let margin = 0.12

    private(set) var at: SIMD2<Double>
    private let low: SIMD2<Double>
    private let high: SIMD2<Double>

    /// Lands on the anchor, but not in the margin. The stroke ends at the margin, or at the screen
    /// edge when it landed so close that there would be no room.
    init(anchor: SIMD2<Double>) {
        let margin = Self.margin
        at = anchor.clamped(lowerBound: .init(repeating: margin), upperBound: .init(repeating: 1 - margin))
        low = SIMD2(repeating: margin).replacing(with: 0, where: at .< 2 * margin)
        high = SIMD2(repeating: 1 - margin).replacing(with: 1, where: at .> 1 - 2 * margin)
    }

    /// Goes as far as the stroke allows, in a straight line. Returns what is left.
    mutating func move(by delta: SIMD2<Double>) -> SIMD2<Double> {
        var share = 1.0
        for axis in delta.indices where delta[axis] != 0 {
            let room = delta[axis] > 0 ? high[axis] - at[axis] : at[axis] - low[axis]
            share = min(share, room / abs(delta[axis]))
        }
        at = (at + delta * share).clamped(lowerBound: low, upperBound: high)
        return delta * (1 - share)
    }

    func sample(_ phase: TouchPhase) -> TouchSample {
        TouchSample(phase: phase, x: at.x, y: at.y)
    }
}
