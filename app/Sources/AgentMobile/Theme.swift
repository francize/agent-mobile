import SwiftUI

extension Color {
    init(hex: UInt32, opacity: Double = 1) {
        self.init(.sRGB, red: Double(hex >> 16 & 0xFF) / 255, green: Double(hex >> 8 & 0xFF) / 255,
                  blue: Double(hex & 0xFF) / 255, opacity: opacity)
    }
}

enum Theme {
    static let accent = Color(hex: 0x0A84FF)
    static let accentLight = Color(hex: 0x64D2FF)
    static let live = Color(hex: 0x30D158)
    static let alert = Color(hex: 0xFF453A)

    static let canvas = Color(hex: 0x262626)
    static let column = Color(hex: 0x282526)
    static let hairline = Color(hex: 0x312F30)
    static let card = Color(hex: 0x2E2B2C)
    static let separator = Color(hex: 0x444142)
    static let rowSelected = Color(hex: 0x363334)
    static let capsule = Color(hex: 0x373737)
    static let capsuleEdge = Color(hex: 0x1F1F1F)
    static let headerButton = Color(hex: 0x3A3537)
    static let headerSelected = Color(hex: 0x4D4849)
    static let bar = Color(hex: 0x2E2E32)
    static let barButton = Color(hex: 0x48484A)
    static let floating = Color(hex: 0x2C2C2E)

    static let idle = Color(hex: 0x8E8E93)
    static let text = Color.white
    static let secondary = Color(hex: 0xEBEBF5, opacity: 0.60)
    static let tertiary = Color(hex: 0xEBEBF5, opacity: 0.45)

    static func label(_ opacity: Double) -> Color { Color(hex: 0xEBEBF5, opacity: opacity) }
}

enum Metrics {
    static let window = CGSize(width: 1120, height: 800)
    static let windowMin = CGSize(width: 720, height: 560)
    static let sidebar: CGFloat = 220
    static let inspector: CGFloat = 260
    /// Below this window width the inspector opens as a popover.
    static let inspectorMinWindow: CGFloat = 900
    static let header: CGFloat = 52
    static let trafficLights: CGFloat = 84
    static let slot: CGFloat = 44
    static let stageMargin: CGFloat = 12
    static let bar = CGSize(width: 340, height: 44)
    /// Below this stage width the Home and App Switcher capsule makes room for the AI bar and its log button, or for
    /// the strip of an outside agent.
    static let navigationMinStage: CGFloat = 580
    static let toolsWidth: CGFloat = 38
    static let hit: CGFloat = 28
}

enum Motion {
    static let swap = Animation.easeOut(duration: 0.15)
    static let reduced = Animation.easeOut(duration: 0.12)

    /// Capsules to AI bar and back.
    static func slot(opening: Bool, reduce: Bool) -> Animation {
        if reduce { return reduced }
        return opening ? .spring(response: 0.28, dampingFraction: 0.84) : .easeOut(duration: 0.18)
    }
}
