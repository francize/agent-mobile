import AppKit
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// Everything but the phone is real: `agent-mobile mcp`, the app with its window, and `mirror-helper --simulate`. A test
/// is what an agent asks for and what a person does, and checks what the agent reads and what the window says:
///
///     try await openApp()
///     let agent = try await admitted()
///     try await inDemo(agent)
///     expect(try await agent.call("tap_text", ["text": "Count"]), says: "Count: 1")
///
/// docs/development.md describes the simulated phone. Its picture is drawn by the test and shows nothing of it.
@MainActor
class EndToEndCase: AppTestCase {
    /// What the person can press on the cards and in the strip.
    enum Choice: String {
        case refuse = "outside.card.refuse"
        case viewOnly = "outside.card.view"
        case act = "outside.card.act"
        case done = "outside.help.done"
        case goOn = "outside.continue"
        case install = "outside.install.yes"
        case remove = "outside.uninstall.yes"
        case stop = "bar.stop"
        case disconnect = "menu.disconnect"
    }

    /// For one test, whatever happens in it.
    private static let limit = 45.0
    /// Makes SwiftUI tell a screen reader what is in the window.
    private static let screenReader = NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface")

    private(set) var window: NSWindow!
    private var agents: [McpAgent] = []
    private var watchdog: Deadline?

    override func setUp() async throws {
        try await super.setUp()
        set("AGENT_MOBILE_HELPER", try Self.built("mirror-helper").path)
        // Never the app of the person.
        set("AGENT_MOBILE_MCP_OPEN", "/usr/bin/false")
        NSApp.accessibilitySetValue(true, forAttribute: Self.screenReader)
        watchdog = Deadline(after: Self.limit) { [weak self] in
            XCTFail("the test took longer than \(Self.limit) s")
            self?.agents.forEach { $0.die() }
        }
    }

    override func tearDown() async throws {
        watchdog = nil
        for agent in agents { await agent.quit() }
        agents = []
        if model != nil { await closeApp() }
        NSApp.accessibilitySetValue(false, forAttribute: Self.screenReader)
        try await super.tearDown()
        XCTAssertFalse(FileManager.default.fileExists(atPath: door), "the socket is left")
        XCTAssertEqual(Self.children("agent-mobile") + Self.children("mirror-helper"), [], "processes are left")
    }

    /// By `make tools`.
    private static func built(_ program: String) throws -> URL {
        let path = folder.appendingPathComponent("../../../target/debug/\(program)").standardizedFileURL
        guard FileManager.default.isExecutableFile(atPath: path.path) else { throw McpAgent.Failure("run `make tools` first") }
        return path
    }

    // MARK: The app

    /// Mirrors the simulated phone. `simulation`: which one and what is wrong with it, such as
    /// "platform=android,tree=busy".
    func openApp(_ simulation: String = "") async throws {
        set("AGENT_MOBILE_SIM", simulation)
        try await launch("--demo", live: false)
        try await until("phone") { !self.model.devices.isEmpty }
        // The app would first wait whether an iPhone comes as well.
        if let device = model.devices.first(where: { $0.platform == .android }) { model.connect(device.id) }
        try await until("ready") { self.model.control == .ready }
        window = openWindow()
        try await until("window") { self.model.screen?.window != nil && self.model.screen!.bounds.width > 100 }
    }

    func closeApp() async {
        window?.close()
        window = nil
        if !model.isShuttingDown { await withCheckedContinuation { done in model.shutDown { done.resume() } } }
    }

    /// As a crash does it.
    func killHelper() throws {
        kill(try XCTUnwrap(Self.children("mirror-helper").first), SIGKILL)
    }

    /// That the tests started and that still run.
    private static func children(_ program: String) -> [pid_t] {
        var all = [pid_t](repeating: 0, count: 1024)
        let count = proc_listchildpids(getpid(), &all, Int32(all.count * MemoryLayout<pid_t>.stride))
        return all.prefix(Int(max(0, count))).filter { pid in
            var name = [CChar](repeating: 0, count: 256)
            return proc_name(pid, &name, UInt32(name.count)) > 0 && String(cString: name) == program
        }
    }

    // MARK: Agents

    /// Has not asked for anything yet.
    func agent(_ name: String = "claude-code") async throws -> McpAgent {
        let agent = try await McpAgent(try Self.built("agent-mobile"), name: name)
        agents.append(agent)
        return agent
    }

    /// It has the phone. With `viewOnly` the person stopped it before, and now lets it look.
    func admitted(_ choice: Choice = .act, _ name: String = "claude-code") async throws -> McpAgent {
        let agent = try await agent(name)
        if choice != .act { try await stopped(agent) }
        let first = agent.begin("observe")
        if choice != .act { try await press(choice) }
        expect(try await agent.answer(to: first), says: "Observation")
        return agent
    }

    /// The person stopped it, and it has heard of that: its next call brings up the card.
    func stopped(_ agent: McpAgent) async throws {
        expect(try await agent.call("observe"), says: "Observation")
        try await press(.stop)
        expect(try await agent.call("observe"), "HUMAN_TAKEOVER", says: "pressed Stop")
        XCTAssertEqual(words(), "", "no card for the call that only hears of it")
    }

    /// Opens the app "Demo" on the phone, and there one of its pages.
    func inDemo(_ agent: McpAgent, _ page: String? = nil) async throws {
        for name in ["Demo", page].compactMap({ $0 }) { expect(try await agent.call("tap_text", ["text": .string(name)])) }
    }

    /// Puts its finger on the picture and keeps it there for ten seconds, unless somebody ends that. Returns the call.
    /// There is no button at that place: an iPhone cannot tell a finger that was taken away from a tap.
    func holding(_ agent: McpAgent) async throws -> Int {
        let look = try await agent.call("observe")
        let call = agent.begin("swipe", ["from": try look.spot(0.5, 0.75), "to": try look.spot(0.5, 0.4), "hold_ms": 10_000])
        try await until("finger") { self.agentTouches }
        return call
    }

    /// `code`: nil for an answer that is no error. `parts`: what the agent has to be able to read.
    func expect(_ answer: McpAgent.Answer, _ code: String? = nil, says parts: String..., file: StaticString = #filePath, line: UInt = #line) {
        XCTAssertEqual(answer.code, code, answer.text, file: file, line: line)
        for part in parts where !answer.text.contains(part) { XCTFail("“\(part)” is not in: \(answer.text)", file: file, line: line) }
    }

    // MARK: The person

    /// Finds the button by what it says, and clicks on it. Waits until it is there, and then as long as a button that
    /// allows something does not count yet.
    func press(_ choice: Choice) async throws {
        var place: CGRect?
        let find = { place = self.button(L(choice.rawValue)); return place != nil }
        try await until("button \(L(choice.rawValue))") { find() }
        try await Task.sleep(for: .seconds(AgreeButton.grace + 0.1))
        try await until("button \(L(choice.rawValue))") { find() }
        let middle = window.convertPoint(fromScreen: CGPoint(x: place!.midX, y: place!.midY))
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] { window.sendEvent(click(type, middle)) }
    }

    /// Clicks on the picture. The point is 0...1 of it.
    func touch(_ point: CGPoint = CGPoint(x: 0.5, y: 0.5), file: StaticString = #filePath, line: UInt = #line) {
        let screen = model.screen!, picture = screen.bounds.insetBy(dx: PhoneScreenNSView.slop, dy: PhoneScreenNSView.slop)
        let place = screen.convert(CGPoint(x: picture.minX + point.x * picture.width, y: picture.minY + point.y * picture.height), to: nil)
        XCTAssertIdentical(window.contentView?.hitTest(place), screen, "something covers the picture", file: file, line: line)
        // Straight to the view: this process is never the active app, and the window drops the click that activates it.
        screen.mouseDown(with: click(.leftMouseDown, place))
        screen.mouseUp(with: click(.leftMouseUp, place))
    }

    /// Moves the clock of the app. The one of the agent and the one of the phone go on as before.
    func pass(_ seconds: TimeInterval) {
        clock.pass(seconds)
        model.tellOutside(.tick)
    }

    private func click(_ type: NSEvent.EventType, _ place: CGPoint) -> NSEvent {
        NSEvent.mouseEvent(with: type, location: place, modifierFlags: [], timestamp: uptime(), windowNumber: window.windowNumber,
                           context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
    }

    // MARK: What the person sees

    /// The words of the card and of the strip. Empty when there is neither.
    func words() -> String {
        questions().flatMap(everything).flatMap { [property($0, "Label"), property($0, "Value")] }.compactMap { $0 as? String }.joined(separator: "\n")
    }

    /// The finger of the agent is on the picture.
    var agentTouches: Bool {
        let layers = model.screen?.layer?.sublayers?.first?.sublayers ?? []
        return layers.compactMap { $0 as? FingerLayer }.first?.opacity == 1
    }

    /// Only of the card and the strip: "Disconnect" is in the window more than once.
    private func button(_ title: String) -> CGRect? {
        let buttons = questions().flatMap(everything).filter { property($0, "Role") as? String == NSAccessibility.Role.button.rawValue }
        let button = buttons.first { property($0, "Label") as? String == title }
        return button.flatMap { property($0, "Frame") as? CGRect }
    }

    private func questions() -> [NSObject] {
        let names = [L("outside.a11y.card"), L("outside.a11y.strip")]
        return everything(in: window?.contentView).filter { names.contains(property($0, "Label") as? String ?? "") }
    }

    private func everything(in element: Any?) -> [NSObject] {
        guard let element = element as? NSObject else { return [] }
        return [element] + (property(element, "Children") as? [Any] ?? []).flatMap(everything)
    }

    /// SwiftUI's own elements have the methods of `NSAccessibilityProtocol`, but do not say that they conform to it.
    private func property(_ element: NSObject, _ name: String) -> Any? {
        element.responds(to: Selector("accessibility\(name)")) ? element.value(forKey: "accessibility\(name)") : nil
    }
}
