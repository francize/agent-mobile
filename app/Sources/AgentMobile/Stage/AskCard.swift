import MirrorKit
import SwiftUI

/// An agent wants to install or remove an app. Says which one exactly, because the answer counts for that one only.
struct AskCard: View {
    @Environment(AppModel.self) private var model
    let client: OutsideAgent.Client
    let ask: OutsideAgent.Ask
    let app: AppOnPhone

    var body: some View {
        OutsideCard(symbol: ask.isInstall ? "square.and.arrow.down" : "trash", title: ask.title(app), label: L("outside.a11y.card")) {
            VStack(alignment: .leading, spacing: 2) {
                if let file = model.askWork?.copy?.file.lastPathComponent {
                    let name = AgentWords.oneLine(file, limit: .max)
                    Text(name).lineLimit(1).truncationMode(.middle)
                        .help(name)
                        .accessibilityLabel(L("outside.ask.file", name))
                }
                Nameplate(app: app)
            }
            .foregroundStyle(Theme.text)
            Text(consequence)
            Text(L("outside.ask.who", client.shownName))
        } buttons: {
            PillButton(title: L("outside.card.refuse"), color: Theme.barButton) { model.tellOutside(.refuse) }
                .help("Esc")
            Spacer(minLength: 8)
            AgreeButton(title: L(ask.isInstall ? "outside.install.yes" : "outside.uninstall.yes"), color: Theme.accent) {
                model.tellOutside(.agree)
            }
            // It would not reach the phone.
            .disabled(model.outside.problem != nil)
            .opacity(model.outside.problem == nil ? 1 : 0.4)
        }
    }

    private var consequence: String {
        guard ask.isInstall else { return L("outside.uninstall.detail") }
        return L(app.replaces ? "outside.install.replaces" : "outside.install.new")
    }
}

/// While it goes on. Lets every click through, because the phone may ask in the picture below.
struct AskPill: View {
    let ask: OutsideAgent.Ask
    let app: AppOnPhone

    var body: some View {
        StagePill(title: L(ask.isInstall ? "outside.install.now" : "outside.uninstall.now", app.name),
                  detail: ask.isInstall ? L("outside.install.phone") : nil)
    }
}

extension OutsideAgent.Ask {
    fileprivate var isInstall: Bool { tool == .installApp }

    func title(_ app: AppOnPhone) -> String { L(isInstall ? "outside.install.title" : "outside.uninstall.title", app.name) }
}

/// "com.example.basil · 1.2". The name of an app is easy to copy, its ID is not. So however long both are, the beginning
/// and the end of the ID can be read.
private struct Nameplate: View {
    let app: AppOnPhone

    var body: some View {
        let id = AgentWords.oneLine(app.id, limit: .max), version = AgentWords.oneLine(app.version, limit: .max)
        let whole = version.isEmpty ? id : "\(id) · \(version)"
        HStack(alignment: .lastTextBaseline, spacing: 0) {
            Text(id).lineLimit(2).truncationMode(.middle)
            if !version.isEmpty {
                Text(" · " + AgentWords.oneLine(version, limit: 20)).lineLimit(1).layoutPriority(1)
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(whole)
        .help(whole)
    }
}
