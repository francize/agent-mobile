import Foundation

// JSON lines of docs/protocol.md. Protocol.swift holds the types, this file only the encoding.

extension HelperCommand {
    /// One JSON object and its newline.
    public func encoded() -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        // Only strings, integers and finite numbers reach the encoder, so it cannot fail.
        var line = try! encoder.encode(WireLine(command: self))
        line.append(0x0A)
        return line
    }
}

/// JSON has no NaN. A phase must still reach the helper, or a finger could stay down.
private func finite(_ value: Double) -> Double { value.isFinite ? value : 0 }

private struct WireLine: Encodable {
    let command: HelperCommand

    func encode(to encoder: Encoder) throws {
        if case .outsideCall(let id, let grant, let tool, let args) = command {
            return try WireCall(id: id, grant: grant, tool: tool, args: args).encode(to: encoder)
        }
        try WireCommand(command).encode(to: encoder)
    }
}

/// Its `id` is a number. Elsewhere it is that of a phone.
private struct WireCall: Encodable {
    var t = "agent.call"
    var id: UInt64
    var grant: UInt64
    var tool: String
    var args: JSON
}

/// Every field any other command uses. Absent ones are left out of the JSON.
private struct WireCommand: Encodable {
    var t: String
    var udid: String?
    var id: String?
    var turn: Int?
    var action: String?
    var w: Int?
    var h: Int?
    var phase: TouchPhase?
    var x: Double?
    var y: Double?
    var usage: UInt16?
    var down: Bool?
    var name: PhoneButton?
    var text: String?
    var on: Bool?
    var ts: UInt64?
    var key: Bool?
    var len: Int?
    var grant: UInt64?
    var level: AgentLevel?
    var dir: String?
    var replace: Bool?

    init(_ command: HelperCommand) {
        switch command {
        case .connect(let udid): t = "connect"; self.udid = udid
        case .disconnect: t = "disconnect"
        case .pair(let udid): t = "pair"; self.udid = udid
        case .installImage(let udid, let folder, let replace):
            t = "image.install"; self.udid = udid; dir = folder; self.replace = replace
        case .revealDeveloperMode(let udid): t = "developer_mode.reveal"; self.udid = udid
        case .geometry(let width, let height): t = "geometry"; w = width; h = height
        case .touch(let phase, let x, let y): t = "touch"; self.phase = phase; self.x = finite(x); self.y = finite(y)
        case .key(let usage, let down): t = "key"; self.usage = usage; self.down = down
        case .button(let button): t = "button"; name = button
        case .text(let text): t = "text"; self.text = text
        case .login: t = "skydive.login"
        case .loginCancel: t = "skydive.login_cancel"
        case .logout: t = "skydive.logout"
        case .limits: t = "skydive.limits"
        case .agentStart(let width, let height): t = "skydive.start"; w = width; h = height
        case .agentStop: t = "skydive.stop"
        case .agentText(let text): t = "skydive.text"; self.text = text
        case .agentMic(let on): t = "skydive.mic"; self.on = on
        case .agentHalt: t = "skydive.halt"
        case .agentPause: t = "skydive.pause"
        case .agentResume: t = "skydive.resume"
        case .agentResize(let width, let height): t = "skydive.resize"; w = width; h = height
        case .video(let timestamp, let key, let length): t = "video"; ts = timestamp; self.key = key; len = length
        case .outsideVirtual(let grant, let level, let turn):
            t = "agent.virtual"; self.grant = grant; self.level = level; self.turn = turn
        case .outsideStart(let grant, let level): t = "agent.start"; self.grant = grant; self.level = level
        case .outsideStop: t = "agent.stop"
        case .outsideCall: t = "agent.call"
        case .screenStart(let id): t = "screen.start"; self.id = id
        case .screenVirtual(let id): t = "screen.virtual"; self.id = id
        case .screenTarget(let id, let turn, let action):
            t = "screen.target"; self.id = id; self.turn = turn; self.action = action
        case .screenStop: t = "screen.stop"
        case .screenGeometry(let width, let height, let turn):
            t = "screen.geometry"; w = width; h = height; self.turn = turn
        case .keyboard(let id, let action): t = "keyboard"; self.id = id; self.action = action.rawValue
        }
    }
}

extension HelperEvent {
    /// Throws for malformed JSON, a missing field or an unknown enum value. An unknown `t` is `.unknown`.
    public static func decode(line: Data) throws -> HelperEvent {
        try JSONDecoder().decode(WireEvent.self, from: line).event
    }
}

private struct WireEvent: Decodable {
    enum Key: String, CodingKey {
        case t, `protocol`, version, devices, state, reason, detail, email, plan, url, error, code
        case turn, name, status, active, phase, x, y, on, rms, windows, socket, udid, id, grant, ok, text
        case virtualScreen = "virtual_screen"
        case signedIn = "signed_in"
    }

    let event: HelperEvent

    init(from decoder: Decoder) throws {
        let line = try decoder.container(keyedBy: Key.self)
        let type = try line.decode(String.self, forKey: .t)
        switch type {
        case "hello":
            event = .hello(protocolVersion: try line.decode(Int.self, forKey: .protocol),
                           version: try line.decode(String.self, forKey: .version),
                           virtualScreen: try line.decodeIfPresent(Bool.self, forKey: .virtualScreen) ?? false)
        case "devices":
            event = .devices(try line.decode([Device].self, forKey: .devices))
        case "control":
            event = .control(try Self.control(line))
        case "image.install":
            event = .imageInstalled(udid: try line.decode(String.self, forKey: .udid),
                                    error: try line.decodeIfPresent(SetupError.self, forKey: .error))
        case "developer_mode.reveal":
            event = .developerModeRevealed(udid: try line.decode(String.self, forKey: .udid),
                                           error: try line.decodeIfPresent(SetupError.self, forKey: .error))
        case "skydive.account":
            event = .account(signedIn: try line.decode(Bool.self, forKey: .signedIn),
                             email: try line.decodeIfPresent(String.self, forKey: .email),
                             plan: try line.decodeIfPresent(String.self, forKey: .plan))
        case "skydive.limits":
            event = .limits(try line.decodeIfPresent([LimitWindow].self, forKey: .windows))
        case "skydive.login":
            event = .login(try Self.login(line))
        case "skydive.session":
            event = .session(try Self.session(line))
        case "skydive.accepted":
            event = .accepted
        case "skydive.action":
            event = .action(try line.decode(AgentActionName.self, forKey: .name),
                            try line.decode(AgentActionStatus.self, forKey: .status))
        case "skydive.safety":
            event = .safety(active: try line.decode(Bool.self, forKey: .active))
        case "skydive.touch":
            event = .agentTouch(try line.decode(TouchPhase.self, forKey: .phase),
                                x: try line.decode(Double.self, forKey: .x),
                                y: try line.decode(Double.self, forKey: .y))
        case "skydive.keyframe":
            event = .keyframeNeeded
        case "skydive.mic":
            event = .mic(on: try line.decode(Bool.self, forKey: .on),
                         error: try line.decodeIfPresent(String.self, forKey: .error))
        case "skydive.level":
            event = .micLevel(try line.decode(Double.self, forKey: .rms))
        case "agent.result":
            event = .outsideResult(id: try line.decode(UInt64.self, forKey: .id),
                                   grant: try line.decode(UInt64.self, forKey: .grant), try Self.result(line))
        case "agent.revoked":
            event = .outsideRevoked(grant: try line.decode(UInt64.self, forKey: .grant))
        case "agent.touch":
            event = .outsideTouch(grant: try line.decode(UInt64.self, forKey: .grant),
                                  try line.decode(TouchPhase.self, forKey: .phase),
                                  x: try line.decode(Double.self, forKey: .x),
                                  y: try line.decode(Double.self, forKey: .y))
        case "screen":
            event = .screen(try Self.screen(line))
        case "screen.waiting":
            event = .virtualWait(turn: try line.decode(Int.self, forKey: .turn))
        case "paste.refused":
            event = .pasteRefused
        case "keyboard":
            event = .keyboard(id: try line.decode(String.self, forKey: .id),
                              state: try line.decodeIfPresent(KeyboardState.self, forKey: .state),
                              error: try line.decodeIfPresent(SetupError.self, forKey: .error))
        default:
            event = .unknown(type)
        }
    }

    private typealias Line = KeyedDecodingContainer<Key>

    private static func control(_ line: Line) throws -> ControlState {
        switch try line.decode(String.self, forKey: .state) {
        case "connecting": return .connecting
        case "ready": return .ready
        case "closed": return .closed
        case "unavailable":
            return .unavailable(try line.decode(ControlUnavailable.self, forKey: .reason),
                                detail: try line.decodeIfPresent(String.self, forKey: .detail))
        case let other: throw unknownState(other, line)
        }
    }

    private static func screen(_ line: Line) throws -> AndroidScreenState {
        switch try line.decode(String.self, forKey: .state) {
        case "connecting": return .connecting
        case "ready": return .ready(socket: try line.decode(String.self, forKey: .socket))
        case "closed": return .closed
        case "unavailable":
            return .unavailable(try line.decode(ControlUnavailable.self, forKey: .reason),
                                detail: try line.decodeIfPresent(String.self, forKey: .detail))
        case let other: throw unknownState(other, line)
        }
    }

    private static func result(_ line: Line) throws -> ToolResult {
        if let error = try line.decodeIfPresent(ToolError.self, forKey: .error) { return .failed(error) }
        return .done(try line.decode(JSON.self, forKey: .ok),
                     text: try line.decodeIfPresent(String.self, forKey: .text) ?? "")
    }

    private static func login(_ line: Line) throws -> LoginEvent {
        switch try line.decode(String.self, forKey: .state) {
        case "waiting": return .waiting(try line.decode(URL.self, forKey: .url))
        case "done": return .done
        case "cancelled": return .cancelled
        case "failed": return .failed(try line.decodeIfPresent(String.self, forKey: .error) ?? "")
        case let other: throw unknownState(other, line)
        }
    }

    private static func session(_ line: Line) throws -> AgentSessionEvent {
        switch try line.decode(String.self, forKey: .state) {
        case "connecting": return .connecting
        case "streaming": return .streaming
        case "ready": return .ready
        case "paused": return .paused
        case "closed": return .closed(try closeReason(line))
        case let other: throw unknownState(other, line)
        }
    }

    private static func closeReason(_ line: Line) throws -> AgentError? {
        guard let code = try line.decodeIfPresent(AgentErrorCode.self, forKey: .code) else { return nil }
        return AgentError(code: code, message: try line.decodeIfPresent(String.self, forKey: .error) ?? "")
    }

    private static func unknownState(_ state: String, _ line: Line) -> DecodingError {
        .dataCorruptedError(forKey: .state, in: line, debugDescription: "unknown state \(state)")
    }
}

/// Reassembles lines from a byte stream that is cut at arbitrary places.
struct WireLineSplitter {
    private var partial = Data()

    /// Bytes of a line that has not ended yet.
    var pendingCount: Int { partial.count }

    mutating func append(_ chunk: Data) -> [Data] {
        var pieces = (partial + chunk).split(separator: 0x0A, omittingEmptySubsequences: false)
        partial = Data(pieces.removeLast())
        return pieces.filter { !$0.isEmpty }.map { Data($0) }
    }
}
