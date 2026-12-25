import AppKit
import SwiftUI

@main
struct AgentMobileApp: App {
    @NSApplicationDelegateAdaptor private var delegate: AppDelegate

    var body: some Scene {
        Window("AgentMobile", id: "main") {
            RootView()
                .environment(delegate.model)
                // SwiftUI adds the title bar height, which the content also covers.
                .frame(minWidth: Metrics.windowMin.width, minHeight: Metrics.windowMin.height - WindowSetup.titleBarHeight)
                .background(WindowSetup(model: delegate.model))
        }
        .windowStyle(.hiddenTitleBar)
        .windowResizability(.contentMinSize)
        .defaultSize(Metrics.window)
        .commands { AppCommands(model: delegate.model) }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    let model: AppModel
    private var keyMonitor: KeyMonitor?

    override init() {
        // Otherwise AppKit takes "en" or a path for a document to open, and SwiftUI opens no window.
        UserDefaults.standard.register(defaults: ["NSTreatUnknownArgumentsAsOpen": false])
        let options = LaunchOptions(arguments: CommandLine.arguments)
        Strings.language = options.language
        model = AppModel(options: options)
        super.init()
    }

    func applicationWillFinishLaunching(_ notification: Notification) {
        // A snapshot run stays out of the Dock and does not take the focus.
        NSApp.setActivationPolicy(model.options.snapshot == nil ? .regular : .accessory)
        NSApp.appearance = NSAppearance(named: .darkAqua)
        // Every mouse sample reaches the phone, not one per frame.
        NSEvent.isMouseCoalescingEnabled = false
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        keyMonitor = KeyMonitor(model: model)
        model.startHelper()
        model.watchUSB()
        if model.options.snapshot == nil { NSApp.activate() }
    }

    func applicationDidBecomeActive(_ notification: Notification) { model.appBecameActive() }

    func applicationDidResignActive(_ notification: Notification) { model.micReleased() }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        model.shutDown { sender.reply(toApplicationShouldTerminate: true) }
        return .terminateLater
    }
}
