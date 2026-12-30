import SwiftUI

struct InspectorView: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                tabs
                HeaderButton(symbol: model.masksDetails ? "eye.slash" : "eye",
                             label: L(model.masksDetails ? "inspector.unmask" : "inspector.mask"),
                             isOn: model.masksDetails) { model.masksDetails.toggle() }
            }
            .padding(.horizontal, 12)
            .frame(maxHeight: .infinity)
            .background(WindowDragArea())
            .frame(height: Metrics.header)
            Rectangle().fill(Theme.hairline).frame(height: 1)
            switch model.inspectorTab {
            case .info: InfoTab()
            case .activity: ActivityTab()
            }
        }
        .background(Theme.column)
    }

    private var tabs: some View {
        SegmentPair {
            SegmentChoice(label: L("inspector.info"), isOn: model.inspectorTab == .info) { model.inspectorTab = .info }
            SegmentChoice(label: L("inspector.activity"), isOn: model.inspectorTab == .activity) { model.inspectorTab = .activity }
        }
    }
}

struct SegmentPair<Content: View>: View {
    @ViewBuilder let content: Content
    var body: some View {
        HStack(spacing: 2) { content }
            .padding(4)
            .background(Capsule(style: .circular).fill(Theme.headerButton))
    }
}

struct SegmentChoice: View {
    let label: String
    let isOn: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(label)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(isOn ? Theme.text : Theme.label(0.75))
                .frame(maxWidth: .infinity)
                .frame(height: Metrics.hit)
                .background(Capsule(style: .circular).fill(isOn ? Theme.headerSelected : .clear))
                .contentShape(Capsule(style: .circular))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isOn ? .isSelected : [])
    }
}

/// Grouped card with an 11 pt header.
struct InspectorSection<Content: View>: View {
    var title: String?
    var footnote: String?
    @ViewBuilder let content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            if let title {
                Text(title)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(Theme.secondary)
                    .padding(.leading, 10)
                    .accessibilityAddTraits(.isHeader)
            }
            VStack(spacing: 0) { content }
                .padding(.horizontal, 10)
                .background(RoundedRectangle(cornerRadius: 10, style: .continuous).fill(Theme.card))
            if let footnote {
                Text(footnote)
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.tertiary)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.horizontal, 10)
            }
        }
    }
}
