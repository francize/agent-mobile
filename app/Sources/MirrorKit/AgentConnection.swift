import Darwin
import Foundation

/// One `agent-mobile mcp` at the socket. Everything runs on the queue of the socket and nothing in here waits.
final class AgentConnection {
    let id: Int
    /// The hello and the calls, one call at a time, and when each arrived.
    var onMessage: ((AgentMessage, TimeInterval) -> Void)?
    /// Once, whoever ended it.
    var onClose: (() -> Void)?
    private(set) var hasGreeted = false

    private let limits: AgentSocketLimits
    private let queue: DispatchQueue
    private let clock: @Sendable () -> TimeInterval
    private let descriptor: AgentDescriptor
    private var reader: DispatchSourceRead?
    /// Only while the other side does not take what is left to write.
    private var writer: DispatchSourceWrite?
    private var splitter = WireLineSplitter()
    private var unsent = Data()
    private var running: UInt64?
    private var waiting: [(id: UInt64, tool: String, args: JSON, at: TimeInterval)] = []

    init(id: Int, descriptor: AgentDescriptor, limits: AgentSocketLimits, queue: DispatchQueue,
         clock: @escaping @Sendable () -> TimeInterval) {
        self.id = id; self.descriptor = descriptor; self.limits = limits; self.queue = queue; self.clock = clock
    }

    func start() {
        let reader = DispatchSource.makeReadSource(fileDescriptor: descriptor.number, queue: queue)
        reader.setEventHandler { [weak self] in self?.read() }
        reader.setCancelHandler { [descriptor] in descriptor.release() }
        descriptor.retain()
        self.reader = reader
        reader.activate()
        queue.asyncAfter(deadline: .now() + limits.greeting) { [weak self] in
            if self?.hasGreeted == false { self?.close() }
        }
    }

    func close() {
        guard let reader else { return }
        reader.cancel()
        writer?.cancel()
        self.reader = nil
        writer = nil
        waiting = []
        onClose?()
    }

    /// When the app quits. Whatever was begun has its answer by now, and an agent must not have to guess about the rest.
    func dismiss() {
        for id in [running].compactMap({ $0 }) + waiting.map(\.id) { send(AgentReply.result(id: id, .notBegun)) }
        close()
    }

    /// Dropped when the call was cancelled in the meantime.
    func answer(_ id: UInt64, _ answer: AgentAnswer) {
        guard running == id else { return }
        running = nil
        send(AgentReply.result(id: id, answer))
        startNext()
    }

    // MARK: In

    private func read() {
        var chunk = [UInt8](repeating: 0, count: 64 * 1024)
        let count = Darwin.read(descriptor.number, &chunk, chunk.count)
        if count < 0, errno == EAGAIN || errno == EINTR { return }
        guard count > 0 else { return close() }
        for line in splitter.append(Data(chunk[..<count])) where reader != nil { take(line) }
        if splitter.pendingCount > limits.line { close() }
    }

    private func take(_ line: Data) {
        guard line.count <= limits.line, let message = try? AgentMessage.decode(line: line) else { return close() }
        switch message {
        case .hello where !hasGreeted:
            hasGreeted = true
            onMessage?(message, clock())
        case .call(let id, let tool, let args) where hasGreeted && waiting.count < limits.waitingCalls:
            waiting.append((id, tool, args, clock()))
            startNext()
        case .cancel(let id): cancel(id)
        case .hello, .unknown: break
        case .call: close()
        }
    }

    private func startNext() {
        guard running == nil, !waiting.isEmpty else { return }
        let next = waiting.removeFirst()
        running = next.id
        onMessage?(.call(id: next.id, tool: next.tool, args: next.args), next.at)
    }

    private func cancel(_ id: UInt64) {
        waiting.removeAll { $0.id == id }
        guard running == id else { return }
        running = nil
        onMessage?(.cancel(id: id), clock())
        startNext()
    }

    // MARK: Out

    func send(_ data: Data) {
        guard reader != nil else { return }
        unsent.append(data)
        flush()
    }

    private func flush() {
        while !unsent.isEmpty {
            let count = unsent.withUnsafeBytes { Darwin.write(descriptor.number, $0.baseAddress, $0.count) }
            if count < 0, errno == EINTR { continue }
            if count < 0 { return errno == EAGAIN ? waitForRoom() : close() }
            unsent = unsent.dropFirst(count)
        }
        unsent = Data()
        writer?.cancel()
        writer = nil
    }

    private func waitForRoom() {
        guard unsent.count <= limits.unsent else { return close() }
        guard writer == nil else { return }
        let writer = DispatchSource.makeWriteSource(fileDescriptor: descriptor.number, queue: queue)
        writer.setEventHandler { [weak self] in self?.flush() }
        writer.setCancelHandler { [descriptor] in descriptor.release() }
        descriptor.retain()
        self.writer = writer
        writer.activate()
    }
}

/// Closed when the last source that listens to it is gone, not earlier. Only on the queue of the socket.
final class AgentDescriptor {
    let number: Int32
    private var users = 0

    init(_ number: Int32) {
        self.number = number
        _ = fcntl(number, F_SETFD, FD_CLOEXEC)
        _ = fcntl(number, F_SETFL, O_NONBLOCK)
    }

    func retain() { users += 1 }

    func release() {
        users -= 1
        if users == 0 { Darwin.close(number) }
    }
}
