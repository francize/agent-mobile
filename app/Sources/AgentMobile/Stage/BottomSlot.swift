import MirrorKit
import SwiftUI

/// Fixed 44 pt row under the phone: capsules, or navigation plus the AI bar. An outside agent has its strip among the
/// capsules, because the person goes on using them. The phone never moves for any of it.
struct BottomSlot: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var barIsOpen: Bool { model.bar.state != .closed }
    private var hasAgent: Bool { !barIsOpen && model.outside.isAdmitted }

    var body: some View {
        GeometryReader { proxy in
            HStack(spacing: barIsOpen ? 14 : 10) {
                if !barIsOpen, !hasAgent { StatusCapsule().transition(capsuleTransition) }
                if !barIsOpen && !hasAgent || proxy.size.width >= Metrics.navigationMinStage { NavigationCapsule() }
                if barIsOpen {
                    AIBarView().transition(barTransition)
                    ActivityCapsule().padding(.leading, -4).transition(capsuleTransition)
                } else {
                    CaptureCapsule().transition(capsuleTransition)
                    MoreAndMcp().transition(capsuleTransition)
                    // ⌘K also works while the strip is there, so what is missing hangs on whatever is in this place.
                    ZStack {
                        if hasAgent {
                            AgentStrip().transition(capsuleTransition)
                        } else {
                            SkydiveCapsule().transition(capsuleTransition)
                        }
                    }
                    .popover(isPresented: model.presents(.macOS), arrowEdge: .top) { MacOSGateView() }
                    .popover(isPresented: model.presents(.touch), arrowEdge: .top) { TouchGateView() }
                    .padding(.leading, hasAgent ? 0 : 4)
                }
            }
            .frame(width: proxy.size.width, height: proxy.size.height)
        }
        .animation(Motion.slot(opening: barIsOpen, reduce: reduceMotion), value: barIsOpen)
        .animation(reduceMotion ? Motion.reduced : Motion.swap, value: hasAgent)
    }

    private var capsuleTransition: AnyTransition {
        reduceMotion ? .opacity : .opacity.combined(with: .scale(scale: 0.96))
    }

    private var barTransition: AnyTransition {
        reduceMotion ? .opacity : .opacity.combined(with: .scale(scale: 0.96)).combined(with: .offset(y: 6))
    }
}

private struct NavigationCapsule: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let isOff = model.control != .ready || model.switchingDisplay || model.isDesktopHome
        Capsules.row {
            if model.isAndroid {
                CapsuleButton(symbol: "chevron.backward", label: L("menu.back"), help: "⌘[") { model.press(.back) }
                    .disabled(model.isVirtual && model.virtualViewOnly)
            }
            CapsuleButton(symbol: "house", label: L(model.isVirtual ? "desktop.home" : "menu.home"), help: "⇧⌘H") { model.press(.home) }
            if !model.isVirtual { CapsuleButton(symbol: "square.stack.3d.up", label: L("menu.switcher"), help: "⇧⌘A") { model.press(.appSwitcher) } }
        }
        .disabled(isOff)
    }
}

private struct CaptureCapsule: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        Capsules.row {
            CapsuleButton(symbol: "camera", label: L("menu.screenshot"), help: "⌘S") { model.takeScreenshot() }
            CapsuleButton(symbol: model.isRecording ? "stop.circle.fill" : "record.circle",
                          label: L(model.isRecording ? "menu.record.stop" : "menu.record"), help: "⌘R",
                          tint: model.isRecording ? Theme.alert : nil) { model.toggleRecording() }
        }
        .disabled(!model.isLive || model.switchingDisplay)
    }
}

struct MoreCapsule: View {
    @Environment(AppModel.self) private var model
    var holdsMcp = false

    var body: some View {
        Menu {
            if model.isVirtual {
                Button(L("desktop.close")) { model.asksToCloseDesktop = true }
                    .disabled(model.isRecording || model.switchingDisplay)
            } else { PhoneButtonItems(model: model) }
            Divider()
            Button(L("menu.reconnect")) { model.reconnect() }.disabled(!model.canMirror)
            Button(L("menu.disconnect")) { model.disconnect() }
            if holdsMcp || model.isAndroid { Divider() }
            if model.isAndroid && !model.isVirtual { AgentAccessItems(model: model) }
            if holdsMcp {
                Button(L("mcp.menu")) { model.showsMcp = true }
            }
        } label: {
            Image(systemName: "ellipsis")
                .font(.system(size: 14, weight: .medium))
                .foregroundStyle(Theme.text)
                .frame(width: 36, height: 30)
                .contentShape(Rectangle())
        }
        .menuStyle(.button)
        .buttonStyle(.plain)
        .menuIndicator(.hidden)
        .fixedSize()
        .accessibilityLabel(L("menu.more"))
        .padding(.horizontal, 4)
        .frame(height: 38)
        .background(CapsuleBackground())
        .agentDot(isHere: holdsMcp)
    }
}

/// The way into AI control. The bar opens in its place.
private struct SkydiveCapsule: View {
    @Environment(AppModel.self) private var model
    @State private var hovers = false

    var body: some View {
        let isReady = model.control == .ready && model.isLive
        let name = model.phoneText("menu.ai", android: "menu.ai.android")
        // Never disabled: a click says what is missing.
        Button { model.openAgent() } label: {
            HStack(spacing: 6) {
                Image(systemName: "sparkles").font(.system(size: 12, weight: .semibold))
                Text("Skydive").font(.system(size: 13, weight: .semibold))
            }
            .foregroundStyle(.white)
            .padding(.horizontal, 14)
            .frame(height: 38)
            .background(Capsule(style: .circular).fill(isReady ? Theme.accent : Theme.capsule))
            .brightness(hovers ? 0.06 : 0)
            .contentShape(Capsule(style: .circular))
        }
        .buttonStyle(.plain)
        .fixedSize()
        .opacity(isReady ? 1 : 0.5)
        .onHover { hovers = $0 }
        .help("\(name) (⌘K)")
        .accessibilityLabel(name)
    }
}

/// What Skydive did in this session, counted. Opens the log.
private struct ActivityCapsule: View {
    @Environment(AppModel.self) private var model
    @State private var hovers = false

    var body: some View {
        let steps = model.activity.stepCount
        Button { model.showInspector(.activity) } label: {
            HStack(spacing: 5) {
                Image(systemName: "list.bullet").font(.system(size: 13, weight: .medium))
                Text(L("inspector.activity"))
                // Room for two digits, or the bar would move with the count.
                ZStack(alignment: .leading) {
                    Text("00").hidden()
                    Text(String(steps)).foregroundStyle(Theme.secondary)
                }
                .monospacedDigit()
            }
            .font(.system(size: 12, weight: .medium))
            .lineLimit(1)
            .foregroundStyle(Theme.text)
            .padding(.horizontal, 12)
            .frame(height: 38)
            .background(CapsuleBackground())
            .brightness(hovers ? 0.06 : 0)
            .contentShape(Capsule(style: .circular))
        }
        .buttonStyle(.plain)
        .fixedSize()
        .onHover { hovers = $0 }
        .help(L("activity.open"))
        .accessibilityLabel(L("activity.open"))
        .accessibilityValue(String(steps))
    }
}

/// Hardware buttons without a control of their own. Used by the More menu and the menu bar.
struct PhoneButtonItems: View {
    let model: AppModel

    var body: some View {
        Group {
            if !model.isAndroid { Button(L("menu.siri")) { model.press(.siri) } }
            Button(L("menu.lock")) { model.press(.lock) }
            Button(L("menu.volume.up")) { model.press(.volumeUp) }
            Button(L("menu.volume.down")) { model.press(.volumeDown) }
        }
        .disabled(model.control != .ready || model.isVirtual || model.switchingDisplay)
    }
}

// MARK: Capsule parts

struct CapsuleBackground: View {
    var body: some View {
        Capsule(style: .circular).fill(Theme.capsule).strokeBorder(Theme.capsuleEdge)
    }
}

enum Capsules {
    static func row(@ViewBuilder _ content: () -> some View) -> some View {
        HStack(spacing: 0, content: content)
            .padding(.horizontal, 4)
            .frame(height: 38)
            .background(CapsuleBackground())
    }

    static func column(@ViewBuilder _ content: () -> some View) -> some View {
        VStack(spacing: 0, content: content)
            .padding(.vertical, 4)
            .frame(width: Metrics.toolsWidth)
            .background(CapsuleBackground())
    }
}

struct CapsuleButton: View {
    @Environment(\.isEnabled) private var isEnabled
    let symbol: String
    let label: String
    var help = ""
    var tint: Color?
    var isOn = false
    let action: () -> Void
    @State private var hovers = false

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 14, weight: .medium))
                .foregroundStyle(tint ?? Theme.text)
                .frame(width: 34, height: Metrics.hit)
                .background(Capsule(style: .circular).fill(fill))
                .frame(width: 36, height: 30)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .opacity(isEnabled ? 1 : 0.4)
        .onHover { hovers = $0 }
        .help(help.isEmpty ? label : "\(label) (\(help))")
        .accessibilityLabel(label)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }

    private var fill: Color {
        if isOn { return Theme.accent }
        return hovers && isEnabled ? Color.white.opacity(0.10) : .clear
    }
}

struct PulsingDot: View {
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let color: Color
    var low = 0.35
    var period = 1.0
    @State private var dimmed = false

    var body: some View {
        Circle().fill(color).frame(width: 7, height: 7)
            .opacity(dimmed ? low : 1)
            .onAppear {
                guard !reduceMotion else { return }
                withAnimation(.easeInOut(duration: period / 2).repeatForever(autoreverses: true)) { dimmed = true }
            }
    }
}
