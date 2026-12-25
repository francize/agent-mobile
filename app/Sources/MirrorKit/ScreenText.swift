import CoreVideo
import Vision
import os

/// Reads the words in a frame, on this Mac alone, for a screen that has no controls to read. It remembers the last few
/// readings, so that an agent can point at a word. One for each agent, and it is safe to use from any thread.
///
/// The first reading on a Mac takes up to a minute, while macOS prepares its models, and every call until then ends with
/// the time limit. `warmUp` gets that out of the way.
public final class ScreenText: Sendable {
    typealias Reader = @Sendable (VNRecognizeTextRequest, CVPixelBuffer) throws -> [TextLine]

    private static let remembered = 8
    /// A game fades to black and back between two scenes, and one reading may find nothing by mistake.
    private static let blankMoment = Duration.seconds(1)

    private struct Seen: Sendable {
        let observation: TextObservation
        let picture: PictureSample

        func piece(_ ref: String) throws -> TextObservation.Piece {
            if let piece = observation.pieces.first(where: { $0.ref == ref }) { return piece }
            throw ToolError.invalid("Observation \(observation.id) has no ref \(ref). Refs look like e5.")
        }
    }

    private struct State {
        var seen: [Seen] = []
        var last: Int
        var isWarm = false
        var secrets = SecretWords()
    }

    private let state: OSAllocatedUnfairLock<State>
    private let limit: TimeInterval
    private let read: Reader

    /// The first id is one that no earlier run of the app got to. An agent does not know that the app was started again,
    /// and may still use an old one.
    public convenience init() { self.init(limit: 5, after: Int(Date().timeIntervalSince1970) % 1_000_000) }

    init(limit: TimeInterval, after last: Int = 0, read: @escaping Reader = TextReading.withVision) {
        state = OSAllocatedUnfairLock(initialState: State(last: last))
        self.limit = limit
        self.read = read
    }

    /// Once, with an empty picture. macOS prepares as much for that as for one with words.
    public func warmUp() async {
        let isWarm = state.withLock { state in
            defer { state.isWarm = true }
            return state.isWarm
        }
        guard !isWarm, let frame = Self.emptyFrame() else { return }
        _ = try? await TextReading(frame, read).lines(within: limit)
    }

    private static func emptyFrame() -> CVPixelBuffer? {
        var frame: CVPixelBuffer?
        CVPixelBufferCreate(nil, 64, 64, kCVPixelFormatType_32BGRA, nil, &frame)
        return frame
    }

    /// After somebody else had the phone. What was seen before is worth nothing, and its ids do not come again.
    public func forget() { state.withLock { $0.seen = [] } }

    /// Whatever is recognized from now on shows dots in its place. The picture itself still shows it.
    public func hide(_ secret: String) { state.withLock { $0.secrets.add(secret) } }

    /// With the consent of the person.
    public func forgetSecrets() { state.withLock { $0.secrets = SecretWords() } }

    /// Throws a `ToolError` after five seconds at the latest, waiting for another reading included. A cancelled task
    /// gets a `CancellationError` at once.
    public func observe(_ frame: CVPixelBuffer) async throws -> TextObservation {
        guard let picture = PictureSample(frame) else { throw ToolError.noWords }
        return keep(picture, try await lines(frame))
    }

    /// For somebody who looks again and again until these words are there, or gone. Nil: not yet. That is not remembered,
    /// or it would soon push out what the agent saw and still points at. `next` gives the newest frame: a picture without
    /// any words shows that they are gone only when it has none a moment later either.
    public func observe(_ frame: CVPixelBuffer, once words: String, areGone: Bool,
                        next: () async -> CVPixelBuffer?) async throws -> TextObservation? {
        var (frame, seen) = (frame, try await lines(frame))
        if areGone, seen.isEmpty {
            try await Task.sleep(for: Self.blankMoment)
            if let later = await next() { frame = later }
            seen = try await lines(frame)
        }
        guard let picture = PictureSample(frame) else { throw ToolError.noWords }
        return seen.contains { $0.says(words) } == areGone ? nil : keep(picture, seen)
    }

    private func lines(_ frame: CVPixelBuffer) async throws -> [TextLine] {
        let lines = TextLine.inReadingOrder(try await TextReading(frame, read).lines(within: limit))
        return state.withLock { $0.secrets }.hide(lines)
    }

    /// Only an id, for an agent that looks at the picture itself and names a point in it.
    public func keep(_ frame: CVPixelBuffer) async throws -> TextObservation {
        guard let picture = PictureSample(frame) else { throw ToolError.noWords }
        return keep(picture, [])
    }

    private func keep(_ picture: PictureSample, _ lines: [TextLine]) -> TextObservation {
        state.withLock { state in
            state.last += 1
            let observation = TextObservation(id: "o\(state.last)", width: picture.width, height: picture.height,
                                              lines: lines)
            state.seen = state.seen.suffix(Self.remembered - 1) + [Seen(observation: observation, picture: picture)]
            return observation
        }
    }

    /// Where to tap for a ref, or a `ToolError`. `frame` is the picture of now: a ref is worth nothing once it changed.
    public func point(_ ref: String, of id: String, on frame: CVPixelBuffer) throws -> CGPoint {
        let seen = try seen(id)
        let piece = try seen.piece(ref)
        let now = try sample(frame, asIn: seen)
        guard Self.whatMatters(to: piece).allSatisfy(now.difference(from: seen.picture).isStill) else {
            throw ToolError.changed(id)
        }
        return piece.tapPoint
    }

    /// What a ref says, wherever it is now.
    public func label(_ ref: String, of id: String) throws -> String {
        let label = try seen(id).piece(ref).label
        return state.withLock { $0.secrets }.hide(label)
    }

    /// For a bare point of an observation, which only turning the phone makes worthless.
    public func checkDirection(of id: String, on frame: CVPixelBuffer) throws {
        guard try seen(id).picture.fits(frame) else { throw ToolError.turned(id) }
    }

    private func seen(_ id: String) throws -> Seen {
        let (seen, last) = state.withLock { state in (state.seen.first { $0.observation.id == id }, state.last) }
        if let seen { return seen }
        guard let number = Int(id.dropFirst()), id == "o\(number)", number > 0, number <= last else {
            throw ToolError.invalid("There is no observation \(id). Use an observation_id that observe gave.")
        }
        throw ToolError.forgotten(id)
    }

    private func sample(_ frame: CVPixelBuffer, asIn seen: Seen) throws -> PictureSample {
        guard let now = PictureSample(frame), now.fits(seen.picture) else { throw ToolError.turned(seen.observation.id) }
        return now
    }
}

// MARK: - What may change

extension ScreenText {
    /// The box of the words only for something in the status bar. Elsewhere it would cut a cursor next to them in two.
    private static func whatMatters(to piece: TextObservation.Piece) -> [CGRect] {
        let page = PictureChange.belowStatusBar
        return piece.box.minY < page.minY ? [page, piece.box] : [page]
    }
}

extension ToolError {
    fileprivate static func invalid(_ message: String) -> ToolError {
        ToolError(code: "INVALID_ARGUMENT", message: message)
    }

    fileprivate static func changed(_ id: String) -> ToolError {
        ToolError(code: "STALE_REF", message: "The picture is not the one of \(id) any more, so its refs mean nothing and "
            + "nothing was done. Call observe again. If the picture never stands still, tap a point (x, y) of the latest "
            + "observation instead of a ref.")
    }

    fileprivate static func forgotten(_ id: String) -> ToolError {
        ToolError(code: "STALE_REF", message: "Observation \(id) is not remembered any more, so nothing was done. Only the last "
            + "few are, and none from before a person had the phone, its connection broke or AgentMobile was started again. "
            + "Call observe again.")
    }

    fileprivate static func turned(_ id: String) -> ToolError {
        ToolError(code: "STALE_REF", message: "The phone was turned after \(id), so its positions are somewhere else now "
            + "and nothing was done. Call observe again.")
    }

    fileprivate static let tookTooLong = ToolError(
        code: "TIMEOUT", message: "The words in the picture were not recognized within 5 seconds. The very first time takes "
            + "up to a minute, while macOS prepares for it. Wait a little and call observe again, or call it with image "
            + "true to look at the picture yourself.")

    fileprivate static let noWords = ToolError(
        code: "UNSUPPORTED", message: "This Mac could not look for words in the picture. Call observe with image true to "
            + "look at it yourself.")
}

// MARK: - Observation

/// The words of one frame.
public struct TextObservation: Equatable, Sendable {
    public struct Piece: Equatable, Sendable {
        public let ref: String
        public let label: String
        /// Fractions of the picture, with the origin at the top left.
        public let box: CGRect
        public var tapPoint: CGPoint { CGPoint(x: box.midX, y: box.midY) }
    }

    public let id: String
    public let width: Int
    public let height: Int
    /// From the top to the bottom, and in one row from the left to the right.
    public let pieces: [Piece]

    init(id: String, width: Int, height: Int, lines: [TextLine]) {
        (self.id, self.width, self.height) = (id, width, height)
        pieces = TextLine.inReadingOrder(lines).enumerated().map { index, line in
            Piece(ref: "e\(index + 1)", label: line.text, box: line.box)
        }
    }

    /// The `Observation` of docs/mcp.md, and what the agent reads of it. A picture does not say which app it shows.
    /// `reason`: why there are no controls instead, if the agent did not ask for this. `hasImage`: the picture goes along.
    public func result(because reason: String? = nil, hasImage: Bool = false) -> ToolResult {
        .done([
            "observation_id": .string(id),
            "source": "ocr",
            "complete": true,
            "screen": screen,
            "elements": .array(pieces.map(Self.element)),
            "uncovered": [],
        ], text: text(because: reason, hasImage))
    }

    /// For an agent that looks at the picture itself.
    public static let howToPoint = "With this observation_id you can tap a point of the attached picture. Points are fractions "
        + "of it, 0,0 is its left top corner and 1,1 its right bottom corner."

    /// "Observation o1: portrait, 1284 x 2778"
    public var title: String { "Observation \(id): \(direction), \(width) x \(height)" }

    public var screen: JSON {
        ["width": .number(Double(width)), "height": .number(Double(height)), "orientation": .string(direction)]
    }

    private var direction: String { width > height ? "landscape" : "portrait" }

    private func text(because reason: String?, _ hasImage: Bool) -> String {
        let head = "\(title), words recognized in the picture\(reason.map { ", because \($0)" } ?? "")."
        guard !pieces.isEmpty else {
            return "\(head) There were none. \(hasImage ? Self.howToPoint : "Call observe with image true to look at it yourself.")"
        }
        let lines = pieces.map { piece in
            "\(piece.ref) “\(piece.label)” (\(Self.short(piece.tapPoint.x)), \(Self.short(piece.tapPoint.y)))"
        }
        return ([head + " Some may be wrong or missing. Each piece with its ref and the point to tap:"] + lines)
            .joined(separator: "\n")
    }

    private static func element(_ piece: Piece) -> JSON {
        let (box, point) = (piece.box, piece.tapPoint)
        func numbers(_ values: [Double]) -> JSON { .array(values.map { .number(short($0)) }) }
        return ["ref": .string(piece.ref), "label": .string(piece.label),
                "box": numbers([box.minX, box.minY, box.maxX, box.maxY]), "tap_point": numbers([point.x, point.y])]
    }

    /// Finer than a finger.
    private static func short(_ fraction: Double) -> Double { (fraction * 1000).rounded() / 1000 }
}

// MARK: - Recognition

/// Words that stand next to each other, as they were recognised.
struct TextLine: Equatable, Sendable {
    let text: String
    let box: CGRect

    /// However it is spaced and written.
    func says(_ words: String) -> Bool { Self.plain(text) == Self.plain(words) }

    private static func plain(_ text: String) -> String {
        text.filter { !$0.isWhitespace }.folding(options: [.caseInsensitive, .widthInsensitive], locale: nil)
    }

    static func inReadingOrder(_ lines: [TextLine]) -> [TextLine] {
        var rows: [[TextLine]] = []
        for line in lines.sorted(by: { $0.box.midY < $1.box.midY }) {
            if let first = rows.last?.first, line.isInRow(of: first) {
                rows[rows.count - 1].append(line)
            } else {
                rows.append([line])
            }
        }
        return rows.flatMap { $0.sorted { $0.box.minX < $1.box.minX } }
    }

    private func isInRow(of other: TextLine) -> Bool {
        abs(box.midY - other.box.midY) < min(box.height, other.box.height) / 2
    }
}

/// One frame on its way through Vision. The words, the time limit or a caller who went away ends it, whatever is first.
private final class TextReading: @unchecked Sendable {
    /// One for the whole app, so that two agents cannot make the Mac do this twice at a time.
    private static let queue = DispatchQueue(label: "mirror.text", qos: .userInitiated)

    private struct State {
        var result: Result<[TextLine], Error>?
        var caller: CheckedContinuation<[TextLine], Error>?
    }

    private let frame: CVPixelBuffer
    private let read: ScreenText.Reader
    private let request = VNRecognizeTextRequest()
    private let state = OSAllocatedUnfairLock(uncheckedState: State())

    init(_ frame: CVPixelBuffer, _ read: @escaping ScreenText.Reader) {
        (self.frame, self.read) = (frame, read)
    }

    func lines(within limit: TimeInterval) async throws -> [TextLine] {
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { caller in
                answer(caller)
                Self.queue.async { self.run() }
                DispatchQueue.global(qos: .userInitiated).asyncAfter(deadline: .now() + limit) { [weak self] in
                    self?.end(.failure(ToolError.tookTooLong))
                }
            }
        } onCancel: {
            end(.failure(CancellationError()))
            // Not after the time limit: the first use on a Mac takes that long, and has to come to an end at some time.
            request.cancel()
        }
    }

    private func run() {
        // Nobody waits any more for what ended in the queue.
        guard state.withLockUnchecked({ $0.result == nil }) else { return }
        end(Result { try read(request, frame) }.mapError { _ in ToolError.noWords })
    }

    /// At once when the task was cancelled before it began to wait.
    private func answer(_ caller: CheckedContinuation<[TextLine], Error>) {
        let result = state.withLockUnchecked { state in
            if state.result == nil { state.caller = caller }
            return state.result
        }
        if let result { caller.resume(with: result) }
    }

    private func end(_ result: Result<[TextLine], Error>) {
        let caller: CheckedContinuation<[TextLine], Error>? = state.withLockUnchecked { state in
            guard state.result == nil else { return nil }
            state.result = result
            defer { state.caller = nil }
            return state.caller
        }
        caller?.resume(with: result)
    }

    static let withVision: ScreenText.Reader = { request, frame in
        request.recognitionLevel = .accurate
        // Chinese has to be first. With English first, Vision takes Chinese words for noise.
        request.recognitionLanguages = ["zh-Hans", "en-US"]
        // Names and codes on a screen are in no dictionary.
        request.usesLanguageCorrection = false
        try VNImageRequestHandler(cvPixelBuffer: frame).perform([request])
        return (request.results ?? []).compactMap { found in
            guard let text = found.topCandidates(1).first?.string, !text.isEmpty else { return nil }
            let box = found.boundingBox.intersection(CGRect(x: 0, y: 0, width: 1, height: 1))
            guard !box.isNull else { return nil }
            // Vision counts from the bottom.
            return TextLine(text: text, box: CGRect(x: box.minX, y: 1 - box.maxY, width: box.width, height: box.height))
        }
    }
}
