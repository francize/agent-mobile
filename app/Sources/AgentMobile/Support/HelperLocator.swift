import Foundation

enum HelperLocator {
    static let name = "mirror-helper"

    /// App bundle first, then AGENT_MOBILE_HELPER, then the cargo output of the checkout this binary was built in.
    static func locate(environment: [String: String] = ProcessInfo.processInfo.environment) -> URL? {
        let bundled = Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/\(name)")
        let override = environment["AGENT_MOBILE_HELPER"].map { URL(fileURLWithPath: $0) }
        return ([bundled, override].compactMap { $0 } + developmentBuilds()).first(where: isExecutable)
    }

    private static func developmentBuilds() -> [URL] {
        let executable = Bundle.main.executableURL?.resolvingSymlinksInPath()
        let working = URL(fileURLWithPath: FileManager.default.currentDirectoryPath)
        return [executable, working].compactMap { $0 }.flatMap(ancestors)
            .map { $0.appendingPathComponent("target/debug/\(name)") }
    }

    private static func ancestors(of url: URL) -> [URL] {
        sequence(first: url) { $0.path == "/" ? nil : $0.deletingLastPathComponent() }.map { $0 }
    }

    private static func isExecutable(_ url: URL) -> Bool {
        FileManager.default.isExecutableFile(atPath: url.path)
    }
}
