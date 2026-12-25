import AppKit
import SwiftUI

struct ActivityTab: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        if model.activity.entries.isEmpty {
            VStack(spacing: 8) {
                Image(systemName: "list.bullet").font(.system(size: 22)).foregroundStyle(Theme.label(0.3))
                Text(L("activity.empty")).font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.secondary)
                Text(model.phoneText("activity.empty.detail", android: "activity.empty.detail.android")).font(.system(size: 12)).foregroundStyle(Theme.tertiary)
            }
            .multilineTextAlignment(.center)
            .padding(.horizontal, 24)
            .padding(.top, 48)
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        } else {
            VStack(spacing: 0) {
                log
                HStack {
                    CardButton(title: L("activity.copy"), action: copy)
                    Spacer()
                }
                .padding(10)
            }
        }
    }

    private var log: some View {
        ScrollView {
            InspectorSection {
                ForEach(model.activity.entries) { entry in
                    ActivityRow(entry: entry)
                        .overlay(alignment: .bottom) {
                            if entry.id != model.activity.entries.last?.id { RowSeparator() }
                        }
                }
            }
            .padding(10)
        }
        .defaultScrollAnchor(.bottom)
        .defaultScrollAnchor(.top, for: .alignment)
    }

    private func copy() {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(model.activity.plainText, forType: .string)
    }
}

private struct ActivityRow: View {
    let entry: ActivityLog.Entry

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: entry.kind.symbol)
                .font(.system(size: 11))
                .foregroundStyle(entry.kind.isProblem ? Theme.alert : isPrompt ? Theme.accent : Theme.secondary)
                .frame(width: 16)
            Text(entry.kind.text)
                .font(.system(size: 12, weight: isPrompt ? .semibold : .regular))
                .foregroundStyle(Theme.text)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            Text(entry.date, format: .dateTime.hour().minute().second())
                .font(.system(size: 10))
                .monospacedDigit()
                .foregroundStyle(Theme.tertiary)
        }
        .padding(.vertical, 8)
        .accessibilityElement(children: .combine)
    }

    private var isPrompt: Bool {
        if case .prompt = entry.kind { return true }
        return false
    }
}
