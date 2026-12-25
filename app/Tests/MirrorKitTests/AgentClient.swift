import Darwin
import Foundation
@testable import MirrorKit

/// The other end of the socket, as `agent-mobile mcp` is one. Never blocks. The app tests link to this file.
final class AgentClient {
    struct Refused: Error { var code: Int32 }
    struct Silence: Error { var after: String }

    let number: Int32
    private var buffer = Data()
    private(set) var isClosed = false
    private var lastCall = 0

    init(_ path: String) throws {
        number = socket(AF_UNIX, SOCK_STREAM, 0)
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: Array(path.utf8) + [0]) }
        let result = withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(number, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard result == 0 else {
            // `deinit` runs after this and closes the socket.
            throw Refused(code: errno)
        }
        _ = fcntl(number, F_SETFL, O_NONBLOCK)
    }

    deinit { hangUp() }

    func hangUp() {
        guard !isClosed else { return }
        isClosed = true
        close(number)
    }

    /// False when the app does not take it.
    @discardableResult
    func send(_ text: String) -> Bool {
        let bytes = Array((text + "\n").utf8)
        return Darwin.send(number, bytes, bytes.count, MSG_NOSIGNAL) == bytes.count
    }

    func hello(_ client: String = "claude-code", launcher: String = "Terminal") {
        send(#"{"t":"hello","v":1,"version":"0.1.1","client":"\#(client)","launcher":"\#(launcher)"}"#)
    }

    @discardableResult
    func call(_ tool: String, _ args: String = "{}") -> Int {
        lastCall += 1
        send(#"{"t":"call","id":\#(lastCall),"tool":"\#(tool)","args":\#(args)}"#)
        return lastCall
    }

    /// The next line from the app.
    func next(_ seconds: Double = 5) async throws -> JSON {
        let end = Date().addingTimeInterval(seconds)
        while true {
            if let line = takeLine() { return try JSONDecoder().decode(JSON.self, from: line) }
            guard Date() < end, !isClosed else { throw Silence(after: String(decoding: buffer.prefix(200), as: UTF8.self)) }
            readMore()
            try await Task.sleep(for: .milliseconds(3))
        }
    }

    /// Waits until the app hangs up.
    func isHungUp(_ seconds: Double = 5) async -> Bool {
        let end = Date().addingTimeInterval(seconds)
        while !isClosed, Date() < end {
            readMore()
            try? await Task.sleep(for: .milliseconds(3))
        }
        return isClosed
    }

    private func takeLine() -> Data? {
        guard let end = buffer.firstIndex(of: 0x0A) else { return nil }
        defer { buffer = Data(buffer[(end + 1)...]) }
        return Data(buffer[..<end])
    }

    private func readMore() {
        var chunk = [UInt8](repeating: 0, count: 256 * 1024)
        while !isClosed {
            let count = read(number, &chunk, chunk.count)
            if count > 0 { buffer.append(contentsOf: chunk[..<count]); continue }
            if count == 0 || errno != EAGAIN { hangUp() }
            return
        }
    }
}
