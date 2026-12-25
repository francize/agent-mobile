import SwiftUI

/// SF Symbols has no Android robot, and its phone symbols look alike at this size.
/// Modified from work created and shared by Google, CC BY 3.0. See NOTICE.md.
struct AndroidHead: Shape {
    /// Width by height.
    static let ratio: CGFloat = 2 / 1.3

    func path(in rect: CGRect) -> Path {
        let radius = min(rect.width / 2, rect.height / 1.3)
        let center = CGPoint(x: rect.midX, y: rect.midY + 0.65 * radius)
        let point = { (x: CGFloat, y: CGFloat) in CGPoint(x: center.x + x * radius, y: center.y - y * radius) }
        var dome = Path()
        dome.addArc(center: center, radius: radius, startAngle: .degrees(180), endAngle: .degrees(0), clockwise: false)
        dome.closeSubpath()
        var antennas = Path()
        var eyes = Path()
        for side in [-1.0, 1.0] {
            antennas.move(to: point(side * 0.45, 0.8))
            antennas.addLine(to: point(side * 0.68, 1.22))
            let eye = point(side * 0.42, 0.42)
            eyes.addEllipse(in: CGRect(x: eye.x, y: eye.y, width: 0, height: 0).insetBy(dx: -0.11 * radius, dy: -0.11 * radius))
        }
        let strokes = antennas.strokedPath(StrokeStyle(lineWidth: 0.13 * radius, lineCap: .round))
        return dome.union(strokes).subtracting(eyes)
    }
}
