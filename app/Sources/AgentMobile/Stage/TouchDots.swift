import AppKit

/// One finger on the screen. A plain layer, so the dot is under the pointer in the same frame as the event.
final class FingerLayer: CALayer {
    enum Owner { case human, agent }

    private static let accent = NSColor(srgbRed: 10 / 255, green: 132 / 255, blue: 1, alpha: 1)
    /// A quick tap stays visible at least this long.
    private static let minimumVisible: CFTimeInterval = 0.15

    private let owner: Owner
    private let inner = CALayer()
    private var pressedAt: CFTimeInterval = 0
    private var isDown = false

    static func diameter(screenWidth: CGFloat) -> CGFloat { max(24, min(34, screenWidth * 0.105)) }

    init(owner: Owner) {
        self.owner = owner
        super.init()
        opacity = 0
        borderWidth = 1.75
        shadowOpacity = 0.15
        shadowRadius = 6
        shadowOffset = .zero
        switch owner {
        case .human:
            backgroundColor = NSColor(white: 0.46, alpha: 0.48).cgColor
            borderColor = NSColor.white.cgColor
        case .agent:
            backgroundColor = Self.accent.withAlphaComponent(0.34).cgColor
            borderColor = Self.accent.cgColor
            inner.borderColor = NSColor.white.withAlphaComponent(0.9).cgColor
            inner.borderWidth = 1
            addSublayer(inner)
        }
    }

    override init(layer: Any) {
        owner = (layer as? FingerLayer)?.owner ?? .human
        super.init(layer: layer)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("not used") }

    /// Every change is explicit. Implicit animations would make the dot trail the pointer.
    override func action(forKey event: String) -> CAAction? { nil }

    func press(at point: CGPoint, diameter: CGFloat, reduceMotion: Bool) {
        removeAllAnimations()
        bounds = CGRect(x: 0, y: 0, width: diameter, height: diameter)
        cornerRadius = diameter / 2
        inner.frame = bounds.insetBy(dx: borderWidth, dy: borderWidth)
        inner.cornerRadius = inner.bounds.width / 2
        position = point
        opacity = 1
        pressedAt = CACurrentMediaTime()
        isDown = true
        animate(scale: reduceMotion ? nil : (0.35, 1), opacity: (0, 1), duration: 0.1)
    }

    func move(to point: CGPoint) {
        guard isDown else { return }
        if owner == .agent { glide(to: point) }
        position = point
    }

    func release(reduceMotion: Bool) {
        guard isDown else { return }
        isDown = false
        opacity = 0
        let wait = max(0, Self.minimumVisible - (CACurrentMediaTime() - pressedAt))
        animate(scale: reduceMotion ? nil : (1, 1.85), opacity: (1, 0), duration: 0.42, delay: wait)
    }

    /// The other side took over: gone at once.
    func cut() {
        guard isDown else { return }
        isDown = false
        opacity = 0
        animate(scale: (1, 0.85), opacity: (1, 0), duration: 0.08)
    }

    /// Agent waypoints are coarse.
    private func glide(to point: CGPoint) {
        let slide = CABasicAnimation(keyPath: "position")
        slide.fromValue = presentation()?.position ?? position
        slide.toValue = point
        slide.duration = 0.04
        add(slide, forKey: "glide")
    }

    private func animate(scale: (CGFloat, CGFloat)?, opacity: (Float, Float), duration: CFTimeInterval, delay: CFTimeInterval = 0) {
        let fade = CABasicAnimation(keyPath: "opacity")
        (fade.fromValue, fade.toValue) = (opacity.0, opacity.1)
        let grow = CABasicAnimation(keyPath: "transform.scale")
        (grow.fromValue, grow.toValue) = (scale?.0 ?? 1, scale?.1 ?? 1)
        let group = CAAnimationGroup()
        group.animations = [fade, grow]
        group.duration = duration
        group.beginTime = convertTime(CACurrentMediaTime(), from: nil) + delay
        group.fillMode = .backwards
        group.timingFunction = CAMediaTimingFunction(name: .easeOut)
        add(group, forKey: "phase")
    }
}
