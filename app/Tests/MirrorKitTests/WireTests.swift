import XCTest
@testable import MirrorKit

/// Commands and events match docs/protocol-samples.jsonl, which the Rust side tests as well.
final class WireTests: XCTestCase {
    // MARK: Commands

    func testEveryCommandSampleIsProducedExactly() throws {
        let commands: [HelperCommand] = [
            .connect(udid: "X"), .disconnect, .pair(udid: "X"), .geometry(width: 1284, height: 2778),
            .touch(.down, x: 0.5, y: 0.25), .key(usage: 4, down: true), .button(.appSwitcher), .text("你好 👋"),
            .login, .loginCancel, .logout, .limits, .agentStart(width: 488, height: 1056), .agentStop,
            .agentText("open Settings"), .agentMic(true), .agentHalt, .agentPause, .agentResume,
            .agentResize(width: 1056, height: 488), .video(timestamp: 1_000_000_000, key: true, length: 5),
            .screenStart(id: "X"), .screenVirtual(id: "X"), .screenTarget(id: "X", turn: 3, action: "virtual"),
            .screenTarget(id: "X", turn: 4194308, action: "write:Test"),
            .screenTarget(id: "X", turn: 13631495, action: "write:草稿"),
            .screenStop, .screenGeometry(width: 720, height: 1600, turn: 3), .button(.back),
            .outsideStart(grant: 7, level: .act), .outsideVirtual(grant: 8, level: .act, turn: 6291457), .outsideStop,
            .outsideCall(id: 3, grant: 7, tool: "tap_text", args: ["text": "蓝牙"]),
            .installImage(udid: "X", folder: "/tmp/example/Restore", replace: true), .revealDeveloperMode(udid: "X"),
            .keyboard(id: "X", .check), .keyboard(id: "X", .install), .keyboard(id: "X", .remove),
        ]
        let samples = try ProtocolSamples.load("command")
        XCTAssertEqual(commands.count, samples.count)
        for (command, sample) in zip(commands, samples) {
            XCTAssertEqual(try object(command.encoded()), try object(sample), "\(command)")
        }
    }

    func testACommandIsOneLineWhateverTheText() throws {
        for text in ["", "a\nb\r\nc", "quote \" and \\ slash /", "\u{2028}\u{0}", String(repeating: "长", count: 50_000)] {
            let line = HelperCommand.text(text).encoded()
            XCTAssertEqual(line.last, 0x0A)
            XCTAssertEqual(line.filter { $0 == 0x0A }.count, 1)
            XCTAssertEqual(try object(line)["text"] as? String, text)
        }
    }

    func testLargestNumbersSurvive() throws {
        let line = HelperCommand.video(timestamp: .max, key: false, length: 16 * 1024 * 1024).encoded()
        XCTAssertEqual(try object(line)["ts"] as? UInt64, .max)
        XCTAssertEqual(try object(line)["key"] as? Bool, false)
    }

    func testATouchPhaseIsNeverLostToABadCoordinate() throws {
        let line = try object(HelperCommand.touch(.up, x: .nan, y: .infinity).encoded())
        XCTAssertEqual(line["phase"] as? String, "up")
        XCTAssertEqual(line["x"] as? Double, 0)
        XCTAssertEqual(line["y"] as? Double, 0)
    }

    // MARK: Events

    func testEveryEventSampleIsUnderstood() throws {
        let phone = Device(id: "X", platform: .ios, name: "Demo iPhone", model: "iPhone 14 Plus",
                           productType: "iPhone14,8", osVersion: "27.3", support: .supported, trust: .trusted)
        let events: [HelperEvent] = [
            .hello(protocolVersion: 1, version: "0.1.0", virtualScreen: true), .devices([phone]), .control(.connecting), .control(.ready),
            .control(.unavailable(.ddiMissing, detail: "no HID service")),
            .account(signedIn: true, email: "a@example.com", plan: "pro"),
            .account(signedIn: false, email: nil, plan: nil),
            .limits([LimitWindow(seconds: 18_000, used: 36.5, resetsAt: Date(timeIntervalSince1970: 1_800_000_000)),
                     LimitWindow(seconds: 604_800, used: 88, resetsAt: nil)]),
            .limits(nil),
            .login(.waiting(URL(string: "https://example.com/auth")!)), .session(.streaming), .session(.ready),
            .session(.closed(AgentError(code: .notAllowed, message: "HTTP 403"))), .accepted,
            .action(.scrollDown, .started), .safety(active: true), .agentTouch(.move, x: 0.5, y: 0.5),
            .keyframeNeeded, .mic(on: false, error: "no input device"), .micLevel(0.5),
            .screen(.connecting), .screen(.ready(socket: "/tmp/example/screen")),
            .screen(.unavailable(.deviceGone, detail: "device offline")), .pasteRefused,
            .virtualWait(turn: 13631489),
            .outsideResult(id: 3, grant: 7, .done(["sent": true, "changed": true], text: "Tapped “蓝牙” (switch). It is on.")),
            .outsideResult(id: 4, grant: 7, .failed(ToolError(code: "NOT_FOUND", message: "Nothing on the screen says that.", data: ["candidates": []]))),
            .outsideRevoked(grant: 7), .outsideTouch(grant: 7, .down, x: 0.5, y: 0.25),
            .imageInstalled(udid: "X", error: nil), .imageInstalled(udid: "X", error: .deviceGone),
            .developerModeRevealed(udid: "X", error: nil),
            .keyboard(id: "X", state: .missing, error: nil), .keyboard(id: "X", state: nil, error: .other),
        ]
        let samples = try ProtocolSamples.load("event")
        XCTAssertEqual(events.count, samples.count)
        for (event, sample) in zip(events, samples) {
            XCTAssertEqual(try HelperEvent.decode(line: sample), event)
        }
    }

    func testStatesWithoutASample() throws {
        XCTAssertEqual(try decode(#"{"t":"control","state":"closed"}"#), .control(.closed))
        XCTAssertEqual(try decode(#"{"t":"control","state":"unavailable","reason":"locked"}"#),
                       .control(.unavailable(.locked, detail: nil)))
        XCTAssertEqual(try decode(#"{"t":"skydive.login","state":"done"}"#), .login(.done))
        XCTAssertEqual(try decode(#"{"t":"skydive.login","state":"cancelled"}"#), .login(.cancelled))
        XCTAssertEqual(try decode(#"{"t":"skydive.login","state":"failed","error":"port in use"}"#),
                       .login(.failed("port in use")))
        XCTAssertEqual(try decode(#"{"t":"skydive.session","state":"connecting"}"#), .session(.connecting))
        XCTAssertEqual(try decode(#"{"t":"skydive.session","state":"paused"}"#), .session(.paused))
        XCTAssertEqual(try decode(#"{"t":"skydive.session","state":"closed"}"#), .session(.closed(nil)))
        XCTAssertEqual(try decode(#"{"t":"skydive.mic","on":true}"#), .mic(on: true, error: nil))
        XCTAssertEqual(try decode(#"{"t":"devices","devices":[]}"#), .devices([]))
        XCTAssertEqual(try decode(#"{"t":"screen","state":"closed"}"#), .screen(.closed))
    }

    func testANewerHelperIsTolerated() throws {
        XCTAssertEqual(try decode(#"{"t":"battery","level":3}"#), .unknown("battery"))
        XCTAssertEqual(try decode(#"{"t":"skydive.accepted","later":{"a":[1]}}"#), .accepted)
    }

    func testBrokenLinesThrow() {
        for line in ["", "x", "[]", "{}", #"{"t":1}"#, #"{"t":"hello"}"#, #"{"t":"control","state":"dancing"}"#,
                     #"{"t":"control","state":"unavailable"}"#, #"{"t":"skydive.action","name":"tap","status":"?"}"#,
                     #"{"t":"skydive.touch","phase":"move","x":"a","y":0}"#, #"{"t":"screen","state":"ready"}"#,
                     #"{"t":"agent.result","id":1,"grant":1}"#] {
            XCTAssertThrowsError(try decode(line), line)
        }
    }

    // MARK: Line splitting

    func testLinesSurviveEveryChunkSize() {
        let stream = Data("{\"a\":1}\n\n{\"b\":\"你好 👋\"}\n{\"c\":3}\npartial".utf8)
        let expected = ["{\"a\":1}", "{\"b\":\"你好 👋\"}", "{\"c\":3}"].map { Data($0.utf8) }
        for size in 1...stream.count {
            var splitter = WireLineSplitter()
            let chunks = stride(from: 0, to: stream.count, by: size).map { stream[$0..<min($0 + size, stream.count)] }
            XCTAssertEqual(chunks.flatMap { splitter.append(Data($0)) }, expected, "chunk size \(size)")
            XCTAssertEqual(splitter.append(Data(" end\n".utf8)), [Data("partial end".utf8)])
        }
    }

    private func decode(_ line: String) throws -> HelperEvent { try HelperEvent.decode(line: Data(line.utf8)) }

    private func object(_ line: Data) throws -> NSDictionary {
        try XCTUnwrap(JSONSerialization.jsonObject(with: line) as? NSDictionary)
    }
}

enum ProtocolSamples {
    /// The JSON of every sample in one direction ("command" or "event"), in file order.
    static func load(_ direction: String) throws -> [Data] {
        let app = URL(fileURLWithPath: #filePath)
            .deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let file = app.deletingLastPathComponent().appendingPathComponent("docs/protocol-samples.jsonl")
        return try String(contentsOf: file, encoding: .utf8).split(separator: "\n").compactMap { line in
            let sample = try JSONSerialization.jsonObject(with: Data(line.utf8)) as? [String: Any]
            guard sample?["dir"] as? String == direction, let json = sample?["json"] else { return nil }
            return try JSONSerialization.data(withJSONObject: json)
        }
    }
}
