import SwiftUI

/// Frame, metal edge and side buttons, drawn upright and turned for a landscape picture.
struct PhoneBezel: View {
    let layout: StageLayout
    var isFocused: Bool

    private var width: CGFloat { layout.shortSide }
    private var upright: CGSize {
        layout.isLandscape ? CGSize(width: layout.body.height, height: layout.body.width) : layout.body
    }

    var body: some View {
        ZStack {
            buttons
            shell(inset: 0, color: Color(hex: 0x21252B))
            shell(inset: 0.009, color: Color(hex: 0x6D7485))
            shell(inset: 0.014, color: Color(hex: 0x3D3F43))
            shell(inset: 0.020, color: .black)
            outline.strokeBorder(Color.white.opacity(isFocused ? 0.32 : 0), lineWidth: 1.5)
        }
        .frame(width: upright.width, height: upright.height)
        .rotationEffect(.degrees(layout.isLandscape ? -90 : 0))
        .frame(width: layout.body.width, height: layout.body.height)
        .compositingGroup()
        .shadow(color: .black.opacity(0.25), radius: 16, y: 4)
        .accessibilityHidden(true)
    }

    private var outline: RoundedRectangle { RoundedRectangle(cornerRadius: layout.outerRadius, style: .continuous) }

    private func shell(inset ratio: CGFloat, color: Color) -> some View {
        RoundedRectangle(cornerRadius: layout.outerRadius - width * ratio, style: .continuous)
            .fill(color)
            .padding(width * ratio)
    }

    /// Fractions of the body height, measured from the top.
    private var buttons: some View {
        ZStack(alignment: .topLeading) {
            button(from: 0.204, to: 0.246, leading: true)
            button(from: 0.283, to: 0.354, leading: true)
            button(from: 0.376, to: 0.447, leading: true)
            button(from: 0.308, to: 0.422, leading: false)
        }
        .frame(width: upright.width, height: upright.height, alignment: .topLeading)
    }

    private func button(from top: CGFloat, to bottom: CGFloat, leading: Bool) -> some View {
        let protrusion = max(1.5, width * 0.0055)
        return RoundedRectangle(cornerRadius: 1)
            .fill(Color(hex: 0x777886))
            .frame(width: protrusion * 2, height: upright.height * (bottom - top))
            .offset(x: leading ? -protrusion : upright.width - protrusion, y: upright.height * top)
    }
}
