import Darwin
import Foundation
import os
import Testing
@testable import MirrorKit

/// A socket in a folder of its own, and what it said.
private final class Door: @unchecked Sendable {
    let folder = FileManager.default.temporaryDirectory.appendingPathComponent("am-\(UUID().uuidString.prefix(8))")
    let socket: AgentSocket
    private let heard = OSAllocatedUnfairLock(initialState: [AgentSocket.Event]())
    let time = OSAllocatedUnfairLock<TimeInterval>(initialState: 5)
    var path: String { folder.appendingPathComponent("s").path }

    init(limits: AgentSocketLimits = AgentSocketLimits(), folder: URL? = nil, answers: Bool = false) {
        let place = folder ?? self.folder
        let box = OSAllocatedUnfairLock<AgentSocket?>(initialState: nil)
        socket = AgentSocket(path: place.appendingPathComponent("s").path, version: "9.9", limits: limits,
                             clock: { [time] in time.withLock { $0 } }) { [heard] event in
            heard.withLock { $0.append(event) }
            guard answers, case .called(let connection, let id, let tool, _, _) = event else { return }
            box.withLock { $0 }?.answer(connection, id: id, AgentAnswer(.done(["tool": .string(tool)], text: "")))
        }
        box.withLock { $0 = socket }
    }

    deinit {
        socket.stop()
        try? FileManager.default.removeItem(at: folder)
    }

    var events: [AgentSocket.Event] { heard.withLock { $0 } }

    func open() async throws {
        socket.start()
        try await until { FileManager.default.fileExists(atPath: self.path) && (try? AgentClient(self.path)) != nil }
    }

    /// An agent that has said hello and got its answer.
    func agent(_ name: String = "claude-code") async throws -> AgentClient {
        let client = try AgentClient(path)
        client.hello(name)
        #expect(try await client.next()["version"] == "9.9")
        return client
    }
}

private func until(_ seconds: Double = 5, _ condition: () -> Bool) async throws {
    let end = Date().addingTimeInterval(seconds)
    while !condition() {
        guard Date() < end else { throw CancellationError() }
        try await Task.sleep(for: .milliseconds(5))
    }
}

@Suite struct AgentSocketTests {
    @Test func helloCallAndResultAreWhatTheContractSays() async throws {
        let door = Door()
        try await door.open()
        let client = try AgentClient(door.path)
        client.hello("claude-code", launcher: "Terminal")
        #expect(try await client.next() == ["t": "hello", "v": 1, "version": "9.9"])
        client.send(#"{"t":"call","id":7,"tool":"tap_text","args":{"text":"蓝牙"},"later":true}"#)
        try await until { door.events.count == 2 }
        guard case .opened(let id, let hello) = door.events[0] else { Issue.record("\(door.events)"); return }
        #expect(hello == AgentHello(version: "0.1.1", client: "claude-code", launcher: "Terminal"))
        #expect(door.events[1] == .called(id, id: 7, tool: "tap_text", args: ["text": "蓝牙"], at: 5))

        door.socket.answer(id, id: 7, AgentAnswer(.done(["sent": true], text: "Tapped"), image: Data([1, 2, 3])))
        #expect(try await client.next() == ["t": "result", "id": 7, "ok": ["sent": true], "text": "Tapped",
                                            "image": ["mime": "image/jpeg", "data": "AQID"]])
        client.send(#"{"t":"call","id":8,"tool":"tap_text"}"#)
        try await until { door.events.count == 3 }
        #expect(door.events[2] == .called(id, id: 8, tool: "tap_text", args: [:], at: 5))
        let error = ToolError(code: "NOT_FOUND", message: "No.", data: ["candidates": []])
        door.socket.answer(id, id: 8, AgentAnswer(.failed(error)))
        #expect(try await client.next() == ["t": "result", "id": 8, "error": ["code": "NOT_FOUND", "message": "No.", "data": ["candidates": []]]])
        client.hangUp()
        try await until { door.events.last == .closed(id) }
    }

    @Test func onlyTheUserMayOpenTheFile() async throws {
        let door = Door()
        try await door.open()
        let file = try FileManager.default.attributesOfItem(atPath: door.path)
        #expect(file[.posixPermissions] as? Int == 0o600)
        #expect(file[.type] as? FileAttributeType == .typeSocket)
        #expect(try FileManager.default.attributesOfItem(atPath: door.folder.path)[.posixPermissions] as? Int == 0o700)
    }

    @Test func callsOfOneConnectionComeOneByOne() async throws {
        let door = Door()
        try await door.open()
        let client = try await door.agent()
        for _ in 0..<3 { client.call("tap") }
        let other = try await door.agent("codex")
        other.call("observe")
        func calls() -> [UInt64] {
            door.events.compactMap { if case .called(1..., let id, "tap", _, _) = $0 { id } else { nil } }
        }
        try await until { door.events.contains { if case .called(_, _, "observe", _, _) = $0 { true } else { false } } }
        #expect(calls() == [1], "the other connection does not wait for this one")
        guard case .called(let id, _, _, _, _)? = door.events.first(where: { if case .called(_, _, "tap", _, _) = $0 { true } else { false } }) else { return }
        door.socket.answer(id, id: 2, AgentAnswer(.done([:], text: "")))
        door.socket.answer(id, id: 1, AgentAnswer(.done([:], text: "")))
        #expect(try await client.next()["id"] == 1, "nothing is answered before its turn")
        try await until { calls() == [1, 2] }
    }

    @Test func aCallThatStoodInLineSaysWhenItArrived() async throws {
        let door = Door()
        try await door.open()
        let client = try await door.agent()
        client.call("observe")
        client.call("tap")
        client.call("list_phones")
        client.send(#"{"t":"cancel","id":3}"#)
        try await until { door.events.count >= 2 }
        guard case .called(let id, _, _, _, _)? = door.events.last else { Issue.record("\(door.events)"); return }
        let other = try await door.agent("codex")   // by now the socket has read all of the first one
        other.call("observe")
        try await until { door.events.count == 4 }
        door.time.withLock { $0 = 60 }
        door.socket.answer(id, id: 1, AgentAnswer(.done([:], text: "")))
        try await until { door.events.count == 5 }
        #expect(door.events.last == .called(id, id: 2, tool: "tap", args: [:], at: 5))
        door.socket.answer(id, id: 2, AgentAnswer(.done([:], text: "")))
        client.call("observe")
        try await until { door.events.count == 6 }
        #expect(door.events.last == .called(id, id: 4, tool: "observe", args: [:], at: 60))
    }

    /// Otherwise the agent has to guess about a call that nobody began.
    @Test func quittingAnswersWhatStoodInLine() async throws {
        let door = Door()
        try await door.open()
        let client = try await door.agent()
        for _ in 0..<3 { client.call("tap") }
        let other = try await door.agent("codex")   // by now the socket has read all of the first one
        guard case .called(let id, _, _, _, _)? = door.events.first(where: { if case .called = $0 { true } else { false } }) else {
            Issue.record("\(door.events)"); return
        }
        door.socket.answer(id, id: 1, AgentAnswer(.done([:], text: "")))
        door.socket.stop()
        #expect(try await client.next()["ok"] != nil)
        for call in 2...3 {
            let answer = try await client.next()
            #expect(answer["id"] == .number(Double(call)))
            #expect(answer["error"]?["code"] == "HUMAN_TAKEOVER")
            #expect(answer["error"]?["message"]?.string?.contains("Nothing was done") == true)
        }
        other.hangUp()
    }

    @Test func cancellingFreesThePlaceOfTheCall() async throws {
        let door = Door()
        try await door.open()
        let client = try await door.agent()
        for _ in 0..<4 { client.call("tap") }
        client.send(#"{"t":"cancel","id":2}"#)
        client.send(#"{"t":"cancel","id":1}"#)
        client.send(#"{"t":"cancel","id":99}"#)
        try await until { door.events.count >= 4 }
        guard case .opened(let id, _) = try #require(door.events.first(where: { if case .opened = $0 { true } else { false } })) else { return }
        #expect(door.events.suffix(3) == [.called(id, id: 1, tool: "tap", args: [:], at: 5), .cancelled(id, id: 1),
                                          .called(id, id: 3, tool: "tap", args: [:], at: 5)], "the second one never ran")
        door.socket.answer(id, id: 1, AgentAnswer(.done([:], text: "late")))
        door.socket.answer(id, id: 3, AgentAnswer(.done([:], text: "")))
        #expect(try await client.next()["id"] == 3)
    }

    // MARK: The file

    @Test func aFileThatACrashLeftIsReplaced() async throws {
        let door = Door()
        try FileManager.default.createDirectory(at: door.folder, withIntermediateDirectories: true)
        let left = Darwin.socket(AF_UNIX, SOCK_STREAM, 0)
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: Array(door.path.utf8) + [0]) }
        withUnsafePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { _ = bind(left, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        close(left)
        #expect(FileManager.default.fileExists(atPath: door.path))
        try await door.open()
        _ = try await door.agent()
    }

    @Test func aRunningAppKeepsItsSocketAndTheNextOneTakesOverWhenItQuits() async throws {
        let first = Door()
        try await first.open()
        let agent = try await first.agent()
        var limits = AgentSocketLimits()
        limits.retry = 0.1
        let second = Door(limits: limits, folder: first.folder)
        second.socket.start()
        try await Task.sleep(for: .milliseconds(250))
        agent.call("tap")
        try await until { first.events.contains { if case .called = $0 { true } else { false } } }
        #expect(second.events.isEmpty)
        first.socket.stop()
        #expect(await agent.isHungUp())
        try await until { (try? AgentClient(first.path)) != nil }
        let later = try await first.agent()   // the same path, now answered by the second one
        later.call("observe")
        try await until { second.events.contains { if case .called(_, _, "observe", _, _) = $0 { true } else { false } } }
    }

    @Test func aFileThatIsNoSocketIsLeftAlone() async throws {
        let door = Door()
        try FileManager.default.createDirectory(at: door.folder, withIntermediateDirectories: true)
        try Data("mine".utf8).write(to: URL(fileURLWithPath: door.path))
        door.socket.start()
        door.socket.stop()
        #expect(try String(contentsOfFile: door.path, encoding: .utf8) == "mine")
    }

    @Test func stoppingRemovesTheFileButNotThatOfAnotherApp() async throws {
        let door = Door()
        try await door.open()
        door.socket.stop()
        #expect(!FileManager.default.fileExists(atPath: door.path))
        #expect(throws: AgentClient.Refused.self) { try AgentClient(door.path) }

        let old = Door()
        try await old.open()
        try FileManager.default.removeItem(atPath: old.path)
        let new = Door(folder: old.folder)
        new.socket.start()
        try await until { (try? AgentClient(old.path)) != nil }
        old.socket.stop()
        #expect(FileManager.default.fileExists(atPath: old.path))
    }

    @Test func demoAndTestsStayAwayFromTheSocketOfTheApp() throws {
        let real = try #require(AgentSocket.path(environment: [:], isDemo: false))
        #expect(real.hasSuffix("/Library/Application Support/AgentMobile/mcp.sock"))
        #expect(AgentSocket.path(environment: [:], isDemo: true) == nil)
        #expect(AgentSocket.path(environment: ["AGENT_MOBILE_MCP_SOCKET": ""], isDemo: true) == nil)
        for isDemo in [true, false] {
            #expect(AgentSocket.path(environment: ["AGENT_MOBILE_MCP_SOCKET": "/tmp/x"], isDemo: isDemo) == "/tmp/x")
        }
    }

    // MARK: Bad company

    @Test func whoeverSaysNothingIsShownOut() async throws {
        var limits = AgentSocketLimits()
        limits.greeting = 0.1
        let door = Door(limits: limits)
        try await door.open()
        let silent = try AgentClient(door.path)
        let polite = try await door.agent()
        #expect(await silent.isHungUp(2))
        #expect(await !polite.isHungUp(0.2))
        #expect(door.events.count == 1, "nobody hears of the silent one")
    }

    @Test(arguments: ["not json", "[]", #"{"id":1}"#, #"{"t":"call","id":1,"tool":"tap"}"#, #"{"t":"hello"}\#n{"t":"call","id":1}"#,
                      #"{"t":"hello"}\#n{"t":"call","id":"x","tool":"tap"}"#])
    func nonsenseEndsTheConnection(_ line: String) async throws {
        let door = Door()
        try await door.open()
        let client = try AgentClient(door.path)
        client.send(line)
        #expect(await client.isHungUp(2))
        _ = try await door.agent()
    }

    @Test func unknownMessagesAreIgnored() async throws {
        let door = Door()
        try await door.open()
        let client = try await door.agent()
        client.send(#"{"t":"weather","id":"sunny"}"#.replacingOccurrences(of: "\"sunny\"", with: "5"))
        client.hello("somebody else")
        client.call("tap")
        try await until { door.events.count == 2 }
    }

    @Test func aLineWithoutAnEndIsCutOff() async throws {
        var limits = AgentSocketLimits()
        limits.line = 100_000
        let door = Door(limits: limits)
        try await door.open()
        let client = try await door.agent()
        for _ in 0..<200 where client.send(String(repeating: "x", count: 1000).replacingOccurrences(of: "\n", with: "")) {
            if await client.isHungUp(0.005) { break }
        }
        #expect(await client.isHungUp(2))
        _ = try await door.agent()
    }

    @Test func aFloodOfCallsEndsOnlyThatConnection() async throws {
        let door = Door()
        try await door.open()
        let polite = try await door.agent("codex")
        let client = try await door.agent()
        for _ in 0..<200 { client.call("tap") }
        #expect(await client.isHungUp(2))
        #expect(door.events.count { if case .called = $0 { true } else { false } } == 1)
        polite.call("observe")
        try await until { door.events.contains { if case .called(_, _, "observe", _, _) = $0 { true } else { false } } }
    }

    @Test func thereIsRoomFor16() async throws {
        let door = Door()
        try await door.open()
        // The probe of `open` may still be on its way out.
        try await Task.sleep(for: .milliseconds(50))
        var clients: [AgentClient] = []
        for _ in 0..<16 { clients.append(try await door.agent()) }
        let late = try AgentClient(door.path)
        late.hello()
        #expect(await late.isHungUp(2))
        clients[0].hangUp()
        try await until { door.events.contains { if case .closed = $0 { true } else { false } } }
        _ = try await door.agent()
    }

    /// A picture is larger than what a socket holds at once.
    @Test func aSlowReaderGetsAllOfItAndHoldsUpNobody() async throws {
        let door = Door()
        try await door.open()
        let slow = try await door.agent()
        slow.call("observe")
        try await until { door.events.count == 2 }
        guard case .called(let id, _, _, _, _) = door.events[1] else { return }
        let picture = Data((0..<3_000_000).map { UInt8(truncatingIfNeeded: $0 &* 31) })
        door.socket.answer(id, id: 1, AgentAnswer(.done([:], text: ""), image: picture))
        let quick = try await door.agent("codex")
        quick.call("tap")
        try await until(1) { door.events.contains { if case .called(_, _, "tap", _, _) = $0 { true } else { false } } }
        try await Task.sleep(for: .milliseconds(100))
        let result = try await slow.next(10)
        #expect(Data(base64Encoded: result["image"]?["data"]?.string ?? "") == picture)
    }

    @Test func whoeverNeverReadsIsCutOff() async throws {
        var limits = AgentSocketLimits()
        limits.unsent = 1_000_000
        let door = Door(limits: limits)
        try await door.open()
        let client = try await door.agent()
        client.call("observe")
        try await until { door.events.count == 2 }
        guard case .called(let id, _, _, _, _) = door.events[1] else { return }
        door.socket.answer(id, id: 1, AgentAnswer(.done([:], text: ""), image: Data(count: 3_000_000)))
        try await until(2) { door.events.last == .closed(id) }
    }

    @Test func anAgentThatDiesWhileItIsAnsweredDoesNoHarm() async throws {
        let door = Door(answers: true)
        try await door.open()
        for _ in 0..<20 {
            let client = try await door.agent()
            client.call("tap")
            client.hangUp()
        }
        let last = try await door.agent()
        last.call("tap")
        #expect(try await last.next()["ok"]?["tool"] == "tap")
    }

    /// Or the app keeps somebody for ever who is not there.
    @Test func anAgentThatLeavesBeforeItIsGreetedIsOpenedAndThenClosed() async throws {
        let door = Door()
        try await door.open()
        let client = try AgentClient(door.path)
        door.time.withLock { _ in   // The socket asks for the time of each message, and waits here.
            client.hello()
            usleep(50_000)
            client.hangUp()
        }
        try await until { door.events.count == 2 }
        guard case .opened(let id, _) = door.events[0] else { Issue.record("\(door.events)"); return }
        #expect(door.events[1] == .closed(id))
    }

    // MARK: Words

    @Test func namesCannotPretendToBeSomethingElse() throws {
        let line = Data("{\"t\":\"hello\",\"client\":\"\\u202eedoc\\nAllow\\u0007 it \\u200b\",\"launcher\":\"\(String(repeating: "长", count: 90))\"}".utf8)
        guard case .hello(let hello) = try AgentMessage.decode(line: line) else { Issue.record("no hello"); return }
        #expect(hello.client == "edoc Allow it")
        #expect(hello.launcher.count == 40)
        #expect(try AgentMessage.decode(line: Data(#"{"t":"hello"}"#.utf8)) == .hello(AgentHello(version: "", client: "", launcher: "")))
    }

    /// Dozens of them on one letter run down over the lines and buttons below.
    @Test func marksDoNotGrowOutOfTheirLine() {
        for mark in ["\u{0301}", "\u{20DD}", "\u{0E47}"] {
            let grown = "Claude".map { "\($0)" + String(repeating: mark, count: 50) }.joined()
            let shown = AgentWords.oneLine(grown, limit: 40)
            #expect(shown.unicodeScalars.count <= 6 * 4, "\(shown.unicodeScalars.count)")
            #expect(shown.unicodeScalars.filter { $0.isASCII }.map(String.init).joined() == "Claude")
        }
        // Words that need them stay as they are: Vietnamese in single marks, Hebrew with vowels, Hindi, Thai and Tibetan.
        for word in ["Tiê\u{0301}ng Viê\u{0323}t".decomposedStringWithCanonicalMapping, "שָׁלוֹם", "क्षत्रिय हिन्दी", "ที่นี่", "བསྒྲུབས", "Café ❤️"] {
            #expect(AgentWords.oneLine(word, limit: 40).unicodeScalars.elementsEqual(word.unicodeScalars), "\(word)")
        }
    }

    /// Or the title of a card has an empty name in it and not “An agent”.
    @Test(arguments: ["\u{3164}", "\u{115F}\u{1160}", "\u{FFA0}", "\u{3000}", "\u{00A0}", "\u{2003}", "\u{2800}", "\u{034F}\u{034F}", "\u{FE0F}", "\u{0301}", " \u{200B} "])
    func aNameThatCannotBeSeenIsNone(_ name: String) {
        #expect(AgentWords.oneLine(name, limit: 40).isEmpty)
        #expect(AgentWords.oneLine("\(name)\(name)", limit: 40).isEmpty)
        #expect(AgentWords.oneLine("\(name) Basil", limit: 40) == "Basil")
    }
}
