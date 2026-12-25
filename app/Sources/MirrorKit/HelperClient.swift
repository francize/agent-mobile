import Foundation
import os

public enum HelperClientError: Error, Equatable {
    /// One client runs one process. Make a new client to start again.
    case alreadyStarted
}

/// Runs `mirror-helper` and speaks docs/protocol.md with it.
public final class HelperClient: @unchecked Sendable {
    /// Video waiting for the helper. More than this means it is not reading, so frames are dropped.
    static let maxPendingVideo = 2 * 1024 * 1024

    /// Private serial queue, in the order the helper wrote. Set before `start`.
    public var onEvent: (@Sendable (HelperEvent) -> Void)?
    /// Exactly once, after the last event, on the same queue. Set before `start`.
    public var onExit: (@Sendable (Int32) -> Void)?

    private struct Gate {
        var started = false
        var stopped = false
        /// Writes are accepted.
        var open = false
        var pendingVideo = 0
    }

    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    private let diagnostics = Pipe()
    private let writer = DispatchQueue(label: "mirror.helper.writer", qos: .userInteractive)
    private let events = DispatchQueue(label: "mirror.helper.events", qos: .userInteractive)
    private let gate = OSAllocatedUnfairLock(initialState: Gate())
    private let logger = Logger(subsystem: "AgentMobile", category: "helper")
    private var exitReported = false   // events queue

    /// `environment` replaces the one of this process.
    public init(executable: URL, arguments: [String] = [], environment: [String: String]? = nil) {
        process.executableURL = executable
        process.arguments = arguments
        process.environment = environment
        process.standardInput = input
        process.standardOutput = output
        process.standardError = diagnostics
    }

    public func start() throws {
        let first = gate.withLock { gate in
            guard !gate.started else { return false }
            gate.started = true
            gate.open = true
            return true
        }
        guard first else { throw HelperClientError.alreadyStarted }

        // A write after the helper died must fail with EPIPE, not kill the app.
        _ = fcntl(input.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1)
        let outputEnded = DispatchGroup()
        outputEnded.enter()
        process.terminationHandler = { [weak self] process in
            self?.finish(status: process.terminationStatus, after: outputEnded)
        }
        do {
            try process.run()
        } catch {
            gate.withLock { $0.open = false }
            throw error
        }
        readLines(from: output, onLine: { [weak self] in self?.deliver($0) }, onEnd: { outputEnded.leave() })
        readLines(from: diagnostics, onLine: { [logger] in
            logger.debug("\(String(decoding: $0, as: UTF8.self), privacy: .private)")
        }, onEnd: {})
    }

    /// Any thread. Never blocks. Commands and video keep their order.
    public func send(_ command: HelperCommand) {
        // Queued under the lock, so nothing can end up behind the close of `stop`.
        gate.withLock { gate in
            guard gate.open else { return }
            writer.async { [self] in write(command.encoded()) }
        }
    }

    /// False means dropped: the helper reads too slowly or is gone. Later frames then need a new key frame.
    @discardableResult
    public func sendVideo(timestamp: UInt64, key: Bool, data: Data) -> Bool {
        gate.withLock { gate in
            guard gate.open, gate.pendingVideo + data.count <= Self.maxPendingVideo else { return false }
            gate.pendingVideo += data.count
            writer.async { [self] in
                write(HelperCommand.video(timestamp: timestamp, key: key, length: data.count).encoded())
                write(data)
                self.gate.withLock { $0.pendingVideo -= data.count }
            }
            return true
        }
    }

    /// Everything sent before is still written, then stdin closes, which tells the helper to lift all touches and
    /// exit. After 2 s it is terminated. Returns at once; `onExit` reports the end.
    public func stop() {
        gate.withLock { gate in
            guard gate.started, !gate.stopped else { return }
            gate.stopped = true
            gate.open = false
            writer.async { [self] in try? input.fileHandleForWriting.close() }
            signal(SIGTERM, after: 2)
            signal(SIGKILL, after: 3)
        }
    }

    private func signal(_ number: Int32, after delay: TimeInterval) {
        events.asyncAfter(deadline: .now() + delay) { [process] in
            if process.isRunning { kill(process.processIdentifier, number) }
        }
    }

    /// Writer queue. May block while the helper is busy; its death ends the wait.
    private func write(_ data: Data) {
        do {
            try input.fileHandleForWriting.write(contentsOf: data)
        } catch {
            gate.withLock { $0.open = false }
        }
    }

    private func readLines(from pipe: Pipe, onLine: @escaping @Sendable (Data) -> Void,
                           onEnd: @escaping @Sendable () -> Void) {
        let splitter = OSAllocatedUnfairLock(initialState: WireLineSplitter())
        pipe.fileHandleForReading.readabilityHandler = { handle in
            let chunk = handle.availableData
            guard !chunk.isEmpty else {
                handle.readabilityHandler = nil
                onEnd()
                return
            }
            splitter.withLock { $0.append(chunk) }.forEach(onLine)
        }
    }

    private func deliver(_ line: Data) {
        events.async { [self] in
            do {
                let event = try HelperEvent.decode(line: line)
                if case .unknown(let type) = event { logger.notice("ignored event \(type, privacy: .public)") }
                onEvent?(event)
            } catch {
                logger.error("unreadable event: \(String(describing: error), privacy: .private)")
            }
        }
    }

    /// Waits for the last output, but not longer than 1 s: a grandchild may still hold the pipe.
    private func finish(status: Int32, after outputEnded: DispatchGroup) {
        gate.withLock { $0.open = false }
        outputEnded.notify(queue: events) { [self] in reportExit(status) }
        events.asyncAfter(deadline: .now() + 1) { [self] in reportExit(status) }
    }

    private func reportExit(_ status: Int32) {
        guard !exitReported else { return }
        exitReported = true
        onExit?(status)
    }
}
