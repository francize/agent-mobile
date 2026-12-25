import AppKit
import SwiftUI

/// What SwiftUI cannot set: traffic lights centred in a 52 pt header, and the snapshot run.
struct WindowSetup: NSViewRepresentable {
    /// An empty unified toolbar makes the title bar as high as the header, which centres the traffic lights.
    /// On macOS 15 it also takes every click on the header buttons. With the SDK of macOS 26 it is 66 pt high and
    /// scroll views reach under it. Without it the traffic lights sit a little higher and all else is the same.
    static let hasToolbar: Bool = {
        #if compiler(>=6.2)
        false
        #else
        ProcessInfo.processInfo.operatingSystemVersion.majorVersion > 15
        #endif
    }()
    static let titleBarHeight: CGFloat = hasToolbar ? Metrics.header : 28

    let model: AppModel

    func makeNSView(context: Context) -> NSView { SetupView(model: model) }
    func updateNSView(_ view: NSView, context: Context) {}

    private final class SetupView: NSView {
        private let model: AppModel

        init(model: AppModel) {
            self.model = model
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("not used") }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window, model.window == nil else { return }
            model.window = window
            if WindowSetup.hasToolbar {
                window.toolbar = NSToolbar()
                window.toolbarStyle = .unified
            }
            window.titlebarSeparatorStyle = .none
            window.titlebarAppearsTransparent = true
            window.titleVisibility = .hidden
            window.backgroundColor = NSColor(srgbRed: 0x26 / 255, green: 0x26 / 255, blue: 0x26 / 255, alpha: 1)
            window.isRestorable = false
            if let file = model.options.snapshot { Snapshot.run(window, model, to: file) }
        }
    }
}
