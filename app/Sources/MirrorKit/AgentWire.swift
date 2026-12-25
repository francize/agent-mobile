import Foundation

// JSON lines between `agent-mobile mcp` and the app. See "应用的 socket" in docs/mcp.md.

/// The first line of an agent. Both names are what it says about itself, only for a person to compare.
public struct AgentHello: Equatable, Sendable {
    public var version: String
    public var client: String
    public var launcher: String

    public init(version: String, client: String, launcher: String) {
        self.version = version; self.client = client; self.launcher = launcher
    }
}

/// What goes back for one call.
public struct AgentAnswer: Equatable, Sendable {
    public var result: ToolResult
    /// JPEG. Only with a result that is not an error.
    public var image: Data?

    public init(_ result: ToolResult, image: Data? = nil) { self.result = result; self.image = image }

    static func failed(_ code: String, _ message: String, data: JSON? = nil) -> AgentAnswer {
        AgentAnswer(.failed(ToolError(code: code, message: message, data: data)))
    }
}

enum AgentMessage: Equatable {
    case hello(AgentHello)
    case call(id: UInt64, tool: String, args: JSON)
    case cancel(id: UInt64)
    /// Ignored, so that a newer agent can say more.
    case unknown

    /// Throws for anything that is not a message at all.
    static func decode(line: Data) throws -> AgentMessage {
        let line = try JSONDecoder().decode(AgentLine.self, from: line)
        switch line.t {
        case "hello":
            return .hello(AgentHello(version: line.version ?? "", client: AgentWords.oneLine(line.client, limit: 40),
                                     launcher: AgentWords.oneLine(line.launcher, limit: 40)))
        case "call":
            guard let id = line.id, let tool = line.tool else { throw CocoaError(.coderValueNotFound) }
            return .call(id: id, tool: tool, args: line.args ?? [:])
        case "cancel":
            guard let id = line.id else { throw CocoaError(.coderValueNotFound) }
            return .cancel(id: id)
        default:
            return .unknown
        }
    }
}

private struct AgentLine: Decodable {
    var t: String
    var version, client, launcher, tool: String?
    var id: UInt64?
    var args: JSON?
}

enum AgentReply {
    static let version = 1

    static func hello(version: String) -> Data {
        line(["t": "hello", "v": .number(Double(Self.version)), "version": .string(version)])
    }

    static func result(id: UInt64, _ answer: AgentAnswer) -> Data { line(Result(id: id, answer: answer)) }

    private static func line(_ fields: JSON) -> Data { line(fields as any Encodable) }

    private static func line(_ value: any Encodable) -> Data {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .withoutEscapingSlashes]
        // Only strings, booleans and finite numbers reach the encoder, so it cannot fail.
        var line = try! encoder.encode(value)
        line.append(0x0A)
        return line
    }

    private struct Image: Encodable {
        var mime = "image/jpeg"
        /// Written as base64.
        var data: Data
    }

    private struct Result: Encodable {
        var t = "result"
        var id: UInt64
        var ok: JSON?
        var text: String?
        var image: Image?
        var error: ToolError?

        init(id: UInt64, answer: AgentAnswer) {
            self.id = id
            switch answer.result {
            case .done(let value, let text):
                ok = value
                self.text = text
                image = answer.image.map { Image(data: $0) }
            case .failed(let error):
                self.error = error
            }
        }
    }
}

/// Text of an agent that a person gets to read. It must not look like something else.
public enum AgentWords {
    /// On top of one letter. A word needs up to three, and dozens would cover the lines and buttons below.
    private static let mostMarks = 3

    /// Without line breaks, control characters and marks that turn the direction of writing. Empty when nobody would see
    /// anything of it.
    public static func oneLine(_ text: String?, limit: Int) -> String {
        var (shown, room) = (String.UnicodeScalarView(), 0)
        for scalar in (text ?? "").unicodeScalars {
            if isMark(scalar) {
                room -= 1
                if room >= 0 { shown.append(scalar) }
            } else {
                room = isBlank(scalar) ? 0 : mostMarks
                shown.append(room == 0 ? " " : scalar)
            }
        }
        let words = String(shown).split(separator: " ").joined(separator: " ")
        return words.count > limit ? words.prefix(limit - 1) + "…" : words
    }

    private static func isMark(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.properties.generalCategory {
        case .nonspacingMark, .enclosingMark, .spacingMark: true
        default: false
        }
    }

    private static func isBlank(_ scalar: Unicode.Scalar) -> Bool {
        switch scalar.properties.generalCategory {
        case .control, .format, .lineSeparator, .paragraphSeparator, .spaceSeparator, .privateUse, .unassigned: true
        // The fillers of Korean are letters, and the empty pattern of Braille is a symbol.
        default: scalar.properties.isDefaultIgnorableCodePoint || scalar == "\u{2800}"
        }
    }
}
