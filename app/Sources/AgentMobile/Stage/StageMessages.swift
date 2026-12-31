import MirrorKit
import SwiftUI

/// Things said over the running picture: short pills and the result of a screenshot.
struct StageMessages: View {
    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        VStack(spacing: 8) {
            if let toast = model.toast { ToastView(toast: toast).transition(transition) }
            if model.capture == .reconnecting { MessagePill(text: L("status.reconnecting")).transition(transition) }
            if model.showsTouchHint { MessagePill(text: L("hint.touchConnecting")).transition(transition) }
        }
        .animation(reduceMotion ? Motion.reduced : Motion.swap, value: model.toast)
        .animation(reduceMotion ? Motion.reduced : Motion.swap, value: model.showsTouchHint)
        .animation(reduceMotion ? Motion.reduced : Motion.swap, value: model.capture)
    }

    private var transition: AnyTransition { reduceMotion ? .opacity : .opacity.combined(with: .offset(y: -6)) }
}

extension AppModel {
    /// An Android phone needs none of what an iPhone may be missing.
    func step(for reason: ControlUnavailable) -> String { isAndroid ? L("banner.error.step.android") : reason.step }

    var bannerReason: ControlUnavailable? {
        guard isLive, !controlBannerHidden, case .unavailable(let reason, _) = control else { return nil }
        return reason
    }
}

struct MessagePill: View {
    let text: String

    var body: some View {
        Text(text)
            .font(.system(size: 12, weight: .medium))
            .foregroundStyle(Theme.text)
            .padding(.horizontal, 14)
            .frame(height: 30)
            .background(FloatingBackground(radius: 15))
            .allowsHitTesting(false)
    }
}

struct FloatingBackground: View {
    let radius: CGFloat

    var body: some View {
        RoundedRectangle(cornerRadius: radius, style: .circular)
            .fill(Theme.floating.opacity(0.94))
            .strokeBorder(Color.white.opacity(0.14))
            .shadow(color: .black.opacity(0.35), radius: 10, y: 4)
    }
}

private extension Toast {
    var symbol: String {
        isError ? "exclamationmark.circle.fill" : isWaiting ? "hourglass" : "checkmark.circle.fill"
    }
}

private struct ToastView: View {
    @Environment(AppModel.self) private var model
    let toast: Toast

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: toast.symbol)
                .foregroundStyle(toast.isError ? Theme.alert : toast.isWaiting ? Theme.secondary : Theme.live)
            Text(toast.message).foregroundStyle(Theme.text)
            if toast.file != nil {
                PillButton(title: L("toast.reveal"), color: Theme.barButton) { model.revealToastFile() }
            }
        }
        .font(.system(size: 12, weight: .medium))
        .padding(.leading, 14)
        .padding(.trailing, toast.file == nil ? 14 : 6)
        .frame(height: 38)
        .background(FloatingBackground(radius: 19))
    }
}

/// Picture works, touch does not. Never blocks the picture and can be put away into the status capsule.
struct ControlBanner: View {
    @Environment(AppModel.self) private var model
    let reason: ControlUnavailable

    var body: some View {
        let texts = model.bannerTexts(for: reason)
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(texts.title).font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.text)
                Text(texts.step)
                    .font(.system(size: 12))
                    .monospacedDigit()
                    .foregroundStyle(Theme.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                if case .downloading(let bytes) = model.imageSetup {
                    ProgressView(value: Double(bytes), total: Double(max(model.imageSize, bytes)))
                        .accessibilityLabel(texts.title)
                }
            }
            Spacer(minLength: 0)
            buttons
            BannerCross { model.controlBannerHidden = true }
        }
        .padding(.leading, 14)
        .padding(.trailing, 6)
        .padding(.vertical, 10)
        .frame(maxWidth: 440)
        .background(FloatingBackground(radius: 12))
        .overlay {
            // The AI bar needs touch: point at what to fix.
            RoundedRectangle(cornerRadius: 12, style: .continuous)
                .strokeBorder(Theme.accent, lineWidth: 2)
                .opacity(model.gate == .touch ? 1 : 0)
        }
        .padding(.horizontal, 16)
    }

    @ViewBuilder private var buttons: some View {
        switch model.imageSetup {
        case .downloading: PillButton(title: L("gate.cancel"), color: Theme.barButton) { model.cancelImageSetup() }
        case .installing: ProgressView().controlSize(.small).padding(.trailing, 8)
        case .failed: PillButton(title: L("bar.retry"), color: Theme.accent) { model.installImage() }
        case nil: fixes
        }
    }

    @ViewBuilder private var fixes: some View {
        switch reason {
        case .ddiMissing: PillButton(title: L("banner.install"), color: Theme.accent) { model.installImage() }
        case .ddiOutdated: PillButton(title: L("banner.replace"), color: Theme.accent) { model.installImage() }
        case .developerModeOff:
            VStack(alignment: .trailing, spacing: 0) {
                PillButton(title: reason.button, color: Theme.accent) { model.recheckControl() }
                PillButton(title: L("banner.reveal"), color: Theme.barButton) { model.revealDeveloperMode() }
            }
        default: PillButton(title: reason.button, color: Theme.accent) { model.recheckControl() }
        }
    }
}

private struct BannerCross: View {
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Image(systemName: "xmark")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(Theme.secondary)
                .frame(width: Metrics.hit, height: Metrics.hit)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(L("banner.hide"))
    }
}

/// Says what would be installed on the phone. The click on Install is the consent.
struct KeyboardBanner: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let texts = model.keyboardTexts
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 3) {
                Text(texts.title).font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.text)
                Text(texts.step).font(.system(size: 12)).foregroundStyle(Theme.secondary)
            }
            .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            if model.keyboard == .installing {
                ProgressView().controlSize(.small).padding(.trailing, 8)
            } else {
                PillButton(title: L(model.keyboard == .missing ? "banner.install" : "bar.retry"), color: Theme.accent) {
                    model.installKeyboard()
                }
                .disabled(!model.canChangeKeyboard)
                BannerCross { model.declineKeyboard() }
            }
        }
        .padding(.leading, 14)
        .padding(.trailing, 6)
        .padding(.vertical, 10)
        .frame(maxWidth: 440)
        .background(FloatingBackground(radius: 12))
        .padding(.horizontal, 16)
    }
}

extension ControlUnavailable {
    private var key: String {
        switch self {
        case .deviceGone: return "error"
        default: return rawValue
        }
    }

    var title: String { L("banner.\(key).title") }
    var step: String { L("banner.\(key).step") }

    var button: String {
        switch self {
        case .deviceGone, .error, .busy: return L("bar.retry")
        default: return L("banner.recheck")
        }
    }
}
