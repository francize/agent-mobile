import AppKit
import XCTest
import os
@testable import MirrorKit

/// An agent as Claude Code is one: runs the real `agent-mobile mcp` and speaks JSON-RPC with it, one message per line.
final class McpAgent: @unchecked Sendable {
    /// All that the model gets of a call.
    struct Answer {
        var text: String
        var picture: NSBitmapImageRep?
        /// Of an answer that starts with one, such as `NOT_FOUND`.
        var code: String?

        /// Where the first control with this text can be tapped, as `observe` writes it: `e5 button “Next” (0.5, 0.31)`.
        func place(of label: String) throws -> CGPoint {
            let line = try XCTUnwrap(text.split(separator: "\n").first { $0.contains("“\(label)”") }, "no “\(label)” in \(text)")
            let numbers = try XCTUnwrap(line.split(separator: "(").last?.dropLast()).split(separator: ",")
            let xy = numbers.compactMap { Double($0.trimmingCharacters(in: .whitespaces)) }
            guard xy.count == 2 else { throw Failure("no place in \(line)") }
            return CGPoint(x: xy[0], y: xy[1])
        }

        /// A place on the picture that this answer of `observe` describes, as `at`, `from` and `to` take it.
        func spot(_ x: Double, _ y: Double) throws -> JSON {
            let first = try XCTUnwrap(text.split(separator: ":").first)
            guard first.hasPrefix("Observation ") else { throw Failure("not an observation: \(text)") }
            return ["observation_id": .string(String(first.dropFirst("Observation ".count))), "x": .number(x), "y": .number(y)]
        }
    }

    struct Failure: LocalizedError {
        var errorDescription: String?
        init(_ what: String) { errorDescription = what }
    }

    private let process = Process()
    private let input = Pipe()
    private let output = Pipe()
    /// What came back, by the number of the request.
    private let replies = OSAllocatedUnfairLock(initialState: [Int: JSON]())
    private let splitter = OSAllocatedUnfairLock(initialState: WireLineSplitter())
    private var lastRequest = 0

    /// Gave its name, as every client does first. The environment is the one of this process.
    init(_ program: URL, name: String) async throws {
        process.executableURL = program
        process.arguments = ["mcp"]
        process.standardInput = input
        process.standardOutput = output
        // A write to an agent that was killed must not kill the tests.
        _ = fcntl(input.fileHandleForWriting.fileDescriptor, F_SETNOSIGPIPE, 1)
        output.fileHandleForReading.readabilityHandler = { [weak self] handle in
            let chunk = handle.availableData
            guard !chunk.isEmpty, let self else { return handle.readabilityHandler = nil }
            splitter.withLock { $0.append(chunk) }.forEach(read)
        }
        try process.run()
        let hello: JSON = ["protocolVersion": "2025-06-18", "capabilities": [:], "clientInfo": ["name": .string(name), "version": "1"]]
        _ = try await reply(to: request("initialize", hello))
        send(["jsonrpc": "2.0", "method": "notifications/initialized"])
    }

    // MARK: Calls

    /// Sends the call and does not wait. Its answer: `answer(to:)`.
    func begin(_ tool: String, _ args: JSON = [:]) -> Int {
        request("tools/call", ["name": .string(tool), "arguments": args])
    }

    func call(_ tool: String, _ args: JSON = [:], within seconds: Double = 10) async throws -> Answer {
        try await answer(to: begin(tool, args), within: seconds)
    }

    func answer(to call: Int, within seconds: Double = 10) async throws -> Answer {
        let result = try await reply(to: call, within: seconds)
        let content = result["content"]?.array ?? []
        let text = content.first?["text"]?.string ?? ""
        let picture = content.first { $0["type"] == "image" }?["data"]?.string.flatMap { Data(base64Encoded: $0) }
        let isError = result["isError"] == true
        return Answer(text: text, picture: picture.flatMap(NSBitmapImageRep.init(data:)),
                      code: isError ? text.split(separator: ":").first.map(String.init) : nil)
    }

    func cancel(_ call: Int) {
        send(["jsonrpc": "2.0", "method": "notifications/cancelled", "params": ["requestId": .number(Double(call))]])
    }

    func tools() async throws -> [JSON] { try await reply(to: request("tools/list", [:]))["tools"]?.array ?? [] }

    func isAnswered(_ call: Int) -> Bool { replies.withLock { $0[call] != nil } }

    /// In any answer that it has got so far.
    func hasRead(_ text: String) -> Bool { replies.withLock { $0.values.contains { "\($0)".contains(text) } } }

    // MARK: Its end

    var isRunning: Bool { process.isRunning }

    /// As a client ends it: closes stdin.
    func quit() async {
        try? input.fileHandleForWriting.close()
        await ends(within: 2)
        die()
        await ends(within: 2)
    }

    /// As a crash does it.
    func die() { if process.isRunning { kill(process.processIdentifier, SIGKILL) } }

    private func ends(within seconds: Double) async {
        let end = Date().addingTimeInterval(seconds)
        while process.isRunning, Date() < end { try? await Task.sleep(for: .milliseconds(5)) }
    }

    // MARK: JSON-RPC

    private func request(_ method: String, _ params: JSON) -> Int {
        lastRequest += 1
        send(["jsonrpc": "2.0", "id": .number(Double(lastRequest)), "method": .string(method), "params": params])
        return lastRequest
    }

    private func send(_ message: JSON) {
        guard let line = try? JSONEncoder().encode(message) else { return }
        try? input.fileHandleForWriting.write(contentsOf: line + Data("\n".utf8))
    }

    private func reply(to id: Int, within seconds: Double = 10) async throws -> JSON {
        let end = Date().addingTimeInterval(seconds)
        while true {
            if let reply = replies.withLock({ $0[id] }) {
                guard let result = reply["result"] else { throw Failure("refused: \(reply)") }
                return result
            }
            guard process.isRunning else { throw Failure("agent-mobile mcp ended before it answered") }
            guard Date() < end else { throw Failure("agent-mobile mcp did not answer within \(seconds) s") }
            try await Task.sleep(for: .milliseconds(5))
        }
    }

    private func read(_ line: Data) {
        guard let message = try? JSONDecoder().decode(JSON.self, from: line), message["jsonrpc"] == "2.0",
              let id = message["id"]?.number.flatMap({ Int(exactly: $0) }) else {
            return XCTFail("stdout has to be the protocol and nothing else: \(String(decoding: line, as: UTF8.self))")
        }
        let isSecond = replies.withLock { $0.updateValue(message, forKey: id) != nil }
        XCTAssertFalse(isSecond, "two answers to request \(id)")
    }
}
