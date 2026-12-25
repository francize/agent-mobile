import CoreGraphics
import CoreVideo
import Foundation
import MirrorKit

/// The places in the arguments of a tool that the agent took from a picture. The helper does not know their ids, but it
/// takes a point of one.
struct PicturePlaces {
    let words: ScreenText
    let frame: CVPixelBuffer

    static func areIn(_ args: JSON) -> Bool {
        switch args {
        case .array(let list): return list.contains(where: areIn)
        case .object(let fields): return id(args) != nil || fields.values.contains(where: areIn)
        default: return false
        }
    }

    private static func hasRef(_ args: JSON) -> Bool {
        switch args {
        case .array(let list): return list.contains(where: hasRef)
        case .object(let fields): return ref(args) != nil || fields.values.contains(where: hasRef)
        default: return false
        }
    }

    /// Whether the first thing that this does to the phone is a finger on words of a picture. Whatever changes the picture
    /// before that is somebody else.
    static func beginWithFinger(_ tool: String, _ args: JSON) -> Bool {
        begin(with: [.tap, .doubleTap, .longPress, .swipe], tool, args)
    }

    /// The same for a text. It may go in without a finger, so what it does itself looks like somebody else, too.
    static func beginWithText(_ tool: String, _ args: JSON) -> Bool { begin(with: [.typeText], tool, args) }

    private static func begin(with some: [AgentTool], _ tool: String, _ args: JSON) -> Bool {
        let first = args["steps"]?.array?.first
        let (tool, args) = (first?["tool"]?.string ?? tool, first?["args"] ?? args)
        return AgentTool(rawValue: tool).map(some.contains) == true && hasRef(args)
    }

    static func ref(_ place: JSON?) -> (id: String, ref: String)? {
        guard let place, let id = id(place), let ref = place["ref"]?.string else { return nil }
        return (id, ref)
    }

    /// Of an observation that came from a picture.
    private static func id(_ place: JSON) -> String? { place["observation_id"]?.string.flatMap { $0.hasPrefix("o") ? $0 : nil } }

    /// The arguments with a point for each ref. Throws a `ToolError` when the picture is another one now.
    func located(_ args: JSON) throws -> JSON {
        // The helper goes through a batch by itself, and nobody would see that a step before turned the page.
        if let step = (args["steps"]?.array ?? []).dropFirst().firstIndex(where: Self.hasRef) {
            throw ToolError.refInStep(step + 1)
        }
        return try located(args, as: "")
    }

    private func located(_ args: JSON, as name: String) throws -> JSON {
        switch args {
        case .array(let list): return .array(try list.map { try located($0, as: name) })
        case .object(let fields):
            if let id = Self.id(args) { return try point(args, id, as: name) }
            return .object(try fields.reduce(into: [:]) { $0[$1.key] = try located($1.value, as: $1.key) })
        default: return args
        }
    }

    private func point(_ place: JSON, _ id: String, as name: String) throws -> JSON {
        guard let ref = place["ref"]?.string else {
            try words.checkDirection(of: id, on: frame)
            return place
        }
        // The helper looks for these again and again, and it looks at the controls.
        if ["target", "until"].contains(name) { throw ToolError.onlyInThePicture }
        let point = try words.point(ref, of: id, on: frame)
        return ["observation_id": .string(id), "x": .number(point.x), "y": .number(point.y)]
    }
}

/// Whether the picture changed where the helper found no controls. It says where that is in `uncovered`, see docs/mcp.md.
struct PictureNews {
    private var changed: [JSON] = []
    /// These changed too, but they did so before anything was done. A video, for example.
    private var restless: [JSON] = []

    /// False for a batch in which something else comes first and changes the picture before that: a key, or a text for a
    /// field that needs no finger. Nobody knows in here which field does.
    static func beginsWithFinger(_ args: JSON) -> Bool {
        let steps = (args["steps"]?.array ?? []).compactMap { AgentTool(rawValue: $0["tool"]?.string ?? "") }
        guard let tool = steps.first(where: { !$0.onlyLooks }) else { return true }
        return [.tap, .tapText, .doubleTap, .longPress, .swipe, .draw, .scroll].contains(tool)
    }

    private init(_ areas: [JSON], _ before: FrameMoment, _ after: FrameMoment) {
        // A phone that shows the same thing sends no new frame.
        guard before.now !== after.now else { return }
        let boxes = areas.map { Self.box($0, of: after.now) }
        let isOther = PictureChange.between(before.now, after.now, in: boxes)
        guard isOther.contains(true) else { return }
        for (index, moved) in before.moved(in: boxes).enumerated() where isOther[index] {
            if moved { restless.append(areas[index]) } else { changed.append(areas[index]) }
        }
    }

    private static func box(_ area: JSON, of frame: CVPixelBuffer) -> CGRect {
        let (box, isUpright) = (CGRect(corners: area), CVPixelBufferGetHeight(frame) > CVPixelBufferGetWidth(frame))
        return isUpright ? box.intersection(PictureChange.belowStatusBar) : box
    }

    /// The result with the answer in place of the question. Compares pixels, so not on the main thread.
    static func told(in result: ToolResult, before: FrameMoment?, after: FrameMoment?) -> ToolResult {
        var result = result
        let isOneAction = result.isOneAction
        let areas = result.takeUncovered()
        let news = before.flatMap { before in after.map { PictureNews(areas, before, $0) } }
        let (sentence, changed) = (news?.sentence ?? "There was no picture to compare.", news?.changed ?? [])
        guard isOneAction else {
            // On a line of its own, or it would be read as what the last step did.
            let whole = result.adding("Over the whole batch: \(sentence)", after: "\n")
            return changed.isEmpty ? whole : whole.adding("It does not tell which step did it.")
        }
        if !changed.isEmpty { result.noteChange("The picture changed in \(list(changed))") }
        return result.adding(sentence)
    }

    private var sentence: String {
        if !changed.isEmpty { return "The picture did change where there are no controls: \(Self.list(changed))." }
        if !restless.isEmpty {
            return "The picture was moving before that already in \(Self.list(restless)), where there are no controls, so it "
                + "does not tell whether anything happened."
        }
        return "The picture did not change where there are no controls."
    }

    /// Left, top, right and bottom, as the helper writes them.
    private static func list(_ areas: [JSON]) -> String {
        areas.map { area in
            "(" + (area.array ?? []).map { String(format: "%g", $0.number ?? 0) }.joined(separator: ", ") + ")"
        }.joined(separator: " ")
    }
}

extension ToolResult {
    /// Whether an action in here, or in a step of a batch, leaves a question to the picture.
    var hasUncovered: Bool {
        var copy = self
        return !copy.takeUncovered().isEmpty
    }

    /// The steps of a batch that stopped are in its message. `done` has them only for `takeUncovered`.
    var forAgent: ToolResult {
        guard case .failed(var error) = self else { return self }
        error.data?["done"] = nil
        return .failed(error)
    }

    /// Another sentence for the agent.
    fileprivate func adding(_ sentence: String, after space: String = " ") -> ToolResult {
        switch self {
        case .done(let ok, let text): return .done(ok, text: text + space + sentence)
        case .failed(var error):
            error.message += space + sentence
            return .failed(error)
        }
    }

    /// Otherwise a batch, which has a result for every step.
    fileprivate var isOneAction: Bool { if case .done(let ok, _) = self { ok["uncovered"] != nil } else { false } }

    fileprivate mutating func noteChange(_ line: String) {
        guard case .done(var ok, let text) = self else { return }
        ok["changed"] = true
        ok["what"] = .array([.string(line)] + (ok["what"]?.array ?? []).prefix(9))
        self = .done(ok, text: text)
    }

    /// Of a batch that failed, the steps before that are in the data of the error.
    fileprivate mutating func takeUncovered() -> [JSON] {
        switch self {
        case .done(var ok, let text):
            defer { self = .done(ok, text: text) }
            return ok.takeUncovered()
        case .failed(var error):
            defer { self = .failed(error) }
            return error.data?.takeUncovered() ?? []
        }
    }
}

extension JSON {
    /// Takes it out of every action. An observation has `uncovered` too, for the agent, and keeps it.
    fileprivate mutating func takeUncovered() -> [JSON] {
        var found: [JSON] = []
        switch self {
        case .array(var list):
            for index in list.indices { found += list[index].takeUncovered() }
            self = .array(list)
        case .object(var fields):
            if fields["sent"] != nil { found = fields.removeValue(forKey: "uncovered")?.array ?? [] }
            for key in fields.keys { found += fields[key]?.takeUncovered() ?? [] }
            self = .object(fields)
        default: break
        }
        return found.reduce(into: []) { if !$0.contains($1) { $0.append($1) } }
    }
}

extension CGRect {
    /// Left, top, right and bottom.
    fileprivate init(corners: JSON) {
        let sides = (corners.array ?? []).compactMap(\.number)
        self = sides.count == 4 ? CGRect(x: sides[0], y: sides[1], width: sides[2] - sides[0], height: sides[3] - sides[1]) : .null
    }
}

extension ToolError {
    fileprivate static func refInStep(_ number: Int) -> ToolError {
        ToolError(code: "INVALID_ARGUMENT", message: "Step \(number) names words in the picture by their ref, and the "
            + "steps before it may change the picture, so nothing was done. Make that step a call of its own, or give it x and y "
            + "of the observation if the place stays the same.")
    }

    fileprivate static let onlyInThePicture = ToolError(
        code: "INVALID_ARGUMENT", message: "That ref names words in the picture, and this looks for controls, so nothing was "
            + "done. Call wait_for by itself to wait for words in the picture, or observe with source ocr after each step.")
}
