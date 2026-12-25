import AppKit
import MirrorKit
import SwiftUI

/// The live picture. Turns mouse, scroll and key events into calls on the model.
/// The view is `slop` larger than the picture on every side, so presses just outside it still count.
struct PhoneScreenView: NSViewRepresentable {
    let model: AppModel
    let cornerRadius: CGFloat

    func makeNSView(context: Context) -> PhoneScreenNSView { PhoneScreenNSView(model: model) }

    func updateNSView(_ view: PhoneScreenNSView, context: Context) {
        view.cornerRadius = cornerRadius
    }
}

final class PhoneScreenNSView: NSView {
    static let slop: CGFloat = 6

    var cornerRadius: CGFloat {
        get { display.cornerRadius }
        set { withoutAnimation { display.cornerRadius = newValue } }
    }

    /// Stands in for the video layer, which only the window server can draw.
    var stillFrame: NSImage? {
        didSet { withoutAnimation { display.contents = stillFrame } }
    }

    private let model: AppModel
    private let display = CALayer()
    private let human = FingerLayer(owner: .human)
    private let agent = FingerLayer(owner: .agent)
    private var observers: [NSObjectProtocol] = []
    /// Chosen when a scroll begins. ⌥ pressed or released half way does not move it from the canvas to the phone.
    private var pansCanvas = false

    init(model: AppModel) {
        self.model = model
        super.init(frame: .zero)
        wantsLayer = true
        display.cornerCurve = .continuous
        display.masksToBounds = true
        display.backgroundColor = .black
        layer?.addSublayer(display)
        [model.pipeline.displayLayer, agent, human].forEach(display.addSublayer)
        // Exactly the picture and its slop, also while the canvas scrolls.
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseEnteredAndExited, .activeAlways, .inVisibleRect],
                                       owner: self))
        model.screen = self
        setAccessibilityElement(true)
        setAccessibilityRole(.image)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    override func accessibilityLabel() -> String? { model.phoneText("a11y.screen", android: "a11y.screen.android") }

    override var isFlipped: Bool { true }
    override var mouseDownCanMoveWindow: Bool { false }

    override func layout() {
        super.layout()
        withoutAnimation {
            display.frame = picture
            model.pipeline.displayLayer.frame = display.bounds
        }
    }

    private func withoutAnimation(_ body: () -> Void) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        body()
        CATransaction.commit()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        guard let window else { return model.cancelInput() }
        let lost: [(Notification.Name, Any)] = [(NSWindow.didResignKeyNotification, window),
                                                (NSApplication.didResignActiveNotification, NSApp as Any)]
        observers = lost.map { name, object in
            NotificationCenter.default.addObserver(forName: name, object: object, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.model.cancelInput() }
            }
        }
    }

    // MARK: Geometry

    private var picture: CGRect { bounds.insetBy(dx: Self.slop, dy: Self.slop) }

    private var geometry: ScreenGeometry { ScreenGeometry(rect: picture) }

    private func location(_ event: NSEvent) -> CGPoint { convert(event.locationInWindow, from: nil) }

    /// Where a finger layer goes: `display` has its own origin.
    private func place(_ target: CGPoint) -> CGPoint {
        let point = geometry.point(target)
        return CGPoint(x: point.x - picture.minX, y: point.y - picture.minY)
    }

    // MARK: Mouse

    /// The click that activates the window must not tap the phone, unless it stops an agent. The person is usually in
    /// another app then.
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { model.agentIsBusy || model.outside.mayLook }

    override func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        let point = location(event)
        guard let target = geometry.normalized(point, slop: Self.slop), model.humanDown(at: target) else { return }
        agent.cut()
        human.press(at: place(target), diameter: dotSize, reduceMotion: reduceMotion)
    }

    override func mouseDragged(with event: NSEvent) {
        guard model.fingerIsDown else { return }
        let target = geometry.clamped(location(event))
        model.humanMove(to: target)
        human.move(to: place(target))
    }

    /// AppKit delivers this even when the pointer has left the window.
    override func mouseUp(with event: NSEvent) {
        guard model.fingerIsDown else { return }
        model.humanUp(at: geometry.clamped(location(event)))
        human.release(reduceMotion: reduceMotion)
    }

    private var dotSize: CGFloat { FingerLayer.diameter(screenWidth: min(picture.width, picture.height)) }

    private var reduceMotion: Bool { NSWorkspace.shared.accessibilityDisplayShouldReduceMotion }

    // MARK: Fingers

    func showAgentFinger(_ phase: TouchPhase, at point: CGPoint) {
        switch phase {
        case .down: agent.press(at: place(point), diameter: dotSize, reduceMotion: reduceMotion)
        case .move: agent.move(to: place(point))
        case .up: agent.release(reduceMotion: reduceMotion)
        case .cancel: agent.cut()
        }
    }

    func cutHumanFinger() { human.cut() }

    // MARK: Scroll

    override func scrollWheel(with event: NSEvent) {
        let isNotch = event.phase.isEmpty && event.momentumPhase.isEmpty
        if event.phase == .began || (isNotch && !model.scrollGesture.isActive) {
            pansCanvas = event.modifierFlags.contains(.option)
        }
        if pansCanvas { return moveCanvas(event) }
        guard event.momentumPhase.isEmpty, let phase = Self.scrollPhase(event) else { return }
        if phase == .ended || phase == .cancelled { return endScroll(phase, event) }
        guard let anchor = geometry.normalized(location(event), slop: Self.slop) else { return }
        model.scroll(phase, dx: distance(event.scrollingDeltaX, event), dy: distance(event.scrollingDeltaY, event),
                     anchor: anchor, viewSize: picture.size)
    }

    /// AppKit sends every scroll event to the view under the pointer. Once the pointer has left, the end of a scroll
    /// does not arrive here any more.
    override func mouseExited(with event: NSEvent) { endScroll(.ended, event) }

    /// Shows another part of a phone that is larger than the stage. The canvas has no free place of its own then.
    private func moveCanvas(_ event: NSEvent) {
        guard let canvas = enclosingScrollView?.contentView else { return }
        let step = CGVector(dx: distance(event.scrollingDeltaX, event), dy: distance(event.scrollingDeltaY, event))
        canvas.scroll(to: canvas.constrainBoundsRect(canvas.bounds.offsetBy(dx: -step.dx, dy: -step.dy)).origin)
        enclosingScrollView?.reflectScrolledClipView(canvas)
    }

    private func endScroll(_ phase: ScrollGesture.Phase, _ event: NSEvent) {
        model.scroll(phase, dx: 0, dy: 0, anchor: geometry.clamped(location(event)), viewSize: picture.size)
    }

    private static func scrollPhase(_ event: NSEvent) -> ScrollGesture.Phase? {
        switch event.phase {
        case []: return .wheel
        case .began: return .began
        case .changed: return .changed
        case .ended: return .ended
        case .cancelled: return .cancelled
        default: return nil
        }
    }

    /// A mouse wheel counts in lines, and macOS reports a slow notch as 0.1 of one. A notch is always worth a line,
    /// and a line is always enough for `ScrollGesture` to start.
    private func distance(_ delta: CGFloat, _ event: NSEvent) -> CGFloat {
        guard !event.hasPreciseScrollingDeltas, delta != 0 else { return delta }
        return copysign(max(1, abs(delta)), delta) * 0.05 * min(picture.width, picture.height)
    }

    // MARK: Keyboard

    override var acceptsFirstResponder: Bool { true }
    /// Only a click or the keyboard button may hand the keyboard to the phone.
    override var canBecomeKeyView: Bool { false }

    override func becomeFirstResponder() -> Bool {
        model.focus = .phone
        return true
    }

    override func resignFirstResponder() -> Bool {
        model.releaseKeys()
        if model.focus == .phone { model.focus = .none }
        return true
    }

    override func keyDown(with event: NSEvent) {
        guard !event.isARepeat, let usage = HIDKeyMap.usage(keyCode: event.keyCode) else { return }
        let command = event.modifierFlags.intersection(.command)
        if command.isEmpty { return model.keyDown(usage) }
        // Whatever the menu made of them, these never mean the phone.
        guard !["q", "w", "h", "m", ",", "k"].contains(event.charactersIgnoringModifiers?.lowercased()) else { return }
        // macOS sends no key up while Command is held.
        model.chord(Array(HIDKeyMap.modifiers(command)), usage)
    }

    override func keyUp(with event: NSEvent) {
        HIDKeyMap.usage(keyCode: event.keyCode).map(model.keyUp)
    }

    /// Command alone is not forwarded: app shortcuts would leave stray presses on the phone.
    override func flagsChanged(with event: NSEvent) {
        // The key ups of what is held now get lost as well.
        if event.modifierFlags.contains(.command) {
            model.heldKeys.filter { !HIDKeyMap.isModifier($0) }.forEach(model.keyUp)
        }
        let wanted = HIDKeyMap.modifiers(event.modifierFlags.subtracting(.command))
        let held = model.heldKeys.filter(HIDKeyMap.isModifier)
        held.subtracting(wanted).forEach(model.keyUp)
        wanted.subtracting(held).forEach(model.keyDown)
    }

    /// Editing shortcuts belong to the phone while it has the keyboard. Everything else is offered to the menu first.
    override func performKeyEquivalent(with event: NSEvent) -> Bool {
        let flags = event.modifierFlags.intersection([.command, .option, .control, .shift])
        guard event.type == .keyDown, window?.firstResponder === self, flags.contains(.command),
              flags.isSubset(of: [.command, .shift]) else { return false }
        switch (event.charactersIgnoringModifiers?.lowercased(), flags) {
        case ("v", .command): model.pasteToPhone()
        case ("a", .command), ("c", .command), ("x", .command), ("z", _): keyDown(with: event)
        default: return false
        }
        return true
    }
}
