import AVFoundation
import ImageIO
import os
import VideoToolbox
import XCTest
@testable import MirrorKit

final class FramePipelineTests: XCTestCase {
    private let pipeline = FramePipeline()

    // MARK: Size, statistics, reset

    func testTheSizeIsReportedForTheFirstFrameAndEachChange() {
        let sizes = Log<[Int]>()
        pipeline.onSize = { sizes.add([$0, $1]) }
        for (width, height) in [(100, 200), (100, 200), (200, 100), (200, 100), (100, 200)] {
            feed(Frame.solid(width, height))
        }
        XCTAssertEqual(sizes.all, [[100, 200], [200, 100], [100, 200]])
        pipeline.reset()
        feed(Frame.solid(100, 200))
        XCTAssertEqual(sizes.all.count, 4, "after a reset the first frame counts again")
    }

    func testFramesPerSecondFallToZeroWhenThePictureStops() {
        let rates = Log<Double>()
        let second = expectation(description: "two reports")
        second.expectedFulfillmentCount = 2
        pipeline.onStats = { rates.add($0); if rates.all.count <= 2 { second.fulfill() } }
        let frame = Frame.solid(100, 200)
        for _ in 0..<25 { feed(frame) }
        wait(for: [second], timeout: 4)
        XCTAssertEqual(Array(rates.all.prefix(2)), [25, 0])
        pipeline.reset()
        let count = rates.all.count
        Thread.sleep(forTimeInterval: 1.2)
        XCTAssertEqual(rates.all.count, count, "nothing is reported without a source")
    }

    // MARK: Display

    func testFramesAreShownWithoutWaitingForTheirTime() throws {
        let sample = try XCTUnwrap(FramePipeline.immediateSample(Frame.solid(100, 200), at: CMTime(value: 5, timescale: 1)))
        XCTAssertEqual(sample.sampleAttachments[0][.displayImmediately] as? Bool, true)
        XCTAssertEqual(sample.presentationTimeStamp.seconds, 5)

        feed(Frame.solid(100, 200))
        feed(Frame.solid(200, 100))
        XCTAssertNil(pipeline.displayLayer.sampleBufferRenderer.error)
        XCTAssertNotEqual(pipeline.displayLayer.sampleBufferRenderer.status, .failed)
    }

    // MARK: The newest frame

    private let everything = CGRect(x: 0, y: 0, width: 1, height: 1)
    /// Whether the picture of this moment moves by itself.
    private var moves: Bool { moves(pipeline) }
    private func moves(_ pipeline: FramePipeline) -> Bool { pipeline.moment?.moved(in: [everything]) == [true] }
    private func pass(_ seconds: TimeInterval) { Thread.sleep(forTimeInterval: seconds) }

    func testTheMomentOfAStillPicture() throws {
        pipeline.remembers = true
        XCTAssertNil(pipeline.moment)
        let (first, second) = (Frame.solid(100, 200, luma: 20), Frame.solid(100, 200, luma: 200))
        feed(first)
        XCTAssertIdentical(pipeline.moment?.now, first)
        XCTAssertEqual(moves, false)
        feed(Frame.solid(100, 200, luma: 20))
        XCTAssertEqual(moves, false, "the same picture came again")
        feed(second)
        XCTAssertIdentical(pipeline.moment?.now, second)
        XCTAssertEqual(moves, true, "something else was there until just now")
        pass(1.6)
        XCTAssertEqual(moves, false, "nothing has moved since")
        feed(first)
        XCTAssertEqual(moves, true)
        pipeline.reset()
        XCTAssertNil(pipeline.moment)
        feed(second)
        XCTAssertEqual(moves, false, "nothing is left of the phone before")
    }

    func testNothingIsKeptForNobody() throws {
        let (first, second) = (Frame.solid(100, 200, luma: 20), Frame.solid(100, 200, luma: 200))
        feed(first)
        feed(second)
        XCTAssertIdentical(pipeline.moment?.now, second)
        XCTAssertEqual(moves, false)
        pipeline.remembers = true
        feed(first)
        XCTAssertEqual(moves, true)
        pipeline.remembers = false
        XCTAssertEqual(moves, false)
    }

    func testOnlyTheAreaThatMoves() throws {
        pipeline.remembers = true
        for ball in [300.0, 1500] {
            var screen = DrawnScreen()
            screen.fill(CGRect(x: 300, y: ball, width: 200, height: 200), .systemRed)
            feed(try screen.frame())
        }
        let halves = [0.0, 0.5].map { CGRect(x: 0, y: $0, width: 1, height: 0.4) } + [CGRect(x: 0.6, y: 0, width: 0.4, height: 1)]
        XCTAssertEqual(pipeline.moment?.moved(in: halves), [true, true, false])
    }

    /// A clock with seconds, in a video that goes on all the time and in one that stops in between, looked at in every
    /// moment of a second.
    func testAClockWithSecondsMoves() {
        for step in [0.05, 1.0] {
            pipeline.remembers = false
            pipeline.remembers = true
            let start = ProcessInfo.processInfo.systemUptime
            var (shown, still) = (-1.0, [Double]())
            while true {
                let time = ProcessInfo.processInfo.systemUptime - start
                guard time < 3.3 else { break }
                if time - shown >= step {
                    shown = (time / step).rounded(.down) * step
                    feed(Frame.solid(100, 200, luma: Int(time) % 2 == 0 ? 20 : 200))
                }
                // From then on there was a whole second to see.
                if time > 1.3, moves == false { still.append(time) }
                pass(0.01)
            }
            XCTAssertEqual(still, [], "a frame every \(step) s")
        }
    }

    /// The picture of one moment before says nothing about these, if it was taken just then. From four a second to one.
    func testAMovementThatRepeats() {
        let videos = [5, 6, 7, 8, 9, 10, 20].map { (period: $0, pipeline: FramePipeline()) }
        let still = Log<Int>()
        DispatchQueue.concurrentPerform(iterations: videos.count) { video in
            let (period, pipeline) = videos[video]
            pipeline.remembers = true
            for index in 0..<100 {
                pipeline.consume(Frame.solid(100, 200, luma: UInt8(20 + 200 * (index % period) / period)), at: Frame.now)
                if index > 25, !moves(pipeline) { still.add(period) }
                pass(0.05)
            }
        }
        XCTAssertEqual(still.all, [])
    }

    /// What an action did is over when it has its answer. A video goes on after that.
    func testAMovementWithAReason() {
        pipeline.remembers = true
        feed(Frame.solid(100, 200, luma: 20))
        feed(Frame.solid(100, 200, luma: 200))
        XCTAssertEqual(moves, true)
        pipeline.forgetMovement()
        XCTAssertEqual(moves, false)
        feed(Frame.solid(100, 200, luma: 100))
        XCTAssertEqual(moves, true, "at once")
    }

    /// The capture has only so many buffers.
    func testNoFrameIsHeld() {
        pipeline.remembers = true
        weak var first: CVPixelBuffer?
        autoreleasepool {
            let frame = Frame.solid(100, 200, luma: 20)
            first = frame
            feed(frame)
            for luma: UInt8 in [100, 200] { feed(Frame.solid(100, 200, luma: luma)) }
        }
        XCTAssertEqual(moves, true)
        let end = Date().addingTimeInterval(2)
        while first != nil, Date() < end { pass(0.02) }   // the display lets go of it a little later
        XCTAssertNil(first)
    }

    // MARK: Snapshot

    func testASnapshotIsTheNewestFrameInFullSize() async throws {
        feed(Frame.solid(1284, 2778, luma: 20))
        feed(Frame.solid(1284, 2778, luma: 200))
        let image = try Picture(png: try await pipeline.snapshotPNG())
        XCTAssertEqual([image.width, image.height], [1284, 2778])
        XCTAssertEqual(image.brightness(), try Frame.brightness(200), accuracy: 1)
    }

    /// What an outside agent gets: never larger than asked, never blown up.
    func testAPictureForAnAgentHasALongestSide() async throws {
        for (width, height, expected) in [(1284, 2778, [740, 1600]), (2778, 1284, [1600, 740]), (720, 1600, [720, 1600]), (300, 600, [300, 600])] {
            feed(Frame.solid(width, height, luma: 200))
            let data = try await pipeline.snapshotJPEG(longSide: 1600, quality: 0.8)
            let source = try XCTUnwrap(CGImageSourceCreateWithData(data as CFData, nil))
            XCTAssertEqual(CGImageSourceGetType(source) as String?, "public.jpeg")
            let image = Picture(try XCTUnwrap(CGImageSourceCreateImageAtIndex(source, 0, nil)))
            XCTAssertEqual(Double(image.width), Double(expected[0]), accuracy: 1)
            XCTAssertEqual(Double(image.height), Double(expected[1]), accuracy: 1)
            XCTAssertEqual(image.brightness(), try Frame.brightness(200), accuracy: 2)
        }
    }

    func testASnapshotNeedsAFrame() async throws {
        await assertThrows(FramePipelineError.noFrame) { _ = try await self.pipeline.snapshotPNG() }
        feed(Frame.solid(100, 200))
        pipeline.reset()
        await assertThrows(FramePipelineError.noFrame) { _ = try await self.pipeline.snapshotPNG() }
    }

    // MARK: Helpers

    private func feed(_ buffer: CVPixelBuffer) { pipeline.consume(buffer, at: Frame.now) }
}

// MARK: - Recording

final class FramePipelineRecordingTests: XCTestCase {
    private let pipeline = FramePipeline()
    private var url: URL!

    override func setUp() {
        url = FileManager.default.temporaryDirectory.appendingPathComponent("rec-\(UUID().uuidString).mov")
    }

    override func tearDown() { try? FileManager.default.removeItem(at: url) }

    func testRotationKeepsTheFirstSizeAndAddsBlackBars() async throws {
        try pipeline.startRecording(to: url)   // before any frame
        let began = Date()
        try await feed(Frame.solid(300, 600, luma: 200), seconds: 0.5)
        try await feed(Frame.solid(600, 300, luma: 200), seconds: 0.5)
        let elapsed = Date().timeIntervalSince(began)
        let movie = try await Movie(try await pipeline.stopRecording())
        XCTAssertEqual(movie.codec, kCMVideoCodecType_H264)
        XCTAssertEqual(movie.size, CGSize(width: 300, height: 600))
        XCTAssertEqual(movie.duration, elapsed, accuracy: 0.15)

        let portrait = try await movie.picture(at: 0.2)
        let gray = try Frame.brightness(200)
        XCTAssertEqual(portrait.brightness(), gray, accuracy: 4)
        // 600 x 300 in 300 x 600 is 300 x 150: the middle quarter.
        let landscape = try await movie.picture(at: movie.duration - 0.1)
        XCTAssertEqual(landscape.brightness(CGRect(x: 0.1, y: 0.4, width: 0.8, height: 0.2)), gray, accuracy: 4)
        XCTAssertLessThan(landscape.brightness(CGRect(x: 0.1, y: 0.05, width: 0.8, height: 0.25)), 8)
        XCTAssertLessThan(landscape.brightness(CGRect(x: 0.1, y: 0.7, width: 0.8, height: 0.25)), 8)
    }

    func testAStaticScreenIsRecordedForItsWholeTime() async throws {
        pipeline.consume(Frame.solid(300, 600, luma: 90), at: Frame.now)
        try pipeline.startRecording(to: url)
        let began = Date()
        try await Task.sleep(for: .milliseconds(800))
        let elapsed = Date().timeIntervalSince(began)
        let movie = try await Movie(try await pipeline.stopRecording())
        XCTAssertEqual(movie.duration, elapsed, accuracy: 0.15)
        let brightness = try await movie.picture(at: 0.6).brightness()
        XCTAssertEqual(brightness, try Frame.brightness(90), accuracy: 4)
    }

    func testStoppingAtOnceStillGivesAPlayableFile() async throws {
        pipeline.consume(Frame.solid(301, 601), at: Frame.now)
        try pipeline.startRecording(to: url)
        let movie = try await Movie(try await pipeline.stopRecording())
        XCTAssertEqual(movie.size, CGSize(width: 300, height: 600), "H.264 needs even sizes")
        XCTAssertGreaterThan(movie.duration, 0)
    }

    func testARecordingWithoutAFrameLeavesNoFile() async throws {
        try pipeline.startRecording(to: url)
        await assertThrows(ScreenRecorderError.noFrames) { _ = try await self.pipeline.stopRecording() }
        XCTAssertFalse(FileManager.default.fileExists(atPath: url.path))
    }

    func testRecordingStates() async throws {
        await assertThrows(ScreenRecorderError.notRecording) { _ = try await self.pipeline.stopRecording() }
        pipeline.consume(Frame.solid(100, 200), at: Frame.now)
        try pipeline.startRecording(to: url)
        XCTAssertThrowsError(try pipeline.startRecording(to: url)) {
            XCTAssertEqual($0 as? ScreenRecorderError, .alreadyRecording)
        }
        _ = try await pipeline.stopRecording()
        await assertThrows(ScreenRecorderError.notRecording) { _ = try await self.pipeline.stopRecording() }

        // The finished file is not overwritten, and another one can follow.
        XCTAssertThrowsError(try pipeline.startRecording(to: url)) {
            XCTAssertEqual(($0 as? CocoaError)?.code, .fileWriteFileExists)
        }
        let second = url.deletingPathExtension().appendingPathExtension("2.mov")
        defer { try? FileManager.default.removeItem(at: second) }
        try pipeline.startRecording(to: second)
        let finished = try await pipeline.stopRecording()
        XCTAssertEqual(finished, second)
    }

    func testABadLocationFailsWhenRecordingStarts() async {
        pipeline.consume(Frame.solid(100, 200), at: Frame.now)
        XCTAssertThrowsError(try pipeline.startRecording(to: URL(fileURLWithPath: "/nonexistent/a.mov")))
        await assertThrows(ScreenRecorderError.notRecording) { _ = try await self.pipeline.stopRecording() }
    }

    /// The file as it lies on the disk in the middle of a recording is what a crash or a power cut leaves behind.
    func testACrashCostsOnlyTheLastSeconds() async throws {
        let recorder = try ScreenRecorder(url: url, firstFrame: nil, now: 100)
        for tick in 0..<250 {   // 25 s
            XCTAssertTrue(recorder.append(Frame.solid(300, 600, luma: 90), capture: nil, now: 100 + Double(tick) / 10))
            try await Task.sleep(for: .milliseconds(4))
        }
        try await Task.sleep(for: .milliseconds(500))
        let left = url.deletingPathExtension().appendingPathExtension("left.mov")
        defer { try? FileManager.default.removeItem(at: left) }
        try FileManager.default.copyItem(at: url, to: left)
        let movie = try await Movie(left)
        XCTAssertGreaterThan(movie.duration, 9)
        let brightness = try await movie.picture(at: 5).brightness()
        XCTAssertEqual(brightness, try Frame.brightness(90), accuracy: 4)

        let whole = try await Movie(try await recorder.finish(now: 125))
        XCTAssertEqual(whole.duration, 25, accuracy: 0.1)
    }

    // MARK: Time axis

    func testCaptureTimesKeepTheirSpacing() {
        var timeline = ScreenRecorderTimeline(origin: 100)
        XCTAssertEqual(timeline.place(capture: 7, now: 100), 0)
        XCTAssertEqual(try XCTUnwrap(timeline.place(capture: 7.1, now: 100.14)), 0.1, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(timeline.place(capture: 7.2, now: 100.2)), 0.2, accuracy: 1e-9)
    }

    func testAJumpOfTheCaptureClockDoesNotStretchTheRecording() {
        var timeline = ScreenRecorderTimeline(origin: 100)
        _ = timeline.place(capture: 7, now: 100)
        XCTAssertEqual(try XCTUnwrap(timeline.place(capture: 9000, now: 101)), 1, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(timeline.place(capture: 9000.5, now: 101.5)), 1.5, accuracy: 1e-9)
        XCTAssertEqual(try XCTUnwrap(timeline.place(capture: 3, now: 102)), 2, accuracy: 1e-9)
    }

    func testAFrameThatIsNotLaterIsDropped() {
        var timeline = ScreenRecorderTimeline(origin: 0)
        XCTAssertEqual(timeline.place(capture: nil, now: 0), 0)
        XCTAssertNil(timeline.place(capture: nil, now: 0))
        XCTAssertEqual(timeline.end(now: 0), 1.0 / 30, accuracy: 1e-9)
        XCTAssertEqual(timeline.end(now: 5), 5)
    }

    private func feed(_ buffer: CVPixelBuffer, seconds: Double) async throws {
        for _ in 0..<Int(seconds * 50) {
            pipeline.consume(buffer, at: Frame.now)
            try await Task.sleep(for: .milliseconds(20))
        }
    }
}

// MARK: - Encoding

final class FramePipelineEncodingTests: XCTestCase {
    private let pipeline = FramePipeline()

    override func tearDown() { pipeline.stopEncoding() }

    func testAStaticScreenGetsAPictureAtOnceAndTwicePerSecond() throws {
        pipeline.consume(Frame.solid(1284, 2778, luma: 180), at: Frame.now)
        let stream = Stream(pipeline)
        stream.waitForPackets(1, within: 5)
        XCTAssertEqual(stream.log.first, .configured(488, 1056))
        let first = try XCTUnwrap(stream.packets.first)
        XCTAssertTrue(first.key)
        XCTAssertTrue(first.startsAStream)
        XCTAssertEqual(first.data[5], 66, "baseline profile")
        let picture = try first.decoded()
        XCTAssertEqual([picture.width, picture.height], [488, 1056])
        XCTAssertEqual(picture.brightness(), try Frame.brightness(180), accuracy: 3)

        Thread.sleep(forTimeInterval: 2)
        XCTAssertEqual(Double(stream.packets.count), 5, accuracy: 1)
        XCTAssertEqual(stream.log.filter { !$0.isPacket }.count, 1, "configured once")
    }

    /// The service may start to decode at any moment, and the phone may be still.
    func testALateReceiverOfAStaticScreenWaitsAboutASecond() throws {
        pipeline.consume(Frame.solid(1284, 2778), at: Frame.now)
        let stream = Stream(pipeline)
        stream.waitForPackets(8, within: 8)
        let packets = stream.packets
        let keys = packets.filter(\.key)
        XCTAssertTrue(keys.allSatisfy(\.startsAStream))
        XCTAssertGreaterThanOrEqual(keys.count, 3)
        let ends = keys.dropFirst().map(\.timestamp) + packets.suffix(1).map(\.timestamp)
        for (from, to) in zip(keys.map(\.timestamp), ends) { XCTAssertLessThan(Double(to - from) / 1e9, 1.7) }
    }

    func testAKeyframeRequestDoesNotWaitForANewFrame() throws {
        pipeline.consume(Frame.solid(300, 600), at: Frame.now)
        let stream = Stream(pipeline)
        stream.waitForPackets(2, within: 5)
        // Only after a normal packet is the next one a keyframe because of the request.
        let end = Date().addingTimeInterval(5)
        while stream.packets.last?.key != false, Date() < end { Thread.sleep(forTimeInterval: 0.002) }
        try XCTSkipIf(stream.packets.last?.key != false, "the software encoder of a virtual machine makes only keyframes")
        let before = stream.packets.count
        let requested = Date()
        pipeline.requestKeyframe()
        stream.waitForPackets(before + 1, within: 5)
        XCTAssertLessThan(Date().timeIntervalSince(requested), 0.35, "before the next repeat")
        XCTAssertTrue(stream.packets[before].startsAStream)
    }

    func testAFastSourceIsLimitedToThirtyPerSecond() throws {
        let stream = Stream(pipeline)
        let frames = (0..<4).map { Frame.solid(300, 600, luma: UInt8(60 + 40 * $0)) }
        let began = Date()
        var index = 0
        while Date().timeIntervalSince(began) < 1.5 {
            pipeline.consume(frames[index % 4], at: Frame.now)
            index += 1
            Thread.sleep(forTimeInterval: 1.0 / 90)
        }
        let sourceRate = Double(index) / Date().timeIntervalSince(began)
        let packets = stream.packets
        let span = Double(try XCTUnwrap(packets.last).timestamp - packets[0].timestamp) / 1e9
        XCTAssertGreaterThan(span, 0.8)
        XCTAssertTrue(zip(packets, packets.dropFirst()).allSatisfy { $0.timestamp < $1.timestamp })
        let rate = Double(packets.count - 1) / span
        XCTAssertLessThan(rate, 33)
        try XCTSkipIf(sourceRate < 45, "this machine only drew \(Int(sourceRate)) frames per second")
        XCTAssertGreaterThan(rate, 27)
    }

    func testTheEndOfAnAnimationIsNotHeldBack() throws {
        pipeline.consume(Frame.solid(300, 600, luma: 40), at: Frame.now)
        let stream = Stream(pipeline)
        stream.waitForPackets(1, within: 5)
        Thread.sleep(forTimeInterval: 0.05)
        pipeline.consume(Frame.solid(300, 600, luma: 80), at: Frame.now)
        pipeline.consume(Frame.solid(300, 600, luma: 220), at: Frame.now)   // too early for 30 fps, and the last one
        pipeline.requestKeyframe()
        Thread.sleep(forTimeInterval: 0.2)
        let last = try XCTUnwrap(stream.packets.last { $0.key })
        XCTAssertEqual(try last.decoded().brightness(), try Frame.brightness(220), accuracy: 3)
    }

    func testRotationAnnouncesTheNewSizeBeforeItsFirstPacket() throws {
        pipeline.consume(Frame.solid(1284, 2778), at: Frame.now)
        let stream = Stream(pipeline)
        stream.waitForPackets(1, within: 5)
        for _ in 0..<10 {
            pipeline.consume(Frame.solid(1284, 2778), at: Frame.now)
            Thread.sleep(forTimeInterval: 0.02)
        }
        pipeline.consume(Frame.solid(2778, 1284), at: Frame.now)
        Thread.sleep(forTimeInterval: 0.4)
        pipeline.stopEncoding()

        let log = stream.log
        let turn = try XCTUnwrap(log.firstIndex(of: .configured(1056, 488)))
        XCTAssertEqual(log.filter { !$0.isPacket }.count, 2)
        guard case .packet(let next) = log[turn + 1] else { return XCTFail("no packet after the rotation") }
        XCTAssertTrue(next.key)
        XCTAssertEqual(try next.format().dimensions.width, 1056)
        let before = log[..<turn].compactMap(\.packet).filter(\.key)
        for packet in before { XCTAssertEqual(try packet.format().dimensions.width, 488) }
    }

    func testStopWaitsForARunningCallbackAndNoneFollows() {
        let frame = Frame.solid(300, 600)
        for callback in ["configured", "packet"] {
            let entered = DispatchSemaphore(value: 0)
            let log = Log<String>()
            let slowly: @Sendable (String) -> Void = { name in
                guard name == callback else { return }
                log.add("begin")
                entered.signal()
                Thread.sleep(forTimeInterval: 0.1)
                log.add("end")
            }
            pipeline.consume(frame, at: Frame.now)
            pipeline.startEncoding(onConfigured: { _, _ in slowly("configured") }, onPacket: { _, _, _ in slowly("packet") })
            XCTAssertEqual(entered.wait(timeout: .now() + 5), .success, callback)
            pipeline.consume(frame, at: Frame.now)   // more work is waiting when it stops
            pipeline.requestKeyframe()
            pipeline.stopEncoding()
            XCTAssertEqual(log.all, ["begin", "end"], callback)
            pipeline.consume(frame, at: Frame.now)
            Thread.sleep(forTimeInterval: 0.7)       // longer than the idle repeat
            XCTAssertEqual(log.all, ["begin", "end"], callback)
        }
    }

    func testStopAndKeyframeRequestsAreAllowedInsideTheCallback() {
        pipeline.consume(Frame.solid(300, 600), at: Frame.now)
        let packets = Log<Bool>()
        let stopped = expectation(description: "stopped from the callback")
        pipeline.startEncoding(onConfigured: { _, _ in }, onPacket: { [pipeline] _, key, _ in
            packets.add(key)
            guard packets.all.count == 2 else { return pipeline.requestKeyframe() }
            pipeline.stopEncoding()
            stopped.fulfill()
        })
        wait(for: [stopped], timeout: 2)
        Thread.sleep(forTimeInterval: 0.7)
        XCTAssertEqual(packets.all, [true, true])
    }

    func testStartBeforeTheFirstFrameAndStartAgain() {
        let early = Stream(pipeline)
        Thread.sleep(forTimeInterval: 0.2)
        XCTAssertEqual(early.log, [])
        pipeline.consume(Frame.solid(300, 600), at: Frame.now)
        early.waitForPackets(1, within: 5)

        let count = early.packets.count
        let second = Stream(pipeline)   // replaces the first
        second.waitForPackets(1, within: 5)
        XCTAssertEqual(second.log.first, .configured(300, 600))
        XCTAssertEqual(second.packets.first?.key, true)
        XCTAssertLessThanOrEqual(early.packets.count, count + 1)
        pipeline.stopEncoding()
        pipeline.stopEncoding()
        pipeline.requestKeyframe()
    }

    // MARK: Encoder

    func testTheEncodedSizeFitsTheLongEdgeAndIsEven() {
        let cases = [(1284, 2778, 488, 1056), (2778, 1284, 1056, 488), (1170, 2532, 488, 1056),
                     (300, 600, 300, 600), (301, 599, 302, 600), (2048, 2732, 792, 1056)]
        for (width, height, encodedWidth, encodedHeight) in cases {
            let size = H264Encoder.outputSize(width: width, height: height)
            XCTAssertEqual([size.width, size.height], [encodedWidth, encodedHeight], "\(width)x\(height)")
        }
    }

    /// Continuous integration machines have no hardware encoder.
    func testTheSoftwareEncoderDeliversEachFrameWithoutTheNextOne() throws {
        let packets = Log<Packet>()
        let encoder = try H264Encoder(sourceWidth: 1284, sourceHeight: 2778, allowHardware: false) {
            packets.add(Packet(timestamp: $0, key: $1, data: $2))
        }
        for index in 1...3 {
            XCTAssertTrue(try encoder.encode(Frame.solid(1284, 2778, luma: 150), timestamp: UInt64(index) * 33_000_000,
                                             forceKey: index == 3))
            let delivered = expectation(for: NSPredicate { _, _ in packets.all.count == index }, evaluatedWith: nil)
            wait(for: [delivered], timeout: 5)
        }
        encoder.finish()
        XCTAssertEqual(packets.all.map(\.key), [true, false, true])
        XCTAssertEqual(packets.all.map(\.timestamp), [33_000_000, 66_000_000, 99_000_000])
        XCTAssertEqual(try packets.all[2].decoded().brightness(), try Frame.brightness(150), accuracy: 3)
    }

    func testAtMostThreeFramesAreInFlightAndNoneOfThemIsLost() throws {
        let delivered = Log<UInt64>()
        let encoder = try H264Encoder(sourceWidth: 300, sourceHeight: 600, allowHardware: false) { timestamp, _, _ in
            delivered.add(timestamp)
            Thread.sleep(forTimeInterval: 0.05)
        }
        let frame = Frame.solid(300, 600)
        var accepted: [UInt64] = []
        for timestamp in 1...12 {
            if try encoder.encode(frame, timestamp: UInt64(timestamp) * 33_000_000, forceKey: false) {
                accepted.append(UInt64(timestamp) * 33_000_000)
            }
            XCTAssertLessThanOrEqual(accepted.count - delivered.all.count, 3)
        }
        XCTAssertLessThan(accepted.count, 12, "a slow encoder must drop, not queue")
        encoder.finish()
        XCTAssertEqual(delivered.all, accepted)
    }

    // MARK: Pace

    func testThePacerHalvesSixtyAndKeepsThirty() {
        for (rate, expected) in [(60.0, 30), (30.0, 30), (120.0, 30), (20.0, 20)] {
            var pacer = FramePipelinePacer(fps: 30)
            let admitted = (0..<Int(rate)).filter { index in
                let jitter = index % 2 == 0 ? 0.002 : -0.002
                return pacer.admit(100 + Double(index) / rate + jitter)
            }
            XCTAssertEqual(Double(admitted.count), Double(expected), accuracy: 1, "\(rate) fps")
        }
    }

    func testAPauseIsNotFollowedByABurst() {
        var pacer = FramePipelinePacer(fps: 30)
        XCTAssertTrue(pacer.admit(0))
        XCTAssertTrue(pacer.admit(10))
        XCTAssertFalse(pacer.admit(10.01))
        XCTAssertTrue(pacer.admit(10.034))
    }
}

// MARK: - Test helpers

/// Collects values from any thread.
final class Log<Value: Sendable>: Sendable {
    private let values = OSAllocatedUnfairLock(initialState: [Value]())
    var all: [Value] { values.withLock { $0 } }
    func add(_ value: Value) { values.withLock { $0.append(value) } }
}

enum Frame {
    static var now: CMTime { CMClockGetTime(CMClockGetHostTimeClock()) }

    /// What `Picture` reads for this luma. Video and image files use different transfer curves.
    static func brightness(_ luma: UInt8) throws -> Double { try Picture(solid(16, 16, luma: luma)).brightness() }

    /// A gray frame as the capture delivers it: 420f, IOSurface backed.
    static func solid(_ width: Int, _ height: Int, luma: UInt8 = 128) -> CVPixelBuffer {
        var created: CVPixelBuffer?
        CVPixelBufferCreate(nil, width, height, kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
                            [kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary] as CFDictionary, &created)
        let buffer = created!
        CVPixelBufferLockBaseAddress(buffer, [])
        for (plane, value) in [(0, luma), (1, 128)] {
            memset(CVPixelBufferGetBaseAddressOfPlane(buffer, plane)!, Int32(value),
                   CVPixelBufferGetBytesPerRowOfPlane(buffer, plane) * CVPixelBufferGetHeightOfPlane(buffer, plane))
        }
        CVPixelBufferUnlockBaseAddress(buffer, [])
        CVBufferSetAttachments(buffer, [
            kCVImageBufferYCbCrMatrixKey: kCVImageBufferYCbCrMatrix_ITU_R_709_2,
            kCVImageBufferColorPrimariesKey: kCVImageBufferColorPrimaries_ITU_R_709_2,
            kCVImageBufferTransferFunctionKey: kCVImageBufferTransferFunction_ITU_R_709_2,
        ] as CFDictionary, .shouldPropagate)
        return buffer
    }
}

/// Gray pixels of an image, for checking what is on it.
struct Picture {
    let width: Int
    let height: Int
    private let pixels: [UInt8]

    init(png: Data) throws {
        let source = try XCTUnwrap(CGImageSourceCreateWithData(png as CFData, nil))
        XCTAssertEqual(CGImageSourceGetType(source) as String?, "public.png")
        self.init(try XCTUnwrap(CGImageSourceCreateImageAtIndex(source, 0, nil)))
    }

    init(_ image: CGImage) {
        width = image.width
        height = image.height
        var pixels = [UInt8](repeating: 0, count: width * height)
        let context = CGContext(data: &pixels, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width,
                                space: CGColorSpace(name: CGColorSpace.genericGrayGamma2_2)!, bitmapInfo: 0)!
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        self.pixels = pixels
    }

    init(_ buffer: CVPixelBuffer) throws {
        var image: CGImage?
        VTCreateCGImageFromCVPixelBuffer(buffer, options: nil, imageOut: &image)
        self.init(try XCTUnwrap(image))
    }

    /// Mean 0...255 of a part given in 0...1, origin at the top left.
    func brightness(_ part: CGRect = CGRect(x: 0, y: 0, width: 1, height: 1)) -> Double {
        let columns = Int(part.minX * Double(width))..<Int(part.maxX * Double(width))
        let rows = Int(part.minY * Double(height))..<Int(part.maxY * Double(height))
        let sum = rows.reduce(0) { sum, row in columns.reduce(sum) { $0 + Int(pixels[row * width + $1]) } }
        return Double(sum) / Double(columns.count * rows.count)
    }
}

private struct Movie {
    let size: CGSize
    let duration: Double
    let codec: CMVideoCodecType
    private let generator: AVAssetImageGenerator

    init(_ url: URL) async throws {
        XCTAssertEqual(url.pathExtension, "mov")
        let asset = AVURLAsset(url: url)
        let tracks = try await asset.loadTracks(withMediaType: .video)
        let track = try XCTUnwrap(tracks.first)
        let (size, formats) = try await track.load(.naturalSize, .formatDescriptions)
        self.size = size
        codec = try XCTUnwrap(formats.first).mediaSubType.rawValue
        duration = try await asset.load(.duration).seconds
        generator = AVAssetImageGenerator(asset: asset)
        generator.requestedTimeToleranceBefore = CMTime(seconds: 0.05, preferredTimescale: 600)
        generator.requestedTimeToleranceAfter = .zero
    }

    func picture(at seconds: Double) async throws -> Picture {
        Picture(try await generator.image(at: CMTime(seconds: seconds, preferredTimescale: 600)).image)
    }
}

/// One Annex-B access unit.
private struct Packet: Equatable, Sendable {
    let timestamp: UInt64
    let key: Bool
    let data: Data

    var units: [Data] {
        var units: [Data] = []
        var start: Int?
        var index = 0
        while index + 4 <= data.count {
            guard data[index..<index + 4].elementsEqual([0, 0, 0, 1]) else { index += 1; continue }
            if let start { units.append(data[start..<index]) }
            start = index + 4
            index += 4
        }
        if let start { units.append(data[start...]) }
        return units.map { Data($0) }
    }

    /// SPS, PPS, then an IDR slice. Some encoders put an SEI message before the slice.
    var startsAStream: Bool {
        let types = units.map { $0[0] & 0x1F }
        return key && types.starts(with: [7, 8]) && types.last == 5
    }

    func format() throws -> CMVideoFormatDescription {
        try CMVideoFormatDescription(h264ParameterSets: units.filter { [7, 8].contains($0[0] & 0x1F) },
                                     nalUnitHeaderLength: 4)
    }

    /// Decodes a key packet on its own, as a receiver that just joined would.
    func decoded() throws -> Picture {
        let format = try format()
        var sample = Data()
        for unit in units where ![7, 8].contains(unit[0] & 0x1F) {
            withUnsafeBytes(of: UInt32(unit.count).bigEndian) { sample.append(contentsOf: $0) }
            sample.append(unit)
        }
        let block = try CMBlockBuffer(length: sample.count, flags: .assureMemoryNow)
        try sample.withUnsafeBytes { try block.replaceDataBytes(with: $0) }
        let buffer = try CMSampleBuffer(dataBuffer: block, formatDescription: format, numSamples: 1,
                                        sampleTimings: [.invalid], sampleSizes: [sample.count])
        var session: VTDecompressionSession?
        VTDecompressionSessionCreate(allocator: nil, formatDescription: format, decoderSpecification: nil,
                                     imageBufferAttributes: nil, outputCallback: nil, decompressionSessionOut: &session)
        let decoder = try XCTUnwrap(session)
        defer { VTDecompressionSessionInvalidate(decoder) }
        let pictures = Log<Picture>()
        VTDecompressionSessionDecodeFrame(decoder, sampleBuffer: buffer, flags: [], infoFlagsOut: nil) { status, _, image, _, _ in
            XCTAssertEqual(status, noErr)
            if let image, let picture = try? Picture(image) { pictures.add(picture) }
        }
        return try XCTUnwrap(pictures.all.first)
    }
}

/// An encoding session that records its callbacks in order.
private final class Stream: Sendable {
    enum Entry: Equatable, Sendable {
        case configured(Int, Int)
        case packet(Packet)

        var packet: Packet? { if case .packet(let packet) = self { packet } else { nil } }
        var isPacket: Bool { packet != nil }
    }

    private let entries = Log<Entry>()
    var log: [Entry] { entries.all }
    var packets: [Packet] { log.compactMap(\.packet) }

    init(_ pipeline: FramePipeline) {
        pipeline.startEncoding(onConfigured: { [entries] in entries.add(.configured($0, $1)) },
                               onPacket: { [entries] in entries.add(.packet(Packet(timestamp: $0, key: $1, data: $2))) })
    }

    func waitForPackets(_ count: Int, within timeout: TimeInterval, file: StaticString = #filePath, line: UInt = #line) {
        let end = Date().addingTimeInterval(timeout)
        while packets.count < count, Date() < end { Thread.sleep(forTimeInterval: 0.002) }
        XCTAssertGreaterThanOrEqual(packets.count, count, file: file, line: line)
    }
}

private func assertThrows<E: Error & Equatable>(_ expected: E, file: StaticString = #filePath, line: UInt = #line,
                                                _ body: () async throws -> Void) async {
    do {
        try await body()
        XCTFail("did not throw", file: file, line: line)
    } catch {
        XCTAssertEqual(error as? E, expected, file: file, line: line)
    }
}
