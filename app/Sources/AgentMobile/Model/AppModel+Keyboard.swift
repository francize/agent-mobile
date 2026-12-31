import MirrorKit

/// The keyboard that writes into WeChat on the virtual screen. Nil while nobody knows, and where it would not work.
enum KeyboardSetup: Equatable {
    case missing, installing, ready, removing
    case failed(SetupError)
}

/// It is asked for once a virtual screen is open, and nothing is installed or removed without a click.
extension AppModel {
    static let keyboardDeclinedKey = "KeyboardDeclined"

    var showsKeyboardBanner: Bool {
        guard isVirtual, isLive, bannerReason == nil, let id = selectedID else { return false }
        switch keyboard {
        case .missing: return keyboardDeclined[id] != true && !showsDesktopGuide
        case .installing, .failed: return true
        case nil, .ready, .removing: return false
        }
    }

    /// While something is being recorded or done by an AI, the virtual screen must not restart.
    var canChangeKeyboard: Bool {
        isVirtual && !isRecording && !switchingDisplay && bar.state == .closed && !outside.isAdmitted
    }

    func checkKeyboard() {
        guard androidMajor >= 16, let id = selectedID, keyboard != .installing, keyboard != .removing else { return }
        send(.keyboard(id: id, .check))
    }

    func installKeyboard() {
        guard canChangeKeyboard, let id = selectedID else { return }
        switch keyboard {
        case .missing, .failed: break
        case nil, .installing, .ready, .removing: return
        }
        keyboard = .installing
        send(.keyboard(id: id, .install))
    }

    func removeKeyboard() {
        guard canChangeKeyboard, keyboard == .ready, let id = selectedID else { return }
        keyboard = .removing
        // Who removes it does not want to be asked for it again.
        keyboardDeclined[id] = true
        send(.keyboard(id: id, .remove))
    }

    /// The cross in the banner. "Info" goes on offering it.
    func declineKeyboard() {
        guard let id = selectedID else { return }
        keyboardDeclined[id] = true
        if case .failed = keyboard { keyboard = .missing }
    }

    func keyboardAnswered(on id: String, state: KeyboardState?, error: SetupError?) {
        guard id == selectedID, isVirtual else { return }
        let before = keyboard
        guard let state else {
            switch before {
            case .installing: keyboard = .failed(error ?? .other)
            case .removing:
                keyboard = .ready
                show(Toast(message: L("keyboard.remove.failed"), isError: true))
            default: break   // A look that failed says nothing.
            }
            return
        }
        keyboard = switch state {
        case .ready: .ready
        case .missing: .missing
        case .unsupported: nil
        }
        guard before == .installing || before == .removing else { return }
        show(Toast(message: L(state == .ready ? "keyboard.done" : "keyboard.removed")))
        // A virtual screen gets its keyboard when it is opened.
        if canChangeKeyboard { reconnect() }
    }

    var keyboardTexts: (title: String, step: String) {
        switch keyboard {
        case .installing: return (L("keyboard.installing"), L("keyboard.installing.step"))
        case .failed(.deviceGone): return (L("keyboard.failed"), L("image.failed.device"))
        case .failed: return (L("keyboard.failed"), L("keyboard.failed.step"))
        default: return (L("keyboard.title"), L("keyboard.step"))
        }
    }
}
