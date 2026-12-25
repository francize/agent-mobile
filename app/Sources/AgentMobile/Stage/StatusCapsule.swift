import MirrorKit
import SwiftUI

/// Its words come before everything else in the row that can give way. In the narrowest stages they are cut, then
/// only the dot is left.
struct StatusCapsule: View {
    private static let shortest: CGFloat = 24

    @Environment(AppModel.self) private var model

    var body: some View { button.layoutPriority(1) }

    @ViewBuilder private var button: some View {
        let status = model.status
        if case .viewOnly = status {
            Button { model.controlBannerHidden.toggle() } label: { content(status) }
                .buttonStyle(.plain)
                .help(L("status.viewOnly.help"))
        } else {
            content(status)
        }
    }

    private func content(_ status: StageStatus) -> some View {
        ViewThatFits(in: .horizontal) {
            capsule(status) { Text(status.title) }
            capsule(status) { Text(status.title).frame(idealWidth: Self.shortest, maxWidth: .infinity, alignment: .leading) }
                .help(status.title)
            capsule(status) {}
                .help(status.title)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(status.title)
    }

    private func capsule(_ status: StageStatus, @ViewBuilder words: () -> some View) -> some View {
        HStack(spacing: 7) {
            StatusDot(status: status).id(status.dotID)
            words()
        }
        .font(.system(size: 12, weight: .medium))
        .monospacedDigit()
        .lineLimit(1)
        .foregroundStyle(Theme.text)
        .padding(.horizontal, 14)
        .frame(height: 38)
        .background(CapsuleBackground())
        .contentShape(Capsule(style: .circular))
    }
}

private struct StatusDot: View {
    let status: StageStatus

    var body: some View {
        switch status {
        case .starting: PulsingDot(color: Theme.idle)
        case .reconnecting: PulsingDot(color: Theme.idle, period: 0.9)
        case .touchConnecting: PulsingDot(color: Theme.live, low: 0.4)
        case .recording: PulsingDot(color: Theme.alert, low: 0.4)
        case .live: Circle().fill(Theme.live).frame(width: 7, height: 7)
        case .viewOnly: Circle().strokeBorder(Theme.label(0.65), lineWidth: 1.5).frame(width: 7, height: 7)
        }
    }
}

extension StageStatus {
    var title: String {
        switch self {
        case .starting: return L("status.starting")
        case .touchConnecting: return L("status.touchConnecting")
        case .live: return L("status.live")
        case .viewOnly: return L("status.viewOnly")
        case .reconnecting: return L("status.reconnecting")
        case .recording(let seconds): return L("status.recording", Self.clock(seconds))
        }
    }

    static func clock(_ seconds: Int) -> String {
        let (minutes, rest) = (seconds / 60, seconds % 60)
        return minutes < 60 ? String(format: "%d:%02d", minutes, rest)
            : String(format: "%d:%02d:%02d", minutes / 60, minutes % 60, rest)
    }

    /// Restarts the pulse when the kind of dot changes, not every second of a recording.
    fileprivate var dotID: Int {
        switch self {
        case .starting: return 0
        case .touchConnecting: return 1
        case .live: return 2
        case .viewOnly: return 3
        case .reconnecting: return 4
        case .recording: return 5
        }
    }
}
