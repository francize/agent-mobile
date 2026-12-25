import AppKit
import XCTest
@testable import AgentMobile
@testable import MirrorKit

extension AppModel {
    /// As if the person had stopped every agent that is connected, or this one: only then does the card come up.
    func wasStopped(_ id: Int? = nil) {
        for id in id.map({ [$0] }) ?? Array(agentClients.keys) { outside.stops[id] = 0 }
    }
}

/// An agent at the real socket, the real app model, and a scripted helper. For the tools that need more of the person
/// than the first consent.
class OutsideCase: AppTestCase {
    var agent: AgentClient!

    override func tearDown() async throws {
        agent?.hangUp(); agent = nil
        NSApp.accessibilitySetValue(false, forAttribute: Self.screenReader)
        try await super.tearDown()
    }

    /// Makes SwiftUI tell a screen reader what is in the window.
    private static let screenReader = NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface")

    /// `elements` finds something in it.
    func openReadableWindow() -> NSWindow {
        NSApp.accessibilitySetValue(true, forAttribute: Self.screenReader)
        return openWindow()
    }

    /// The agent is in and may act.
    func start(android: Bool = false, _ level: AgentLevel = .act) async throws {
        if android { set("FAKE_ANDROID", "alone") }
        try await launch(android ? "app" : "--demo")
        try await admit(level)
    }

    func admit(_ level: AgentLevel = .act) async throws {
        var found: AgentClient?
        // The file is there a moment before anybody listens.
        try await until("socket") { found = try? AgentClient(self.door); return found != nil }
        agent = try XCTUnwrap(found)
        agent.hello("claude-code")
        _ = try await agent.next()
        if level == .view { model.wasStopped() }
        agent.call("observe")
        if level == .view {
            try await until("card") { self.model.outside.state == .asking }
            model.tellOutside(.allow(level))
        }
        let answer = try await agent.next()
        XCTAssertNotNil(answer["ok"])
    }

    func answer(_ tool: String, _ args: JSON = [:]) async throws -> JSON {
        agent.call(tool, text(args))
        return try await agent.next()
    }

    func text(_ args: JSON) -> String { String(decoding: try! JSONEncoder().encode(args), as: UTF8.self) }

    func passes(_ seconds: TimeInterval) {
        clock.pass(seconds)
        model.tellOutside(.tick)
    }

    func touchPicture() {
        _ = model.humanDown(at: .init(x: 0.5, y: 0.5))
        model.humanUp(at: .init(x: 0.5, y: 0.5))
    }

    // MARK: Cards

    /// Middle of the button that says this, in the window.
    func button(_ key: String, in window: NSWindow) async throws -> NSPoint {
        var place: CGRect?
        try await until("button \(L(key))") {
            place = self.elements(in: window).first {
                self.property($0, "Role") as? String == NSAccessibility.Role.button.rawValue && self.property($0, "Label") as? String == L(key)
            }.flatMap { self.property($0, "Frame") as? CGRect }
            return place != nil
        }
        let frame = try XCTUnwrap(place)
        return window.convertPoint(fromScreen: NSPoint(x: frame.midX, y: frame.midY))
    }

    func click(_ point: NSPoint, in window: NSWindow) {
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            window.sendEvent(NSEvent.mouseEvent(with: type, location: point, modifierFlags: [], timestamp: uptime(), windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!)
        }
    }

    /// What VoiceOver finds.
    func elements(in window: NSWindow) -> [NSObject] {
        func all(_ element: Any?) -> [NSObject] {
            guard let element = element as? NSObject else { return [] }
            return [element] + (property(element, "Children") as? [Any] ?? []).flatMap(all)
        }
        return all(window.contentView)
    }

    /// SwiftUI's own elements have the methods of `NSAccessibilityProtocol`, but do not say that they conform to it.
    func property(_ element: NSObject, _ name: String) -> Any? {
        element.responds(to: Selector("accessibility\(name)")) ? element.value(forKey: "accessibility\(name)") : nil
    }

    /// Arguments of the calls of one tool that reached the helper.
    func sent(_ tool: String) -> [JSON] {
        let lines = ((try? String(contentsOf: log, encoding: .utf8)) ?? "").split(separator: "\n")
        return lines.compactMap { try? JSONDecoder().decode(JSON.self, from: Data($0.utf8)) }
            .filter { $0["t"] == "agent.call" && $0["tool"] == .string(tool) }.compactMap { $0["args"] }
    }

    var steps: [String] {
        model.activity.entries.compactMap { if case .step = $0.kind { $0.kind.text } else { nil } }
    }

    func code(_ answer: JSON) -> String? { answer["error"]?["code"]?.string }
    func message(_ answer: JSON) -> String { answer["error"]?["message"]?.string ?? "" }

    /// A folder of the test, by its real path.
    func folder(_ name: String) throws -> URL {
        let folder = files.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return URL(fileURLWithPath: try XCTUnwrap(RealPath.of(folder.path)))
    }

    @discardableResult
    func write(_ text: String, _ name: String, in folder: URL) throws -> URL {
        let file = folder.appendingPathComponent(name)
        try text.write(to: file, atomically: true, encoding: .utf8)
        return file
    }
}
