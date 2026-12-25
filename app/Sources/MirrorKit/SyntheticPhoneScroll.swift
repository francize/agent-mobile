import Foundation

/// Finger physics of the demo phone: the list sticks to the finger, coasts after a flick, and a tap lights a row.
struct SyntheticPhoneScroll: Equatable {
    /// Farther than this from the start is a drag, not a tap.
    static let tapSlop = 10.0
    static let tapHighlight: TimeInterval = 0.35
    /// Speed lost per second while coasting, as a power of e.
    private static let friction = 2.0
    private static let slowest = 8.0
    /// The flick speed is measured over this last part of the drag.
    private static let flickWindow: TimeInterval = 0.08

    private struct Finger: Equatable {
        var startY: Double
        var startOffset: Double
        var dragged = false
        var trail: [Sample]
    }

    private struct Sample: Equatable {
        var time: TimeInterval
        var y: Double
    }

    let maxOffset: Double
    /// Points the content has moved up.
    private(set) var offset = 0.0
    /// Position in the content that is pressed or was just tapped.
    private(set) var highlight: Double?

    private var velocity = 0.0
    private var finger: Finger?
    private var highlightEnd: TimeInterval?
    private var updated: TimeInterval = 0

    init(maxOffset: Double) { self.maxOffset = maxOffset }

    /// `y` in points from the top of the screen.
    mutating func touch(_ phase: TouchPhase, y: Double, now: TimeInterval) {
        advance(to: now)
        switch phase {
        case .down: down(y, now)
        case .move: move(y, now)
        case .up: up(now)
        case .cancel:
            finger = nil
            highlight = nil
        }
    }

    mutating func advance(to now: TimeInterval) {
        let elapsed = max(0, now - updated)
        updated = now
        if let end = highlightEnd, now >= end {
            highlight = nil
            highlightEnd = nil
        }
        guard velocity != 0 else { return }
        let next = velocity * exp(-Self.friction * elapsed)
        offset = clamped(offset + (velocity - next) / Self.friction)
        let atEdge = offset == 0 || offset == maxOffset
        velocity = abs(next) < Self.slowest || atEdge ? 0 : next
    }

    private mutating func down(_ y: Double, _ now: TimeInterval) {
        velocity = 0
        highlight = y + offset
        highlightEnd = nil
        finger = Finger(startY: y, startOffset: offset, trail: [Sample(time: now, y: y)])
    }

    private mutating func move(_ y: Double, _ now: TimeInterval) {
        guard var current = finger else { return }
        if abs(y - current.startY) > Self.tapSlop {
            current.dragged = true
            highlight = nil
        }
        current.trail.append(Sample(time: now, y: y))
        current.trail.removeAll { $0.time < now - Self.flickWindow }
        offset = clamped(current.startOffset - (y - current.startY))
        finger = current
    }

    private mutating func up(_ now: TimeInterval) {
        guard let current = finger else { return }
        finger = nil
        guard current.dragged else {
            highlightEnd = now + Self.tapHighlight
            return
        }
        let trail = current.trail.filter { $0.time >= now - Self.flickWindow }
        guard let first = trail.first, let last = trail.last, last.time > first.time else { return }
        velocity = -(last.y - first.y) / (last.time - first.time)
    }

    private func clamped(_ value: Double) -> Double { min(max(value, 0), maxOffset) }
}
