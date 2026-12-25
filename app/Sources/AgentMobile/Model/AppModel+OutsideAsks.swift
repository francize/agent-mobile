import Foundation
import MirrorKit

/// What the helper does for the ask that is open. First it reads, later it installs or removes.
struct AskWork {
    var ask: String
    /// Nil while the helper has nothing to do.
    var call: UInt64?
    /// What gets installed. Its name is on the card.
    var copy: PrivateCopy?
    /// In the activity log.
    var row: Int
}

/// `install_app` and `uninstall_app`. When, and what the agent hears, is decided by `OutsideAgent.Ask`.
extension AppModel {
    func inspect(_ ask: OutsideAgent.Ask, _ grant: UInt64) {
        askWork = AskWork(ask: ask.id, row: activity.begin(OutsideStep(tool: ask.tool.rawValue, args: [:])))
        guard ask.tool == .installApp else {
            return askHelper(about: ask, grant)
        }
        let (copies, path) = (copies, ask.args["path"]?.string ?? "")
        Task {
            // Another volume or a question of macOS about the folder takes its time.
            switch await Task.detached(operation: { copies.make(of: path) }).value {
            case .success(let copy) where askWork?.ask != ask.id: discard(copy)
            case .success(let copy):
                askWork?.copy = copy
                askHelper(about: ask, outside.grant ?? grant)
            case .failure(let error): tellOutside(.inspected(ask.id, .failure(error)))
            }
        }
    }

    private func askHelper(about ask: OutsideAgent.Ask, _ grant: UInt64) {
        let copy = askWork?.copy.map { JSON.string($0.file.path) }
        tellHelper("inspect_app", copy.map { ["path": $0] } ?? ["name": ask.args["name"] ?? ""], for: ask, grant)
    }

    private func discard(_ copy: PrivateCopy) {
        Task.detached(priority: .utility) { [copies] in copies.remove(copy) }
    }

    /// The person has agreed to what was in our copy.
    func recheck(_ ask: OutsideAgent.Ask) {
        guard let copy = askWork?.copy else { return tellOutside(.rechecked(ask.id, nil)) }
        Task {
            // Reading a large app again takes a second or two.
            let isUntouched = await Task.detached(priority: .userInitiated) { copy.isUntouched }.value
            tellOutside(.rechecked(ask.id, isUntouched ? nil : Self.changedCopy))
        }
    }

    private static let changedCopy = ToolError(
        code: "NOT_PERMITTED",
        message: "Another program changed the copy that the person was asked about, so nothing was installed. Tell them. "
            + "Call install_app without a handoff_id to ask them about the file as it is now.")

    func carryOut(_ ask: OutsideAgent.Ask, _ grant: UInt64) {
        guard case .underWay(let app) = ask.phase else { return }
        let copy = askWork?.copy.map { JSON.string($0.file.path) }
        tellHelper(ask.tool.rawValue, copy.map { ["path": $0] } ?? ["id": .string(app.id)], for: ask, grant)
    }

    private func tellHelper(_ tool: String, _ args: JSON, for ask: OutsideAgent.Ask, _ grant: UInt64) {
        let id = nextOutsideID()
        askWork?.call = id
        send(.outsideCall(id: id, grant: grant, tool: tool, args: args))
    }

    /// False: the result belongs to somebody else.
    func askResult(_ id: UInt64, _ grant: UInt64, _ result: ToolResult) -> Bool {
        guard let work = askWork, work.call == id else { return false }
        askWork?.call = nil
        if let ask = outside.ask, ask.phase == .checking, let now = outside.grant, now != grant, result.error?.code == "HUMAN_TAKEOVER" {
            // Nobody did: another call was cancelled or took too long. That brings a new grant, which ended this one too.
            askHelper(about: ask, now)
        } else if outside.ask?.isUnderWay == true {
            tellOutside(.carriedOut(work.ask, AgentAnswer(result)))
        } else {
            tellOutside(.inspected(work.ask, AppOnPhone.read(result)))
        }
        return true
    }

    func askEnded(_ ask: OutsideAgent.Ask, _ end: OutsideAgent.Ask.End) {
        guard let work = askWork, work.ask == ask.id else { return }
        askWork = nil
        activity.end(work.row, end.shown)
        // Only here does it still run. What ended by itself has no number any more.
        if let call = work.call { cancelAtHelper(call) }
        if let copy = work.copy { discard(copy) }
    }

    /// No grant is needed for that.
    func cancelAtHelper(_ call: UInt64) {
        send(.outsideCall(id: nextOutsideID(), grant: 0, tool: "cancel", args: ["id": .number(Double(call))]))
    }
}

extension AppOnPhone {
    /// Of the file or the phone, so a person gets to see it only without line breaks and marks that hide something.
    fileprivate static func read(_ result: ToolResult) -> Result<AppOnPhone, ToolError> {
        switch result {
        case .failed(let error): return .failure(error)
        case .done(let app, _):
            guard let id = app["id"]?.string, !id.isEmpty else {
                return .failure(ToolError(code: "UNSUPPORTED", message: "This version of AgentMobile cannot tell which app that is."))
            }
            let name = AgentWords.oneLine(app["name"]?.string, limit: 40)
            return .success(AppOnPhone(name: name.isEmpty ? id : name, id: id, version: app["version"]?.string,
                                       replaces: app["replaces"]?.bool == true))
        }
    }
}

extension OutsideAgent.Ask.End {
    fileprivate var shown: ActivityLog.StepState {
        switch self {
        case .done: return .done
        case .failed: return .failed
        case .refused: return .refused
        case .interrupted: return .interrupted
        }
    }
}
