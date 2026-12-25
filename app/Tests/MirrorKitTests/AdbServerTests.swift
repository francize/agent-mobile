import XCTest
@testable import MirrorKit

/// With a script in place of adb. The real server of this Mac is never asked or started.
final class AdbServerTests: XCTestCase {
    private var folder: URL!

    override func setUpWithError() throws {
        folder = FileManager.default.temporaryDirectory.appendingPathComponent("adb-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
    }
    override func tearDownWithError() throws { try FileManager.default.removeItem(at: folder) }

    @discardableResult
    private func tool(_ path: String, _ script: String = "exit 0", mode: Int = 0o755) throws -> URL {
        let file = folder.appendingPathComponent(path)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try "#!/bin/sh\n\(script)\n".write(to: file, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: mode], ofItemAtPath: file.path)
        return file
    }
    private func locate(_ environment: [String: String] = [:]) -> String? {
        AdbServer.locate(environment: environment, home: folder.path, common: ["\(folder.path)/common"])?.path
    }

    func testStartsOnThePortOfTheHelperWithoutLookingAtTheNetwork() async throws {
        let log = folder.appendingPathComponent("log").path
        let adb = try tool("adb", "echo \"$* mdns=$ADB_MDNS\" > '\(log)'; cat >> '\(log)'; echo noise; echo noise >&2")
        let started = await AdbServer.start(adb)
        XCTAssertTrue(started)
        XCTAssertEqual(try String(contentsOfFile: log, encoding: .utf8), "-P 5037 start-server mdns=0\n", "and stdin is empty")
    }
    func testAServerThatStaysDoesNotHoldTheStartUp() async throws {
        let adb = try tool("adb", "sleep 3 &\nexit 0")
        let began = Date()
        let started = await AdbServer.start(adb)
        XCTAssertTrue(started)
        XCTAssertLessThan(Date().timeIntervalSince(began), 2)
    }
    func testFailuresAreReported() async throws {
        let refused = await AdbServer.start(try tool("refuses", "exit 1"))
        XCTAssertFalse(refused)
        let missing = await AdbServer.start(folder.appendingPathComponent("missing"))
        XCTAssertFalse(missing)
    }
    func testAStartThatHangsEnds() async throws {
        let began = Date()
        let started = await AdbServer.start(try tool("hangs", "exec sleep 20"), timeout: 0.3)
        XCTAssertFalse(started)
        XCTAssertLessThan(Date().timeIntervalSince(began), 5)
    }
    func testWhereItIsLookedFor() throws {
        XCTAssertNil(locate())
        try tool("common/adb")
        XCTAssertEqual(locate(), "\(folder.path)/common/adb")
        try tool("bin/adb")
        XCTAssertEqual(locate(["PATH": "/nowhere:\(folder.path)/bin"]), "\(folder.path)/bin/adb")
        try tool("Library/Android/sdk/platform-tools/adb")
        XCTAssertEqual(locate(["PATH": "\(folder.path)/bin"]), "\(folder.path)/Library/Android/sdk/platform-tools/adb")
        try tool("sdk/platform-tools/adb")
        XCTAssertEqual(locate(["ANDROID_HOME": "\(folder.path)/sdk"]), "\(folder.path)/sdk/platform-tools/adb")
    }
    func testAFileThatCannotRunIsNoAdb() throws {
        try tool("common/adb", mode: 0o644)
        XCTAssertNil(locate())
    }
    func testWhetherAServerListens() async throws {
        let descriptor = socket(AF_INET, SOCK_STREAM, 0)
        var address = sockaddr_in()
        address.sin_family = sa_family_t(AF_INET)
        address.sin_addr.s_addr = inet_addr("127.0.0.1")
        var size = socklen_t(MemoryLayout<sockaddr_in>.size)
        let bound = withUnsafeMutablePointer(to: &address) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.bind(descriptor, $0, size) == 0 && listen(descriptor, 4) == 0 && getsockname(descriptor, $0, &size) == 0
            }
        }
        XCTAssertTrue(bound)
        let port = UInt16(bigEndian: address.sin_port)
        let whileOpen = await AdbServer.isRunning(port: port)
        XCTAssertTrue(whileOpen)
        close(descriptor)
        let afterwards = await AdbServer.isRunning(port: port)
        XCTAssertFalse(afterwards)
    }
}
