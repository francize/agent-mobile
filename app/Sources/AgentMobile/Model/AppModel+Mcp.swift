import Foundation
import MirrorKit

/// Who can be given the phone, with the text that makes `agent-mobile mcp` known to it.
enum McpClient: CaseIterable {
    case claudeCode, codex, other

    /// `tool` is the absolute path of `agent-mobile`.
    func setup(_ tool: String) -> String {
        switch self {
        // Without the scope it would be there only in the folder where the command ran.
        case .claudeCode: return "claude mcp add --scope user agent-mobile -- \(Self.quoted(tool)) mcp"
        case .codex: return "codex mcp add agent-mobile -- \(Self.quoted(tool)) mcp"
        case .other: return Self.json(tool)
        }
    }

    /// One word for the shell, whatever is in it.
    private static func quoted(_ path: String) -> String {
        let plain = path.unicodeScalars.allSatisfy { $0.isASCII && ($0.properties.isAlphabetic || "0123456789/._-+".unicodeScalars.contains($0)) }
        return plain ? path : "'" + path.replacingOccurrences(of: "'", with: #"'\''"#) + "'"
    }

    private static func json(_ tool: String) -> String {
        let servers: JSON = ["mcpServers": ["agent-mobile": ["command": .string(tool), "args": ["mcp"]]]]
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
        // Strings alone always encode.
        return String(decoding: try! encoder.encode(servers), as: UTF8.self)
    }
}

/// The `agent-mobile` that came with this app. The client keeps its path, so it has to be there for good.
enum McpTool: Equatable {
    case ready(String)
    /// The app runs from a disk image, or macOS runs a downloaded one that was never moved from a random folder.
    case mustMove
    case missing

    static func find(app: URL = Bundle.main.bundleURL, tool: URL? = HelperLocator.agentTool()) -> McpTool {
        if isPassing(app) { return .mustMove }
        return tool.map { .ready($0.path) } ?? .missing
    }

    private static func isPassing(_ app: URL) -> Bool {
        if app.path.contains("/AppTranslocation/") { return true }
        let volume = try? app.resourceValues(forKeys: [.volumeIsReadOnlyKey, .volumeIsEjectableKey])
        return volume?.volumeIsReadOnly == true || volume?.volumeIsEjectable == true
    }
}

extension AppModel {
    static let copiedSeconds = 2.0

    func copyMcp(_ client: McpClient, tool: String) {
        clipboard.clearContents()
        clipboard.setString(client.setup(tool), forType: .string)
        copiedMcp = client
        copiedMcpTimer = Deadline(after: Self.copiedSeconds) { [weak self] in self?.copiedMcp = nil }
    }
}
