import AppKit
import MirrorKit

extension AppModel {
    static let guideKey = "VirtualScreenGuide.v1"

    var androidMajor: Int {
        Int((selectedDevice?.osVersion ?? "").prefix(while: { $0.isNumber })) ?? 0
    }

    var offersDesktop: Bool {
        isAndroid && selectedDevice?.trust == .trusted && androidMajor >= 8 && canMirror && virtualScreenAvailable
    }

    var virtualViewOnly: Bool { isVirtual ? turn & 0x040000 != 0 : androidMajor < 10 }
    var virtualFocusProtected: Bool { isVirtual && turn & 0x800000 == 0 && !virtualViewOnly }
    var borrowsFocus: Bool { isVirtual && turn & 0xf40000 == 0xd00000 }
    var canWriteVirtual: Bool {
        (virtualFocusProtected || borrowsFocus) && androidMajor >= 16 && !isDesktopHome && !switchingDisplay
            && isLive && control == .ready && bar.state == .closed && !isRecording
    }

    var desktopInputNote: String {
        if borrowsFocus { return L("desktop.borrow") }
        if virtualViewOnly { return L("desktop.viewOnly") }
        if androidMajor < 16 { return L("desktop.upgrade") }
        if isVirtual && !virtualFocusProtected { return L("desktop.shared") }
        return L("desktop.dual")
    }

    func writeVirtual() {
        guard canWriteVirtual, !desktopText.isEmpty, desktopText.utf16.count <= 256,
              !desktopText.unicodeScalars.contains(where: CharacterSet.controlCharacters.contains),
              gate == nil, connectQuestion == nil, !outside.isAdmitted else { return }
        writingVirtual = true
        changeDisplay("write:" + desktopText)
    }

    var isVirtual: Bool { isAndroid && turn & 0x400000 != 0 }
    var isDesktopHome: Bool { isVirtual && turn & 0x200000 != 0 }

    var verifiedVirtualApp: Bool { isVirtual && turn & 0x300000 != 0 }
    var hasDisplayConflict: Bool { isDesktopHome && turn & 0x080000 != 0 }

    var canIntroduceDesktop: Bool {
        offersDesktop && turn != 0 && !isVirtual && !switchingDisplay && control == .ready && isLive
            && gate == nil && connectQuestion == nil && !isRecording && !showsInspectorPopover
            && !showsLimits && !showsMcp && !showsAdbHelp && !outside.isAdmitted && bar.state == .closed
    }

    func sendDisplayCommand(_ command: HelperCommand) {
        if case .screenStart(let id) = command {
            guard isCapturing, id == selectedID else { return }
            if virtualRequested || isVirtual || switchingDisplay {
                guard virtualScreenAvailable, turn == 0 && virtualRequested else { return displayUnavailable() }
                return send(.screenVirtual(id: id))
            }
        }
        send(command)
    }

    func changeDisplay(_ action: String) {
        guard let id = selectedID, offersDesktop, !switchingDisplay, !isRecording,
              !outside.isAdmitted, gate == nil, connectQuestion == nil else { return }
        showsDesktopGuide = false
        if !wantsMirror {
            connect(id, virtual: action == "virtual")
            return
        }
        guard isLive, control == .ready, turn != 0 else { return }
        cancelInput()
        closeAgent()
        virtualRequested = action != "main"
        if action != "back" { awaitDisplay() }
        send(.screenTarget(id: id, turn: turn, action: action))
    }

    func awaitDisplay() {
        cancelDesktopRequest()
        switchingDisplay = true
        phoneMayHaveChanged()
        displayDeadline = Deadline(after: 12) { [weak self] in self?.displayUnavailable() }
    }

    func displayUnavailable() {
        disconnect()
        show(Toast(message: L("desktop.failed"), isError: true))
    }

    func resetDisplay() {
        cancelDesktopRequest()
        displayDeadline = nil
        asksToCloseDesktop = false
        asksToShowPhone = false
        desktopFilter = ""
        desktopText = ""
        writingVirtual = false
        showsDesktopGuide = false
        switchingDisplay = false
        virtualRequested = false
        virtualConsent = false
        turn = 0
    }
}
