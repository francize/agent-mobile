import Foundation
import UIKit
import XCTest

enum RunnerRouteError: LocalizedError {
    case invalidArguments(String)
    case unsupported(String)

    var errorDescription: String? {
        switch self {
        case .invalidArguments(let message): return message
        case .unsupported(let message): return message
        }
    }
}

final class GestureRouter {
    private static let springboardID = "com.apple.springboard"
    /// Of this start only, so that the host notices an answer from a Runner that an earlier session left behind.
    private let token: String
    // Resolve what is actually visible before any explicit launch route. Home,
    // launch, and terminate keep this handle current after foreground changes.
    private var activeApplication =
        ForegroundApplicationResolver.foregroundApplication()
        ?? XCUIApplication(bundleIdentifier: GestureRouter.springboardID)

    init(token: String) {
        self.token = token
    }

    let supportedRoutes: Set<String> = [
        "/runner/tap",
        "/runner/longPress",
        "/runner/drag",
        "/runner/typeText",
        "/runner/pressButton",
        "/runner/pressKey",
        "/runner/launchApp",
        "/runner/terminateApp",
        "/runner/screenshot",
        "/runner/getUITree",
        "/runner/deviceInfo",
        "/runner/hello",
        "/runner/bringBack",
        "/runner/setOrientation",
        "/runner/enterText",
        "/runner/submit",
    ]

    func handle(method: String, params: [String: Any]) throws -> Any {
        switch method {
        case "/runner/tap":
            coordinate(params, prefix: "").tap()
            return ["ok": true]
        case "/runner/longPress":
            let duration = number(params, "duration", default: 0.5)
            coordinate(params, prefix: "").press(forDuration: duration)
            return ["ok": true]
        case "/runner/drag":
            let start = coordinate(params, prefix: "from")
            let end = coordinate(params, prefix: "to")
            let duration = number(params, "duration", default: 0.3)
            let realCoordinates = (params["realCoordinates"] as? NSNumber)?.boolValue ?? false
            let dx = number(params, "toX", default: 0) - number(params, "fromX", default: 0)
            let dy = number(params, "toY", default: 0) - number(params, "fromY", default: 0)
            let frame = activeApplication.frame
            let distance = realCoordinates
                ? hypot(dx, dy)
                : hypot(dx * frame.width, dy * frame.height)
            let velocity = distance / max(duration, 0.01)
            start.press(
                forDuration: 0.05,
                thenDragTo: end,
                withVelocity: XCUIGestureVelocity(rawValue: velocity),
                thenHoldForDuration: 0
            )
            return ["ok": true]
        case "/runner/typeText":
            guard let content = params["content"] as? String else {
                throw RunnerRouteError.invalidArguments("typeText requires content")
            }
            activeApplication.typeText(content)
            return ["ok": true]
        case "/runner/pressButton":
            try pressButton(params)
            return ["ok": true]
        case "/runner/pressKey":
            try pressKey(params)
            return ["ok": true]
        case "/runner/launchApp":
            let bundleID = try requiredString(params, "bundleId")
            let application = XCUIApplication(bundleIdentifier: bundleID)
            application.launch()
            activeApplication = application
            return ["ok": true]
        case "/runner/terminateApp":
            let bundleID = try requiredString(params, "bundleId")
            XCUIApplication(bundleIdentifier: bundleID).terminate()
            activeApplication = springboard()
            return ["ok": true]
        case "/runner/screenshot":
            return XCUIScreen.main.screenshot().pngRepresentation.base64EncodedString()
        case "/runner/getUITree":
            return try controlTree()
        case "/runner/deviceInfo":
            return deviceInfo()
        case "/runner/hello":
            return ["version": RunnerVersion.number, "token": token]
        case "/runner/bringBack":
            bringBack(params)
            return ["ok": true]
        case "/runner/setOrientation":
            return try AgentRoutes.setOrientation(params, on: self)
        case "/runner/enterText":
            return try AgentRoutes.enterText(params, on: self)
        case "/runner/submit":
            return try AgentRoutes.submit(params, on: self)
        default:
            throw RunnerRouteError.unsupported("unknown method \(method)")
        }
    }

    private func coordinate(_ params: [String: Any], prefix: String) -> XCUICoordinate {
        let xKey = prefix.isEmpty ? "x" : "\(prefix)X"
        let yKey = prefix.isEmpty ? "y" : "\(prefix)Y"
        let x = number(params, xKey, default: 0)
        let y = number(params, yKey, default: 0)
        let realCoordinates = (params["realCoordinates"] as? NSNumber)?.boolValue ?? false
        if realCoordinates {
            let origin = activeApplication.coordinate(withNormalizedOffset: CGVector(dx: 0, dy: 0))
            return origin.withOffset(CGVector(dx: x, dy: y))
        }
        return activeApplication.coordinate(
            withNormalizedOffset: CGVector(dx: min(max(x, 0), 1), dy: min(max(y, 0), 1))
        )
    }

    private func pressButton(_ params: [String: Any]) throws {
        switch try requiredString(params, "name") {
        case "home":
            XCUIDevice.shared.press(.home)
            activeApplication = springboard()
        case "volumeUp": XCUIDevice.shared.press(.volumeUp)
        case "volumeDown": XCUIDevice.shared.press(.volumeDown)
        default: throw RunnerRouteError.unsupported("unsupported hardware button")
        }
    }

    private func pressKey(_ params: [String: Any]) throws {
        switch try requiredString(params, "name") {
        case "return":
            activeApplication.typeKey(.return, modifierFlags: [])
        case "back":
            let candidate = activeApplication.navigationBars.buttons.element(boundBy: 0)
            if candidate.exists && candidate.isHittable {
                candidate.tap()
            } else {
                activeApplication.typeKey(.escape, modifierFlags: [])
            }
        default:
            throw RunnerRouteError.unsupported("unsupported keyboard key")
        }
    }

    private func controlTree() throws -> [String: Any] {
        let screen = try readScreen()
        var tree = ControlTree.encode(screen)
        let bundleID = ForegroundApplicationResolver.bundleIdentifier(of: activeApplication)
        tree["app"] = ["id": bundleID ?? "", "name": screen.label.withoutHalves]
        return tree
    }

    /// Starting the Runner may put it in front. Then the host tells which process was there before, if it knows, and
    /// otherwise the home screen is the place that shows nothing of the Runner. iOS 27 leaves the app of the user where
    /// it is, so there is nothing to bring back.
    private func bringBack(_ params: [String: Any]) {
        if UIApplication.shared.applicationState == .background { return }
        let process = (params["pid"] as? NSNumber)?.int32Value
        let bundleID = process.flatMap(ForegroundApplicationResolver.bundleIdentifier(ofProcess:))
        if let bundleID, bundleID != Self.springboardID {
            let application = XCUIApplication(bundleIdentifier: bundleID)
            application.activate()
            activeApplication = application
            if application.state == .runningForeground { return }
        }
        XCUIDevice.shared.press(.home)
        activeApplication = springboard()
    }

    private func springboard() -> XCUIApplication {
        XCUIApplication(bundleIdentifier: Self.springboardID)
    }

    private func deviceInfo() -> [String: Any] {
        let screenshot = XCUIScreen.main.screenshot()
        let image = UIImage(data: screenshot.pngRepresentation)
        let pixels = image?.cgImage.map { CGSize(width: $0.width, height: $0.height) }
            ?? CGSize(
                width: UIScreen.main.bounds.width * UIScreen.main.scale,
                height: UIScreen.main.bounds.height * UIScreen.main.scale
            )
        return [
            "widthPixels": Int(pixels.width),
            "heightPixels": Int(pixels.height),
            "scale": Double(UIScreen.main.scale),
            "widthPoints": Double(UIScreen.main.bounds.width),
            "heightPoints": Double(UIScreen.main.bounds.height),
        ]
    }

    private func number(_ params: [String: Any], _ key: String, default fallback: Double) -> Double {
        (params[key] as? NSNumber)?.doubleValue ?? fallback
    }

    private func requiredString(_ params: [String: Any], _ key: String) throws -> String {
        guard let value = params[key] as? String, !value.isEmpty else {
            throw RunnerRouteError.invalidArguments("missing \(key)")
        }
        return value
    }
}

extension GestureRouter: AgentPhone {
    /// Nothing tells the Runner about an application switch it did not make, so every read looks at the screen again.
    func readScreen() throws -> XCUIElementSnapshot {
        activeApplication = ForegroundApplicationResolver.foregroundApplication() ?? activeApplication
        return try activeApplication.snapshot()
    }

    func typeText(_ text: String) {
        activeApplication.withoutWaiting { $0.typeText(text) }
    }

    func selectAllAndDelete() {
        activeApplication.withoutWaiting {
            $0.typeKey("a", modifierFlags: .command)
            // As a key it does nothing on a web page.
            $0.typeText(XCUIKeyboardKey.delete.rawValue)
        }
    }

    var isLandscape: Bool? {
        let orientation = XCUIDevice.shared.orientation
        return orientation.isValidInterfaceOrientation ? orientation.isLandscape : nil
    }

    /// XCTest waits after it until nothing moves in the app, up to a minute, and in Safari that took all of it.
    /// Whoever calls this looks at the screen instead.
    ///
    /// Not public in XCTest. Without it, XCTest waits.
    func turn(landscape: Bool) {
        let wanted: UIDeviceOrientation = landscape ? .landscapeLeft : .portrait
        typealias Update = @convention(c) (NSObject, Selector, Int, @escaping @convention(block) (Bool, NSError?) -> Void) -> Void
        let owner = NSSelectorFromString("deviceEventAndStateInterface")
        let update = NSSelectorFromString("updateDeviceOrientation:completion:")
        guard XCUIDevice.shared.responds(to: owner),
            let phone = XCUIDevice.shared.perform(owner)?.takeUnretainedValue() as? NSObject,
            phone.responds(to: update), let method = phone.method(for: update)
        else {
            XCUIDevice.shared.orientation = wanted
            return
        }
        unsafeBitCast(method, to: Update.self)(phone, update, wanted.rawValue) { _, _ in }
    }
}

extension XCUIApplication {
    /// XCTest waits until nothing moves in the app, before it does something and after it, up to a minute each time.
    /// In an app that plays a video, one word took two minutes. Whoever calls this looks at the screen instead.
    ///
    /// Not public in XCTest. Without it, XCTest waits.
    func withoutWaiting(_ work: @escaping (XCUIApplication) -> Void) {
        typealias Perform = @convention(c) (XCUIApplication, Selector, UInt32, @convention(block) () -> Void) -> Void
        let names = ["_performWithInteractionOptions:block:", "performWithInteractionOptions:block:"]
        let known = names.map(NSSelectorFromString).first { responds(to: $0) }
        guard let known, let perform = method(for: known) else { return work(self) }
        let skipWaitBefore: UInt32 = 1, skipWaitAfter: UInt32 = 2
        unsafeBitCast(perform, to: Perform.self)(self, known, skipWaitBefore | skipWaitAfter) { work(self) }
    }
}
