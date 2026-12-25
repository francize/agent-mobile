import AppKit
import XCTest
@testable import AgentMobile
@testable import MirrorKit

/// An Android phone on a Mac where nobody has started adb. No real adb and no real USB are involved.
final class AdbTests: AppTestCase {
    private let first = "DEMO-0001"
    private let droid = "DROID-0001"
    private let phone = Device(id: "DROID-0001", platform: .android, name: "Demo Android", model: "Demo", productType: "demo",
                               osVersion: "13", support: .supported, trust: .trusted)
    private let tool = URL(fileURLWithPath: "/nowhere/adb")
    private var serverRuns = false
    private var starts = 0
    /// What `adb start-server` does here.
    private var startWorks = true
    private var installed = true
    private var holdsStart = false

    /// `iPhone` false: the helper lists nothing until the test says so.
    private func begin(iPhone: Bool = false, auto: Bool = false) async throws {
        if !iPhone { set("FAKE_ANDROID", "none") }
        try await launch("app", live: false, auto: auto)
        model.adbIsRunning = { [unowned self] in serverRuns }
        model.findAdb = { [unowned self] in installed ? tool : nil }
        model.startAdbServer = { [unowned self] url in
            XCTAssertEqual(url, tool)
            starts += 1
            while holdsStart { try? await Task.sleep(for: .milliseconds(5)) }
            serverRuns = startWorks
            return startWorks
        }
        try await until("listed") { self.model.devices.isEmpty != iPhone && self.model.account != nil }
    }
    private func settle() async throws { try await Task.sleep(for: .milliseconds(100)) }

    // MARK: Who sees it

    func testWithoutAnAndroidPhoneNothingIsOffered() async throws {
        try await begin(iPhone: true)
        model.androidsOnUSB([])
        try await settle()
        XCTAssertNil(model.adb)
        XCTAssertEqual(starts, 0)
    }
    func testARunningServerIsLeftAlone() async throws {
        try await begin()
        serverRuns = true
        model.androidsOnUSB([droid])
        try await settle()
        XCTAssertNil(model.adb)
        XCTAssertEqual(starts, 0)
        XCTAssertEqual(model.setupCard, .noDevice)
    }
    func testAPhoneWithoutAServerIsOfferedButNothingStarts() async throws {
        try await begin()
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        XCTAssertEqual(model.setupCard, .adb(.stopped))
        try await settle()
        XCTAssertEqual(starts, 0, "only a click starts it")
    }
    func testUnpluggingTakesTheOfferBack() async throws {
        try await begin()
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        model.androidsOnUSB([])
        XCTAssertNil(model.adb)
        XCTAssertEqual(model.setupCard, .noDevice)
    }
    func testNextToAnIPhoneOnlyTheSidebarOffersIt() async throws {
        try await begin(iPhone: true)
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        XCTAssertEqual(model.setupCard, .ready)
        XCTAssertEqual(model.selectedID, first)
    }
    func testAServerStartedElsewhereEndsTheOffer() async throws {
        try await begin()
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        model.devicesChanged([phone])
        XCTAssertNil(model.adb)
    }
    func testAServerThatEndsIsOfferedAgainButNotForced() async throws {
        try await begin(auto: true)
        serverRuns = true
        model.androidsOnUSB([droid]); model.devicesChanged([phone])
        try await until("live") { self.model.control == .ready }
        serverRuns = false
        model.devicesChanged([])
        try await until("offered") { self.model.adb == .stopped }
        try await settle()
        XCTAssertEqual(starts, 0, "someone may have stopped it on purpose")
    }

    // MARK: One click

    func testOneClickStartsItAndThePhoneAppears() async throws {
        try await begin()
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        holdsStart = true
        model.perform(.adb(.stopped)); model.adbClicked()
        XCTAssertEqual(model.setupCard, .adb(.starting))
        holdsStart = false
        try await until("waits for the list") { self.model.adbWait != nil }
        XCTAssertEqual(starts, 1, "a second click changes nothing")
        XCTAssertEqual(model.adb, .starting)
        model.devicesChanged([phone])
        XCTAssertNil(model.adb)
        XCTAssertNil(model.adbWait)
        XCTAssertEqual(model.selectedID, droid, "at once, there is no iPhone to wait for")
        XCTAssertEqual(model.setupCard, .ready)
        XCTAssertTrue(model.isFresh(phone))
        XCTAssertEqual(android.calls, [], "starting adb is not connecting")
    }
    func testAServerThatRunsByNowIsNotStartedAgain() async throws {
        try await begin()
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        serverRuns = true
        model.adbClicked()
        try await until("waits") { self.model.adbWait != nil }
        XCTAssertEqual(starts, 0)
    }
    func testAFailedStartCanBeTriedAgain() async throws {
        try await begin()
        startWorks = false
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        model.adbClicked()
        try await until("failed") { self.model.setupCard == .adb(.failed) }
        startWorks = true
        model.perform(.adb(.failed))
        try await until("waits") { self.model.adbWait != nil }
        XCTAssertEqual(starts, 2)
    }
    func testAPhoneThatNeverAppearsIsAFailure() async throws {
        try await begin()
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        model.adbClicked()
        try await until("waits") { self.model.adbWait != nil }
        model.adbWait?.fire()
        XCTAssertEqual(model.adb, .failed)
        model.devicesChanged([phone])
        XCTAssertNil(model.adb, "late is not never")
    }
    func testAPhoneUnpluggedWhileItStartsLeavesNothingBehind() async throws {
        try await begin()
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        holdsStart = true
        model.adbClicked()
        model.androidsOnUSB([])
        holdsStart = false
        try await settle()
        XCTAssertNil(model.adb)
        XCTAssertNil(model.adbWait)
    }

    // MARK: Not installed

    func testWithoutAdbTheClickExplainsHowToInstallIt() async throws {
        try await begin()
        installed = false
        model.androidsOnUSB([droid])
        try await until("offered") { self.model.adb == .stopped }
        XCTAssertFalse(model.showsAdbHelp, "nothing pops up by itself")
        model.adbClicked()
        XCTAssertEqual(model.setupCard, .adb(.notInstalled))
        XCTAssertTrue(model.showsAdbHelp)
        model.copyAdbCommand()
        XCTAssertEqual(clipboard.string(forType: .string), "brew install --cask android-platform-tools")
        model.showsAdbHelp = false
        model.adbClicked()
        XCTAssertTrue(model.showsAdbHelp)
        model.appBecameActive()
        XCTAssertEqual(model.adb, .notInstalled)
        installed = true
        model.appBecameActive()
        XCTAssertEqual(model.adb, .stopped)
        XCTAssertEqual(starts, 0)
    }

    // MARK: Without a click

    func testAPhoneThatMayMirrorByItselfAlsoStartsAdb() async throws {
        try await begin(auto: true)
        model.androidsOnUSB([droid])
        try await until("started") { self.model.adbWait != nil }
        XCTAssertEqual(starts, 1)
        model.devicesChanged([phone])
        try await until("live") { self.model.control == .ready }
        XCTAssertEqual(android.calls, ["start DROID-0001"])
    }
    func testThatNeverOpensTheInstallHelp() async throws {
        try await begin(auto: true)
        installed = false
        model.androidsOnUSB([droid])
        try await until("known") { self.model.adb == .notInstalled }
        XCTAssertFalse(model.showsAdbHelp)
    }
    func testTheDemoNeverLooksAtUSB() async throws {
        try await launch("--demo", live: false)
        model.watchUSB()
        XCTAssertNil(model.androidUSB)
    }
}
