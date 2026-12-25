import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// The same flows against the real helper in its simulated mode: no phone, no account, no network.
final class RealHelperTests: AppTestCase {
    /// `make helper` builds it.
    private var real: String {
        ProcessInfo.processInfo.environment["REAL_HELPER"]
            ?? Self.folder.appendingPathComponent("../../../target/debug/mirror-helper").standardizedFileURL.path
    }
    private func begin(_ argument: String) async throws {
        try XCTSkipUnless(FileManager.default.isExecutableFile(atPath: real), "run `make helper` first")
        set("AGENT_MOBILE_HELPER", real)
        try await launch(argument)
    }
    func testConnectTouchAndQuit() async throws {
        try await begin("--demo")
        XCTAssertEqual(model.selectedDevice?.platform, .ios)
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5))); model.humanUp(at: .init(x: 0.5, y: 0.5))
        try await Task.sleep(for: .milliseconds(300))
        XCTAssertEqual(model.control, .ready); XCTAssertEqual(model.helperStatus, .running)
        let started = Date()
        await withCheckedContinuation { done in model.shutDown { done.resume() } }
        XCTAssertLessThan(Date().timeIntervalSince(started), 2.1)
    }
    func testInstructionRunsAndHumanTouchPausesAndResumes() async throws {
        try await begin("--demo-ai")
        try await until("ready") { if case .ready = self.model.bar.state { true } else { false } }
        model.prompt = "open settings"; model.submitPrompt()
        try await until("finished", 20) {
            if case .ready(let note) = self.model.bar.state { return note != nil } else { return false }
        }
        model.prompt = "again"; model.submitPrompt()
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5))); model.humanUp(at: .init(x: 0.5, y: 0.5))
        XCTAssertEqual(model.bar.state, .paused)
        try await Task.sleep(for: .milliseconds(600))
        XCTAssertEqual(model.bar.state, .paused)
        model.openAgent()
        try await until("resumed") { if case .ready = self.model.bar.state { true } else { false } }
        try await Task.sleep(for: .milliseconds(500))
        if case .failed(let e) = model.bar.state { XCTFail("\(e)") }
        model.toggleMic()
        try await until("listening") { self.model.bar.state == .listening }
        XCTAssertTrue(model.humanDown(at: .init(x: 0.5, y: 0.5))); model.humanUp(at: .init(x: 0.5, y: 0.5))
        try await Task.sleep(for: .milliseconds(500))
        if case .failed(let e) = model.bar.state { XCTFail("\(e)") }
        model.closeAgent()
        XCTAssertEqual(model.bar.state, .closed)
    }
}
