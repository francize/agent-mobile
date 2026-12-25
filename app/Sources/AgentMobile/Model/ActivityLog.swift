import Foundation
import MirrorKit

/// What the agent was told and did in this session of the app. Never written to disk.
struct ActivityLog: Equatable {
    enum Kind: Equatable {
        case prompt(String)
        case action(AgentActionName, AgentActionStatus)
        case safety
        case connected, paused, disconnected
        case failed(AgentError)
    }

    struct Entry: Equatable, Identifiable {
        let id: Int
        let date: Date
        var kind: Kind
    }

    static let limit = 100
    private(set) var entries: [Entry] = []
    private var nextID = 0

    mutating func add(_ kind: Kind, at date: Date = Date()) {
        entries.append(Entry(id: nextID, date: date, kind: kind))
        nextID += 1
        if entries.count > Self.limit { entries.removeFirst(entries.count - Self.limit) }
    }

    /// One row per action: the result replaces the started state.
    mutating func update(_ name: AgentActionName, _ status: AgentActionStatus, at date: Date = Date()) {
        let started = Kind.action(name, .started)
        guard status != .started, let index = entries.lastIndex(where: { $0.kind == started }) else {
            return add(.action(name, status), at: date)
        }
        entries[index].kind = .action(name, status)
    }

    /// Actions since the session started.
    var stepCount: Int {
        let start = entries.lastIndex { $0.kind == .connected } ?? 0
        return entries[start...].count { if case .action = $0.kind { true } else { false } }
    }

    var plainText: String {
        entries.map { "\($0.date.formatted(date: .omitted, time: .standard))  \($0.kind.text)" }.joined(separator: "\n")
    }
}

extension ActivityLog.Kind {
    var text: String {
        switch self {
        case .prompt(let text): return text
        case .action(let name, .skipped): return "\(name.finishedTitle) — \(L("activity.skipped"))"
        case .action(let name, .failed): return "\(name.finishedTitle) — \(L("activity.failed"))"
        case .action(let name, _): return name.finishedTitle
        case .safety: return L("activity.safety")
        case .connected: return L("activity.connected")
        case .paused: return L("activity.paused")
        case .disconnected: return L("activity.disconnected")
        case .failed(let error): return error.title
        }
    }

    var symbol: String {
        switch self {
        case .prompt: return "text.bubble"
        case .action(let name, _): return name.symbol
        case .safety: return "checkmark.shield.fill"
        case .connected: return "sparkles"
        case .paused: return "pause.fill"
        case .disconnected: return "xmark"
        case .failed: return "exclamationmark.circle.fill"
        }
    }

    var isProblem: Bool {
        switch self {
        case .failed, .action(_, .failed): return true
        default: return false
        }
    }
}

// MARK: Names shared by the bar and the log

extension AgentActionName {
    /// "Tapping…"
    var runningTitle: String { L("action.\(rawValue)") }
    /// "Tap"
    var finishedTitle: String { L("done.\(rawValue)") }

    var symbol: String {
        switch self {
        case .tap, .longPress: return "hand.tap.fill"
        case .drag: return "hand.draw.fill"
        case .scrollUp, .scrollDown: return "arrow.up.and.down"
        case .scrollLeft, .scrollRight: return "arrow.left.and.right"
        case .swipe: return "hand.point.up.left.fill"
        case .type, .key, .return, .delete: return "keyboard"
        case .home: return "house.fill"
        case .appSwitcher: return "square.stack.3d.up"
        case .back: return "chevron.backward"
        case .wait: return "clock"
        case .stop: return "stop.fill"
        case .unsupported: return "forward.end.fill"
        }
    }
}

extension AgentError {
    /// At most about 25 Latin letters, so it fits the bar.
    var title: String { L("error.\(code.rawValue)") }
}
