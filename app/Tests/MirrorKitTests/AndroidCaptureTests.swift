import CoreMedia
import CoreVideo
import XCTest
import os
@testable import MirrorKit

final class AndroidPacketTests: XCTestCase {
    func testAFormatSaysSizeAndTurn() {
        XCTAssertEqual(AndroidPacket(Packets.format(1600, 720, turn: 3).message),
                       .format(width: 1600, height: 720, turn: 3))
    }

    func testAFrameKeepsItsBytesAndSaysIfItIsAKeyFrame() {
        XCTAssertEqual(AndroidPacket(Packets.frame([1, 2, 3], key: true).message), .frame(isKey: true, data: Data([1, 2, 3])))
        XCTAssertEqual(AndroidPacket(Packets.frame([], key: false).message), .frame(isKey: false, data: Data()))
    }

    func testWhatIsNotAPictureIsPassedOver() {
        for message in [Data([3, 2, 0, 0, 0, 0]), Data([1, 9, 0, 0, 0, 0]), Data([1, 2, 0, 0, 0, 0, 5]), Data([1, 3, 0, 0, 0, 0]), Data()] {
            XCTAssertEqual(AndroidPacket(message), .other)
        }
    }

    func testALengthThatCannotBeOursIsRefused() {
        XCTAssertEqual(AndroidPacket.length(Data([6, 0, 0, 0])), 6)
        XCTAssertEqual(AndroidPacket.length(Data([0, 0, 0, 1])), 16 * 1024 * 1024)
        for bytes: [UInt8] in [[5, 0, 0, 0], [0, 0, 0, 0], [1, 0, 0, 1], [255, 255, 255, 255]] {
            XCTAssertNil(AndroidPacket.length(Data(bytes)))
        }
    }
}

final class H264DecoderTests: XCTestCase {
    func testUnitsAreSplitAtBothStartCodes() {
        let stream = Data([0, 0, 0, 1, 0x67, 9, 0, 0, 1, 0x68, 8, 0, 0, 0, 1, 0x65, 0, 0, 3, 7])
        XCTAssertEqual(H264Decoder.units(stream), [Data([0x67, 9]), Data([0x68, 8]), Data([0x65, 0, 0, 3, 7])])
        XCTAssertEqual(H264Decoder.units(Data([1, 2, 3])), [])
        XCTAssertEqual(H264Decoder.units(Data([0, 0, 1])), [])
        XCTAssertEqual(H264Decoder.units(Data()), [])
    }

    func testEveryFrameComesOutAtOnceInTheFormatOfAnIPhone() throws {
        let decoder = H264Decoder()
        for frame in try Clip.frames(480, 1056, count: 5) {
            let picture = try XCTUnwrap(try decoder.decode(frame.data))
            XCTAssertEqual(CVPixelBufferGetWidth(picture), 480)
            XCTAssertEqual(CVPixelBufferGetHeight(picture), 1056)
            XCTAssertEqual(CVPixelBufferGetPixelFormatType(picture), kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)
            XCTAssertNotNil(CVPixelBufferGetIOSurface(picture))
        }
    }

    func testANewSizeNeedsOnlyItsKeyFrame() throws {
        let decoder = H264Decoder()
        for (width, height) in [(480, 1056), (1056, 480), (480, 1056)] {
            let picture = try XCTUnwrap(try decoder.decode(Clip.frames(width, height, count: 1)[0].data))
            XCTAssertEqual(CVPixelBufferGetWidth(picture), width)
        }
    }

    func testNothingIsDecodedBeforeAKeyFrame() throws {
        let frames = try Clip.frames(480, 1056, count: 2)
        XCTAssertThrowsError(try H264Decoder().decode(frames[1].data)) {
            XCTAssertEqual($0 as? H264Decoder.Failure, .noParameterSets)
        }
    }

    func testAfterBrokenBytesAKeyFrameStartsAgain() throws {
        let decoder = H264Decoder()
        let key = try Clip.frames(480, 1056, count: 1)[0].data
        XCTAssertNotNil(try decoder.decode(key))
        XCTAssertThrowsError(try decoder.decode(Data([0, 0, 0, 1, 0x67, 1, 0, 0, 0, 1, 0x68, 1, 0, 0, 0, 1, 0x65, 1])))
        XCTAssertNotNil(try decoder.decode(key))
    }
}

/// The capture against a socket that behaves like the one of the helper.
final class AndroidCaptureTests: XCTestCase {
    private let capture = AndroidCapture()
    private let log = OSAllocatedUnfairLock(initialState: [String]())
    private var events: [String] { log.withLock { $0 } }

    override func setUp() {
        capture.onState = { [log] state in log.withLock { $0.append("\(state)") } }
        capture.onTurn = { [log] turn in log.withLock { $0.append("turn \(turn)") } }
        capture.onFrame = { [log] picture, _ in
            let size = "frame \(CVPixelBufferGetWidth(picture))x\(CVPixelBufferGetHeight(picture))"
            log.withLock { $0.append(size) }
        }
        capture.send = { [log] command in log.withLock { $0.append("send \(command)") } }
    }

    override func tearDown() { stop() }

    private let start = [#"waitingForDevice"#, #"send screenStart(id: "X")"#]
    private func live(_ w: Int, _ h: Int) -> String { "live(width: \(w), height: \(h))" }

    private func begin(_ server: ScreenServer) {
        capture.start(deviceID: "X", name: nil)
        capture.handle(.connecting)
        capture.handle(.ready(socket: server.path))
    }

    private func stop() {
        let stopped = expectation(description: "stopped")
        capture.stop { stopped.fulfill() }
        wait(for: [stopped], timeout: 5)
    }

    private func until(_ what: String, _ condition: () -> Bool) {
        let end = Date().addingTimeInterval(5)
        while !condition() {
            guard Date() < end else { return XCTFail("timeout: \(what): \(events)") }
            usleep(5_000)
        }
    }

    func testThePictureComesAndThenItsTurn() throws {
        let server = try ScreenServer()
        begin(server)
        let app = server.accept()
        let frames = try Clip.frames(480, 1056, count: 2)
        app.send(Packets.format(480, 1056, turn: 0), Packets.frame(frames[0]), Packets.frame(frames[1]))
        until("live") { self.events.contains(self.live(480, 1056)) && self.events.count { $0 == "frame 480x1056" } == 2 }
        XCTAssertEqual(events.filter { !$0.hasPrefix("live") }, start + ["starting", "frame 480x1056", "turn 0", "frame 480x1056"])
        XCTAssertEqual(events.count { $0.hasPrefix("live") }, 1)
    }

    func testHalfATurnKeepsTheSizeAndIsSaidAfterItsFrame() throws {
        let server = try ScreenServer()
        begin(server)
        let app = server.accept()
        let key = try Clip.frames(1056, 480, count: 1)[0]
        app.send(Packets.format(1056, 480, turn: 1), Packets.frame(key))
        app.send(Packets.format(1056, 480, turn: 3), Packets.frame(key))
        until("both") { self.events.contains("turn 3") }
        XCTAssertEqual(events.filter { $0.hasPrefix("turn") || $0.hasPrefix("frame") },
                       ["frame 1056x480", "turn 1", "frame 1056x480", "turn 3"])
    }

    func testAQuarterTurnGivesTheNewSize() throws {
        let server = try ScreenServer()
        begin(server)
        let app = server.accept()
        app.send(Packets.format(480, 1056, turn: 0), Packets.frame(try Clip.frames(480, 1056, count: 1)[0]))
        app.send(Packets.format(1056, 480, turn: 1), Packets.frame(try Clip.frames(1056, 480, count: 1)[0]))
        until("new size") { self.events.last == self.live(1056, 480) }
        XCTAssertEqual(events.filter { $0.hasPrefix("live") }, [live(480, 1056), live(1056, 480)])
    }

    func testALostPhoneComesBackThroughANewSocket() throws {
        let frame = Packets.frame(try Clip.frames(480, 1056, count: 1)[0])
        let first = try ScreenServer()
        begin(first)
        let old = first.accept()
        old.send(Packets.format(480, 1056, turn: 0), frame)
        until("live") { self.events.contains(self.live(480, 1056)) }
        old.close()
        capture.handle(.connecting)
        until("says so") { self.events.last == "reconnecting" }
        let second = try ScreenServer()
        capture.handle(.ready(socket: second.path))
        second.accept().send(Packets.format(480, 1056, turn: 0), frame)
        until("live again") { self.events.last == self.live(480, 1056) }
    }

    func testAFrameThatCannotBeDecodedAsksForTheStreamAgain() throws {
        let server = try ScreenServer()
        begin(server)
        let broken = Packets.frame(try Clip.frames(480, 1056, count: 2)[1])
        server.accept().send(Packets.format(480, 1056, turn: 0), broken)
        server.accept().send(Packets.format(480, 1056, turn: 0), Packets.frame(try Clip.frames(480, 1056, count: 1)[0]))
        until("live") { self.events.last == self.live(480, 1056) }
        XCTAssertFalse(events.contains("reconnecting"))
    }

    func testAPictureThatNeverDecodesEndsWithAReason() throws {
        let server = try ScreenServer()
        begin(server)
        let broken = Packets.frame(try Clip.frames(480, 1056, count: 2)[1])
        for _ in 0...5 { server.accept().send(Packets.format(480, 1056, turn: 0), broken) }
        until("failed") { self.events.last?.hasPrefix("failed") == true }
        XCTAssertEqual(events.suffix(2).first, "send screenStop")
    }

    func testNothingArrivesAfterStop() throws {
        let server = try ScreenServer()
        begin(server)
        let app = server.accept()
        let frames = try Clip.frames(480, 1056, count: 2)
        app.send(Packets.format(480, 1056, turn: 0), Packets.frame(frames[0]))
        until("live") { self.events.contains(self.live(480, 1056)) }
        stop()
        let count = events.count
        XCTAssertEqual(events.suffix(2), ["send screenStop", "idle"])
        app.send(Packets.frame(frames[1]))
        capture.handle(.closed)
        capture.handle(.ready(socket: server.path))
        usleep(100_000)
        XCTAssertEqual(events.count, count)
    }

    func testTheLastWordsOfOnePhoneDoNotEndTheNext() throws {
        capture.start(deviceID: "X", name: nil)
        stop()
        capture.start(deviceID: "Y", name: nil)
        capture.handle(.unavailable(.error, detail: "X failed"))
        capture.handle(.closed)
        capture.handle(.connecting)
        let server = try ScreenServer()
        capture.handle(.ready(socket: server.path))
        server.accept().send(Packets.format(480, 1056, turn: 0), Packets.frame(try Clip.frames(480, 1056, count: 1)[0]))
        until("live") { self.events.last == self.live(480, 1056) }
        XCTAssertFalse(events.contains { $0.hasPrefix("failed") })
    }

    func testAHelperThatDiedConfirmsNoStop() throws {
        capture.start(deviceID: "X", name: nil)
        stop()
        capture.start(deviceID: "Y", name: nil)
        capture.helperStarted()
        capture.handle(.unavailable(.error, detail: "no encoder"))
        until("failed") { self.events.last?.hasPrefix("failed") == true }
    }

    func testAPhoneThatIsGoneAndOneThatRefuses() {
        capture.start(deviceID: "X", name: nil)
        capture.handle(.unavailable(.deviceGone, detail: "device offline"))
        capture.start(deviceID: "X", name: nil)
        capture.handle(.unavailable(.error, detail: "no encoder"))
        until("both") { self.events.count == 6 }
        XCTAssertEqual(events, start + ["\(CaptureState.failed(.deviceNotFound))"] + start + ["\(CaptureState.failed(.session("no encoder")))"])
    }

    func testANewHelperIsAskedAgainOnlyWhileWanted() throws {
        capture.helperStarted()
        let server = try ScreenServer()
        begin(server)
        server.accept().send(Packets.format(480, 1056, turn: 0), Packets.frame(try Clip.frames(480, 1056, count: 1)[0]))
        until("live") { self.events.contains(self.live(480, 1056)) }
        capture.helperStarted()
        until("asked") { self.events.last == self.start[1] }
        XCTAssertEqual(events.count { $0 == start[1] }, 2)
        XCTAssertEqual(events.suffix(2).first, "reconnecting")
    }

    func testASocketThatIsGoneWaitsForTheNextWord() {
        capture.start(deviceID: "X", name: nil)
        capture.handle(.ready(socket: "/tmp/example/none"))
        capture.handle(.ready(socket: String(repeating: "x", count: 300)))
        stop()
        XCTAssertEqual(events, start + ["send screenStop", "idle"])
    }
}

// MARK: What the helper would send

struct Packets {
    let message: Data

    static func format(_ width: Int, _ height: Int, turn: Int) -> Packets {
        var body = [UInt8](repeating: 0, count: 32)
        body[5] = UInt8(turn)
        for (at, value) in [(9, width), (11, height)] { (body[at], body[at + 1]) = (UInt8(value & 255), UInt8(value >> 8)) }
        return Packets(message: Data([1, 2, 0, 0, 0, 0] + body))
    }
    static func frame(_ data: [UInt8], key: Bool) -> Packets {
        Packets(message: Data([1, 3, 0, 0, 0, 0, key ? 1 : 0] + [UInt8](repeating: 7, count: 8) + data))
    }
    static func frame(_ frame: Clip.Frame) -> Packets { .frame([UInt8](frame.data), key: frame.isKey) }

    var bytes: Data { withUnsafeBytes(of: UInt32(message.count).littleEndian) { Data($0) } + message }
}

enum Clip {
    struct Frame: Sendable { let isKey: Bool, data: Data }

    /// Real frames, the first one a key frame.
    static func frames(_ width: Int, _ height: Int, count: Int) throws -> [Frame] {
        let packets = OSAllocatedUnfairLock(initialState: [Frame]())
        let encoder = try H264Encoder(sourceWidth: width, sourceHeight: height) { _, key, data in
            packets.withLock { $0.append(Frame(isKey: key, data: data)) }
        }
        for index in 0..<count {
            var picture: CVPixelBuffer?
            CVPixelBufferCreate(nil, width, height, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
                                [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary, &picture)
            let buffer = try XCTUnwrap(picture)
            CVPixelBufferLockBaseAddress(buffer, [])
            for plane in 0..<2 {
                memset(CVPixelBufferGetBaseAddressOfPlane(buffer, plane), Int32(60 + 20 * index),
                       CVPixelBufferGetBytesPerRowOfPlane(buffer, plane) * CVPixelBufferGetHeightOfPlane(buffer, plane))
            }
            CVPixelBufferUnlockBaseAddress(buffer, [])
            let isTaken = try encoder.encode(buffer, timestamp: UInt64(index) * 33_000_000, forceKey: index == 0)
            XCTAssertTrue(isTaken)
            // One at a time, so that none is dropped.
            let end = Date().addingTimeInterval(5)
            while packets.withLock({ $0.count }) <= index, Date() < end { usleep(1_000) }
        }
        encoder.finish()
        let frames = packets.withLock { $0 }
        XCTAssertEqual(frames.map(\.isKey), [true] + Array(repeating: false, count: count - 1))
        return frames
    }
}

/// A Unix socket that only this test knows.
final class ScreenServer {
    struct Client {
        let descriptor: Int32
        func send(_ packets: Packets...) {
            for packet in packets {
                _ = packet.bytes.withUnsafeBytes { Darwin.send(descriptor, $0.baseAddress, $0.count, 0) }
            }
        }
        func close() { shutdown(descriptor, SHUT_RDWR) }
    }

    let path = FileManager.default.temporaryDirectory.appendingPathComponent("screen-\(UInt32.random(in: 0 ... .max))").path
    private let listener = socket(AF_UNIX, SOCK_STREAM, 0)
    private var clients: [Int32] = []

    init() throws {
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: Array(path.utf8)) }
        let bound = withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                bind(listener, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
            }
        }
        XCTAssertEqual(bound, 0)
        XCTAssertEqual(listen(listener, 8), 0)
        var limit = timeval(tv_sec: 5, tv_usec: 0)
        setsockopt(listener, SOL_SOCKET, SO_RCVTIMEO, &limit, socklen_t(MemoryLayout<timeval>.size))
    }

    deinit {
        clients.forEach { Darwin.close($0) }
        Darwin.close(listener)
        unlink(path)
    }

    func accept() -> Client {
        let client = Darwin.accept(listener, nil, nil)
        XCTAssertGreaterThanOrEqual(client, 0, "nobody connected")
        var on: Int32 = 1
        setsockopt(client, SOL_SOCKET, SO_NOSIGPIPE, &on, socklen_t(MemoryLayout<Int32>.size))
        clients.append(client)
        return Client(descriptor: client)
    }
}
