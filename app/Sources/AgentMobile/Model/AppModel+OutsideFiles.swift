import AVFoundation
import AppKit
import MirrorKit

/// The last recording that an agent started, for its `record_screen` with `on` false.
struct AgentRecording {
    /// Its connection.
    var owner: Int
    /// Nil: nothing could be saved.
    var made: Recording?
}

/// What an agent may do only as far as the person has set it in the menu, and recording, which happens in this app.
///
/// Neither setting is ever stored. An agent usually has a terminal on this Mac and could write the preferences of this
/// app, but only a person gets to its menu. So both are off again after a restart, and no message on the socket reaches them.
extension AppModel {
    // MARK: Settings

    func chooseSharedFolder() {
        Task {
            guard let folder = await pickFolder().flatMap(SharedFolder.init) else { return }
            setSharedFolder(folder)
        }
    }

    func setSharedFolder(_ folder: SharedFolder?) {
        guard folder != sharedFolder else { return }
        sharedFolder = folder
        cutShort([.pushFile, .pullFile])
    }

    func allowShell(_ isAllowed: Bool) {
        agentMayUseShell = isAllowed
        if !isAllowed { cutShort([.shell]) }
    }

    /// The person took back what the running call needs.
    private func cutShort(_ tools: [AgentTool]) {
        guard let call = outside.running, uses(tools, call.tool, call.args) else { return }
        cancelAtHelper(call.id)
    }

    private func uses(_ tools: [AgentTool], _ tool: String, _ args: JSON) -> Bool {
        if tools.contains(where: { $0.rawValue == tool }) { return true }
        guard tool == AgentTool.batch.rawValue else { return false }
        return (args["steps"]?.array ?? []).contains { uses(tools, $0["tool"]?.string ?? "", [:]) }
    }

    // MARK: Before the helper gets a call

    /// The arguments as they go to the helper, or why they do not. For `batch` that counts for every step.
    func allowed(_ tool: String, _ args: JSON) throws -> JSON {
        var args = args
        switch AgentTool(rawValue: tool) {
        case .batch: args["steps"] = try args["steps"]?.array.map { .array(try steps($0)) } ?? args["steps"]
        case .shell, .pushFile, .pullFile:
            if !isAndroid { throw ToolError(code: "UNSUPPORTED", message: "\(tool) works only with Android phones, and this is an iPhone.") }
            if tool == AgentTool.shell.rawValue { return try allowedShell(args) }
            let folder = try folderForFiles()
            if tool == AgentTool.pushFile.rawValue {
                args["from"] = .string(try folder.source(args["from"]?.string ?? ""))
            } else {
                args["to"] = .string(try folder.target(args["to"]?.string ?? ""))
            }
        // Any program of this person gets to the socket, and the helper has calls that are for this app alone.
        case nil: throw ToolError(code: "UNSUPPORTED", message: "This version of AgentMobile cannot do “\(tool)”.")
        default: break
        }
        return args
    }

    private func allowedShell(_ args: JSON) throws -> JSON {
        if agentMayUseShell { return args }
        throw ToolError(code: "NOT_PERMITTED", message: "The person has not allowed shell commands, and nothing was run. Only they can: "
            + "in the menu bar of AgentMobile, Android > \(L("menu.agents")) > \(L("menu.agents.shell")). It is off again after a restart.")
    }

    private func folderForFiles() throws -> SharedFolder {
        if let sharedFolder { return sharedFolder }
        throw ToolError(code: "NOT_PERMITTED", message: "The person has not chosen a folder for files, and nothing was copied. Only they can: "
            + "in the menu bar of AgentMobile, Android > \(L("menu.agents")) > \(L("menu.agents.folder")). It has to be chosen again after a restart.")
    }

    /// Only the two fields that were looked at go on. The helper would do a step without asking anybody.
    private func steps(_ steps: [JSON]) throws -> [JSON] {
        try steps.enumerated().map { index, step in
            let tool = step["tool"]?.string ?? ""
            do {
                guard let known = AgentTool(rawValue: tool), !known.needsAgreement, ![.recordScreen, .askHuman].contains(known) else {
                    throw ToolError(code: "INVALID_ARGUMENT", message: "“\(tool)” cannot be a step of batch. Call it by itself.")
                }
                return ["tool": .string(tool), "args": try allowed(tool, step["args"] ?? [:])]
            } catch let error as ToolError {
                throw ToolError(code: error.code, message: "Step \(index + 1): \(error.message) No step was done.")
            }
        }
    }

    /// The helper says only that a call was cancelled. While the agent still waits for it, that was `cutShort`.
    func whyCancelled(_ result: ToolResult) -> ToolResult {
        guard case .failed(let error) = result, error.code == "CANCELLED" else { return result }
        return .failed(ToolError(code: "NOT_PERMITTED", message: "The person took back the permission while this ran. Part of it may "
            + "have happened. Do not try again, and tell them which step you had reached."))
    }

    // MARK: Recording

    func record(_ call: OutsideAgent.Call, _ grant: UInt64) {
        let agent = call.client.id
        guard call.args["on"]?.bool == false else {
            Task {
                // The file of the one before may still be open.
                await recordingEnd?.value
                // The person may have taken over in this moment.
                guard outside.running?.id == call.id else { return }
                tellOutside(.finished(call.id, grant: grant, AgentAnswer(startRecording(for: agent))))
            }
            return
        }
        Task {
            let answer = await stopRecording(of: agent)
            // A person who took over in this moment keeps the agent from hearing of the file. It can ask again.
            if outside.running?.id == call.id, case .done = answer { agentRecording = nil }
            tellOutside(.finished(call.id, grant: grant, AgentAnswer(answer)))
        }
    }

    /// Where its recording is, for the agent that asks after the phone went away. The app needs no phone to say it, and
    /// the file has nothing that the agent was not allowed to see. Nil: it has none.
    func recordingWithoutPhone(of agent: Int) async -> AgentAnswer? {
        await recordingEnd?.value
        guard agentRecording?.owner == agent else { return nil }
        return AgentAnswer(await stopRecording(of: agent))
    }

    private func startRecording(for agent: Int) -> ToolResult {
        if isRecording, recordingOwner != agent {
            return .failed(ToolError(code: "DEVICE_BUSY", message: "The person is recording the screen already. There can be only one recording, "
                + "and theirs is not yours to stop."))
        }
        let before = isRecording ? "" : wordsAboutTheOneBefore(of: agent)
        if !isRecording { beginRecording(for: agent) }
        guard isRecording else {
            return .failed(ToolError(code: "PHONE_NOT_READY", message: "The recording could not be started. The disk of this Mac may be full. Tell the person."))
        }
        return .done(["recording": true], text: "Recording.\(before) Call record_screen with on false to get the file. It also ends, and is kept, "
            + "when the person takes over, when you ask the person for help, when the phone is gone, and after 3 minutes without a call.")
    }

    /// It ended without a call, and the agent did not ask for it since.
    private func wordsAboutTheOneBefore(of agent: Int) -> String {
        guard let ended = agentRecording, ended.owner == agent else { return "" }
        guard let made = ended.made else { return " The one before could not be saved." }
        return " The one before ended early and is at \(made.file.path)."
    }

    private func stopRecording(of agent: Int) async -> ToolResult {
        let isTheirs = isRecording && recordingOwner != agent
        let endsNow = isRecording && !isTheirs
        // Also waits for one that is being closed at the moment.
        if isTheirs { await recordingEnd?.value } else { await finishRecording() }
        guard let ended = agentRecording, ended.owner == agent else {
            return isTheirs
                ? .failed(ToolError(code: "NOT_PERMITTED", message: "The person started this recording, so only they stop it."))
                : .failed(ToolError(code: "INVALID_ARGUMENT", message: "Nothing is being recorded. Call record_screen with on true to start."))
        }
        guard let made = ended.made else {
            return .failed(ToolError(code: "UNKNOWN_OUTCOME", message: "The recording could not be saved. The disk of this Mac may be full. Tell the person."))
        }
        return await describe(made, endedEarly: !endsNow)
    }

    private func describe(_ made: Recording, endedEarly: Bool) async -> ToolResult {
        let seconds = try? await AVURLAsset(url: made.file).load(.duration).seconds
        let bytes = try? made.file.resourceValues(forKeys: [.fileSizeKey]).fileSize
        guard let seconds, let bytes else {
            return .failed(ToolError(code: "NOT_FOUND", message: "The recording is not where it was saved any more: \(made.file.path)"))
        }
        let length = (seconds * 10).rounded() / 10
        var text = "Saved \(length) s, \(bytes.formatted(.byteCount(style: .file).locale(Locale(identifier: "en_US")))): \(made.file.path)"
        if made.isPartial { text += "\nThe end is missing, because it could not be written. The disk of this Mac may be full." }
        else if endedEarly { text += "\nIt had ended before this call: the person took over or stopped it, you asked the person for help, the phone was gone, or 3 minutes passed without a call." }
        return .done(["recording": false, "path": .string(made.file.path), "seconds": .number(length), "bytes": .number(Double(bytes))], text: text)
    }

    /// The file is on this Mac, where the agent can open it. So it shows nothing from a time when the agent may not look.
    func endAgentRecording() {
        guard recordingOwner != nil, !outside.mayLook else { return }
        Task { await finishRecording() }
    }
}

enum FolderPanel {
    @MainActor static func ask() async -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.canCreateDirectories = true
        panel.message = L("menu.agents.folder.detail")
        panel.prompt = L("menu.agents.folder.choose")
        return await panel.begin() == .OK ? panel.url : nil
    }
}
