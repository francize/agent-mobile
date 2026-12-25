import Foundation

enum HelperLocator {
    static let name = "mirror-helper"

    /// App bundle first, then AGENT_MOBILE_HELPER, then the cargo output of the checkout this binary was built in.
    static func locate(environment: [String: String] = ProcessInfo.processInfo.environment) -> URL? {
        let override = environment["AGENT_MOBILE_HELPER"].map { URL(fileURLWithPath: $0) }
        return ([bundled(name), override].compactMap { $0 } + developmentBuilds(name)).first(where: isExecutable)
    }

    /// What an outside agent runs. The app bundle first, then the cargo output.
    static func agentTool() -> URL? {
        ([bundled("agent-mobile")] + developmentBuilds("agent-mobile")).first(where: isExecutable)
    }

    private static func bundled(_ name: String) -> URL {
        Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/\(name)")
    }

    private static func developmentBuilds(_ name: String) -> [URL] {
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
