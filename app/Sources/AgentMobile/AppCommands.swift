import AppKit
import SwiftUI

struct AppCommands: Commands {
    let model: AppModel

    var body: some Commands {
        CommandGroup(replacing: .newItem) {}
        CommandGroup(replacing: .help) {}
        CommandGroup(before: .saveItem) {
            Button(L("menu.screenshot")) { model.takeScreenshot() }
                .keyboardShortcut("s")
                .disabled(!model.isLive)
            Button(L(model.isRecording ? "menu.record.stop" : "menu.record")) { model.toggleRecording() }
                .keyboardShortcut("r")
                .disabled(!model.isLive)
        }
        CommandGroup(replacing: .sidebar) { viewItems }
        CommandMenu(model.isAndroid ? "Android" : "iPhone") { phoneItems }
    }

    @ViewBuilder private var phoneItems: some View {
        if model.isAndroid {
            Button(L("menu.back")) { model.press(.back) }
                .keyboardShortcut("[")
                .disabled(model.control != .ready)
        }
        Button(L("menu.home")) { model.press(.home) }
            .keyboardShortcut("h", modifiers: [.command, .shift])
            .disabled(model.control != .ready)
        Button(L("menu.switcher")) { model.press(.appSwitcher) }
            .keyboardShortcut("a", modifiers: [.command, .shift])
            .disabled(model.control != .ready)
        PhoneButtonItems(model: model)
        Divider()
        Button(model.phoneText("menu.ai", android: "menu.ai.android")) { model.openAgent() }
            .keyboardShortcut("k")
        if model.isAndroid { AgentAccessItems(model: model) }
        Divider()
        Button(L(model.wantsMirror ? "menu.reconnect" : "menu.connect")) { model.reconnect() }
            .keyboardShortcut("r", modifiers: [.command, .shift])
            .disabled(!model.canMirror)
        Button(L("menu.disconnect")) { model.disconnect() }
            .keyboardShortcut("d", modifiers: [.command, .shift])
            .disabled(!model.wantsMirror)
    }

    @ViewBuilder private var viewItems: some View {
        Button(L("menu.sidebar")) { withAnimation(Motion.swap) { model.showsSidebar.toggle() } }
            .keyboardShortcut("s", modifiers: [.command, .control])
        Button(L("menu.inspector")) { model.toggleInspector() }
            .keyboardShortcut("i", modifiers: [.command, .option])
        Button(model.phoneText("menu.bezel", android: "menu.bezel.android")) { model.showsBezel.toggle() }
            .keyboardShortcut("b")
        Divider()
        Button(L("menu.zoom.fit")) { model.zoom = nil }
            .keyboardShortcut("9")
        Button(L("menu.zoom.actual")) { model.zoom = 1 }
            .keyboardShortcut("0")
        Button(L("menu.zoom.in")) { model.zoomIn() }
            .keyboardShortcut("+")
            .disabled(model.largerZoom == nil)
        Button(L("menu.zoom.out")) { model.zoomOut() }
            .keyboardShortcut("-")
            .disabled(model.smallerZoom == nil)
        Divider()
    }
}
