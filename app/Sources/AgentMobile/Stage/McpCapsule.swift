import SwiftUI

/// "MCP" beside "More". Where the row is too narrow for both, it is an item of the menu.
struct MoreAndMcp: View {
    /// About that of either capsule. The one that opens the panel is the last.
    private static let anchorWidth: CGFloat = 48

    @Environment(AppModel.self) private var model

    var body: some View {
        @Bindable var model = model
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 10) {
                MoreCapsule()
                McpCapsule()
            }
            MoreCapsule(holdsMcp: true)
        }
        // Not on a capsule: the status beside them changes its width at any time, and the capsule that has to go
        // would take the open panel with it.
        .background(alignment: .trailing) {
            Color.clear.frame(width: Self.anchorWidth)
                .popover(isPresented: $model.showsMcp, arrowEdge: .top) { McpPanel() }
        }
    }
}

/// The way in for Claude Code, Codex and others. The dot says that one of them is connected.
private struct McpCapsule: View {
    @Environment(AppModel.self) private var model
    @State private var hovers = false

    var body: some View {
        Button { model.showsMcp.toggle() } label: {
            Text("MCP")
                .font(.system(size: 12, weight: .medium))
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
        .help(model.connectedAgent ?? L("mcp.title"))
        .accessibilityLabel(L("mcp.title"))
        .agentDot()
    }
}

extension View {
    /// Says that an agent is connected, on the capsule through which the person gets to the panel.
    func agentDot(isHere: Bool = true) -> some View { modifier(AgentDot(isHere: isHere)) }
}

private struct AgentDot: ViewModifier {
    @Environment(AppModel.self) private var model
    let isHere: Bool

    func body(content: Content) -> some View {
        let agent = isHere ? model.connectedAgent : nil
        content
            // Over the capsule and not beside its text, so that nothing moves when an agent comes or goes.
            .overlay(alignment: .topTrailing) {
                if agent != nil {
                    Circle().fill(Theme.accent).frame(width: 7, height: 7).padding(.top, 5).padding(.trailing, 7)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
            }
            .accessibilityValue(agent ?? "")
    }
}

/// What an agent gets, and the text that connects it.
struct McpPanel: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 6) {
                title(L("mcp.title"))
                if let agent = model.connectedAgent { connected(agent) }
                detail(L("mcp.detail"))
            }
            RowSeparator()
            switch model.findMcpTool() {
            case .ready(let tool): clients(tool)
            case .mustMove: notice(L("mcp.move.title"), L("mcp.move.detail"))
            case .missing: notice(L("card.helper.missing.title"), L("mcp.missing.detail"))
            }
        }
        .padding(16)
        .frame(width: 340, alignment: .leading)
    }

    @ViewBuilder private func clients(_ tool: String) -> some View {
        ForEach(McpClient.allCases, id: \.self) { McpRow(client: $0, tool: tool) }
        Text(L("mcp.next"))
            .font(.system(size: 11)).foregroundStyle(Theme.tertiary)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func notice(_ what: String, _ todo: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            title(what)
            detail(todo)
        }
    }

    private func connected(_ agent: String) -> some View {
        HStack(spacing: 6) {
            Circle().fill(Theme.accent).frame(width: 7, height: 7).accessibilityHidden(true)
            Text(agent).font(.system(size: 12)).foregroundStyle(Theme.text)
                .lineLimit(1).truncationMode(.middle)
        }
    }

    private func title(_ text: String) -> some View {
        Text(text).font(.system(size: 13, weight: .semibold)).foregroundStyle(Theme.text)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func detail(_ text: String) -> some View {
        Text(text).font(.system(size: 12)).foregroundStyle(Theme.secondary)
            .fixedSize(horizontal: false, vertical: true)
    }
}

private struct McpRow: View {
    @Environment(AppModel.self) private var model
    let client: McpClient
    let tool: String

    var body: some View {
        let isCopied = model.copiedMcp == client
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(client.title).font(.system(size: 13)).foregroundStyle(Theme.text)
                Spacer(minLength: 8)
                CardButton(title: L(isCopied ? "mcp.copied" : "mcp.copy")) {
                    model.copyMcp(client, tool: tool)
                    AccessibilityNotification.Announcement(L("mcp.copied")).post()
                }
                .accessibilityLabel(L("info.copy", client.title))
            }
            text
        }
    }

    /// The whole command, because it is going to run in a terminal.
    @ViewBuilder private var text: some View {
        if client == .other {
            Text(L("mcp.other.detail")).font(.system(size: 11)).foregroundStyle(Theme.tertiary)
        } else {
            Text(client.setup(tool))
                .font(.system(size: 11, design: .monospaced))
                .foregroundStyle(Theme.secondary)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

extension McpClient {
    fileprivate var title: String {
        switch self {
        case .claudeCode: return "Claude Code"
        case .codex: return "Codex"
        case .other: return L("mcp.other")
        }
    }
}

extension AppModel {
    /// The dot in words.
    fileprivate var connectedAgent: String? { outsideAgentName.map { L("mcp.connected", $0) } }
}
