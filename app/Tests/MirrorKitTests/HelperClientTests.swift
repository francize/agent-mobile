import os
import XCTest
@testable import MirrorKit

/// The client against small real processes: /bin/cat and /bin/sh scripts stand in for the helper.
final class HelperClientTests: XCTestCase {
    private var file: URL!

    override func setUp() {
        file = FileManager.default.temporaryDirectory.appendingPathComponent("helper-\(UUID().uuidString)")
    }

    override func tearDown() { try? FileManager.default.removeItem(at: file) }

    // MARK: Output of the helper

    func testEventsArriveInOrderHoweverTheOutputIsCut() throws {
        let helper = Helper(script: """
            printf '{"t":"hello","protocol":1,'; sleep 0.05; printf '"version":"0.1.0"}\\n{"t":"skydive.acc'
            sleep 0.05; printf 'epted"}\\n\\n{"t":"skydive.safety","active":true}\\n{"t":"skydive.keyframe"}\\n'
            """)
        try helper.client.start()
        wait(for: [helper.exited], timeout: 5)
        XCTAssertEqual(helper.events, [.hello(protocolVersion: 1, version: "0.1.0"), .accepted,
                                       .safety(active: true), .keyframeNeeded])
    }

    func testEverySampleEventComesThrough() throws {
        let samples = try ProtocolSamples.load("event")
        try samples.map { String(decoding: $0, as: UTF8.self) + "\n" }.joined()
            .write(to: file, atomically: true, encoding: .utf8)
        let helper = Helper("/bin/cat", [file.path])
        try helper.client.start()
        wait(for: [helper.exited], timeout: 5)
        XCTAssertEqual(helper.events, try samples.map(HelperEvent.decode))
    }

    func testAnUnreadableLineDoesNotStopTheNextOnes() throws {
        let helper = Helper(script: #"echo 'panic!'; echo '{"t":"control"}'; echo '{"t":"skydive.accepted"}'"#)
        try helper.client.start()
        wait(for: [helper.exited], timeout: 5)
        XCTAssertEqual(helper.events, [.accepted])
    }

    func testAChattyStderrDoesNotBlockTheHelper() throws {
        let helper = Helper(script: #"head -c 1000000 /dev/zero | tr '\0' 'x' >&2; echo '{"t":"skydive.accepted"}'"#)
        try helper.client.start()
        wait(for: [helper.exited], timeout: 5)
        XCTAssertEqual(helper.events, [.accepted])
    }

    func testTheHelperGetsTheGivenEnvironment() throws {
        let script = #"[ "$HTTPS_PROXY" = "http://127.0.0.1:7890" ] && echo '{"t":"skydive.accepted"}'"#
        let helper = Helper("/bin/sh", ["-c", script], environment: ["HTTPS_PROXY": "http://127.0.0.1:7890"])
        try helper.client.start()
        wait(for: [helper.exited], timeout: 5)
        XCTAssertEqual(helper.events, [.accepted])
    }

    // MARK: Input of the helper

    func testCommandsAndVideoKeepTheirOrderAndBytes() throws {
        let helper = Helper(script: "cat > '\(file.path)'")
        try helper.client.start()
        var expected = Data()
        for index in 0..<300 {
            let touch = HelperCommand.touch(.move, x: Double(index) / 300, y: 0.5)
            helper.client.send(touch)
            expected += touch.encoded()
            let payload = Data((0..<1000).map { UInt8(truncatingIfNeeded: $0 &* index) })   // includes newlines
            XCTAssertTrue(helper.client.sendVideo(timestamp: UInt64(index), key: index == 0, data: payload))
            expected += HelperCommand.video(timestamp: UInt64(index), key: index == 0, length: 1000).encoded() + payload
        }
        helper.client.send(.disconnect)
        expected += HelperCommand.disconnect.encoded()
        helper.client.stop()
        wait(for: [helper.exited], timeout: 5)
        XCTAssertEqual(helper.status, 0)
        XCTAssertEqual(try Data(contentsOf: file), expected)
    }

    func testCommandsFromManyThreadsStayWhole() throws {
        let helper = Helper(script: "cat > '\(file.path)'")
        try helper.client.start()
        DispatchQueue.concurrentPerform(iterations: 400) { index in
            if index % 2 == 0 {
                helper.client.send(.text(String(repeating: "x", count: index)))
            } else {
                helper.client.send(.key(usage: UInt16(index), down: true))
            }
        }
        helper.client.stop()
        wait(for: [helper.exited], timeout: 5)
        let lines = try Data(contentsOf: file).split(separator: 0x0A)
        XCTAssertEqual(lines.count, 400)
        for line in lines { XCTAssertNoThrow(try JSONSerialization.jsonObject(with: line)) }
    }

    func testABusyHelperDropsVideoButNeverBlocksOrLosesCommands() throws {
        let helper = Helper(script: "sleep 0.7; cat > '\(file.path)'")
        try helper.client.start()
        let began = Date()
        let frame = Data(count: 512 * 1024)
        XCTAssertEqual((0..<6).map { helper.client.sendVideo(timestamp: UInt64($0), key: false, data: frame) },
                       [true, true, true, true, false, false])
        helper.client.send(.touch(.up, x: 0, y: 0))
        XCTAssertLessThan(Date().timeIntervalSince(began), 0.3)

        // Once the helper reads again, video is accepted again.
        let accepted = expectation(for: NSPredicate { _, _ in
            helper.client.sendVideo(timestamp: 9, key: true, data: Data([7]))
        }, evaluatedWith: nil)
        wait(for: [accepted], timeout: 5)
        helper.client.stop()
        wait(for: [helper.exited], timeout: 5)
        let written = try Data(contentsOf: file)
        XCTAssertNotNil(written.range(of: HelperCommand.touch(.up, x: 0, y: 0).encoded()))
        XCTAssertGreaterThan(written.count, 4 * frame.count)
    }

    func testAFrameOverTheLimitIsRefused() throws {
        let helper = Helper("/bin/cat")
        try helper.client.start()
        XCTAssertFalse(helper.client.sendVideo(timestamp: 0, key: true, data: Data(count: 2 * 1024 * 1024 + 1)))
        helper.client.stop()
        wait(for: [helper.exited], timeout: 5)
    }

    // MARK: Exit

    func testExitIsReportedOnceWithItsStatusAfterTheLastEvent() throws {
        let helper = Helper(script: #"echo '{"t":"skydive.accepted"}'; exit 3"#)
        try helper.client.start()
        wait(for: [helper.exited], timeout: 5)
        XCTAssertEqual(helper.status, 3)
        XCTAssertEqual(helper.log, ["event", "exit"])
        helper.client.stop()
        Thread.sleep(forTimeInterval: 1.3)   // past every fallback timer of an exit
        XCTAssertEqual(helper.log, ["event", "exit"])
    }

    func testWritingToADeadHelperIsHarmless() throws {
        signal(SIGPIPE, SIG_DFL)   // as in the app: an unprotected write would kill this process
        let helper = Helper(script: "exec <&-; sleep 0.4")   // closes stdin, then lives on for a moment
        try helper.client.start()
        for _ in 0..<50 {
            helper.client.send(.touch(.move, x: 0, y: 0))
            helper.client.sendVideo(timestamp: 0, key: false, data: Data(count: 10_000))
            Thread.sleep(forTimeInterval: 0.005)
        }
        wait(for: [helper.exited], timeout: 5)
        helper.client.send(.disconnect)
        XCTAssertFalse(helper.client.sendVideo(timestamp: 0, key: false, data: Data([1])))
    }

    func testAGrandchildHoldingTheOutputDoesNotHideTheExit() throws {
        let helper = Helper(script: "sleep 4 & exit 5")
        try helper.client.start()
        wait(for: [helper.exited], timeout: 2.5)
        XCTAssertEqual(helper.status, 5)
    }

    // MARK: Start and stop

    func testStopClosesStdinAndLetsTheHelperFinish() throws {
        let helper = Helper(script: #"cat >/dev/null; echo '{"t":"control","state":"closed"}'; exit 0"#)
        try helper.client.start()
        helper.client.stop()
        helper.client.stop()
        helper.client.send(.disconnect)
        wait(for: [helper.exited], timeout: 1.5)
        XCTAssertEqual(helper.events, [.control(.closed)])
        XCTAssertEqual(helper.status, 0)
    }

    func testAHelperThatIgnoresTheEndOfInputIsTerminatedAfterTwoSeconds() throws {
        let helper = Helper("/bin/sleep", ["30"])
        try helper.client.start()
        let began = Date()
        helper.client.stop()
        XCTAssertLessThan(Date().timeIntervalSince(began), 0.1, "stop must not wait on the caller's thread")
        wait(for: [helper.exited], timeout: 4)
        XCTAssertEqual(Date().timeIntervalSince(began), 2, accuracy: 0.6)
        XCTAssertEqual(helper.status, SIGTERM)
    }

    func testAStuckHelperIsKilledEvenWithUnreadInput() throws {
        let helper = Helper(script: "trap '' TERM; while :; do sleep 0.1; done")
        try helper.client.start()
        helper.client.sendVideo(timestamp: 0, key: true, data: Data(count: 1_000_000))   // more than a pipe holds
        Thread.sleep(forTimeInterval: 0.2)
        helper.client.stop()
        wait(for: [helper.exited], timeout: 6)
        XCTAssertEqual(helper.status, SIGKILL)
    }

    func testAMissingExecutableThrowsAndReportsNothing() {
        let helper = Helper("/nonexistent/helper")
        helper.exited.isInverted = true
        XCTAssertThrowsError(try helper.client.start())
        XCTAssertFalse(helper.client.sendVideo(timestamp: 0, key: true, data: Data([1])))
        helper.client.stop()
        wait(for: [helper.exited], timeout: 0.3)
    }

    func testAClientStartsOnlyOnce() throws {
        let helper = Helper("/bin/cat")
        helper.client.send(.disconnect)   // before start: ignored
        XCTAssertFalse(helper.client.sendVideo(timestamp: 0, key: true, data: Data([1])))
        try helper.client.start()
        XCTAssertThrowsError(try helper.client.start()) {
            XCTAssertEqual($0 as? HelperClientError, .alreadyStarted)
        }
        helper.client.stop()
        wait(for: [helper.exited], timeout: 5)
        XCTAssertEqual(helper.events, [])
    }
}

/// A client with everything it reported.
private final class Helper: Sendable {
    private struct Record {
        var events: [HelperEvent] = []
        var log: [String] = []
        var status: Int32?
    }

    let client: HelperClient
    let exited = XCTestExpectation(description: "exit")
    private let record = OSAllocatedUnfairLock(initialState: Record())

    var events: [HelperEvent] { record.withLock { $0.events } }
    var log: [String] { record.withLock { $0.log } }
    var status: Int32? { record.withLock { $0.status } }

    convenience init(script: String) { self.init("/bin/sh", ["-c", script]) }

    init(_ executable: String, _ arguments: [String] = [], environment: [String: String]? = nil) {
        client = HelperClient(executable: URL(fileURLWithPath: executable), arguments: arguments,
                              environment: environment)
        client.onEvent = { [record] event in
            record.withLock { $0.events.append(event); $0.log.append("event") }
        }
        client.onExit = { [record, exited] status in
            record.withLock { $0.status = status; $0.log.append("exit") }
            exited.fulfill()
        }
    }
}
