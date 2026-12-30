import Foundation
import MirrorKit

/// One call of an outside agent in words for the person. Says what it does, never to which control, with which text
/// or to which address.
struct OutsideStep: Equatable {
    let tool: AgentTool?
    /// The same words as for Skydive, where both can do it.
    private let action: AgentActionName?
    /// Host or scheme of a link, or the tools of a batch.
    private let detail: String?

    init(tool: String, args: JSON) {
        self.tool = AgentTool(rawValue: tool)
        action = self.tool.flatMap { Self.action($0, args) }
        switch self.tool {
        case .openURL: detail = Self.site(args["url"]?.string)
        case .batch: detail = Self.steps(args["steps"]?.array)
        default: detail = nil
        }
    }

    var onlyLooks: Bool { tool?.onlyLooks == true }

    /// "Tapping…"
    var runningTitle: String { action?.runningTitle ?? L("outside.now.\(name)") }

    /// "Tap"
    var finishedTitle: String {
        let title = action?.finishedTitle ?? L("outside.done.\(name)")
        return detail.map { L("outside.detail", title, $0) } ?? title
    }

    var symbol: String { action?.symbol ?? Self.symbol(tool) }

    /// A call for help has a line of its own in the log, see `Note`.
    private var name: String { tool == .askHuman ? "other" : tool?.rawValue ?? "other" }

    private static func action(_ tool: AgentTool, _ args: JSON) -> AgentActionName? {
        switch tool {
        case .tap, .tapText: return .tap
        case .longPress: return .longPress
        case .swipe: return .swipe
        case .typeText: return .type
        case .waitFor: return .wait
        case .scroll:
            let directions: [String: AgentActionName] = ["above": .scrollUp, "below": .scrollDown,
                                                         "left": .scrollLeft, "right": .scrollRight]
            return directions[args["show"]?.string ?? ""] ?? .scrollDown
        case .press:
            let keys: [String: AgentActionName] = ["home": .home, "back": .back, "app_switcher": .appSwitcher]
            return keys[args["key"]?.string ?? ""] ?? .key
        default: return nil
        }
    }

    /// The host, or the scheme for the link of an app. The rest of a link may be private.
    private static func site(_ link: String?) -> String? {
        guard let link, let colon = link.firstIndex(of: ":") else { return nil }
        let scheme = link[..<colon]
        let isScheme = scheme.first?.isLetter == true && scheme.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || "+-.".contains($0)) }
        guard isScheme else { return nil }
        let isWeb = ["http", "https"].contains(scheme.lowercased())
        let host = isWeb ? host(of: link[colon...].dropFirst()) : ""
        return host.isEmpty ? AgentWords.oneLine("\(scheme):", limit: 60) : host
    }

    /// Where a browser finds it, which is not where `URLComponents` does: for a browser a backslash is a slash, and after
    /// the scheme any number of them will do.
    private static func host(of rest: Substring) -> String {
        let place = rest.drop { "/\\".contains($0) }.prefix { !"/\\?#".contains($0) }
        let site = place[(place.lastIndex(of: "@").map(place.index(after:)) ?? place.startIndex)...]
        let name = site.hasPrefix("[") ? site.prefix { $0 != "]" } + "]" : site.prefix { $0 != ":" }
        let host = AgentWords.oneLine(name.removingPercentEncoding ?? String(name), limit: 1000).lowercased()
        // Who it belongs to is at the end.
        return host.count > 60 ? "…" + host.suffix(59) : host
    }

    /// The first ten, and behind them every other link: nobody is asked before one opens. A hundred at most, because an
    /// agent that nobody has allowed anything yet can send thousands.
    private static func steps(_ steps: [JSON]?) -> String? {
        let all = (steps ?? []).compactMap { step in
            // The helper refuses a batch in a batch, so what is in it does not happen.
            step["tool"]?.string.map { OutsideStep(tool: $0, args: $0 == AgentTool.batch.rawValue ? [:] : step["args"] ?? step) }
        }
        var titles = all.prefix(10).map(\.finishedTitle)
        for link in all.dropFirst(10) where link.tool == .openURL && titles.count < 100 {
            let title = link.finishedTitle
            if !titles.contains(title) { titles.append(title) }
        }
        if all.count > titles.count { titles.append("+\(all.count - titles.count)") }
        return titles.isEmpty ? nil : titles.joined(separator: ", ")
    }

    private static func symbol(_ tool: AgentTool?) -> String {
        switch tool {
        case .observe: return "eye"
        case .doubleTap: return "hand.tap.fill"
        case .draw: return "scribble"
        case .setOrientation: return "rotate.right"
        case .batch: return "list.number"
        case .openURL: return "link"
        case .listApps, .openApp, .stopApp, .virtualDesktop: return "square.grid.2x2"
        case .installApp: return "square.and.arrow.down"
        case .uninstallApp: return "trash"
        case .readLogs, .crashLogs: return "doc.text"
        case .recordScreen: return "record.circle"
        case .pushFile, .pullFile: return "folder"
        case .shell: return "terminal"
        case .askHuman: return "person.fill"
        default: return "circle.fill"
        }
    }
}

extension OutsideAgent.Client {
    /// Of itself, so it may also be missing.
    var shownName: String { name.isEmpty ? L("outside.unnamed") : name }
}

extension OutsideAgent.Note {
    func text(_ client: OutsideAgent.Client) -> String { L("outside.log.\(key)", client.shownName) }

    private var key: String {
        switch self {
        case .connected(.view): return "view"
        case .connected(.act): return "act"
        case .refused: return "refused"
        case .paused: return "paused"
        case .resumed: return "resumed"
        case .standby: return "standby"
        case .stopped: return "stopped"
        case .disconnected: return "disconnected"
        case .askedForHelp: return "help"
        case .helpDone: return "helpDone"
        case .helpRefused: return "helpRefused"
        }
    }

    var symbol: String {
        switch self {
        case .connected: return "link"
        case .refused, .helpRefused: return "hand.raised"
        case .paused: return "pause.fill"
        case .resumed: return "play.fill"
        case .standby: return "moon"
        case .stopped: return "stop.fill"
        case .disconnected: return "xmark"
        case .askedForHelp: return "person.fill"
        case .helpDone: return "checkmark"
        }
    }
}

extension AppModel {
    /// What the strip says below the name of the agent.
    var outsideStatus: String {
        switch outside.state {
        case .none, .checking, .asking: return ""
        case .active where !outside.mayLook: return L("outside.away")
        case .active:
            if case .asking = outside.ask?.phase { return L("outside.waits") }
            if let call = outside.running { return OutsideStep(tool: call.tool, args: call.args).runningTitle }
            if let ask = outside.ask { return ask.agreedTo != nil ? OutsideStep(tool: ask.tool.rawValue, args: [:]).runningTitle : L("outside.now.other") }
            return L(outside.level == .act ? "outside.act" : "outside.view")
        case .standby: return L("outside.standby")
        case .paused(asked: false): return L("outside.paused")
        case .paused(asked: true): return L("outside.asks")
        case .handedOver: return L("outside.waits")
        }
    }
}
