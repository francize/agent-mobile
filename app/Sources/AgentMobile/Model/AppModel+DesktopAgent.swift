import AppKit
import MirrorKit

/// One request grants one action on the currently visible generation. Never a grant on the phone.
@MainActor
final class DesktopRequest {
    let client: OutsideAgent.Client
    let id: UInt64
    let turn: Int
    let action: String
    let alert = NSAlert()
    var timeout: Deadline?

    init(_ client: OutsideAgent.Client, id: UInt64, turn: Int, action: String) {
        self.client = client
        self.id = id
        self.turn = turn
        self.action = action
    }
}

extension AppModel {
    func allowsDesktopAction(_ action: String) -> Bool {
        guard offersDesktop, isVirtual, !switchingDisplay, isLive, control == .ready,
              !isShuttingDown, !isRecording, !outside.isAdmitted, bar.state == .closed,
              gate == nil, connectQuestion == nil, !fingerIsDown, !asksToCloseDesktop,
              !asksToShowPhone, !missingTooLong, missingDevice == nil else { return false }
        return isDesktopHome ? ["view", "next", "previous", "wallpaper"].contains(action) : action == "home"
    }

    func askForDesktop(_ args: JSON, from client: OutsideAgent.Client, request: UInt64) {
        guard let action = args["action"]?.string, allowsDesktopAction(action),
              desktopRequest == nil, let window, window.occlusionState.contains(.visible),
              window.attachedSheet == nil else {
            let error = ToolError(code: "PHONE_NOT_READY", message: "Check phone_status. The person must show the virtual desktop first. Only home works from a virtual app.")
            agentSocket?.answer(client.id, id: request, AgentAnswer(.failed(error)))
            return
        }
        let call = DesktopRequest(client, id: request, turn: turn, action: action)
        desktopRequest = call
        call.timeout = Deadline(after: 40) { [weak self] in self?.cancelDesktopRequest() }
        call.alert.messageText = L("desktop.mcp.request", client.shownName)
        call.alert.informativeText = switch action {
        case "home": L("desktop.mcp.home")
        case "view": L("desktop.mcp.view")
        case "previous": L("desktop.mcp.previous")
        case "next": L("desktop.mcp.next")
        default: L("desktop.mcp.wallpaper")
        }
        call.alert.addButton(withTitle: L("gate.cancel"))
        call.alert.addButton(withTitle: L("desktop.mcp.once"))
        call.alert.beginSheetModal(for: window) { [weak self, weak call] result in
            guard let self, let call, self.desktopRequest === call else { return }
            guard result == .alertSecondButtonReturn else { return self.cancelDesktopRequest() }
            Task { await self.approveDesktop(call) }
        }
    }

    private func isCurrent(_ call: DesktopRequest) -> Bool {
        desktopRequest === call && agentClients[call.client.id] == call.client && turn == call.turn
            && allowsDesktopAction(call.action) && window?.occlusionState.contains(.visible) == true
    }

    private func approveDesktop(_ call: DesktopRequest) async {
        guard desktopRequest === call else { return }
        guard isCurrent(call) else { return cancelDesktopRequest() }
        if call.action == "view" {
            guard let frame = pipeline.moment, AndroidCapture.matches(frame, turn: call.turn),
                  let jpeg = try? await FramePipeline.jpeg(of: frame.now, longSide: 1056, quality: 0.8) else {
                if desktopRequest === call { cancelDesktopRequest() }
                return
            }
            guard desktopRequest === call else { return }
            guard isCurrent(call) else { return cancelDesktopRequest() }
            desktopRequest = nil
            agentSocket?.answer(call.client.id, id: call.id,
                AgentAnswer(.done(["display": "virtual"], text: "Virtual desktop only."), image: jpeg))
        } else {
            desktopRequest = nil
            changeDisplay(call.action)
            agentSocket?.answer(call.client.id, id: call.id,
                AgentAnswer(.done(["requested": .string(call.action)], text: "Requested on the virtual display. Check phone_status before continuing.")))
        }
    }

    func cancelDesktopRequest() {
        guard let call = desktopRequest else { return }
        desktopRequest = nil
        if let parent = call.alert.window.sheetParent { parent.endSheet(call.alert.window) }
        let error = ToolError(code: "NOT_PERMITTED", message: "The request expired, was declined or the screen changed. No access granted.")
        agentSocket?.answer(call.client.id, id: call.id, AgentAnswer(.failed(error)))
    }
}
