import XCTest
@testable import AgentMobile
@testable import MirrorKit

final class PureTests: XCTestCase {
    func testLaunchOptions() {
        var o = LaunchOptions(arguments: ["app", "--demo-ai", "--snapshot", "/tmp/a.png", "--snapshot-size", "720x560", "--snapshot-delay", "1.5", "--lang", "zh-Hans", "-x"])
        XCTAssertTrue(o.demo && o.demoAI); XCTAssertEqual(o.snapshot?.path, "/tmp/a.png")
        XCTAssertEqual(o.snapshotSize, CGSize(width: 720, height: 560)); XCTAssertEqual(o.snapshotDelay, 1.5); XCTAssertEqual(o.language, "zh-Hans")
        o = LaunchOptions(arguments: ["app"]); XCTAssertFalse(o.demo); XCTAssertNil(o.snapshot)
        o = LaunchOptions(arguments: ["app", "--snapshot-size", "0x9", "--snapshot-delay"]); XCTAssertEqual(o.snapshotSize, Metrics.window); XCTAssertEqual(o.snapshotDelay, 3)
    }
    func testStageLayoutFitsBothOrientations() {
        for frame in [CGSize(width: 1284, height: 2778), CGSize(width: 2778, height: 1284), CGSize(width: 750, height: 1334)] {
            for area in [CGSize(width: 640, height: 660), CGSize(width: 376, height: 420)] {
                let l = StageLayout(frame: frame, area: area, zoom: nil, showsBezel: true)
                XCTAssertLessThanOrEqual(l.body.width, area.width + 0.01); XCTAssertLessThanOrEqual(l.body.height, area.height + 0.01)
                XCTAssertEqual(l.screen.width / l.screen.height, frame.width / frame.height, accuracy: 0.001)
                XCTAssertEqual(l.isLandscape, frame.width > frame.height)
            }
        }
        XCTAssertEqual(StageLayout(frame: CGSize(width: 1284, height: 2778), area: .init(width: 100, height: 100), zoom: 1, showsBezel: false).screen, CGSize(width: 428, height: 926))
    }
    func testActivityLogKeepsOneRowPerActionAndALimit() {
        var log = ActivityLog()
        log.update(.tap, .started); log.update(.tap, .done); log.update(.tap, .started); log.update(.type, .skipped)
        XCTAssertEqual(log.entries.map(\.kind), [.action(.tap, .done), .action(.tap, .started), .action(.type, .skipped)])
        for i in 0..<150 { log.add(.prompt("\(i)")) }
        XCTAssertEqual(log.entries.count, 100); XCTAssertEqual(log.entries.last?.kind, .prompt("149"))
        XCTAssertEqual(Set(log.entries.map(\.id)).count, 100)
    }
    func testEveryKeyUsedInTheSourcesExistsInBothLanguages() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Sources/AgentMobile").resolvingSymlinksInPath()
        let table = { (l: String) in try PropertyListSerialization.propertyList(from: Data(contentsOf: root.appendingPathComponent("Resources/\(l).lproj/Localizable.strings")), format: nil) as! [String: String] }
        let (en, zh) = (try table("en"), try table("zh-Hans"))
        XCTAssertEqual(Set(en.keys), Set(zh.keys))
        for key in en.keys { XCTAssertEqual(en[key]!.components(separatedBy: "%").count, zh[key]!.components(separatedBy: "%").count, key) }
        var used = Set<String>()
        for case let f as URL in FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil)! where f.pathExtension == "swift" {
            let text = try String(contentsOf: f, encoding: .utf8)
            for m in text.matches(of: try Regex("\"([a-z0-9]+(?:\\.[A-Za-z0-9_]+)+)\"", as: (Substring, Substring).self)) { used.insert(String(m.1)) }
        }
        AgentActionName.allCases.forEach { used.insert("action.\($0.rawValue)"); used.insert("done.\($0.rawValue)") }
        for tool in AgentTool.allCases.map(\.rawValue) + ["other"] {
            let calls: [JSON] = tool == "scroll" ? ["above", "below", "left", "right"].map { ["show": .string($0)] } : [[:]]
            for step in calls.map({ OutsideStep(tool: tool, args: $0) }) {
                XCTAssertFalse(step.runningTitle.contains("."), "no words for \(tool)"); XCTAssertFalse(step.finishedTitle.contains("."), "no words for \(tool)")
                XCTAssertNotNil(NSImage(systemSymbolName: step.symbol, accessibilityDescription: nil), step.symbol)
            }
            if en["outside.now.\(tool)"] != nil { used.insert("outside.now.\(tool)"); used.insert("outside.done.\(tool)") }
        }
        for n in ["view", "act", "refused", "paused", "resumed", "standby", "stopped", "disconnected", "help", "helpDone", "helpRefused"] { used.insert("outside.log.\(n)") }
        for r in ["developer_mode_off", "ddi_missing", "ddi_outdated", "untrusted", "locked", "busy", "error"] { used.insert("banner.\(r).title"); used.insert("banner.\(r).step") }
        for c in ["signed_out", "not_allowed", "rate_limited", "network", "microphone", "device", "service"] { used.insert("error.\(c)") }
        for c in used.filter({ $0.hasPrefix("card.") && en[$0] == nil }) { used.remove(c); used.insert(c + ".title"); used.insert(c + ".detail") }
        let symbols: (String) -> Bool = { NSImage(systemSymbolName: $0, accessibilityDescription: nil) != nil }
        let missing = used.filter { en[$0] == nil && !symbols($0) && $0 != "transform.scale" && !$0.hasPrefix("com.") }
        XCTAssertEqual(missing, [])
        XCTAssertEqual(Set(en.keys).subtracting(used), [], "unused strings")
    }
    /// The texts of the app and the declared version, `MIN_SUPPORTED_IOS` in the helper, must not drift apart.
    func testWordsAboutSupportedVersions() throws {
        let project = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        for (language, readme, section, tested) in [("en", "README.md", "Developer disk image", "tested"), ("zh-Hans", "README.zh-CN.md", "开发者磁盘镜像", "测试")] {
            let table = try PropertyListSerialization.propertyList(from: Data(contentsOf: project.appendingPathComponent("app/Sources/AgentMobile/Resources/\(language).lproj/Localizable.strings")), format: nil) as! [String: String]
            XCTAssertEqual(table.filter { $0.value.contains(tested) }, [:])
            for key in ["card.noDevice.detail", "badge.unverified.detail"] { XCTAssertTrue(table[key]!.contains("iOS 18"), key) }
            // iOS hides the setting until a developer tool has asked for it.
            XCTAssertTrue(table["banner.developer_mode_off.step"]!.contains(table["banner.reveal"]!))
            XCTAssertTrue(table["image.ask.detail"]!.contains("Xcode 27"))
            let text = try String(contentsOf: project.appendingPathComponent(readme), encoding: .utf8)
            XCTAssertTrue(text.contains("# \(section)\n"), "the banner names this section")
            XCTAssertTrue(table["image.failed.other"]!.contains(section))
        }
    }
    func testBarTextsFitTheirSlot() throws {
        let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Sources/AgentMobile/Resources").resolvingSymlinksInPath()
        for language in ["en", "zh-Hans"] {
            let table = try PropertyListSerialization.propertyList(from: Data(contentsOf: root.appendingPathComponent("\(language).lproj/Localizable.strings")), format: nil) as! [String: String]
            let bar = table.filter { $0.key.hasPrefix("action.") || $0.key.hasPrefix("error.") || ["bar.paused", "bar.noAction", "bar.noMicrophone", "bar.safety"].contains($0.key) }
            XCTAssertGreaterThan(bar.count, 20)
            for (key, text) in bar {
                // 344 pt bar less icon, button, spacing and padding.
                let limit = key.hasPrefix("error.") || key == "bar.paused" ? 210.0 : 250
                XCTAssertLessThan((text as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: 14)]).width, limit, "\(language) \(key): \(text)")
            }
            // 290 pt strip of an outside agent less icon, button, spacing and padding.
            let strip = table.filter { $0.key.hasPrefix("outside.now.") || $0.key.hasPrefix("action.") || ["outside.view", "outside.act", "outside.away", "outside.standby", "outside.waits"].contains($0.key) }
            XCTAssertGreaterThan(strip.count, 30)
            for (key, text) in strip {
                XCTAssertLessThan((text as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: 11)]).width, key == "outside.standby" ? 130 : 160, "\(language) \(key): \(text)")
            }
        }
    }
}
