import AppKit
import MirrorKit

/// Mouse, scroll and keyboard of the person. All points are 0...1 of the visible picture.
extension AppModel {
    /// A palm resting on the trackpad must not stop the agent.
    static let takeoverTravel = 4.0
    static let touchHintSeconds = 1.5
    /// Wheel steps closer together than this are one scroll. A wheel reports no begin and no end.
    static let wheelPause: TimeInterval = 1
    /// UTF-8 bytes. The helper refuses more, see MAX_TEXT in crates/mirror-input/src/owner.rs.
    static let longestPaste = 8192

    // MARK: Mouse

    /// False when touch is not available yet; the caller then draws no finger.
    func humanDown(at point: CGPoint) -> Bool {
        guard touchIsReady() else { return false }
        cancelTouch()
        agent(.humanTouch)
        fingerIsDown = true
        touch(.down, point)
        return true
    }

    func humanMove(to point: CGPoint) {
        if fingerIsDown { touch(.move, point) }
    }

    func humanUp(at point: CGPoint) {
        guard fingerIsDown else { return }
        fingerIsDown = false
        touch(.up, point)
    }

    /// Lifts the finger and all keys without meaning a tap. Safe to repeat.
    func cancelInput() {
        cancelTouch()
        releaseKeys()
        screen?.cutHumanFinger()
    }

    private func cancelTouch() {
        if fingerIsDown { touch(.cancel, lastTouch) }
        fingerIsDown = false
        deliver(scrollGesture.handle(.cancelled, dx: 0, dy: 0, anchor: lastTouch, viewSize: .zero, now: uptime()))
        scrollTimer = nil
        scrollWaitsForTravel = false
    }

    private func touch(_ phase: TouchPhase, _ point: CGPoint) {
        lastTouch = point
        send(.touch(phase, x: point.x, y: point.y))
        (source as? SyntheticSource)?.touch(phase, x: point.x, y: point.y)
    }

    private func touchIsReady() -> Bool {
        if control == .ready, isLive { return true }
        explainMissingTouch()
        return false
    }

    private func explainMissingTouch() {
        guard isLive else { return }
        if case .unavailable = control {
            controlBannerHidden = false
            return
        }
        showsTouchHint = true
        touchHintTimer = Deadline(after: Self.touchHintSeconds) { [weak self] in self?.showsTouchHint = false }
    }

    // MARK: Scroll

    func scroll(_ phase: ScrollGesture.Phase, dx: Double, dy: Double, anchor: CGPoint, viewSize: CGSize) {
        guard !fingerIsDown else { return }
        if beginsScroll(phase) {
            guard touchIsReady() else { return }
            scrollTravel = 0
        }
        guard control == .ready, isLive else { return }
        scrollTravel += hypot(dx, dy)
        if agentIsBusy, phase != .ended, phase != .cancelled {
            guard scrollTravel > Self.takeoverTravel else { return scrollWaitsForTravel = true }
            agent(.humanTouch)
        }
        let resumes = scrollWaitsForTravel && phase == .changed
        scrollWaitsForTravel = false
        if resumes {
            deliver(scrollGesture.handle(.began, dx: 0, dy: 0, anchor: anchor, viewSize: viewSize, now: uptime()))
        }
        deliver(scrollGesture.handle(phase, dx: dx, dy: dy, anchor: anchor, viewSize: viewSize, now: uptime()))
        scheduleScrollTick()
    }

    private func beginsScroll(_ phase: ScrollGesture.Phase) -> Bool {
        guard phase == .wheel else { return phase == .began }
        let goesOn = scrollWaitsForTravel && uptime() - lastWheel < Self.wheelPause
        lastWheel = uptime()
        return !scrollGesture.isActive && !goesOn
    }

    private func deliver(_ samples: [TouchSample]) {
        for sample in samples {
            if sample.phase == .down { agent(.humanTouch) }
            touch(sample.phase, CGPoint(x: sample.x, y: sample.y))
        }
    }

    private func scheduleScrollTick() {
        scrollTimer = scrollGesture.nextDeadline.map { due in
            Deadline(after: due - uptime()) { [weak self] in
                guard let self else { return }
                deliver(scrollGesture.tick(now: uptime()))
                scheduleScrollTick()
            }
        }
    }

    // MARK: Keyboard

    func keyDown(_ usage: UInt16) {
        guard phoneHasKey(usage) else { return }
        guard touchIsReady(), heldKeys.insert(usage).inserted else { return }
        // Alone, a modifier does nothing on the phone: it may belong to ⌥Space or ⌥ scroll on the Mac.
        if !HIDKeyMap.isModifier(usage) { agent(.humanTouch) }
        send(.key(usage: usage, down: true))
    }

    func keyUp(_ usage: UInt16) {
        guard heldKeys.remove(usage) != nil else { return }
        send(.key(usage: usage, down: false))
    }

    /// One complete press together with modifiers that are not already held.
    func chord(_ modifiers: [UInt16], _ usage: UInt16) {
        guard phoneHasKey(usage, modifiers) else { return }
        guard touchIsReady() else { return }
        agent(.humanTouch)
        let extra = modifiers.filter { !heldKeys.contains($0) } + [usage]
        extra.forEach { send(.key(usage: $0, down: true)) }
        extra.reversed().forEach { send(.key(usage: $0, down: false)) }
    }

    /// An Android phone gets a few keys and no modifiers. Any other must not stop the agent either.
    private func phoneHasKey(_ usage: UInt16, _ modifiers: [UInt16] = []) -> Bool {
        guard isAndroid, !HIDKeyMap.android.contains(usage) || !modifiers.isEmpty else { return true }
        if !saidWhichKeys, !HIDKeyMap.isModifier(usage) {
            saidWhichKeys = true
            show(Toast(message: L("toast.android.keys"), isError: false))
        }
        return false
    }

    func releaseKeys() {
        heldKeys.forEach { send(.key(usage: $0, down: false)) }
        heldKeys = []
    }

    func pasteToPhone() {
        guard touchIsReady(), let text = clipboard.string(forType: .string), !text.isEmpty else { return }
        guard text.utf8.count <= Self.longestPaste else {
            return show(Toast(message: L("toast.paste.tooLong"), isError: true))
        }
        releaseKeys()
        agent(.humanTouch)
        send(.text(text))
    }

    func press(_ button: PhoneButton) {
        guard touchIsReady() else { return }
        agent(.humanTouch)
        send(.button(button))
    }

    // MARK: Keyboard focus

    func focusPhone() {
        guard let screen else { return }
        screen.window?.makeFirstResponder(screen)
    }

    /// The keyboard button of the tool capsule.
    func togglePhoneFocus() {
        guard focus == .phone else { return focusPhone() }
        if bar.state == .closed { window?.makeFirstResponder(nil) } else { focusBar() }
    }

    /// The bar has a text field only while it is ready, so the phone must let go of the keyboard here.
    func focusBar() {
        if let screen, window?.firstResponder === screen { window?.makeFirstResponder(nil) }
        focus = .bar
    }

    // MARK: Agent finger

    func agentTouched(_ phase: TouchPhase, _ point: CGPoint) {
        screen?.showAgentFinger(phase, at: point)
        (source as? SyntheticSource)?.touch(phase, x: point.x, y: point.y)
    }
}
