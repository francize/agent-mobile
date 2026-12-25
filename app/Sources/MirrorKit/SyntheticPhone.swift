import AppKit

/// Draws the screen of a phone that does not exist: a settings-like list with a running clock. 390 x 844 points at 3x.
/// Every name in it is invented and every shape is drawn here.
final class SyntheticPhone {
    static let scale = 3
    static let size = CGSize(width: 390, height: 844)
    static let pixelWidth = 390 * scale
    static let pixelHeight = 844 * scale

    private static let colorSpace = CGColorSpace(name: CGColorSpace.sRGB)!
    private static let clockCard = CGRect(x: 16, y: 116, width: 358, height: 126)

    private let content: CGImage
    private let contentHeight: Double
    private let time = SyntheticPhone.formatter("HH:mm")
    private let seconds = SyntheticPhone.formatter("ss")
    private let date = SyntheticPhone.formatter("EEEE, MMMM d")

    init() {
        contentHeight = Self.rowFrames.last!.maxY + 48
        let height = contentHeight
        let context = Self.bitmap(data: nil, height: Int(height) * Self.scale, bytesPerRow: 0)
        Self.withPoints(context, height: Double(Int(height))) { Self.drawContent($0, height: height) }
        content = context.makeImage()!
    }

    var maxOffset: Double { contentHeight - Self.size.height }

    func draw(into buffer: CVPixelBuffer, offset: Double, highlight: Double?, date now: Date) {
        CVPixelBufferLockBaseAddress(buffer, [])
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        CVBufferSetAttachment(buffer, kCVImageBufferCGColorSpaceKey, Self.colorSpace, .shouldPropagate)
        let context = Self.bitmap(data: CVPixelBufferGetBaseAddress(buffer), height: Self.pixelHeight,
                                  bytesPerRow: CVPixelBufferGetBytesPerRow(buffer))
        Self.withPoints(context, height: Self.size.height) { context in
            // Whole pixels keep the text sharp while it moves.
            let top = -(offset * Double(Self.scale)).rounded() / Double(Self.scale)
            drawImage(context, top: top)
            context.saveGState()
            context.translateBy(x: 0, y: top)
            drawHighlight(context, at: highlight)
            drawClock(context, now)
            context.restoreGState()
            drawHeader(context, offset: offset, now)
            Self.fill(context, CGRect(x: 125, y: 831, width: 140, height: 5), radius: 2.5, .black)
        }
    }

    private func drawImage(_ context: CGContext, top: Double) {
        let height = Double(content.height) / Double(Self.scale)
        context.saveGState()
        context.interpolationQuality = .none
        context.translateBy(x: 0, y: top + height)
        context.scaleBy(x: 1, y: -1)
        context.draw(content, in: CGRect(x: 0, y: 0, width: Self.size.width, height: height))
        context.restoreGState()
    }

    private func drawHighlight(_ context: CGContext, at position: Double?) {
        guard let position, let row = Self.rowFrames.first(where: { $0.minY <= position && position < $0.maxY }) else {
            return
        }
        context.saveGState()
        context.addPath(CGPath(roundedRect: Self.card(containing: row), cornerWidth: 14, cornerHeight: 14,
                               transform: nil))
        context.clip()
        Self.fill(context, row, .black.withAlphaComponent(0.09))
        context.restoreGState()
    }

    private func drawClock(_ context: CGContext, _ now: Date) {
        let card = Self.clockCard
        context.saveGState()
        context.addPath(CGPath(roundedRect: card, cornerWidth: 22, cornerHeight: 22, transform: nil))
        context.clip()
        let colors = [Self.color(0x4C5BD4), Self.color(0x2FA7B8)].map(\.cgColor) as CFArray
        let gradient = CGGradient(colorsSpace: Self.colorSpace, colors: colors, locations: [0, 1])!
        context.drawLinearGradient(gradient, start: card.origin, end: CGPoint(x: card.maxX, y: card.maxY), options: [])
        context.restoreGState()

        Self.text(time.string(from: now), at: CGPoint(x: card.minX + 20, y: card.minY + 17),
                  .monospacedDigitSystemFont(ofSize: 54, weight: .semibold), .white)
        Self.text(date.string(from: now), at: CGPoint(x: card.minX + 22, y: card.minY + 85),
                  .systemFont(ofSize: 16, weight: .medium), .white.withAlphaComponent(0.85))
        drawSeconds(context, now, center: CGPoint(x: card.maxX - 58, y: card.midY))
    }

    private func drawSeconds(_ context: CGContext, _ now: Date, center: CGPoint) {
        let radius = 34.0
        let turn = now.timeIntervalSince1970.truncatingRemainder(dividingBy: 60) / 60
        context.setLineWidth(6)
        context.setLineCap(.round)
        context.setStrokeColor(NSColor.white.withAlphaComponent(0.25).cgColor)
        context.strokeEllipse(in: CGRect(x: center.x - radius, y: center.y - radius,
                                         width: 2 * radius, height: 2 * radius))
        context.setStrokeColor(NSColor.white.cgColor)
        context.addArc(center: center, radius: radius, startAngle: -.pi / 2,
                       endAngle: -.pi / 2 + max(turn, 0.001) * 2 * .pi, clockwise: false)
        context.strokePath()
        Self.text(seconds.string(from: now), centeredAt: center,
                  .monospacedDigitSystemFont(ofSize: 22, weight: .semibold), .white)
    }

    /// Status bar, and the small title once the large one has scrolled away.
    private func drawHeader(_ context: CGContext, offset: Double, _ now: Date) {
        let shown = min(max((offset - 36) / 20, 0), 1)
        let height = 54 + 40 * shown
        Self.fill(context, CGRect(x: 0, y: 0, width: Self.size.width, height: height),
                  Self.color(0xF2F3F7).withAlphaComponent(offset > 0 ? 1 : 0))
        if shown > 0 {
            Self.fill(context, CGRect(x: 0, y: height, width: Self.size.width, height: 1.0 / 3),
                      .black.withAlphaComponent(0.18 * shown))
            Self.text("Settings", centeredAt: CGPoint(x: Self.size.width / 2, y: 74),
                      .systemFont(ofSize: 17, weight: .semibold), .black.withAlphaComponent(shown))
        }
        Self.text(time.string(from: now), centeredAt: CGPoint(x: 62, y: 32),
                  .monospacedDigitSystemFont(ofSize: 17, weight: .semibold), .black)
        drawIndicators(context)
    }

    private func drawIndicators(_ context: CGContext) {
        for bar in 0..<4 {
            let height = 4 + 2.6 * Double(bar)
            Self.fill(context, CGRect(x: 300 + 5 * Double(bar), y: 38 - height, width: 3.4, height: height),
                      radius: 1, .black)
        }
        context.setStrokeColor(NSColor.black.withAlphaComponent(0.4).cgColor)
        context.setLineWidth(1)
        context.addPath(CGPath(roundedRect: CGRect(x: 328.5, y: 25.5, width: 25, height: 12), cornerWidth: 3.6,
                               cornerHeight: 3.6, transform: nil))
        context.strokePath()
        Self.fill(context, CGRect(x: 330.5, y: 27.5, width: 17, height: 8), radius: 2, .black)
        Self.fill(context, CGRect(x: 355, y: 29.5, width: 1.5, height: 4), radius: 0.7, .black.withAlphaComponent(0.4))
    }
}

// MARK: - List

extension SyntheticPhone {
    private enum Symbol { case waves, bars, link, bell, moon, sun, grid, person, lock, bolt, disk, contrast, globe, arrow, info }

    private struct Row {
        let symbol: Symbol
        let tint: Int
        let title: String
        var value = ""
    }

    private static let rowHeight = 52.0
    private static let groupGap = 24.0

    private static let groups: [[Row]] = [
        [
            Row(symbol: .waves, tint: 0x2F7DE1, title: "Wireless", value: "Studio"),
            Row(symbol: .bars, tint: 0x35A853, title: "Mobile Data", value: "On"),
            Row(symbol: .link, tint: 0x2F7DE1, title: "Nearby Devices", value: "2 connected"),
        ],
        [
            Row(symbol: .bell, tint: 0xD9534A, title: "Notifications"),
            Row(symbol: .moon, tint: 0x5B5BD6, title: "Quiet Hours", value: "22:00 – 7:00"),
            Row(symbol: .sun, tint: 0xE8912D, title: "Display", value: "Automatic"),
            Row(symbol: .grid, tint: 0x3E8E9E, title: "Home Layout"),
        ],
        [
            Row(symbol: .person, tint: 0x8A6FD1, title: "Accounts", value: "1"),
            Row(symbol: .lock, tint: 0x5F6B7A, title: "Privacy"),
            Row(symbol: .bolt, tint: 0x35A853, title: "Battery", value: "82%"),
            Row(symbol: .disk, tint: 0x5F6B7A, title: "Storage", value: "64 GB free"),
        ],
        [
            Row(symbol: .contrast, tint: 0xC2568C, title: "Themes", value: "Ocean"),
            Row(symbol: .globe, tint: 0x3E8E9E, title: "Language", value: "English"),
            Row(symbol: .arrow, tint: 0x5B5BD6, title: "Updates", value: "Up to date"),
            Row(symbol: .info, tint: 0x5F6B7A, title: "About"),
        ],
    ]

    private static let cards: [CGRect] = {
        var top = clockCard.maxY + groupGap
        return groups.map { rows in
            let height = rowHeight * Double(rows.count)
            defer { top += height + groupGap }
            return CGRect(x: 16, y: top, width: 358, height: height)
        }
    }()

    /// In content coordinates, top to bottom.
    static let rowFrames: [CGRect] = zip(groups, cards).flatMap { rows, card in
        rows.indices.map { CGRect(x: card.minX, y: card.minY + rowHeight * Double($0),
                                  width: card.width, height: rowHeight) }
    }

    private static func card(containing row: CGRect) -> CGRect { cards.first { $0.contains(row) } ?? row }

    private static func drawContent(_ context: CGContext, height: Double) {
        fill(context, CGRect(x: 0, y: 0, width: size.width, height: height), color(0xF2F3F7))
        text("Settings", at: CGPoint(x: 18, y: 62), .systemFont(ofSize: 34, weight: .bold), .black)
        for card in cards { fill(context, card, radius: 14, .white) }
        for (row, frame) in zip(groups.joined(), rowFrames) { draw(row, in: frame, context) }
    }

    private static func draw(_ row: Row, in frame: CGRect, _ context: CGContext) {
        let icon = CGRect(x: frame.minX + 14, y: frame.midY - 15, width: 30, height: 30)
        fill(context, icon, radius: 8, color(row.tint))
        draw(row.symbol, center: CGPoint(x: icon.midX, y: icon.midY), context)

        text(row.title, at: CGPoint(x: icon.maxX + 14, y: frame.midY - 10.5), .systemFont(ofSize: 17), .black)
        let gray = color(0x8A8D96)
        let font = NSFont.systemFont(ofSize: 17)
        let width = (row.value as NSString).size(withAttributes: [.font: font]).width
        text(row.value, at: CGPoint(x: frame.maxX - 34 - width, y: frame.midY - 10.5), font, gray)

        context.setStrokeColor(color(0xBFC2CA).cgColor)
        context.setLineWidth(2)
        context.setLineCap(.round)
        context.setLineJoin(.round)
        context.addLines(between: [CGPoint(x: frame.maxX - 22, y: frame.midY - 5.5),
                                   CGPoint(x: frame.maxX - 16.5, y: frame.midY),
                                   CGPoint(x: frame.maxX - 22, y: frame.midY + 5.5)])
        context.strokePath()
        guard !cards.contains(where: { $0.maxY == frame.maxY }) else { return }
        fill(context, CGRect(x: icon.maxX + 14, y: frame.maxY - 0.5, width: frame.maxX - icon.maxX - 14, height: 0.5),
             color(0xDADCE2))
    }

    private static func draw(_ symbol: Symbol, center: CGPoint, _ context: CGContext) {
        context.saveGState()
        defer { context.restoreGState() }
        context.translateBy(x: center.x, y: center.y)
        context.setStrokeColor(.white)
        context.setFillColor(.white)
        context.setLineWidth(2)
        context.setLineCap(.round)
        context.setLineJoin(.round)
        switch symbol {
        case .waves:
            for radius in [4.0, 8.5, 13] {
                context.addArc(center: CGPoint(x: 0, y: 6), radius: radius, startAngle: -.pi * 0.72,
                               endAngle: -.pi * 0.28, clockwise: false)
                context.strokePath()
            }
        case .bars:
            for bar in 0..<4 {
                let height = 4 + 3 * Double(bar)
                context.fill(CGRect(x: -8 + 4.4 * Double(bar), y: 7 - height, width: 3, height: height))
            }
        case .link:
            context.strokeEllipse(in: CGRect(x: -8.5, y: -4, width: 8, height: 8))
            context.strokeEllipse(in: CGRect(x: 0.5, y: -4, width: 8, height: 8))
        case .bell:
            context.addArc(center: CGPoint(x: 0, y: -1), radius: 5.5, startAngle: .pi, endAngle: 0, clockwise: false)
            context.addLines(between: [CGPoint(x: 5.5, y: -1), CGPoint(x: 7, y: 4), CGPoint(x: -7, y: 4),
                                       CGPoint(x: -5.5, y: -1)])
            context.fillPath()
            context.fillEllipse(in: CGRect(x: -2, y: 5, width: 4, height: 3.4))
        case .moon:
            context.addArc(center: .zero, radius: 7.5, startAngle: 0.25, endAngle: -1.85, clockwise: false)
            context.addQuadCurve(to: CGPoint(x: 7.27, y: 1.86), control: CGPoint(x: -2.5, y: 3.5))
            context.fillPath()
        case .sun:
            context.fillEllipse(in: CGRect(x: -4, y: -4, width: 8, height: 8))
            for ray in 0..<8 {
                let angle = Double(ray) * .pi / 4
                context.move(to: CGPoint(x: 6.8 * cos(angle), y: 6.8 * sin(angle)))
                context.addLine(to: CGPoint(x: 8.8 * cos(angle), y: 8.8 * sin(angle)))
            }
            context.strokePath()
        case .grid:
            for x in [-7.5, 1.5] {
                for y in [-7.5, 1.5] { fill(context, CGRect(x: x, y: y, width: 6, height: 6), radius: 1.6, .white) }
            }
        case .person:
            context.fillEllipse(in: CGRect(x: -3.6, y: -8, width: 7.2, height: 7.2))
            context.addArc(center: CGPoint(x: 0, y: 8), radius: 7, startAngle: .pi, endAngle: 0, clockwise: false)
            context.fillPath()
        case .lock:
            fill(context, CGRect(x: -6, y: -1, width: 12, height: 9), radius: 2, .white)
            context.addArc(center: CGPoint(x: 0, y: -2), radius: 4, startAngle: .pi, endAngle: 0, clockwise: false)
            context.strokePath()
        case .bolt:
            context.addLines(between: [CGPoint(x: 2, y: -9), CGPoint(x: -6, y: 1.5), CGPoint(x: -0.5, y: 1.5),
                                       CGPoint(x: -2, y: 9), CGPoint(x: 6, y: -1.5), CGPoint(x: 0.5, y: -1.5)])
            context.fillPath()
        case .disk:
            for y in [-7.0, 1] { fill(context, CGRect(x: -8, y: y, width: 16, height: 6), radius: 2, .white) }
        case .contrast:
            context.strokeEllipse(in: CGRect(x: -7.5, y: -7.5, width: 15, height: 15))
            context.addArc(center: .zero, radius: 7.5, startAngle: -.pi / 2, endAngle: .pi / 2, clockwise: false)
            context.fillPath()
        case .globe:
            context.setLineWidth(1.6)
            context.strokeEllipse(in: CGRect(x: -8, y: -8, width: 16, height: 16))
            context.strokeEllipse(in: CGRect(x: -3.6, y: -8, width: 7.2, height: 16))
            context.addLines(between: [CGPoint(x: -8, y: 0), CGPoint(x: 8, y: 0)])
            context.strokePath()
        case .arrow:
            context.addLines(between: [CGPoint(x: 0, y: -8), CGPoint(x: 0, y: 4)])
            context.addLines(between: [CGPoint(x: -4.5, y: -0.5), CGPoint(x: 0, y: 4), CGPoint(x: 4.5, y: -0.5)])
            context.addLines(between: [CGPoint(x: -7, y: 8), CGPoint(x: 7, y: 8)])
            context.strokePath()
        case .info:
            context.fillEllipse(in: CGRect(x: -1.6, y: -8, width: 3.2, height: 3.2))
            context.move(to: CGPoint(x: 0, y: -1))
            context.addLine(to: CGPoint(x: 0, y: 7))
            context.setLineWidth(3)
            context.strokePath()
        }
    }
}

// MARK: - Drawing helpers

extension SyntheticPhone {
    private static func bitmap(data: UnsafeMutableRawPointer?, height: Int, bytesPerRow: Int) -> CGContext {
        CGContext(data: data, width: pixelWidth, height: height, bitsPerComponent: 8, bytesPerRow: bytesPerRow,
                  space: colorSpace,
                  bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue)!
    }

    /// Point coordinates with the origin at the top left, for shapes and text.
    private static func withPoints(_ context: CGContext, height: Double, _ body: (CGContext) -> Void) {
        context.scaleBy(x: Double(scale), y: -Double(scale))
        context.translateBy(x: 0, y: -height)
        let previous = NSGraphicsContext.current
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
        defer { NSGraphicsContext.current = previous }
        body(context)
    }

    private static func fill(_ context: CGContext, _ rect: CGRect, radius: Double = 0, _ color: NSColor) {
        context.setFillColor(color.cgColor)
        context.addPath(CGPath(roundedRect: rect, cornerWidth: radius, cornerHeight: radius, transform: nil))
        context.fillPath()
    }

    private static func text(_ string: String, at point: CGPoint, _ font: NSFont, _ color: NSColor) {
        (string as NSString).draw(at: point, withAttributes: [.font: font, .foregroundColor: color])
    }

    private static func text(_ string: String, centeredAt center: CGPoint, _ font: NSFont, _ color: NSColor) {
        let size = (string as NSString).size(withAttributes: [.font: font])
        text(string, at: CGPoint(x: center.x - size.width / 2, y: center.y - size.height / 2), font, color)
    }

    private static func color(_ rgb: Int) -> NSColor {
        NSColor(srgbRed: Double(rgb >> 16 & 0xFF) / 255, green: Double(rgb >> 8 & 0xFF) / 255,
                blue: Double(rgb & 0xFF) / 255, alpha: 1)
    }

    private static func formatter(_ format: String) -> DateFormatter {
        let formatter = DateFormatter()
        formatter.locale = Locale(identifier: "en_US_POSIX")
        formatter.dateFormat = format
        return formatter
    }
}
