import Foundation
import MirrorKit

/// `list_phones` and `phone_status`: what any agent may know, whoever has the phone. No device ID, nothing from the screen.
extension AppModel {
    /// Nil: another tool, which needs the phone.
    func answerAboutPhones(_ tool: String, to client: OutsideAgent.Client) -> AgentAnswer? {
        switch tool {
        case "list_phones": return listPhones()
        case "phone_status": return phoneStatus(client)
        default: return nil
        }
    }

    private func listPhones() -> AgentAnswer {
        let phones = listedDevices
        let text = phones.isEmpty ? "No phone is connected to this Mac." : phones.map(line).joined(separator: "\n")
        return AgentAnswer(.done(.array(phones.map(fields)), text: text))
    }

    private func phoneStatus(_ client: OutsideAgent.Client) -> AgentAnswer {
        let access = outside.access(of: client)
        guard hasVideo, let device = selectedDevice else {
            let problem = outsideProblem ?? ""
            return AgentAnswer(.done(["ready": false, "problem": .string(problem), "access": .string(access.rawValue)],
                                     text: access == .act ? problem : "\(problem)\n\(access.sentence(outside.buttons))"))
        }
        var status = fields(device)
        status["access"] = .string(access.rawValue)
        if isAndroid {
            status["display"] = .string(switchingDisplay ? "switching" : isVirtual ? "virtual" : "main")
            status["virtual_desktop"] = .bool(isVirtual && !switchingDisplay && isLive && control == .ready)
        }
        let display = isVirtual && !switchingDisplay
            ? "Android virtual display. Observe and act on the visible display. Use open_app with an exact name or package, press home/back, type_text for a short draft in an empty field on supported Android 16+. No clipboard or submit.\n"
            : isAndroid && !switchingDisplay ? "Android main display.\n" : ""
        return AgentAnswer(.done(status, text: "\(display)\(line(device))\n\(access.sentence(outside.buttons))"))
    }

    private func isShown(_ device: Device) -> Bool { hasVideo && device.id == selectedID }

    private func problem(of device: Device) -> String? {
        guard isShown(device) else {
            return "It is not mirrored. The person can click \(L("menu.connect")) next to it in AgentMobile."
        }
        return outsideProblem ?? runnerProblem.map { "\($0.message) That was so at the last call. The next one tries again." }
    }

    private func fields(_ device: Device) -> JSON {
        var fields: JSON = ["name": .string(device.name), "model": .string(device.model),
                            "platform": .string(device.platform.rawValue), "os_version": .string(device.osVersion),
                            "mirrored": .bool(isShown(device)), "ready": .bool(problem(of: device) == nil)]
        fields["problem"] = problem(of: device).map(JSON.string)
        return fields
    }

    private func line(_ device: Device) -> String {
        let kind = [device.model, "\(device.systemName) \(device.osVersion)"].filter { !$0.isEmpty }.joined(separator: ", ")
        let state = problem(of: device).map { isShown(device) ? "mirrored, not ready. \($0)" : "not mirrored" }
        return "\(device.name) (\(kind)): \(state ?? "mirrored, ready")"
    }

    // MARK: Whether the phone can be used

    /// Nil when it can. Otherwise a sentence for the agent.
    var outsideProblem: String? {
        if switchingDisplay { return "Changing displays. Wait for the next picture." }
        if isVirtual && window?.occlusionState.contains(.visible) == false {
            return "Show the virtual display window first."
        }
        if case .failed = helperStatus {
            return "A part of AgentMobile stopped. The person has to click \(L("card.restart")) in AgentMobile, or reinstall it."
        }
        guard hasVideo else {
            return wantsMirror ? "The picture of the phone is not there yet. If it does not come within a minute, the person has to look at AgentMobile."
                : "No phone is mirrored. Ask the person to connect a phone by USB and to click \(L("menu.connect")) in AgentMobile."
        }
        guard isLive else { return "The connection to the phone broke and is coming back. Try again in a few seconds." }
        switch control {
        case .ready: return nil
        case .connecting, .closed: return "Touch is still connecting. Try again in a few seconds."
        case .unavailable: return "The phone only shows its picture, it cannot be controlled. AgentMobile tells the person what is missing."
        }
    }

    /// Picture and touch change in many places, so this follows their properties.
    func phoneMayHaveChanged() {
        let blocked = switchingDisplay || (isVirtual && window?.occlusionState.contains(.visible) == false)
        let (id, problem) = (hasVideo && !blocked ? selectedID.map { isVirtual ? $0 + "#virtual" : $0 } : nil, outsideProblem)
        guard id != outside.phoneID || problem != outside.problem else { return }
        // A person may use it by hand until it is back. The helper forgets with its connection too.
        if problem != nil { words.forget() }
        if id != outside.phoneID { runnerProblem = nil }
        tellOutside(.phone(id: id, problem: problem, isAndroid: isAndroid))
    }
}
