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
    // Resolve what is actually visible before any explicit launch route. Home,
    // launch, and terminate keep this handle current after foreground changes.
    private var activeApplication =
        ForegroundApplicationResolver.foregroundApplication()
        ?? XCUIApplication(bundleIdentifier: "com.apple.springboard")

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
            return controlTree()
        case "/runner/deviceInfo":
            return deviceInfo()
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

    private func controlTree() -> [String: Any] {
        let root = node(activeApplication, id: "root", includeChildren: false)
        let children = activeApplication.descendants(matching: .any).allElementsBoundByIndex
            .filter { $0.exists }
            .prefix(2_000)
            .enumerated()
            .map { index, element in
                node(element, id: element.identifier.isEmpty ? "node-\(index)" : element.identifier, includeChildren: false)
            }
        var result = root
        result["children"] = children
        return result
    }

    private func node(_ element: XCUIElement, id: String, includeChildren: Bool) -> [String: Any] {
        let frame = element.frame
        var info: [String: Any] = [
            "type": String(describing: element.elementType),
            "rect": [
                "left": frame.origin.x,
                "top": frame.origin.y,
                "width": frame.size.width,
                "height": frame.size.height,
            ],
            "identifier": element.identifier,
            "label": element.label,
            "value": element.value.map { String(describing: $0) } ?? "",
            "enabled": element.isEnabled,
            "visible": element.exists && !frame.isEmpty,
            "selected": element.isSelected,
        ]
        if element.elementType == .switch {
            let value = element.value.map { String(describing: $0).lowercased() } ?? ""
            info["checked"] = value == "1" || value == "true" || value == "on"
        }
        return [
            "elem_id": id,
            "elem_info": info,
        ]
    }

    private func springboard() -> XCUIApplication {
        XCUIApplication(bundleIdentifier: "com.apple.springboard")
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
