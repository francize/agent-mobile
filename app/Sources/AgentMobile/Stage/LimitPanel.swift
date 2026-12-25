import MirrorKit
import SwiftUI

/// The account and everything about its plan. Opens below the header chip.
struct LimitPanel: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            account
            RowSeparator()
            allowances
            RowSeparator()
            CardButton(title: L("info.signOut")) { model.signOut() }
        }
        .padding(.horizontal, 14)
        .padding(.top, 14)
        .padding(.bottom, 10)
        .frame(width: 264)
    }

    private var account: some View {
        HStack(spacing: 8) {
            PrivateText(model.account?.email ?? L("info.signedIn"))
                .font(.system(size: 13, weight: .medium)).foregroundStyle(Theme.text)
                .truncationMode(.middle)
            Spacer(minLength: 0)
            if let plan = model.account?.plan {
                PrivateText(plan.capitalized).font(.system(size: 11)).foregroundStyle(Theme.secondary).fixedSize()
            }
        }
        .lineLimit(1)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var allowances: some View {
        ForEach(model.currentLimits, id: \.seconds) { LimitRow(limit: $0) }
        if model.currentLimits.isEmpty {
            if model.limitsFailed { failure } else if model.limits == nil { loading }
        }
        Text([L("limit.shared"), model.limitsAge].compactMap { $0 }.joined(separator: " "))
            .font(.system(size: 11)).foregroundStyle(Theme.tertiary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private var loading: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small).accessibilityHidden(true)
            Text(L("limit.loading")).font(.system(size: 13)).foregroundStyle(Theme.secondary)
        }
        .frame(minHeight: Metrics.hit)
    }

    private var failure: some View {
        HStack {
            Text(L("limit.unavailable")).font(.system(size: 13)).foregroundStyle(Theme.secondary)
            Spacer()
            CardButton(title: L("bar.retry")) { model.readLimits() }
        }
    }
}

private struct LimitRow: View {
    @Environment(AppModel.self) private var model
    let limit: LimitWindow

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text(limit.name).foregroundStyle(Theme.text)
                Spacer(minLength: 8)
                PrivateText(limit.remainingText).monospacedDigit()
                    .foregroundStyle(limit.isLow && !model.masksDetails ? Theme.alert : Theme.secondary)
            }
            .font(.system(size: 13))
            GeometryReader { proxy in
                Capsule(style: .circular).fill(Color.white.opacity(0.10))
                Capsule(style: .circular).fill(model.limitColor(limit))
                    .frame(width: model.masksDetails ? 0 : proxy.size.width * Double(limit.remaining) / 100)
            }
            .frame(height: 4)
            if let reset = limit.resetText(from: model.limitsClock) {
                PrivateText(reset).font(.system(size: 11)).foregroundStyle(Theme.tertiary)
            }
        }
        .accessibilityElement(children: .combine)
    }
}
