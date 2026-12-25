import CoreGraphics
import Testing
@testable import MirrorKit

@Suite struct ScreenGeometryTests {
    /// Sizes and offsets whose fractions do not divide evenly.
    static let rects = [
        CGRect(x: 0, y: 0, width: 328, height: 713),
        CGRect(x: 141.3, y: 52.7, width: 327.9, height: 712.1),
        CGRect(x: -20.1, y: -7.7, width: 0.3, height: 1e6),
        CGRect(x: 0.1, y: 0.1, width: 0.2, height: 0.7),
    ]

    @Test(arguments: rects)
    func cornersAreExact(_ rect: CGRect) {
        let geometry = ScreenGeometry(rect: rect)
        #expect(geometry.normalized(CGPoint(x: rect.minX, y: rect.minY), slop: 0) == CGPoint(x: 0, y: 0))
        #expect(geometry.normalized(CGPoint(x: rect.maxX, y: rect.maxY), slop: 0) == CGPoint(x: 1, y: 1))
        #expect(geometry.point(CGPoint(x: 0, y: 0)) == CGPoint(x: rect.minX, y: rect.minY))
        #expect(geometry.point(CGPoint(x: 1, y: 1)) == CGPoint(x: rect.maxX, y: rect.maxY))
    }

    @Test func mapsBothWays() throws {
        let geometry = ScreenGeometry(rect: CGRect(x: 100, y: 50, width: 200, height: 400))
        let n = try #require(geometry.normalized(CGPoint(x: 150, y: 350), slop: 0))
        #expect(n == CGPoint(x: 0.25, y: 0.75))
        #expect(geometry.point(n) == CGPoint(x: 150, y: 350))
    }

    @Test func slopAcceptsNearMissesOnTheEdge() {
        let geometry = ScreenGeometry(rect: CGRect(x: 100, y: 50, width: 200, height: 400))
        #expect(geometry.normalized(CGPoint(x: 94, y: 250), slop: 6) == CGPoint(x: 0, y: 0.5))
        #expect(geometry.normalized(CGPoint(x: 306, y: 456), slop: 6) == CGPoint(x: 1, y: 1))
        #expect(geometry.normalized(CGPoint(x: 93.9, y: 250), slop: 6) == nil)
        #expect(geometry.normalized(CGPoint(x: 306.1, y: 250), slop: 6) == nil)
        #expect(geometry.normalized(CGPoint(x: 200, y: 43.9), slop: 6) == nil)
        #expect(geometry.normalized(CGPoint(x: 200, y: 456.1), slop: 6) == nil)
        #expect(geometry.normalized(CGPoint(x: 99.9, y: 250), slop: 0) == nil)
    }

    @Test func aDragFarOutsideStaysOnTheEdge() {
        let geometry = ScreenGeometry(rect: CGRect(x: 100, y: 50, width: 200, height: 400))
        #expect(geometry.clamped(CGPoint(x: -5000, y: 250)) == CGPoint(x: 0, y: 0.5))
        #expect(geometry.clamped(CGPoint(x: 200, y: 5000)) == CGPoint(x: 0.5, y: 1))
    }

    @Test(arguments: [
        CGRect.zero, .null,
        CGRect(x: 10, y: 10, width: 0, height: 100),
        CGRect(x: 10, y: 10, width: 100, height: 0),
    ])
    func anEmptyPictureTakesNoTouch(_ rect: CGRect) {
        let geometry = ScreenGeometry(rect: rect)
        #expect(geometry.normalized(CGPoint(x: 10, y: 10), slop: 6) == nil)
        let clamped = geometry.clamped(CGPoint(x: 10, y: 10))
        #expect((0...1).contains(clamped.x) && (0...1).contains(clamped.y))
    }

    @Test func aFlippedRectIsTheSameRect() {
        #expect(ScreenGeometry(rect: CGRect(x: 300, y: 450, width: -200, height: -400))
            == ScreenGeometry(rect: CGRect(x: 100, y: 50, width: 200, height: 400)))
    }

    @Test func notANumberIsNotOnTheScreen() {
        let geometry = ScreenGeometry(rect: CGRect(x: 0, y: 0, width: 10, height: 10))
        #expect(geometry.normalized(CGPoint(x: CGFloat.nan, y: 5), slop: 6) == nil)
        #expect(geometry.clamped(CGPoint(x: CGFloat.nan, y: 5)) == CGPoint(x: 0, y: 0.5))
    }
}
