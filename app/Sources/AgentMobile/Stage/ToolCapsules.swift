import SwiftUI

/// Keyboard, bezel and zoom, right of the phone.
struct ToolCapsules: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        VStack(spacing: 10) {
            Capsules.column {
                CapsuleButton(symbol: "keyboard", label: model.phoneText("tool.keyboard", android: "tool.keyboard.android"), isOn: model.focus == .phone) {
                    model.togglePhoneFocus()
                }
                .disabled(model.control != .ready)
                CapsuleButton(symbol: "iphone", label: model.phoneText("menu.bezel", android: "menu.bezel.android"), help: "⌘B", isOn: model.showsBezel) {
                    model.showsBezel.toggle()
                }
            }
            Capsules.column {
                CapsuleButton(symbol: "plus.magnifyingglass", label: L("menu.zoom.in"), help: L("tool.zoom.help")) { model.zoomIn() }
                    .disabled(model.largerZoom == nil)
                CapsuleButton(symbol: "arrow.up.left.and.down.right.magnifyingglass", label: L("menu.zoom.fit"), help: "⌘9") {
                    model.zoom = nil
                }
                .disabled(model.zoom == nil)
                CapsuleButton(symbol: "minus.magnifyingglass", label: L("menu.zoom.out"), help: "⌘-") { model.zoomOut() }
                    .disabled(model.smallerZoom == nil)
            }
        }
    }
}
