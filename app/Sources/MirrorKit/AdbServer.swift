import Foundation

/// The background program of Google's adb through which the helper reaches Android phones. It is not part of the
/// app, and other tools on this Mac share it, so it is only ever started, never stopped or replaced.
public enum AdbServer {
    /// Where the helper looks, whatever the environment says.
    public static let port: UInt16 = 5037

    public static func isRunning(port: UInt16 = port) async -> Bool {
        await Task.detached { accepts(port) }.value
    }

    /// The one of the Android SDK first: Android Studio replaces a running server of another version.
    public static func locate(environment: [String: String] = ProcessInfo.processInfo.environment,
                              home: String = NSHomeDirectory(),
                              common: [String] = ["/opt/homebrew/bin", "/usr/local/bin", "/Applications/platform-tools"]) -> URL? {
        let sdks = ["ANDROID_HOME", "ANDROID_SDK_ROOT"].compactMap { environment[$0] } + ["\(home)/Library/Android/sdk"]
        let path = (environment["PATH"] ?? "").split(separator: ":").map(String.init)
        // An app opened from Finder has neither the variables nor the PATH of a shell.
        return (sdks.map { "\($0)/platform-tools" } + path + common)
            .map { URL(fileURLWithPath: $0).appendingPathComponent("adb") }
            .first { FileManager.default.isExecutableFile(atPath: $0.path) }
    }

    /// False when it did not start in time.
    public static func start(_ adb: URL, timeout: TimeInterval = 10) async -> Bool {
        let process = Process()
        process.executableURL = adb
        process.arguments = ["-P", "\(port)", "start-server"]
        // Phones are reached by cable. Looking for them on the network would make macOS ask for permission in our name.
        process.environment = ProcessInfo.processInfo.environment.merging(["ADB_MDNS": "0"]) { $1 }
        // The server lives on with what it inherits, so it gets no pipe of ours.
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = FileHandle.nullDevice
        process.standardError = FileHandle.nullDevice
        return await withCheckedContinuation { done in
            process.terminationHandler = { done.resume(returning: $0.terminationStatus == 0) }
            do {
                try process.run()
            } catch {
                process.terminationHandler = nil
                return done.resume(returning: false)
            }
            DispatchQueue.global().asyncAfter(deadline: .now() + timeout) {
                if process.isRunning { process.terminate() }
            }
        }
    }

    private static func accepts(_ port: UInt16) -> Bool {
        let descriptor = socket(AF_INET, SOCK_STREAM, 0)
        guard descriptor >= 0 else { return false }
        defer { close(descriptor) }
        _ = fcntl(descriptor, F_SETFL, O_NONBLOCK)
        var address = sockaddr_in()
        address.sin_len = UInt8(MemoryLayout<sockaddr_in>.size)
        address.sin_family = sa_family_t(AF_INET)
        address.sin_port = port.bigEndian
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        let result = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                connect(descriptor, $0, socklen_t(MemoryLayout<sockaddr_in>.size))
            }
        }
        if result == 0 { return true }
        guard errno == EINPROGRESS else { return false }
        var waiting = pollfd(fd: descriptor, events: Int16(POLLOUT), revents: 0)
        guard poll(&waiting, 1, 500) == 1 else { return false }
        var problem: Int32 = 0
        var size = socklen_t(MemoryLayout<Int32>.size)
        getsockopt(descriptor, SOL_SOCKET, SO_ERROR, &problem, &size)
        return problem == 0
    }
}
