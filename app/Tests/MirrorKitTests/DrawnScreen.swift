import Accelerate
import AppKit
import XCTest
@testable import MirrorKit

/// The size of a picture as it arrives here, and how many pixels a point has in it. An iPhone and an iPad send every
/// pixel. `ScreenMediaFormat` makes the short side of an Android screen 720, so that text on a wide one gets small. The
/// last shape is that of an unfolded phone without this.
struct ScreenShape {
    let name: String
    let size: CGSize
    let scale: CGFloat

    init(_ name: String, _ width: CGFloat, _ height: CGFloat, _ scale: CGFloat) {
        (self.name, size, self.scale) = (name, CGSize(width: width, height: height), scale)
    }

    static let iPhone = ScreenShape("iPhone", 1284, 2778, 3)
    static let all = [iPhone, ScreenShape("iPhone with two pixels a point", 828, 1792, 2), ScreenShape("iPad", 1640, 2360, 2),
                      ScreenShape("large iPad", 2048, 2732, 2), ScreenShape("Android phone", 720, 1600, 1.75),
                      ScreenShape("unfolded phone", 720, 864, 1.04), ScreenShape("unfolded phone in full size", 1812, 2176, 2.625)]
}

/// The screen of a phone that does not exist, in pixels, with the origin at the top left. The app tests link to this
/// file.
struct DrawnScreen {
    let size: CGSize
    let scale: CGFloat
    let background: NSColor
    private var items: [() -> Void] = []

    init(size: CGSize = ScreenShape.iPhone.size, scale: CGFloat = 3, background: NSColor = .white) {
        (self.size, self.scale, self.background) = (size, scale, background)
    }

    init(_ shape: ScreenShape) { self.init(size: shape.size, scale: shape.scale) }

    mutating func fill(_ rect: CGRect, _ color: NSColor) {
        items.append { color.setFill(); rect.fill() }
    }

    /// `at`: the left end, in the middle of the line. Gives where the line is, in fractions of the picture.
    @discardableResult
    mutating func text(_ text: String, at: CGPoint, points: CGFloat = 17, _ color: NSColor = .black) -> CGRect {
        let text = NSAttributedString(string: text, attributes: [
            .font: NSFont.systemFont(ofSize: scale * points), .foregroundColor: color,
        ])
        let area = text.size()
        let rect = CGRect(x: at.x, y: at.y - area.height / 2, width: area.width, height: area.height)
        items.append { text.draw(at: rect.origin) }
        return fraction(rect)
    }

    func fraction(_ rect: CGRect) -> CGRect {
        CGRect(x: rect.minX / size.width, y: rect.minY / size.height,
               width: rect.width / size.width, height: rect.height / size.height)
    }

    /// 420f, like every frame of a real phone.
    func frame() throws -> CVPixelBuffer {
        try H264FrameScaler(width: Int(size.width), height: Int(size.height)).scale(bgraFrame())
    }

    /// What the simulated phone delivers.
    func bgraFrame() throws -> CVPixelBuffer {
        var created: CVPixelBuffer?
        CVPixelBufferCreate(nil, Int(size.width), Int(size.height), kCVPixelFormatType_32BGRA,
                            [kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary] as CFDictionary, &created)
        let buffer = try XCTUnwrap(created)
        CVPixelBufferLockBaseAddress(buffer, [])
        defer { CVPixelBufferUnlockBaseAddress(buffer, []) }
        let context = try XCTUnwrap(CGContext(
            data: CVPixelBufferGetBaseAddress(buffer), width: Int(size.width), height: Int(size.height), bitsPerComponent: 8,
            bytesPerRow: CVPixelBufferGetBytesPerRow(buffer), space: CGColorSpace(name: CGColorSpace.sRGB)!,
            bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue))
        context.translateBy(x: 0, y: size.height)
        context.scaleBy(x: 1, y: -1)
        NSGraphicsContext.saveGraphicsState()
        defer { NSGraphicsContext.restoreGraphicsState() }
        NSGraphicsContext.current = NSGraphicsContext(cgContext: context, flipped: true)
        background.setFill()
        CGRect(origin: .zero, size: size).fill()
        items.forEach { $0() }
        return buffer
    }
}

extension DrawnScreen {
    static let names = ["无线局域网", "蓝牙", "蜂窝网络", "个人热点", "通知", "声音与触感", "Privacy & Security", "屏幕使用时间",
                        "General", "控制中心", "Display & Brightness", "Wallpaper", "电池", "Notifications", "游戏中心", "App Store"]

    /// Status bar, a title, and a list that was moved up by `offset` pixels.
    static func list(clock: String = "9:41", offset: CGFloat = 0, names: [String] = names) -> DrawnScreen {
        var screen = DrawnScreen(background: NSColor(white: 0.95, alpha: 1))
        for (index, name) in names.enumerated() {
            let y = 480 + 138 * CGFloat(index) - offset
            screen.fill(CGRect(x: 48, y: y - 66, width: 1188, height: 132), .white)
            screen.text(name, at: CGPoint(x: 180, y: y))
        }
        screen.fill(CGRect(x: 0, y: 0, width: 1284, height: 330), NSColor(white: 0.95, alpha: 1))
        screen.text(clock, at: CGPoint(x: 130, y: 96))
        screen.text("设置", at: CGPoint(x: 60, y: 260), points: 34)
        return screen
    }
}

extension DrawnScreen {
    /// Some words, and an empty field between 180 and 240 points.
    static func form(_ shape: ScreenShape) -> DrawnScreen {
        var screen = DrawnScreen(shape)
        for (index, name) in names.prefix(6).enumerated() where index != 2 {
            screen.text(name, at: CGPoint(x: 60 * shape.scale, y: (90 + 60 * CGFloat(index)) * shape.scale))
        }
        return screen
    }

    /// A page full of small text, which is the hardest for a video codec.
    static func article(_ shape: ScreenShape = .iPhone, points: CGFloat = 11) -> DrawnScreen {
        var screen = DrawnScreen(shape)
        let words = "这是一段很密的小字 with small English words 0123456789 "
        let step = 1.4 * points * shape.scale
        for line in 0..<Int(shape.size.height / step) {
            screen.text("第 \(line) 行。" + words + words + words, at: CGPoint(x: 40, y: step * (CGFloat(line) + 0.7)),
                        points: points, line % 3 == 0 ? .gray : .black)
        }
        return screen
    }
}

enum Noise {
    /// A copy with every value of every channel off by up to `amplitude`. The same seed gives the same noise.
    static func added(to frame: CVPixelBuffer, amplitude: Double, seed: Int) throws -> CVPixelBuffer {
        let copy = try H264FrameScaler(width: CVPixelBufferGetWidth(frame), height: CVPixelBufferGetHeight(frame)).scale(frame)
        // The length is a prime number, so that no two lines of the picture get the same part of it.
        srand48(seed)
        let noise = (0..<65_537).map { _ in Float((2 * drand48() - 1) * amplitude) }
        CVPixelBufferLockBaseAddress(copy, [])
        defer { CVPixelBufferUnlockBaseAddress(copy, []) }
        for plane in 0..<2 {
            let size = CVPixelBufferGetBytesPerRowOfPlane(copy, plane) * CVPixelBufferGetHeightOfPlane(copy, plane)
            let values = CVPixelBufferGetBaseAddressOfPlane(copy, plane)!.assumingMemoryBound(to: UInt8.self)
            for start in stride(from: 0, to: size, by: noise.count) {
                add(noise, to: values + start, count: vDSP_Length(min(noise.count, size - start)))
            }
        }
        return copy
    }

    private static func add(_ noise: [Float], to values: UnsafeMutablePointer<UInt8>, count: vDSP_Length) {
        var clean = noise, noisy = noise, clipped = noise
        vDSP_vfltu8(values, 1, &clean, 1, count)
        vDSP_vadd(clean, 1, noise, 1, &noisy, 1, count)
        vDSP_vclip(noisy, 1, [0], [255], &clipped, 1, count)
        vDSP_vfixru8(clipped, 1, values, 1, count)
    }
}
