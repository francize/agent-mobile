import MirrorKit
import SwiftUI

/// Header, phone and bottom slot.
struct StageView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 0) {
            StageHeader()
                .frame(height: Metrics.header)
                // The AppKit scroll view behind the canvas reaches up to the window edge.
                .zIndex(1)
            // In the flow, not over the picture: the status bar of the phone stays readable.
            if let reason = model.bannerReason {
                ControlBanner(reason: reason)
                    .padding(.top, 8)
                    .transition(reduceMotion ? .opacity : .opacity.combined(with: .offset(y: -6)))
            }
            if model.showsKeyboardBanner {
                KeyboardBanner()
                    .padding(.top, 8)
                    .transition(reduceMotion ? .opacity : .opacity.combined(with: .offset(y: -6)))
            }
            phoneArea
                .clipped()
                .overlay(alignment: .top) {
                    VStack(spacing: 8) {
                        OutsideCards()
                        StageMessages()
                    }
                    .padding(.top, 10)
                }
            Group { if model.setupCard == nil { BottomSlot() } else { Color.clear } }
                .frame(height: Metrics.slot)
                .padding(.top, 4)
                .padding(.bottom, 14)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Theme.canvas)
        .animation(reduceMotion ? Motion.reduced : Motion.swap, value: model.bannerReason)
        .animation(reduceMotion ? Motion.reduced : Motion.swap, value: model.showsKeyboardBanner)
    }

    private var phoneArea: some View {
        GeometryReader { proxy in
            let area = CGSize(width: proxy.size.width - 2 * (Metrics.stageMargin * 2 + Metrics.toolsWidth),
                              height: proxy.size.height - 2 * Metrics.stageMargin)
            let layout = StageLayout(frame: model.frameSize, area: area, zoom: model.zoom, showsBezel: model.showsBezel)
            ZStack {
                if let card = model.setupCard {
                    SetupCardView(card: card)
                } else {
                    PhoneCanvas(layout: layout, area: proxy.size)
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height)
            .overlay(alignment: .trailing) {
                if model.setupCard == nil { ToolCapsules().padding(.trailing, Metrics.stageMargin) }
            }
            .onChange(of: layout.fitScale, initial: true) { _, scale in model.fitScale = scale }
        }
    }
}

/// Scrolls when the phone is zoomed past the stage. Over the picture that takes ⌥; otherwise the phone scrolls.
private struct PhoneCanvas: View {
    let layout: StageLayout
    let area: CGSize

    private var needsScroll: Bool {
        layout.body.width > area.width || layout.body.height > area.height
    }

    var body: some View {
        ScrollView([.horizontal, .vertical], showsIndicators: needsScroll) {
            PhoneView(layout: layout)
                .frame(minWidth: area.width, minHeight: area.height)
        }
        .scrollDisabled(!needsScroll)
        .scrollClipDisabled(!needsScroll)
        .defaultScrollAnchor(.center)
    }
}

/// Bezel, picture, glow and what lies over a picture that is not running.
struct PhoneView: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let layout: StageLayout

    var body: some View {
        ZStack {
            StreamingGlow(radius: model.showsBezel ? layout.outerRadius : layout.screenRadius, strength: glow,
                          label: L(model.bar.isStreaming ? "a11y.streaming" : "outside.a11y.glow"))
                .frame(width: layout.body.width, height: layout.body.height)
            if model.showsBezel { PhoneBezel(layout: layout, isFocused: model.focus == .phone) }
            RoundedRectangle(cornerRadius: layout.screenRadius, style: .continuous)
                .fill(.black)
                .frame(width: layout.screen.width, height: layout.screen.height)
            PhoneScreenView(model: model, cornerRadius: layout.screenRadius)
                .frame(width: layout.screen.width + 2 * PhoneScreenNSView.slop,
                       height: layout.screen.height + 2 * PhoneScreenNSView.slop)
                .clipShape(RoundedRectangle(cornerRadius: model.isVirtual ? layout.screenRadius : 0, style: .continuous))
                .opacity(pictureOpacity)
            if !model.hasVideo { StartingView() }
        }
        .frame(width: layout.body.width, height: layout.body.height)
        .animation(Motion.swap, value: model.focus)
        .animation(.easeOut(duration: glow == 0 ? 0.12 : 0.22), value: glow)
    }

    /// Of whoever sees the picture. Never both.
    private var glow: Double { max(model.bar.glow, model.outside.glow) }

    private var pictureOpacity: Double {
        guard model.hasVideo, !model.switchingDisplay else { return 0 }
        return model.capture == .reconnecting ? 0.4 : 1
    }
}

/// On exactly while frames leave this Mac, or an outside agent may take one. Outside the phone, where no picture can
/// wash it out.
private struct StreamingGlow: View {
    private static let width: CGFloat = 2.5
    let radius: CGFloat
    let strength: Double
    let label: String

    var body: some View {
        RoundedRectangle(cornerRadius: radius + Self.width, style: .continuous)
            .fill(Theme.accent)
            .padding(-Self.width)
            .shadow(color: Theme.accent.opacity(0.6), radius: strength > 0.5 ? 16 : 10)
            .opacity(strength)
            .allowsHitTesting(false)
            .accessibilityElement()
            .accessibilityLabel(label)
            .accessibilityHidden(strength == 0)
    }
}

private struct StartingView: View {
    @Environment(AppModel.self) private var model
    @State private var isSlow = false

    var body: some View {
        VStack(spacing: 12) {
            ProgressView().controlSize(.small)
            Text(L("status.starting")).font(.system(size: 13, weight: .medium))
            if isSlow {
                Text(model.phoneText("starting.slow", android: "starting.slow.android"))
                    .font(.system(size: 12))
                    .foregroundStyle(Theme.secondary)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 200)
            }
        }
        .foregroundStyle(Theme.text)
        .task(id: model.selectedID) {
            isSlow = false
            try? await Task.sleep(for: .seconds(4))
            if !Task.isCancelled { withAnimation(Motion.swap) { isSlow = true } }
        }
    }
}
