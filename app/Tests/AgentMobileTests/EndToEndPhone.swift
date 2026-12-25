import CoreMedia
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// The two kinds of simulated phones, and their picture. It is what the test shows: the helper does not draw.
extension EndToEndCase {
    enum Phone {
        case iPhone, android

        /// Upright, as the app gets it.
        var size: CGSize { self == .iPhone ? CGSize(width: 1170, height: 2532) : CGSize(width: 720, height: 1600) }
        var package: String { self == .iPhone ? "ipa" : "apk" }
    }

    /// `more`: words of docs/development.md, such as "install=ask".
    func openApp(_ phone: Phone, _ more: String = "") async throws {
        try await openApp([phone == .android ? "platform=android" : "", more].filter { !$0.isEmpty }.joined(separator: ","))
    }

    var phone: Phone { model.isAndroid ? .android : .iPhone }
    private var camera: FakeSource { model.isAndroid ? android : source }

    /// White, and what `draw` adds.
    func show(_ draw: (inout DrawnScreen) -> Void = { _ in }) throws {
        var screen = DrawnScreen(size: phone.size, scale: phone.size.width / 390)
        draw(&screen)
        try show(screen.frame())
    }

    private func show(_ frame: CVPixelBuffer) {
        camera.onFrame?(frame, CMTime(seconds: CACurrentMediaTime(), preferredTimescale: 1_000_000))
    }

    /// Bars that never stand still, until the task is cancelled. No picture comes again within twelve seconds.
    func playVideo() -> Task<Void, Error> {
        let bar = CGSize(width: phone.size.width / 7, height: phone.size.height)
        return Task { @MainActor in
            for index in 1... {
                try self.show { screen in
                    for place in 0..<7 where (index * 45) >> place & 1 == 1 {
                        screen.fill(CGRect(origin: CGPoint(x: CGFloat(place) * bar.width, y: 0), size: bar), .black)
                    }
                }
                try await Task.sleep(for: .milliseconds(100))
            }
        }
    }

    /// The first frame after the phone has turned.
    func turnPicture(landscape: Bool) {
        let size = landscape ? CGSize(width: phone.size.height, height: phone.size.width) : phone.size
        switch phone {
        case .iPhone: source.frame(Int(size.width), Int(size.height))
        case .android: android.frame(Int(size.width), Int(size.height), turn: landscape ? 1 : 0)
        }
    }
}

extension EndToEndCase {
    /// An app file as the simulated phones read it, in the folder of a project. Gives its path.
    func package(_ file: String, _ lines: String, for phone: Phone) throws -> String {
        let folder = files.appendingPathComponent("build")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let file = folder.appendingPathComponent("\(file).\(phone.package)")
        try lines.write(to: file, atomically: true, encoding: .utf8)
        return file.path
    }
}

/// What an agent takes out of an answer to go on with.
extension McpAgent.Answer {
    func found(_ pattern: String, in text: String? = nil) throws -> String {
        let text = text ?? self.text
        return try String(text[XCTUnwrap(text.range(of: pattern, options: .regularExpression), "no \(pattern) in \(text)")])
    }

    /// The first line that has all of these.
    func line(_ parts: String...) throws -> String {
        let line = text.components(separatedBy: "\n").first { line in parts.allSatisfy(line.contains) }
        return try XCTUnwrap(line, "no line with \(parts) in \(text)")
    }

    /// `Observation t7: …`, also at the end of a batch.
    func observation() throws -> JSON { .string(try found(#"(?<=Observation )[to]\d+(?=:)"#)) }

    /// The control of the first line that has all of these, as `at`, `into`, `from` and `to` take it.
    func ref(_ parts: String...) throws -> JSON {
        let controls = text.components(separatedBy: "\n").filter { $0.range(of: #"^e\d+ "#, options: .regularExpression) != nil }
        let control = controls.first { line in parts.allSatisfy(line.contains) }
        return try ["observation_id": observation(),
                    "ref": .string(found(#"^e\d+"#, in: XCTUnwrap(control, "no control with \(parts) in \(text)")))]
    }

    /// The first area without controls: `… (left, top, right, bottom): (0, 0.188, 1, 1). …`
    func uncovered() throws -> CGRect {
        let area = Self.numbers(in: try found(#"(?<=bottom\): \()[^)]*"#))
        return CGRect(x: area[0], y: area[1], width: area[2] - area[0], height: area[3] - area[1])
    }

    /// Of the screen, in pixels: `…, portrait, 1170 x 2532, …`
    func size() throws -> CGSize {
        let sides = Self.numbers(in: try found(#"\d+ x \d+"#))
        return CGSize(width: sides[0], height: sides[1])
    }

    /// To go on waiting for a person.
    func handoff() throws -> JSON { .string(try found("(?<=handoff_id “)[^”]+")) }

    static func numbers(in text: String) -> [Double] {
        text.components(separatedBy: CharacterSet(charactersIn: "0123456789.").inverted).compactMap(Double.init)
    }
}
