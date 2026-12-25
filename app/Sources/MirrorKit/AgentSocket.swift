import Darwin
import Foundation
import os

struct AgentSocketLimits: Sendable {
    var connections = 16
    /// Bytes of one message.
    var line = 1 << 20
    /// Calls of one connection behind the one that runs.
    var waitingCalls = 32
    /// Bytes that one connection does not take.
    var unsent = 16 << 20
    /// Seconds until the first line.
    var greeting: TimeInterval = 10
    /// Seconds until the next try, while another running app has the socket.
    var retry: TimeInterval = 5
}

/// Where `agent-mobile mcp` finds the app: the Unix socket of docs/mcp.md. Never a network port.
/// Whoever connects only gets a message through. What it may do is decided by `OutsideAgent`.
public final class AgentSocket: @unchecked Sendable {
    public enum Event: Equatable, Sendable {
        case opened(Int, AgentHello)
        /// The next one of this connection comes only after the answer to this one, or after it was cancelled. `at` is
        /// when it arrived, which may be a while ago then.
        case called(Int, id: UInt64, tool: String, args: JSON, at: TimeInterval)
        case cancelled(Int, id: UInt64)
        case closed(Int)
    }

    private enum Problem: Error { case pathTooLong, notASocket, inUse, system(Int32) }

    private let path: String
    private let version: String
    private let limits: AgentSocketLimits
    private let clock: @Sendable () -> TimeInterval
    /// Private serial queue, in order.
    private let onEvent: @Sendable (Event) -> Void
    private let queue = DispatchQueue(label: "mirror.agent.socket", qos: .userInitiated)
    private let logger = Logger(subsystem: "AgentMobile", category: "mcp")

    // Only on the queue.
    private var listener: DispatchSourceRead?
    private var isStopped = false
    private var saidWhy = false
    /// Which file is ours. Another app may have put its own in the same place.
    private var file: stat?
    private var connections: [Int: AgentConnection] = [:]
    private var lastID = 0

    /// Nil: nobody shall find this app. A demo must not take the place of the app that the person works with.
    public static func path(environment: [String: String], isDemo: Bool) -> String? {
        if let path = environment["AGENT_MOBILE_MCP_SOCKET"], !path.isEmpty { return path }
        guard !isDemo else { return nil }
        return FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
            .appendingPathComponent("AgentMobile/mcp.sock").path
    }

    /// `version` is the one of the app. An agent of another version is told to restart.
    public convenience init(path: String, version: String, clock: @escaping @Sendable () -> TimeInterval,
                            onEvent: @escaping @Sendable (Event) -> Void) {
        self.init(path: path, version: version, limits: AgentSocketLimits(), clock: clock, onEvent: onEvent)
    }

    init(path: String, version: String, limits: AgentSocketLimits, clock: @escaping @Sendable () -> TimeInterval,
         onEvent: @escaping @Sendable (Event) -> Void) {
        self.path = path; self.version = version; self.limits = limits; self.clock = clock; self.onEvent = onEvent
    }

    public func start() { queue.async { [self] in open() } }

    /// At quit, after the last answers. Nobody finds the app any more when this returns.
    public func stop() {
        queue.sync {
            isStopped = true
            listener?.cancel()
            listener = nil
            if isOurs() { unlink(path) }
            connections.values.forEach { $0.dismiss() }
        }
    }

    public func answer(_ connection: Int, id: UInt64, _ answer: AgentAnswer) {
        queue.async { [self] in connections[connection]?.answer(id, answer) }
    }
}

// MARK: - Listening

extension AgentSocket {
    private func open() {
        guard !isStopped, listener == nil else { return }
        do {
            try listen()
        } catch {
            if !saidWhy { logger.error("no socket for agents: \(String(describing: error), privacy: .public)") }
            saidWhy = true
            queue.asyncAfter(deadline: .now() + limits.retry) { [weak self] in self?.open() }
        }
    }

    private func listen() throws {
        let folder = URL(fileURLWithPath: path).deletingLastPathComponent()
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let descriptor = AgentDescriptor(try bound())
        let source = DispatchSource.makeReadSource(fileDescriptor: descriptor.number, queue: queue)
        source.setEventHandler { [weak self] in self?.accept(descriptor.number) }
        source.setCancelHandler { descriptor.release() }
        descriptor.retain()
        listener = source
        source.activate()
    }

    /// A socket that listens. Until `listen` nobody can connect, so there is no moment with other permissions.
    private func bound() throws -> Int32 {
        let number = socket(AF_UNIX, SOCK_STREAM, 0)
        guard number >= 0 else { throw Problem.system(errno) }
        do {
            try bind(number)
            guard chmod(path, 0o600) == 0, Darwin.listen(number, 16) == 0 else { throw Problem.system(errno) }
            file = Self.look(at: path)
            return number
        } catch {
            close(number)
            throw error
        }
    }

    private func bind(_ number: Int32) throws {
        if try Self.withAddress(path, { Darwin.bind(number, $0, $1) }) == 0 { return }
        guard errno == EADDRINUSE else { throw Problem.system(errno) }
        try removeStale()
        guard try Self.withAddress(path, { Darwin.bind(number, $0, $1) }) == 0 else { throw Problem.system(errno) }
    }

    /// An app that crashed leaves its file behind, and nobody answers there.
    private func removeStale() throws {
        guard let found = Self.look(at: path) else { return }
        guard found.st_mode & S_IFMT == S_IFSOCK else { throw Problem.notASocket }
        let probe = socket(AF_UNIX, SOCK_STREAM, 0)
        guard probe >= 0 else { throw Problem.system(errno) }
        defer { close(probe) }
        _ = fcntl(probe, F_SETFL, O_NONBLOCK)
        guard try Self.withAddress(path, { connect(probe, $0, $1) }) != 0, errno == ECONNREFUSED else {
            throw Problem.inUse
        }
        unlink(path)
    }

    private func isOurs() -> Bool {
        guard let file, let found = Self.look(at: path) else { return false }
        return found.st_ino == file.st_ino && found.st_dev == file.st_dev
    }

    private static func look(at path: String) -> stat? {
        var found = stat()
        return lstat(path, &found) == 0 ? found : nil
    }

    private static func withAddress(_ path: String, _ body: (UnsafePointer<sockaddr>, socklen_t) -> Int32) throws -> Int32 {
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8) + [0]
        guard bytes.count <= MemoryLayout.size(ofValue: address.sun_path) else { throw Problem.pathTooLong }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: bytes) }
        return withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                body($0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
    }
}

// MARK: - Connections

extension AgentSocket {
    private func accept(_ listener: Int32) {
        let number = Darwin.accept(listener, nil, nil)
        guard number >= 0 else {
            // Out of descriptors: the caller stays in line, and this would be called again at once.
            if errno == EMFILE || errno == ENFILE { usleep(100_000) }
            return
        }
        // A write after the agent died must fail, not kill the app. macOS refuses the option once it is dead.
        guard connections.count < limits.connections, Self.isSameUser(number), Self.set(SO_NOSIGPIPE, 1, of: number) else {
            close(number)
            return
        }
        // Room for a picture, which the 8 KB of macOS would cut into many pieces.
        Self.set(SO_SNDBUF, 512 * 1024, of: number)
        welcome(AgentDescriptor(number))
    }

    @discardableResult
    private static func set(_ option: Int32, _ value: Int32, of number: Int32) -> Bool {
        var value = value
        return setsockopt(number, SOL_SOCKET, option, &value, socklen_t(MemoryLayout<Int32>.size)) == 0
    }

    private static func isSameUser(_ number: Int32) -> Bool {
        var (user, group) = (uid_t(), gid_t())
        return getpeereid(number, &user, &group) == 0 && user == getuid()
    }

    private func welcome(_ descriptor: AgentDescriptor) {
        lastID += 1
        let id = lastID
        let connection = AgentConnection(id: id, descriptor: descriptor, limits: limits, queue: queue, clock: clock)
        connections[id] = connection
        connection.onMessage = { [weak self, weak connection] message, at in
            guard let self, let connection else { return }
            pass(message, at, from: connection)
        }
        connection.onClose = { [weak self] in
            guard let self else { return }
            if connections.removeValue(forKey: id)?.hasGreeted == true { onEvent(.closed(id)) }
        }
        connection.start()
    }

    private func pass(_ message: AgentMessage, _ at: TimeInterval, from connection: AgentConnection) {
        switch message {
        case .hello(let hello):
            // First, because the greeting may find out that nobody is there any more, and then `closed` follows.
            onEvent(.opened(connection.id, hello))
            connection.send(AgentReply.hello(version: version))
        case .call(let id, let tool, let args): onEvent(.called(connection.id, id: id, tool: tool, args: args, at: at))
        case .cancel(let id): onEvent(.cancelled(connection.id, id: id))
        case .unknown: break
        }
    }
}
