import SwiftUI
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// The way in for outside agents: what is copied, where it is offered, and that it fits.
final class McpTests: AppTestCase {
    private let places = [
        "/Applications/AgentMobile.app/Contents/Helpers/agent-mobile",
        "/Users/tester/My Apps/AgentMobile 2.app/Contents/Helpers/agent-mobile",
        "/Users/tester/it's \"mine\" $HOME `id` \\ & co; 应用/AgentMobile.app/Contents/Helpers/agent-mobile",
    ]

    /// Only the model and its clipboard. No helper runs.
    private func open() {
        model = AppModel(options: LaunchOptions(arguments: ["app"]), source: source, defaults: defaults, clipboard: clipboard,
                         output: OutputFolder(folder: files), android: android)
    }
    private func copied(_ client: McpClient, _ tool: String) throws -> String {
        model.copyMcp(client, tool: tool)
        return try XCTUnwrap(clipboard.string(forType: .string))
    }
    /// Runs the line in a real shell, where `claude` and `codex` only write down what they were given.
    private func words(_ line: String, shell: String) throws -> [String] {
        let programs = files.appendingPathComponent("bin")
        try FileManager.default.createDirectory(at: programs, withIntermediateDirectories: true)
        for name in ["claude", "codex"] {
            let program = programs.appendingPathComponent(name)
            try "#!/bin/sh\nprintf '%s\\n' \(name) \"$@\"\n".write(to: program, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: program.path)
        }
        let process = Process(), output = Pipe()
        process.executableURL = URL(fileURLWithPath: shell)
        process.arguments = ["-c", line]
        process.environment = ["PATH": programs.path, "HOME": files.path]
        process.standardOutput = output
        try process.run()
        let text = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0, line)
        return text.split(separator: "\n").map(String.init)
    }

    // MARK: What is copied

    func testTheCommandsReachTheClientsWholeInEveryShell() throws {
        open()
        for tool in places {
            let claude = try copied(.claudeCode, tool), codex = try copied(.codex, tool)
            for shell in ["/bin/zsh", "/bin/bash", "/bin/sh"] {
                XCTAssertEqual(try words(claude, shell: shell), ["claude", "mcp", "add", "--scope", "user", "agent-mobile", "--", tool, "mcp"])
                XCTAssertEqual(try words(codex, shell: shell), ["codex", "mcp", "add", "agent-mobile", "--", tool, "mcp"])
            }
        }
    }
    func testAnOrdinaryPathIsNotQuoted() throws {
        open()
        XCTAssertEqual(try copied(.codex, places[0]), "codex mcp add agent-mobile -- \(places[0]) mcp")
    }
    func testOtherClientsGetTheirJSON() throws {
        open()
        for tool in places {
            let text = try copied(.other, tool)
            let json = try XCTUnwrap(JSONSerialization.jsonObject(with: Data(text.utf8)) as? NSDictionary)
            XCTAssertEqual(json, ["mcpServers": ["agent-mobile": ["command": tool, "args": ["mcp"]]]])
        }
    }
    func testTheButtonSaysForAMomentThatItCopied() async throws {
        open()
        _ = try copied(.codex, places[0])
        XCTAssertEqual(model.copiedMcp, .codex)
        try await Task.sleep(for: .seconds(1))
        _ = try copied(.other, places[0])
        XCTAssertEqual(model.copiedMcp, .other, "one at a time")
        try await Task.sleep(for: .seconds(1.5))
        XCTAssertEqual(model.copiedMcp, .other, "its own moment, not the rest of the first")
        try await until("over", 3) { self.model.copiedMcp == nil }
    }

    // MARK: Where the tool is

    func testTheToolIsTheOneInsideTheApp() throws {
        let app = files.appendingPathComponent("My Apps/AgentMobile.app"), tool = app.appendingPathComponent("Contents/Helpers/agent-mobile")
        try FileManager.default.createDirectory(at: app, withIntermediateDirectories: true)
        XCTAssertEqual(McpTool.find(app: app, tool: tool), .ready(tool.path))
        XCTAssertEqual(McpTool.find(app: app, tool: nil), .missing)
    }
    func testAnAppFromARandomPlaceHasToMoveFirst() {
        let app = URL(fileURLWithPath: "/private/var/folders/zz/T/AppTranslocation/00000000-0000-0000-0000-000000000000/d/AgentMobile.app")
        XCTAssertEqual(McpTool.find(app: app, tool: app.appendingPathComponent("Contents/Helpers/agent-mobile")), .mustMove)
    }
    /// Real disk images, one like a download and one that can be written to.
    func testAnAppOnADiskImageHasToMoveFirst() throws {
        let content = files.appendingPathComponent("content")
        try FileManager.default.createDirectory(at: content.appendingPathComponent("AgentMobile.app"), withIntermediateDirectories: true)
        for format in ["UDZO", "UDRW"] {
            let image = files.appendingPathComponent("\(format).dmg"), volume = files.appendingPathComponent(format)
            try hdiutil("create", "-quiet", "-fs", "HFS+", "-format", format, "-srcfolder", content.path, image.path)
            try hdiutil("attach", "-quiet", "-nobrowse", "-noautoopen", "-mountpoint", volume.path, image.path)
            defer { try? hdiutil("detach", "-quiet", "-force", volume.path) }
            let app = volume.appendingPathComponent("AgentMobile.app")
            XCTAssertTrue(FileManager.default.fileExists(atPath: app.path))
            XCTAssertEqual(McpTool.find(app: app, tool: app), .mustMove, format)
        }
    }
    private func hdiutil(_ arguments: String...) throws {
        let process = try Process.run(URL(fileURLWithPath: "/usr/bin/hdiutil"), arguments: arguments)
        process.waitUntilExit()
        XCTAssertEqual(process.terminationStatus, 0, arguments.joined(separator: " "))
    }

    // MARK: The panel

    private var panels: Int { NSApp.windows.count { $0.isVisible && $0.className.contains("Popover") } }

    /// Between "Touch connecting" and "Live", and when a recording starts, the way in moves from More to MCP or back.
    func testThePanelStaysOpenWhileTheRowChanges() async throws {
        try await launch("--demo")
        let window = openWindow(Metrics.windowMin)
        defer { window.close() }
        model.control = .connecting
        try await Task.sleep(for: .milliseconds(300))
        let changes: [(String, () -> Void)] = [
            ("touch is ready", { self.model.control = .ready }),
            ("a recording starts", { self.model.toggleRecording() }),
            ("it stops", { self.model.toggleRecording() }),
            ("a large window", { window.setContentSize(Metrics.window) }),
            ("an agent connects", { self.model.outsideAgentName = "claude-code" }),
            ("the smallest window", { window.setContentSize(Metrics.windowMin); self.model.control = .connecting }),
        ]
        for (name, change) in changes {
            model.showsMcp = true
            try await until("open") { self.panels == 1 }
            change()
            try await Task.sleep(for: .milliseconds(500))
            XCTAssertTrue(model.showsMcp, name)
            XCTAssertEqual(panels, 1, name)
        }
        model.showsMcp = false
        try await until("closed") { self.panels == 0 }
    }

    // MARK: The row under the phone

    /// How far the row reaches beyond a stage of this width, in points.
    private func overflow(_ stage: CGFloat) throws -> CGFloat {
        let margin: CGFloat = 200
        let row = BottomSlot().environment(model).frame(width: stage, height: Metrics.slot).padding(.horizontal, margin)
        let host = NSHostingView(rootView: row.background(Color.blue).environment(\.colorScheme, .dark))
        host.frame.size = host.fittingSize
        host.layoutSubtreeIfNeeded()
        let picture = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
        host.cacheDisplay(in: host.bounds, to: picture)
        let scale = CGFloat(picture.pixelsWide) / host.bounds.width, middle = picture.pixelsHigh / 2
        let paper = try XCTUnwrap(picture.colorAt(x: 0, y: middle))
        let drawn = (0..<picture.pixelsWide).filter { picture.colorAt(x: $0, y: middle) != paper }
        let (first, last) = (try XCTUnwrap(drawn.first), try XCTUnwrap(drawn.last))
        return max(margin - CGFloat(first) / scale, CGFloat(last + 1) / scale - margin - stage)
    }
    /// The narrowest stages: the smallest window, and the narrowest one with the inspector as a column.
    private let narrow = [Metrics.windowMin.width - Metrics.sidebar, Metrics.inspectorMinWindow - Metrics.sidebar - Metrics.inspector]

    private func assertTheRowFits(_ phone: String) throws {
        let states: [(String, ControlState, Int?)] = [
            ("live", .ready, nil), ("touch connecting", .connecting, nil), ("view only", .unavailable(.developerModeOff, detail: nil), nil),
            // Longer than any word of ours.
            ("a long recording", .ready, 36_000_000),
        ]
        for name in [nil, "claude-code"] {
            model.outsideAgentName = name
            for (state, control, seconds) in states {
                model.control = control; model.recordingSeconds = seconds
                for stage in narrow + [Metrics.windowMin.width, Metrics.window.width - Metrics.sidebar - Metrics.inspector] {
                    XCTAssertLessThanOrEqual(try overflow(stage), 0.5, "\(phone), \(state), \(stage) pt")
                }
            }
        }
        model.control = .ready; model.recordingSeconds = nil
    }
    func testTheRowFitsTheSmallestWindow() async throws {
        try await launch("--demo")
        try assertTheRowFits("iPhone")
    }
    func testTheRowOfAnAndroidPhoneFitsToo() async throws {
        set("FAKE_ANDROID", "alone")
        try await launch("app")
        try assertTheRowFits("Android")
    }
}
