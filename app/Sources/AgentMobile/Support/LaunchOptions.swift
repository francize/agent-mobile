import Foundation

/// Command line switches. Unknown arguments are ignored because AppKit adds its own.
struct LaunchOptions: Equatable {
    /// Simulated phone and simulated helper. Never touches a device.
    var demo = false
    /// `demo`, and the AI bar opens by itself without the macOS, sign-in and consent gates.
    var demoAI = false
    /// Write the window content to this PNG, then quit.
    var snapshot: URL?
    var snapshotSize = CGSize(width: 1120, height: 800)
    var snapshotDelay: TimeInterval = 3
    /// "en" or "zh-Hans". Nil follows the system.
    var language: String?

    init() {}

    init(arguments: [String]) {
        var rest = arguments.dropFirst()
        while let argument = rest.popFirst() {
            switch argument {
            case "--demo": demo = true
            case "--demo-ai": demo = true; demoAI = true
            case "--snapshot": snapshot = rest.popFirst().map { URL(fileURLWithPath: $0) }
            case "--snapshot-size": snapshotSize = rest.popFirst().flatMap(Self.size) ?? snapshotSize
            case "--snapshot-delay": snapshotDelay = rest.popFirst().flatMap(TimeInterval.init) ?? snapshotDelay
            case "--lang": language = rest.popFirst()
            default: break
            }
        }
    }

    private static func size(_ text: String) -> CGSize? {
        let parts = text.lowercased().split(separator: "x").compactMap { Double($0) }
        guard parts.count == 2, parts.allSatisfy({ $0 > 0 }) else { return nil }
        return CGSize(width: parts[0], height: parts[1])
    }
}
