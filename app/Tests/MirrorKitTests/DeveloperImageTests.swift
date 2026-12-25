import CryptoKit
import XCTest
@testable import MirrorKit

/// Small files in place of the image. Nothing leaves this Mac.
final class DeveloperImageTests: XCTestCase {
    private let folder = FileManager.default.temporaryDirectory.appendingPathComponent("image-\(UUID().uuidString)")
    private var xcode: URL { folder.appendingPathComponent("xcode") }
    private var downloads: URL { folder.appendingPathComponent("downloads") }
    private var origin: URL { folder.appendingPathComponent("origin") }
    private let contents = ["BuildManifest.plist": Data("manifest".utf8), "Image.dmg": Data(repeating: 7, count: 300_000)]

    override func tearDown() { try? FileManager.default.removeItem(at: folder) }

    private func image() -> DeveloperImage {
        let files = contents.sorted { $0.key < $1.key }.map { name, data in
            DeveloperImage.File(name: name, size: Int64(data.count),
                                sha256: SHA256.hash(data: data).map { String(format: "%02x", $0) }.joined())
        }
        return DeveloperImage(xcode: xcode, downloads: downloads, origin: origin, files: [.cryptex: files, .personalized: files])
    }
    private func write(_ data: Data, _ path: String) throws {
        let file = folder.appendingPathComponent(path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try data.write(to: file)
    }
    private func publish(_ name: String = "Xcode_iOS_DDI_Cryptex") throws {
        for (file, data) in contents { try write(data, "origin/\(name)/\(file)") }
    }
    private func installXcode(_ build: String?) throws {
        let version = build.map { ["ProductBuildVersion": $0] } ?? [:]
        try write(PropertyListSerialization.data(fromPropertyList: version, format: .xml, options: 0), "xcode/version.plist")
        try write(Data(), "xcode/Restore/BuildManifest.plist")
    }

    // MARK: Which image

    func testTheVersionOfThePhoneDecidesTheForm() {
        for (version, form) in [("27.0", DeveloperImage.Form.cryptex), ("27.3.1", .cryptex), ("28", .cryptex), ("26.4", .personalized),
                                ("18.5", .personalized), ("", .cryptex)] {
            XCTAssertEqual(DeveloperImage.Form(osVersion: version), form, version)
        }
    }
    func testXcodeCountsFrom27On() throws {
        XCTAssertNil(image().local(.cryptex), "no Xcode")
        for (build, counts) in [("27C47", true), ("28A5", true), ("26E100", false), ("16F6", false), ("", false), (nil, false)] {
            try installXcode(build)
            for form in DeveloperImage.Form.allCases {
                XCTAssertEqual(image().local(form)?.lastPathComponent, counts ? "Restore" : nil, build ?? "none")
            }
        }
    }
    func testXcodeWithoutTheFilesDoesNotCount() throws {
        try installXcode("27C47")
        try FileManager.default.removeItem(at: xcode.appendingPathComponent("Restore"))
        XCTAssertNil(image().local(.cryptex))
    }

    // MARK: Download

    func testADownloadIsKeptForThisFormOnly() async throws {
        try publish()
        let seen = Bytes()
        let place = try await image().download(.cryptex) { seen.add($0) }
        for (name, data) in contents { XCTAssertEqual(try Data(contentsOf: place.appendingPathComponent(name)), data) }
        XCTAssertEqual(image().local(.cryptex)?.path, place.path)
        XCTAssertNil(image().local(.personalized))
        XCTAssertEqual(seen.all.last, image().size(of: .cryptex))
        XCTAssertEqual(seen.all, seen.all.sorted(), "never backwards")
        XCTAssertLessThanOrEqual(seen.all.max()!, image().size(of: .cryptex))
    }
    func testEachFormHasItsOwnSource() async throws {
        try publish("Xcode_iOS_DDI_Personalized")
        _ = try await image().download(.personalized) { _ in }
        XCTAssertNotNil(image().local(.personalized))
        do { _ = try await image().download(.cryptex) { _ in }; XCTFail("nothing is published there") } catch {}
    }
    func testAChangedFileIsRefused() async throws {
        try publish()
        // Of the same size, so that only the content tells.
        try write(Data(repeating: 8, count: 300_000), "origin/Xcode_iOS_DDI_Cryptex/Image.dmg")
        do { _ = try await image().download(.cryptex) { _ in }; XCTFail("accepted") } catch { XCTAssertTrue(error is DeveloperImage.Changed) }
        XCTAssertNil(image().local(.cryptex))
    }
    func testTheNextTryFetchesOnlyWhatIsMissing() async throws {
        try publish()
        let dmg = origin.appendingPathComponent("Xcode_iOS_DDI_Cryptex/Image.dmg")
        try FileManager.default.removeItem(at: dmg)
        do { _ = try await image().download(.cryptex) { _ in }; XCTFail("one file is missing") } catch {}
        XCTAssertNil(image().local(.cryptex))
        try contents["Image.dmg"]!.write(to: dmg)
        try FileManager.default.removeItem(at: origin.appendingPathComponent("Xcode_iOS_DDI_Cryptex/BuildManifest.plist"))
        _ = try await image().download(.cryptex) { _ in }
        XCTAssertNotNil(image().local(.cryptex))
    }
    func testACutFileIsFetchedAgain() async throws {
        try publish()
        let place = try await image().download(.cryptex) { _ in }
        try Data("cut".utf8).write(to: place.appendingPathComponent("Image.dmg"))
        XCTAssertNil(image().local(.cryptex))
        _ = try await image().download(.cryptex) { _ in }
        XCTAssertNotNil(image().local(.cryptex))
    }

    // MARK: The real list

    func testThePublishedFilesArePinned() {
        XCTAssertTrue(DeveloperImage.origin.absoluteString.hasPrefix("https://"))
        XCTAssertTrue(DeveloperImage.origin.path.contains("/ddi-\(DeveloperImage.build)"), "a tag, not a branch")
        XCTAssertTrue(DeveloperImage.origin.path.hasPrefix("/doronz88/DeveloperDiskImage/") && DeveloperImage.source.hasSuffix("doronz88/DeveloperDiskImage"))
        for form in DeveloperImage.Form.allCases {
            let files = DeveloperImage.files[form]!
            XCTAssertTrue(files.contains { $0.name == "BuildManifest.plist" } && files.contains { $0.name == "Image.dmg" })
            XCTAssertTrue(files.allSatisfy { $0.sha256.count == 64 && $0.size > 0 })
            XCTAssertEqual(Double(DeveloperImage(files: nil).size(of: form)) / 1_000_000, 20.4, accuracy: 0.2)
        }
    }
}

private final class Bytes: @unchecked Sendable {
    private let lock = NSLock()
    private var values: [Int64] = []
    var all: [Int64] { lock.withLock { values } }
    func add(_ value: Int64) { lock.withLock { values.append(value) } }
}
