import MirrorKit
import SwiftUI

/// What is left of the tightest allowance, always at the same place. It names Skydive, because a bare
/// percentage next to a phone reads as its battery.
struct LimitChip: View {
    @Environment(AppModel.self) private var model
    @State private var hovers = false

    /// There from the sign-in on, even with nothing read: the way to sign out is behind it.
    var body: some View {
        @Bindable var model = model
        if model.account?.isSignedIn == true {
            Button { model.toggleLimits() } label: { content(model.tightestLimit) }
                .buttonStyle(.plain)
                .onHover { hovers = $0 }
                .popover(isPresented: $model.showsLimits, arrowEdge: .bottom) { LimitPanel() }
                .help(model.limitsSummary)
                .accessibilityLabel("Skydive")
                .accessibilityValue(model.limitsSummary)
        }
    }

    private func content(_ limit: LimitWindow?) -> some View {
        HStack(spacing: 6) {
            LimitRing(limit: limit)
            Text("Skydive").foregroundStyle(Theme.secondary)
            if let limit {
                Text(text(limit)).monospacedDigit()
                    .foregroundStyle(model.masksDetails || model.limitsAreStale ? Theme.tertiary : limit.isLow ? Theme.alert : Theme.text)
            }
        }
        .font(.system(size: 11, weight: .medium))
        .lineLimit(1)
        .fixedSize()
        .padding(.horizontal, 10)
        .frame(height: Metrics.hit)
        .background(Capsule(style: .circular).fill(hovers || model.showsLimits ? Theme.headerSelected : Theme.headerButton))
        .contentShape(Capsule(style: .circular))
    }

    /// "82% left". With several allowances it says which one.
    private func text(_ limit: LimitWindow) -> String {
        if model.masksDetails { return AppModel.mask }
        return model.currentLimits.count > 1 ? "\(limit.shortName) \(limit.remainingText)" : limit.remainingText
    }
}

private struct LimitRing: View {
    @Environment(AppModel.self) private var model
    let limit: LimitWindow?

    var body: some View {
        ZStack {
            Circle().stroke(Color.white.opacity(0.14), lineWidth: 2)
            if let limit, !model.masksDetails {
                Circle()
                    .trim(from: 0, to: Double(limit.remaining) / 100)
                    .stroke(model.limitColor(limit), style: StrokeStyle(lineWidth: 2, lineCap: .round))
                    .rotationEffect(.degrees(-90))
            }
        }
        .frame(width: 11, height: 11)
    }
}

extension AppModel {
    /// One line per allowance, and the age of an old reading.
    var limitsSummary: String {
        if masksDetails { return L("a11y.masked") }
        return (currentLimits.map { $0.summary(from: limitsClock) } + [limitsAge].compactMap { $0 }).joined(separator: "\n")
    }

    /// "Updated 14 min. ago", once that matters.
    var limitsAge: String? {
        guard limitsAreStale, let limits else { return nil }
        let style = Date.RelativeFormatStyle(presentation: .numeric, unitsStyle: .abbreviated, locale: Strings.locale)
        return L("limit.updated", limits.readAt.formatted(style))
    }

    func limitColor(_ limit: LimitWindow) -> Color {
        if limitsAreStale { return Theme.idle.opacity(0.55) }
        return limit.isLow ? Theme.alert : Theme.accent
    }
}
