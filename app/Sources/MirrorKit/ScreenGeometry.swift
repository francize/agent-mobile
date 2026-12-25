import CoreGraphics

/// Where the phone picture sits in its view. The picture fills the rect, and the origin is top left.
public struct ScreenGeometry: Equatable, Sendable {
    private let rect: CGRect

    public init(rect: CGRect) {
        self.rect = rect.standardized
    }

    /// View point to 0...1 of the picture. Nil further than `slop` outside of it.
    public func normalized(_ p: CGPoint, slop: CGFloat) -> CGPoint? {
        guard rect.width > 0, rect.height > 0,
              p.x >= rect.minX - slop, p.x <= rect.maxX + slop,
              p.y >= rect.minY - slop, p.y <= rect.maxY + slop
        else { return nil }
        return clamped(p)
    }

    /// Same, but a point outside lands on the nearest edge. For a drag that left the picture.
    public func clamped(_ p: CGPoint) -> CGPoint {
        CGPoint(x: Self.fraction(p.x, from: rect.minX, to: rect.maxX),
                y: Self.fraction(p.y, from: rect.minY, to: rect.maxY))
    }

    /// 0...1 of the picture to a view point.
    public func point(_ n: CGPoint) -> CGPoint {
        CGPoint(x: rect.minX + n.x * rect.width, y: rect.minY + n.y * rect.height)
    }

    private static func fraction(_ value: CGFloat, from low: CGFloat, to high: CGFloat) -> CGFloat {
        guard value > low else { return 0 }
        guard value < high else { return 1 }
        return (value - low) / (high - low)
    }
}
