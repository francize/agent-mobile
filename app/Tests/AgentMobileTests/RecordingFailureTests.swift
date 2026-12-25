import AVFoundation
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// Recording onto a small disk image that fills up.
final class RecordingFailureTests: AppTestCase {
    private func attachDisk(megabytes: Int) throws {
        let image = files.appendingPathExtension("dmg")
        addTeardownBlock { try? FileManager.default.removeItem(at: image) }
        try hdiutil("create", "-size", "\(megabytes)m", "-fs", "HFS+", "-volname", "AgentMobileTests", image.path)
        try hdiutil("attach", "-nobrowse", "-mountpoint", files.path, image.path)
        // Before the test case removes its folder, which is the mount point.
        addTeardownBlock { [files] in try self.hdiutil("detach", "-force", files.path) }
    }
    private func hdiutil(_ arguments: String...) throws {
        let p = Process(); p.executableURL = URL(fileURLWithPath: "/usr/bin/hdiutil")
        p.arguments = arguments; p.standardOutput = FileHandle.nullDevice; p.standardError = FileHandle.nullDevice
        try p.run(); p.waitUntilExit()
        guard p.terminationStatus == 0 else { throw XCTSkip("hdiutil \(arguments[0]) failed") }
    }
    /// Noise does not compress: half a megabyte per frame.
    private func fillDisk(until done: @escaping @MainActor () -> Bool) async throws {
        try await until("disk full", 20) { self.source.noise(1170, 2532); return done() }
    }
    func testAFullDiskEndsTheRecordingAtOnceAndSaysSo() async throws {
        try attachDisk(megabytes: 12)
        try await launch()
        model.toggleRecording()
        XCTAssertTrue(model.isRecording)
        try await fillDisk { self.model.toast != nil }
        XCTAssertFalse(model.isRecording, "the clock stops")
        XCTAssertEqual(model.toast, Toast(message: L("toast.recording.failed"), isError: true))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: files.path).filter { $0.hasSuffix("mov") }, [], "nothing that no player opens")
    }
    func testWhatWasRecordedBeforeTheDiskWasFullIsKept() async throws {
        try attachDisk(megabytes: 12)
        try await launch()
        model.toggleRecording()
        try await until("11 s", 15) { self.source.frame(1170, 2532); return self.model.recordingSeconds == 11 }
        try await fillDisk { self.model.toast != nil }
        XCTAssertFalse(model.isRecording)
        let toast = try XCTUnwrap(model.toast)
        XCTAssertEqual(toast.message, L("toast.recording.partial")); XCTAssertTrue(toast.isError)
        let movie = AVURLAsset(url: try XCTUnwrap(toast.file, "Reveal needs the file"))
        let seconds = try await movie.load(.duration).seconds
        XCTAssertGreaterThan(seconds, 9)
    }
}
