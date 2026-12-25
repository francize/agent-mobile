import MirrorKit
import SwiftUI

/// The AI control capsule. One row per state of design round 2, Q6.
struct AIBarView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        HStack(spacing: 10) {
            BarIcon().frame(width: iconWidth)
            BarText().frame(maxWidth: .infinity, alignment: .leading)
            BarControls()
        }
        .padding(.leading, 16)
        .padding(.trailing, 8)
        .frame(width: Metrics.bar.width, height: Metrics.bar.height)
        .background(BarBackground())
        .overlay(BarRing())
        .overlay(alignment: .topLeading) { closeButton.offset(x: -9, y: -9) }
        .opacity(isWaitingForClick ? 0.85 : 1)
        .animation(Motion.swap, value: model.focus)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(model.phoneText("menu.ai", android: "menu.ai.android"))
    }

    /// The empty, focused field starts at the left edge like a plain text field.
    private var iconWidth: CGFloat? {
        guard case .ready(let note) = model.bar.state else { return 20 }
        return note == .done || isWaitingForClick ? 20 : 0
    }

    private var isWaitingForClick: Bool {
        if case .ready = model.bar.state { return model.focus != .bar }
        return false
    }

    /// 22 pt orb, 28 pt hit area. Always stops, disconnects and closes.
    private var closeButton: some View {
        Button { model.closeAgent() } label: {
            Image(systemName: "xmark")
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(Theme.label(0.85))
                .frame(width: 22, height: 22)
                .background(Circle().fill(Theme.floating).strokeBorder(Color.white.opacity(0.18)))
                .shadow(color: .black.opacity(0.35), radius: 3, y: 1)
                .frame(width: Metrics.hit, height: Metrics.hit)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .help(L("bar.close"))
        .accessibilityLabel(L("bar.close"))
    }
}

private struct BarBackground: View {
    var body: some View {
        Capsule(style: .circular)
            .fill(Theme.bar.opacity(0.92))
            .background(.regularMaterial, in: Capsule(style: .circular))
            .shadow(color: .black.opacity(0.42), radius: 14, y: 6)
    }
}

// MARK: Left

private struct BarIcon: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        switch model.bar.state {
        case .closed: EmptyView()
        case .connecting:
            PulsingSymbol(name: "sparkles", color: Theme.label(0.65), pulse: .opacity)
        case .ready(let note): readyIcon(note)
        case .working: PulsingSymbol(name: "sparkles", color: Theme.accent, pulse: .scale)
        case .listening: LevelMeter(level: model.bar.level)
        case .acting(let activity): symbol(activity.symbol, Theme.accent)
        case .paused: symbol("pause.fill", Theme.label(0.7))
        case .failed: symbol("exclamationmark.circle.fill", Theme.alert)
        }
    }

    @ViewBuilder private func readyIcon(_ note: AIBarMachine.Note?) -> some View {
        if note == .done {
            symbol("checkmark.circle.fill", Theme.live)
        } else if model.focus != .bar {
            symbol("sparkles", Theme.label(0.45))
        }
    }

    private func symbol(_ name: String, _ color: Color) -> some View {
        Image(systemName: name).font(.system(size: 14, weight: .medium)).foregroundStyle(color)
    }
}

private struct PulsingSymbol: View {
    enum Pulse { case opacity, scale }
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    let name: String
    let color: Color
    let pulse: Pulse
    @State private var isLow = false

    var body: some View {
        Image(systemName: name)
            .font(.system(size: 14, weight: .medium))
            .foregroundStyle(color)
            .opacity(pulse == .opacity && isLow ? 0.4 : 1)
            .scaleEffect(pulse == .scale ? (isLow ? 0.92 : 1.06) : 1)
            .onAppear {
                guard !reduceMotion else { return }
                withAnimation(.easeInOut(duration: 0.6).repeatForever(autoreverses: true)) { isLow = true }
            }
    }
}

/// Real microphone level. Four bars, 3 to 14 pt.
private struct LevelMeter: View {
    private static let weights: [Double] = [0.65, 1, 0.85, 0.5]
    let level: Double

    var body: some View {
        HStack(spacing: 2.5) {
            ForEach(Self.weights.indices, id: \.self) { index in
                Capsule(style: .circular).fill(Theme.accent).frame(width: 2.5, height: 3 + 11 * min(1, level * Self.weights[index]))
            }
        }
        .frame(height: 14)
        .animation(.linear(duration: 0.06), value: level)
        .accessibilityHidden(true)
    }
}

// MARK: Middle

private struct BarText: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        switch model.bar.state {
        case .closed: EmptyView()
        case .connecting: label(L("bar.connecting"), Theme.secondary)
        case .ready(let note): readyText(note)
        case .working: label(L("bar.working"))
        case .listening: label(L("bar.listening"))
        case .acting(let activity): label(activity.title)
        case .paused: pausedLabel
        case .failed(let error): label(model.title(of: error)).help(error.message)
        }
    }

    @ViewBuilder private func readyText(_ note: AIBarMachine.Note?) -> some View {
        if model.focus == .bar {
            PromptField(model: model, placeholder: placeholder(note))
        } else {
            Button { model.focusBar() } label: {
                label(note.map(placeholder) ?? (model.prompt.isEmpty ? L("bar.unfocused") : model.prompt), Theme.label(0.6))
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
    }

    private func placeholder(_ note: AIBarMachine.Note?) -> String {
        switch note {
        case nil: return model.phoneText("bar.placeholder", android: "bar.placeholder.android")
        case .done: return L("bar.done")
        case .noAction: return L("bar.noAction")
        case .noMicrophone: return L("bar.noMicrophone")
        }
    }

    private var pausedLabel: some View {
        Button { model.openAgent() } label: {
            label(L("bar.paused"), Theme.label(0.85))
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    private func label(_ text: String, _ color: Color = Theme.text) -> some View {
        Text(text).font(.system(size: 14)).foregroundStyle(color).lineLimit(1).minimumScaleFactor(0.85)
    }
}

extension AIBarMachine.Activity {
    var title: String {
        switch self {
        case .action(let name): return name.runningTitle
        case .safety: return L("bar.safety")
        case .skipped: return L("action.unsupported")
        }
    }

    var symbol: String {
        switch self {
        case .action(let name): return name.symbol
        case .safety: return "checkmark.shield.fill"
        case .skipped: return "forward.end.fill"
        }
    }
}

// MARK: Right

private struct BarControls: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        switch model.bar.state {
        case .closed, .connecting: EmptyView()
        case .ready where !model.prompt.isEmpty && model.focus == .bar: sendButton
        case .ready, .listening: MicButton()
        case .working, .acting:
            HStack(spacing: 6) {
                if model.bar.micOn { micBadge }
                stopButton
            }
        case .paused: PillButton(title: L("bar.resume"), color: Theme.accent) { model.openAgent() }
        case .failed(let error):
            PillButton(title: error.fixTitle, color: Theme.barButton) { model.fixAgentError(error) }
        }
    }

    private var sendButton: some View {
        Button { model.submitPrompt() } label: {
            Image(systemName: "arrow.up.circle.fill")
                .font(.system(size: 24))
                .symbolRenderingMode(.palette)
                .foregroundStyle(.white, Theme.accent)
                .frame(width: Metrics.hit, height: Metrics.hit)
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .help(L("bar.send"))
        .accessibilityLabel(L("bar.send"))
    }

    private var stopButton: some View {
        Button { model.agent(.halt) } label: {
            Image(systemName: "stop.fill")
                .font(.system(size: 10))
                .foregroundStyle(.white)
                .frame(width: Metrics.hit, height: Metrics.hit)
                .background(Circle().fill(Theme.barButton).strokeBorder(Color.white.opacity(0.14)))
                .contentShape(Circle())
        }
        .buttonStyle(.plain)
        .help(L("bar.stop"))
        .accessibilityLabel(L("bar.stop"))
    }

    private var micBadge: some View {
        Image(systemName: "mic.fill")
            .font(.system(size: 12))
            .foregroundStyle(Theme.accent)
            .accessibilityLabel(L("bar.mic.on"))
    }
}

extension AgentError {
    var fixTitle: String {
        switch code {
        case .signedOut: return L("bar.signIn")
        case .microphone: return L("bar.settings")
        default: return L("bar.retry")
        }
    }
}

/// Click toggles, press and hold is push-to-talk.
private struct MicButton: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let isOn = model.bar.state == .listening
        // The action ends a press made with the keyboard; `KeyMonitor` sees the mouse go up, wherever it is.
        Button { model.micReleased() } label: {
            Image(systemName: isOn ? "mic.fill" : "mic")
                .font(.system(size: isOn ? 13 : 16, weight: .regular))
                .foregroundStyle(isOn ? .white : Theme.label(model.focus == .bar ? 0.75 : 0.45))
                .frame(width: 26, height: 26)
                .background(Circle().fill(isOn ? Theme.accent : .clear))
                .frame(width: Metrics.hit, height: Metrics.hit)
                .contentShape(Circle())
        }
        .buttonStyle(PressReportingStyle { model.micPressed() })
        .help(L("bar.mic.help"))
        .accessibilityLabel(L("bar.mic"))
        .accessibilityValue(L(isOn ? "a11y.on" : "a11y.off"))
        .accessibilityAction { model.toggleMic() }
    }
}

private struct PressReportingStyle: ButtonStyle {
    let onPress: () -> Void

    func makeBody(configuration: Configuration) -> some View {
        configuration.label.onChange(of: configuration.isPressed) { _, isPressed in
            if isPressed { onPress() }
        }
    }
}

struct PillButton: View {
    let title: String
    let color: Color
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(.white)
                .padding(.horizontal, 12)
                .frame(height: 26)
                .background(Capsule(style: .circular).fill(color))
                .frame(minHeight: Metrics.hit)
                .contentShape(Capsule(style: .circular))
        }
        .buttonStyle(.plain)
        .fixedSize()
    }
}

// MARK: Ring

private struct BarRing: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        Group {
            switch model.bar.state {
            case .closed: EmptyView()
            case .connecting: hairline(0.16)
            case .ready: readyRing
            case .working: sweep
            case .listening: listeningRing
            case .acting: ring(Theme.accent, 2)
            case .paused: hairline(0.20)
            case .failed: ring(Theme.alert, 1.5, glow: 0.5, radius: 5)
            }
        }
        .allowsHitTesting(false)
    }

    @ViewBuilder private var readyRing: some View {
        if model.focus == .bar {
            ring(Theme.accent, 2, glow: 0.55, radius: 6)
        } else {
            hairline(0.14)
        }
    }

    private var listeningRing: some View {
        let level = min(1, model.bar.level)
        return ring(Theme.accent, 1.5, glow: 0.4 + 0.45 * level, radius: 4 + 6 * level)
            .animation(.linear(duration: 0.06), value: level)
    }

    private var sweep: some View {
        TimelineView(.animation(paused: reduceMotion)) { timeline in
            let turn = timeline.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1.6) / 1.6
            Capsule(style: .circular).strokeBorder(
                AngularGradient(colors: [Theme.accent, Theme.accentLight, .clear, .clear, Theme.accent],
                                center: .center, angle: .degrees(reduceMotion ? 0 : turn * 360)),
                lineWidth: 1.5)
        }
        .background(hairline(0.14))
    }

    private func ring(_ color: Color, _ width: CGFloat, glow: Double = 0, radius: CGFloat = 0) -> some View {
        Capsule(style: .circular).inset(by: -width / 2).stroke(color, lineWidth: width)
            .shadow(color: color.opacity(glow), radius: radius)
    }

    private func hairline(_ opacity: Double) -> some View {
        Capsule(style: .circular).strokeBorder(Color.white.opacity(opacity))
    }
}
