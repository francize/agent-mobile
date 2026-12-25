// Draws the app icon and writes an .icns: swift scripts/make-icon.swift app/Support/AppIcon.icns
import AppKit

let accent = CGColor(srgbRed: 0x0A / 255, green: 0x84 / 255, blue: 1, alpha: 1)

func gray(_ white: CGFloat, _ alpha: CGFloat = 1) -> CGColor {
    CGColor(srgbRed: white, green: white, blue: white, alpha: alpha)
}

func rounded(_ rect: CGRect, _ radius: CGFloat) -> CGPath {
    CGPath(roundedRect: rect, cornerWidth: radius, cornerHeight: radius, transform: nil)
}

func circle(_ center: CGPoint, _ radius: CGFloat) -> CGRect {
    CGRect(x: center.x - radius, y: center.y - radius, width: radius * 2, height: radius * 2)
}

/// Draws on a 1024 x 1024 canvas, origin at the bottom left.
func draw(in context: CGContext) {
    let tile = rounded(CGRect(x: 100, y: 100, width: 824, height: 824), 185)
    context.saveGState()
    context.setShadow(offset: CGSize(width: 0, height: -10), blur: 20, color: gray(0, 0.3))
    context.addPath(tile)
    context.setFillColor(gray(0.15))
    context.fillPath()
    context.restoreGState()

    context.saveGState()
    context.addPath(tile)
    context.clip()
    let shade = CGGradient(colorsSpace: nil, colors: [gray(0.25), gray(0.10)] as CFArray, locations: [0, 1])!
    context.drawLinearGradient(shade, start: CGPoint(x: 512, y: 924), end: CGPoint(x: 512, y: 100), options: [])
    context.restoreGState()

    let phone = rounded(CGRect(x: 346, y: 204, width: 332, height: 616), 76)
    context.addPath(phone)
    context.setFillColor(gray(0.05))
    context.fillPath()
    context.addPath(phone)
    context.setStrokeColor(gray(0.96))
    context.setLineWidth(30)
    context.strokePath()
    context.addPath(rounded(CGRect(x: 462, y: 746, width: 100, height: 26), 13))
    context.setFillColor(gray(0.96))
    context.fillPath()

    let touch = CGPoint(x: 512, y: 430)
    context.setFillColor(accent.copy(alpha: 0.28)!)
    context.fillEllipse(in: circle(touch, 104))
    context.setFillColor(accent)
    context.fillEllipse(in: circle(touch, 62))
    context.setStrokeColor(gray(1))
    context.setLineWidth(12)
    context.strokeEllipse(in: circle(touch, 62))
}

func png(pixels: Int) -> Data {
    let context = CGContext(
        data: nil, width: pixels, height: pixels, bitsPerComponent: 8, bytesPerRow: 0,
        space: CGColorSpace(name: CGColorSpace.sRGB)!,
        bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    context.scaleBy(x: CGFloat(pixels) / 1024, y: CGFloat(pixels) / 1024)
    draw(in: context)
    return NSBitmapImageRep(cgImage: context.makeImage()!).representation(using: .png, properties: [:])!
}

guard CommandLine.arguments.count == 2 else {
    print("usage: swift scripts/make-icon.swift <output.icns>")
    exit(64)
}
let iconset = FileManager.default.temporaryDirectory.appendingPathComponent("AppIcon-\(getpid()).iconset")
try FileManager.default.createDirectory(at: iconset, withIntermediateDirectories: true)
defer { try? FileManager.default.removeItem(at: iconset) }
for points in [16, 32, 128, 256, 512] {
    try png(pixels: points).write(to: iconset.appendingPathComponent("icon_\(points)x\(points).png"))
    try png(pixels: points * 2).write(to: iconset.appendingPathComponent("icon_\(points)x\(points)@2x.png"))
}
let iconutil = try Process.run(
    URL(fileURLWithPath: "/usr/bin/iconutil"),
    arguments: ["-c", "icns", iconset.path, "-o", CommandLine.arguments[1]])
iconutil.waitUntilExit()
guard iconutil.terminationStatus == 0 else { fatalError("iconutil failed") }
