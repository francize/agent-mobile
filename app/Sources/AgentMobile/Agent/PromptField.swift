import AppKit
import SwiftUI

/// The instruction field. Return while an input method is composing confirms the candidate and never sends.
struct PromptField: NSViewRepresentable {
    let model: AppModel
    let placeholder: String

    func makeCoordinator() -> Coordinator { Coordinator(model: model) }

    func makeNSView(context: Context) -> PromptTextField {
        let field = PromptTextField()
        field.mayTakeFocus = { [model] in model.focus == .bar }
        field.delegate = context.coordinator
        field.font = .systemFont(ofSize: 14)
        field.textColor = .white
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.usesSingleLineMode = true
        field.lineBreakMode = .byTruncatingTail
        field.cell?.isScrollable = true
        field.setContentHuggingPriority(.defaultLow, for: .horizontal)
        field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        field.setAccessibilityLabel(model.phoneText("bar.placeholder", android: "bar.placeholder.android"))
        return field
    }

    func updateNSView(_ field: PromptTextField, context: Context) {
        if !field.isComposing, field.stringValue != model.prompt { field.stringValue = model.prompt }
        field.placeholderAttributedString = NSAttributedString(
            string: placeholder,
            attributes: [.font: NSFont.systemFont(ofSize: 14), .foregroundColor: NSColor(white: 0.92, alpha: 0.45)])
        if model.focus == .bar { field.takeFocus() }
    }

    @MainActor
    final class Coordinator: NSObject, NSTextFieldDelegate {
        private let model: AppModel

        init(model: AppModel) { self.model = model }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? PromptTextField else { return }
            model.prompt = field.stringValue
            model.agent(.edited)
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy command: Selector) -> Bool {
            guard command == #selector(NSResponder.insertNewline(_:)) else { return false }
            if !textView.hasMarkedText() { model.submitPrompt() }
            return true
        }
    }
}

final class PromptTextField: NSTextField {
    /// False once the person gave the keyboard to something else.
    var mayTakeFocus: () -> Bool = { true }

    var isComposing: Bool { (currentEditor() as? NSTextView)?.hasMarkedText() == true }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        takeFocus()
    }

    /// Waits for the current view update, which must not change the first responder. By then the person may have given
    /// the keyboard to the phone.
    func takeFocus() {
        guard currentEditor() == nil else { return }
        DispatchQueue.main.async { [weak self] in
            guard let self, let window, currentEditor() == nil, mayTakeFocus() else { return }
            window.makeFirstResponder(self)
            (currentEditor() as? NSTextView)?.insertionPointColor = NSColor(srgbRed: 10 / 255, green: 132 / 255, blue: 1, alpha: 1)
        }
    }
}
