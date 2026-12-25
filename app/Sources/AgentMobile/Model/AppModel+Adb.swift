import AppKit
import MirrorKit

/// The helper finds Android phones through the adb server. Most people have no Android phone and never need one, so
/// it is offered only while such a phone is plugged in and cannot be listed, and it starts with one click.
extension AppModel {
    enum AdbState: Equatable {
        case stopped, starting, notInstalled, failed
    }

    /// The helper looks every 4 s, and the server first has to find the phone.
    static let adbListSeconds = 12.0
    static let adbDownload = URL(string: "https://developer.android.com/tools/releases/platform-tools")!
    static let adbHomebrew = "brew install --cask android-platform-tools"

    private var hasUnlistedAndroid: Bool { !usbAndroids.subtracting(devices.map(\.id)).isEmpty }

    func watchUSB() {
        guard !options.demo else { return }
        androidUSB = AndroidUSB { [weak self] in self?.androidsOnUSB($0) }
    }

    /// Whoever lets a phone mirror by itself has already allowed it to debug, so nothing pops up on it.
    func androidsOnUSB(_ serials: Set<String>) {
        let arrived = serials.subtracting(usbAndroids)
        usbAndroids = serials
        lookForAdb(startsIt: arrived.contains { autoMirror[$0] == true })
    }

    func lookForAdb(startsIt: Bool = false) {
        guard hasUnlistedAndroid else { return adbIsSettled() }
        guard adb == nil else { return }
        Task {
            let isRunning = await adbIsRunning()
            guard !isRunning, adb == nil, hasUnlistedAndroid else { return }
            adb = .stopped
            if startsIt { startAdb(wasClicked: false) }
        }
    }

    /// The phone is listed, or gone.
    private func adbIsSettled() {
        guard adb != nil else { return }
        adb = nil
        adbWait = nil
        // Nobody has to wait for an iPhone after asking for the Android phone.
        androidGrace?.fire()
    }

    /// The button of the row and of the card.
    func adbClicked() {
        if adb == .notInstalled { showsAdbHelp = true } else { startAdb(wasClicked: true) }
    }

    private func startAdb(wasClicked: Bool) {
        guard adb != nil, adb != .starting else { return }
        guard let executable = findAdb() else {
            adb = .notInstalled
            showsAdbHelp = wasClicked
            return
        }
        adb = .starting
        Task {
            // Another version of adb would replace a server that runs by now, and break the tools that use it.
            var isRunning = await adbIsRunning()
            if !isRunning { isRunning = await startAdbServer(executable) }
            guard adb == .starting else { return }
            guard isRunning else { return adb = .failed }
            adbWait = Deadline(after: Self.adbListSeconds) { [weak self] in self?.adb = .failed }
        }
    }

    /// The user may come back from installing it.
    func lookForInstalledAdb() {
        if adb == .notInstalled, findAdb() != nil { adb = .stopped }
    }

    func openAdbDownload() { NSWorkspace.shared.open(Self.adbDownload) }

    func copyAdbCommand() {
        clipboard.clearContents()
        clipboard.setString(Self.adbHomebrew, forType: .string)
    }
}
