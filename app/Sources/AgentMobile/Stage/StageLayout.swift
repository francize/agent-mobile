import CoreGraphics

/// Sizes of the phone drawing. All chrome is a fraction of the short side of the displayed screen.
struct StageLayout: Equatable {
    static let defaultFrame = CGSize(width: 1284, height: 2778)
    /// Metal and black border on each side.
    static let borderRatio: CGFloat = 0.036

    let screen: CGSize
    let body: CGSize
    let scale: CGFloat
    let fitScale: CGFloat
    let isLandscape: Bool
    /// Home button phones have square display corners.
    let hasRoundDisplay: Bool

    /// The displayed width a finger-sized element is measured against.
    var shortSide: CGFloat { min(screen.width, screen.height) }
    var border: CGFloat { (body.width - screen.width) / 2 }
    var outerRadius: CGFloat { hasRoundDisplay ? shortSide * 0.177 : shortSide * 0.12 }
    var screenRadius: CGFloat { hasRoundDisplay ? shortSide * 0.141 : shortSide * 0.012 }

    init(frame: CGSize?, area: CGSize, zoom: CGFloat?, showsBezel: Bool) {
        let points = Self.phonePoints(frame ?? Self.defaultFrame)
        let short = min(points.width, points.height)
        let border = showsBezel ? short * Self.borderRatio * 2 : 0
        fitScale = max(0.05, min(area.width / (points.width + border), area.height / (points.height + border)))
        scale = zoom ?? fitScale
        screen = CGSize(width: points.width * scale, height: points.height * scale)
        body = CGSize(width: screen.width + border * scale, height: screen.height + border * scale)
        isLandscape = points.width > points.height
        hasRoundDisplay = max(points.width, points.height) / short > 1.9
    }

    /// Captured pixels to iOS points. Only phones with a display narrower than 1000 px use 2x.
    static func phonePoints(_ frame: CGSize) -> CGSize {
        let factor: CGFloat = min(frame.width, frame.height) >= 1000 ? 3 : 2
        return CGSize(width: frame.width / factor, height: frame.height / factor)
    }
}
