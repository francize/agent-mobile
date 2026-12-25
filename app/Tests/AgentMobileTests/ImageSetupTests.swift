import AppKit
import CryptoKit
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// From the banner to working touch. The image is a few bytes on this Mac and the phone is the fake helper.
final class ImageSetupTests: AppTestCase {
    private var folder: URL { files.appendingPathComponent("image") }
    private let content = Data("image".utf8)

    /// `xcode`: this Mac has the image. `published`: it can be downloaded.
    private func begin(_ reason: String = "ddi_missing", xcode: Bool = false, published: Bool = true, origin: URL? = nil) async throws {
        set("FAKE_CONTROL", reason)
        try await launch("app", live: false)
        for form in ["Cryptex", "Personalized"] where published {
            try write(content, "origin/Xcode_iOS_DDI_\(form)/Image.dmg")
        }
        if xcode {
            try write(PropertyListSerialization.data(fromPropertyList: ["ProductBuildVersion": "27C47"], format: .xml, options: 0), "xcode/version.plist")
            try write(Data(), "xcode/Restore/BuildManifest.plist")
        }
        let file = DeveloperImage.File(name: "Image.dmg", size: Int64(content.count),
                                       sha256: SHA256.hash(data: content).map { String(format: "%02x", $0) }.joined())
        model.developerImage = DeveloperImage(xcode: folder.appendingPathComponent("xcode"), downloads: folder.appendingPathComponent("downloads"),
                                              origin: origin ?? folder.appendingPathComponent("origin"), files: [.cryptex: [file], .personalized: [file]])
        try await until("view only") { self.model.bannerReason != nil }
    }
    private func write(_ data: Data, _ path: String) throws {
        let file = folder.appendingPathComponent(path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: file)
    }
    private func installs() throws -> [[String: Any]] {
        try String(contentsOf: log, encoding: .utf8).split(separator: "\n")
            .compactMap { try JSONSerialization.jsonObject(with: Data($0.utf8)) as? [String: Any] }
            .filter { $0["t"] as? String == "image.install" }
    }

    // MARK: Install

    func testNothingHappensWithoutAClick() async throws {
        try await begin(xcode: true)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertNil(model.imageSetup)
        XCTAssertFalse(model.asksForDownload)
        let sent = try await flush()
        XCTAssertFalse(sent.contains { $0.hasPrefix("image") || $0.hasPrefix("developer_mode") })
    }
    func testTheImageOfXcodeIsInstalledWithoutAQuestion() async throws {
        try await begin(xcode: true)
        model.installImage()
        XCTAssertEqual(model.imageSetup, .installing)
        XCTAssertFalse(model.asksForDownload)
        model.installImage()   // a second click
        try await until("touch") { self.model.control == .ready }
        XCTAssertNil(model.imageSetup)
        XCTAssertNil(model.bannerReason)
        let sent = try installs()
        XCTAssertEqual(sent.count, 1)
        XCTAssertEqual(sent[0]["udid"] as? String, "DEMO-0001")
        XCTAssertEqual(sent[0]["dir"] as? String, folder.appendingPathComponent("xcode/Restore").path)
        XCTAssertEqual(sent[0]["replace"] as? Bool, false)
        XCTAssertTrue(model.isLive, "the picture was never interrupted")
        XCTAssertEqual(source.calls, ["start DEMO-0001"])
    }
    func testAnOldImageIsReplaced() async throws {
        try await begin("ddi_outdated", xcode: true)
        model.installImage()
        try await until("touch") { self.model.control == .ready }
        XCTAssertEqual(try installs().map { $0["replace"] as? Bool }, [true])
    }
    func testADownloadIsAskedForOnceAndThenKept() async throws {
        set("FAKE_SETUP", "locked,ok")
        try await begin()
        model.installImage()
        XCTAssertTrue(model.asksForDownload)
        XCTAssertNil(model.imageSetup, "nothing before the answer")
        XCTAssertEqual(try installs().count, 0)

        model.asksForDownload = false
        model.downloadImage()
        XCTAssertEqual(model.imageSetup, .downloading(0))
        try await until("refused") { self.model.imageSetup == .failed(.install(.locked)) }
        model.installImage()
        XCTAssertFalse(model.asksForDownload, "it is here now")
        try await until("touch") { self.model.control == .ready }
        XCTAssertEqual(Set(try installs().map { $0["dir"] as? String }), [folder.appendingPathComponent("downloads/27C47/cryptex").path])
    }
    func testAnOlderPhoneGetsTheOtherForm() async throws {
        set("FAKE_IOS", "26.1")
        try await begin()
        model.downloadImage()
        try await until("touch") { self.model.control == .ready }
        XCTAssertEqual(try installs().first?["dir"] as? String, folder.appendingPathComponent("downloads/27C47/personalized").path)
    }

    // MARK: What goes wrong

    func testAFailedDownloadCanBeRetried() async throws {
        try await begin(published: false)
        model.downloadImage()
        model.controlBannerHidden = true
        try await until("failed") { self.model.imageSetup == .failed(.download) }
        XCTAssertFalse(model.controlBannerHidden, "it has something to say")
        XCTAssertEqual(try installs().count, 0)
        model.installImage()
        XCTAssertTrue(model.asksForDownload)
    }
    func testEveryRefusalHasItsWords() async throws {
        set("FAKE_SETUP", "signing,locked,device_gone,other")
        try await begin(xcode: true)
        var words = Set<String>()
        for error in [SetupError.signing, .locked, .deviceGone, .other] {
            model.installImage()
            try await until("\(error)") { self.model.imageSetup == .failed(.install(error)) }
            words.insert(model.bannerTexts(for: .ddiMissing).step)
        }
        XCTAssertEqual(words.count, 4)
        XCTAssertEqual(commands().filter { $0 == "connect" }.count, 1, "touch is only tried after a success")
    }
    func testAFailureIsForgottenOnceTouchIsTriedAgain() async throws {
        set("FAKE_SETUP", "other")
        try await begin(xcode: true)
        model.installImage()
        try await until("failed") { self.model.imageSetup == .failed(.install(.other)) }
        model.connectControl()
        XCTAssertNil(model.imageSetup)
        try await until("banner") { self.model.bannerReason == .ddiMissing }
    }

    // MARK: Interrupted

    /// Takes connections and never answers.
    private func silentServer() throws -> (URL, Int32) {
        let server = socket(AF_INET, SOCK_STREAM, 0)
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        var size = socklen_t(MemoryLayout<sockaddr_in>.size)
        try withUnsafeMutablePointer(to: &address) {
            try $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                guard Darwin.bind(server, $0, size) == 0, listen(server, 4) == 0, getsockname(server, $0, &size) == 0 else { throw POSIXError(.EIO) }
            }
        }
        return (URL(string: "http://127.0.0.1:\(UInt16(bigEndian: address.sin_port))")!, server)
    }
    func testADownloadCanBeCancelled() async throws {
        let (origin, server) = try silentServer()
        defer { close(server) }
        try await begin(origin: origin)
        model.downloadImage()
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertEqual(model.imageSetup, .downloading(0), "still waiting")
        model.cancelImageSetup()
        XCTAssertNil(model.imageSetup)
        try await Task.sleep(for: .milliseconds(200))
        XCTAssertNil(model.imageSetup, "a cancelled download is not a failed one")
        XCTAssertEqual(model.bannerReason, .ddiMissing)
        XCTAssertEqual(try installs().count, 0)
    }
    func testLeavingThePhoneEndsTheDownload() async throws {
        let (origin, server) = try silentServer()
        defer { close(server) }
        try await begin(origin: origin)
        model.downloadImage()
        model.disconnect()
        XCTAssertNil(model.imageSetup)
        XCTAssertNil(model.imageDownload)
    }
    func testACrashOfTheHelperEndsTheWaiting() async throws {
        set("FAKE_SETUP", "wait")
        try await begin(xcode: true)
        model.installImage()
        XCTAssertEqual(model.imageSetup, .installing)
        kill(try await helperProcess(), SIGKILL)
        try await until("can be clicked again") { self.model.imageSetup == nil && self.model.bannerReason == .ddiMissing }
    }
    private func helperProcess() async throws -> pid_t {
        _ = try await flush()
        let ps = Process(); let pipe = Pipe()
        ps.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep"); ps.standardOutput = pipe
        ps.arguments = ["-P", "\(ProcessInfo.processInfo.processIdentifier)", "-f", "Fixtures/mirror-helper"]
        try ps.run(); ps.waitUntilExit()
        let text = String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        return try XCTUnwrap(text.split(separator: "\n").last.flatMap { pid_t($0) })
    }
    func testAnAnswerForAnotherPhoneChangesNothing() async throws {
        set("FAKE_SETUP", "wait")
        try await begin(xcode: true)
        model.installImage()
        model.imageInstalled(on: "DEMO-0002", error: .other)
        XCTAssertEqual(model.imageSetup, .installing)
        model.imageInstalled(on: "DEMO-0002", error: nil)
        XCTAssertEqual(model.imageSetup, .installing)
    }

    // MARK: Developer Mode

    func testTheSwitchIsShownOnAClick() async throws {
        set("FAKE_SETUP", "ok,locked,other")
        try await begin("developer_mode_off")
        var said: [Toast] = []
        for _ in 0..<3 {
            model.toast = nil
            model.revealDeveloperMode()
            try await until("answer") { self.model.toast != nil }
            said.append(model.toast!)
        }
        XCTAssertEqual(said.map(\.isError), [false, true, true])
        XCTAssertEqual(Set(said.map(\.message)).count, 3)
        XCTAssertEqual(model.bannerReason, .developerModeOff, "only the user can turn it on")
    }
}
