import Foundation

/// Runs its action once: when fired, or when the time is up. Releasing or cancelling it drops the action.
@MainActor
final class Deadline {
    private var action: (@MainActor () -> Void)?
    private var timer: Task<Void, Never>?

    init(after seconds: TimeInterval, action: @escaping @MainActor () -> Void) {
        self.action = action
        timer = Task { [weak self] in
            try? await Task.sleep(for: .seconds(max(0, seconds)))
            if !Task.isCancelled { self?.fire() }
        }
    }

    deinit { timer?.cancel() }

    func fire() {
        timer?.cancel()
        let pending = action
        action = nil
        pending?()
    }
}

/// Ordered hop to the main actor from any callback queue.
func onMain(_ body: @escaping @MainActor @Sendable () -> Void) {
    DispatchQueue.main.async { MainActor.assumeIsolated(body) }
}

@Sendable func uptime() -> TimeInterval { ProcessInfo.processInfo.systemUptime }
