import AppKit
import UserNotifications

/// A question that waits while the person is in another app: usually in the terminal of the agent that asks.
/// macOS asks for permission with the first one, not earlier.
@MainActor
enum PersonCall {
    private static let id = "outside-agent"

    /// Notifications exist only for an app package. Without one there is no center to ask.
    private static var center: UNUserNotificationCenter? {
        Bundle.main.bundleURL.pathExtension == "app" ? .current() : nil
    }

    /// Raised when a question is over. The answer of macOS may come long after that.
    private static var over = 0

    static func send(title: String, detail: String) {
        NSApp.requestUserAttention(.informationalRequest)
        guard let center else { return }
        let before = over
        Task {
            guard (try? await center.requestAuthorization(options: [.alert, .sound])) == true, over == before else { return }
            let content = UNMutableNotificationContent()
            content.title = title
            content.body = detail
            content.sound = .default
            try? await center.add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
        }
    }

    /// It has been answered, or nobody waits any more.
    static func withdraw() {
        over += 1
        center?.removeDeliveredNotifications(withIdentifiers: [id])
    }
}
