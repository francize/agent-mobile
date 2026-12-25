import AppKit
import MirrorKit

/// Keys that belong to the AI bar wherever the focus is: Esc and Option+Space. Also sees the end of a
/// microphone press after its button has gone, and Command with the + key, which the menu takes only with Shift.
@MainActor
final class KeyMonitor {
    private enum Key { static let escape: UInt16 = 53, space: UInt16 = 49 }

    private let model: AppModel
    private var monitor: Any?
    private var spaceIsDown = false

    init(model: AppModel) {
        self.model = model
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp, .leftMouseUp]) { [weak self] event in
            // AppKit calls monitors on the main thread.
            nonisolated(unsafe) let event = event
            let isTaken = MainActor.assumeIsolated { self?.swallows(event) == true }
            return isTaken ? nil : event
        }
    }

    func swallows(_ event: NSEvent) -> Bool {
        switch event.type {
        case .leftMouseUp:
            if !spaceIsDown { model.micReleased() }
            return false
        case .keyUp where event.keyCode == Key.space && spaceIsDown:
            spaceIsDown = false
            model.micReleased()
            return true
        case .keyDown where event.window === model.window: return keyDown(event)
        default: return false
        }
    }

    private func keyDown(_ event: NSEvent) -> Bool {
        let modifiers = event.modifierFlags.intersection([.command, .option, .control, .shift])
        if event.keyCode == Key.space, modifiers == .option { return optionSpace(event) }
        if modifiers == .command, event.charactersIgnoringModifiers == "=" {
            model.zoomIn()
            return true
        }
        // Before the phone and the AI bar: it is on top of both.
        if event.keyCode == Key.escape, modifiers.isEmpty, model.showsLimits {
            model.showsLimits = false
            return true
        }
        guard event.keyCode == Key.escape, modifiers.isEmpty, model.focus != .phone, !isComposing(event.window) else {
            return false
        }
        return model.escape()
    }

    private func optionSpace(_ event: NSEvent) -> Bool {
        guard spaceIsDown || model.micIsAvailable else { return false }
        if !event.isARepeat {
            spaceIsDown = true
            model.micPressed()
        }
        return true
    }

    /// Esc first belongs to the input method.
    private func isComposing(_ window: NSWindow?) -> Bool {
        (window?.firstResponder as? NSTextView)?.hasMarkedText() == true
    }
}
