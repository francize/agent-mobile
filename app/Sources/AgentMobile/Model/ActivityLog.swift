import Foundation
import MirrorKit

/// What the agents were told and did in this session of the app. Never written to disk.
struct ActivityLog: Equatable {
    /// How far a call of an outside agent got.
    enum StepState: Equatable { case running, done, failed, interrupted, refused }

    enum Kind: Equatable {
        case prompt(String)
        case action(AgentActionName, AgentActionStatus)
        case safety
        case connected, paused, disconnected
        case failed(AgentError)
        case outside(OutsideAgent.Note, OutsideAgent.Client)
        case step(OutsideStep, StepState)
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

    /// Returns the ID of the row, for `end`. An agent that looks again and again fills one row, not the whole log.
    @discardableResult
    mutating func begin(_ step: OutsideStep, at date: Date = Date()) -> Int {
        if step.onlyLooks, entries.last?.kind == .step(step, .done) { entries.removeLast() }
        add(.step(step, .running), at: date)
        return nextID - 1
    }

    mutating func end(_ row: Int, _ state: StepState) {
        guard let index = entries.lastIndex(where: { $0.id == row }),
              case .step(let step, .running) = entries[index].kind else { return }
        entries[index].kind = .step(step, state)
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
        case .outside(let note, let client): return note.text(client)
        case .step(let step, .failed): return "\(step.finishedTitle) — \(L("activity.failed"))"
        case .step(let step, .interrupted): return "\(step.finishedTitle) — \(L("activity.interrupted"))"
        case .step(let step, .refused): return "\(step.finishedTitle) — \(L("activity.refused"))"
        case .step(let step, _): return step.finishedTitle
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
        case .outside(let note, _): return note.symbol
        case .step(let step, _): return step.symbol
        }
    }

    var isProblem: Bool {
        switch self {
        case .failed, .action(_, .failed), .step(_, .failed): return true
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
