import MirrorKit
import SwiftUI

/// In the place of the Skydive button while an outside agent has the phone: who it is, what it does now, and the way
/// to stop it. As wide in every state, so that nothing beside it moves.
struct AgentStrip: View {
    static let width: CGFloat = 290

    @Environment(AppModel.self) private var model
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        if let client = model.outside.client {
            HStack(spacing: 8) {
                Image(systemName: symbol)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(model.outside.mayLook ? Theme.accent : Theme.label(0.65))
                    .frame(width: 18)
                    .accessibilityHidden(true)
                names(client)
                controls(client)
            }
            .padding(.leading, 12)
            .padding(.trailing, 6)
            .frame(width: Self.width, height: 38)
            .background(CapsuleBackground())
            .overlay {
                Capsule(style: .circular).strokeBorder(Theme.accent, lineWidth: 1.5).opacity(isWaiting ? 1 : 0)
                    .animation(reduceMotion ? Motion.reduced : Motion.swap, value: isWaiting)
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel(L("outside.a11y.strip"))
        }
    }

    /// A click shows what it did so far.
    private func names(_ client: OutsideAgent.Client) -> some View {
        Button { model.showInspector(.activity) } label: {
            VStack(alignment: .leading, spacing: 1) {
                Text(client.shownName)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(Theme.text)
                    .truncationMode(.middle)
                Text(model.outsideStatus)
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.secondary)
            }
            .lineLimit(1)
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(L("outside.open"))
        .accessibilityElement(children: .combine)
        .accessibilityHint(L("outside.open"))
    }

    @ViewBuilder private func controls(_ client: OutsideAgent.Client) -> some View {
        switch model.outside.state {
        case .paused:
            PillButton(title: L("outside.continue"), color: Theme.accent) { model.tellOutside(.goOn) }
            Button { model.tellOutside(.stop) } label: {
                Image(systemName: "xmark")
                    .font(.system(size: 10, weight: .semibold))
                    .foregroundStyle(Theme.secondary)
                    .frame(width: 22, height: Metrics.hit)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(L("menu.disconnect"))
            .accessibilityLabel(L("menu.disconnect"))
        case .standby:
            PillButton(title: L("menu.disconnect"), color: Theme.barButton) { model.tellOutside(.stop) }
        default:
            PillButton(title: L("bar.stop"), color: Theme.barButton) { model.tellOutside(.stop) }
        }
    }

    private var isWaiting: Bool { model.outsideQuestion != nil }

    private var symbol: String {
        switch model.outside.state {
        case .paused: return "pause.fill"
        case .standby: return "moon"
        case .handedOver: return "person.fill"
        default:
            guard let call = model.outside.running else { return model.outside.level == .act ? "hand.point.up.left.fill" : "eye" }
            return OutsideStep(tool: call.tool, args: call.args).symbol
        }
    }
}
