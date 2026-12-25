import AppKit
import MirrorKit

/// How much of the ChatGPT plan is left. Asked only while signed in.
extension AppModel {
    private static let tick: TimeInterval = 60

    var tightestLimit: LimitWindow? { limits?.tightest(at: limitsClock) }
    var currentLimits: [LimitWindow] { limits?.current(at: limitsClock) ?? [] }
    var limitsAreStale: Bool { limits?.isStale(at: limitsClock) ?? false }

    func accountChanged(_ new: Account) {
        if !new.isSignedIn || new.email != account?.email { limits = nil }
        account = new
        limitsFailed = false
        limitsTimer = nil
        if new.isSignedIn { readLimits() } else { showsLimits = false }
    }

    func readLimits() {
        guard account?.isSignedIn == true else { return }
        limitsClock = Date()
        send(.limits)
        limitsTimer = Deadline(after: Self.tick) { [weak self] in self?.limitsTicked() }
    }

    /// Nil: they could not be read. The last answer stays, and shows its age.
    func limitsRead(_ windows: [LimitWindow]?) {
        guard account?.isSignedIn == true else { return }
        limitsClock = Date()
        limitsFailed = windows == nil
        if let windows { limits = PlanLimits(windows: windows, readAt: limitsClock) }
    }

    /// Who opens the panel wants to know it now, so an old answer is asked for again.
    func toggleLimits() {
        showsLimits.toggle()
        if showsLimits { refreshLimits() }
    }

    /// Also when the app comes to the front.
    func refreshLimits() {
        limitsClock = Date()
        if limits?.isDue(at: limitsClock, streaming: bar.isStreaming) ?? true { readLimits() }
    }

    /// Nobody looks at an app in the background, unless Skydive is at work.
    private func limitsTicked() {
        limitsClock = Date()
        limitsTimer = Deadline(after: Self.tick) { [weak self] in self?.limitsTicked() }
        if bar.isStreaming || NSApp.isActive { refreshLimits() }
    }

    /// Says when it goes on, if that is known.
    func title(of error: AgentError) -> String {
        if error.code == .device, isAndroid { return L("error.device.android") }
        guard error.code == .rateLimited, let until = limits?.blockedUntil(at: limitsClock) else { return error.title }
        return L("error.rate_limited.until", until.resetText(from: limitsClock))
    }
}

extension LimitWindow {
    private var isDays: Bool { seconds >= 86_400 && seconds % 86_400 == 0 }
    private var count: Int { isDays ? seconds / 86_400 : max(1, Int((Double(seconds) / 3600).rounded())) }

    /// "5h", "7d"
    var shortName: String { L(isDays ? "limit.days.short" : "limit.hours.short", count) }
    /// "5-hour limit", "7-day limit"
    var name: String { L(isDays ? "limit.days" : "limit.hours", count) }
    var remainingText: String { L("limit.left", remaining) }

    func resetText(from now: Date) -> String? { resetsAt.map { L("limit.resets", $0.resetText(from: now)) } }

    /// "7-day limit: 82% left · Resets Mon 09:00"
    func summary(from now: Date) -> String {
        "\(name): " + [remainingText, resetText(from: now)].compactMap { $0 }.joined(separator: " · ")
    }
}

extension Date {
    /// The time today, the weekday within six days, the date after that.
    func resetText(from now: Date, locale: Locale = Strings.locale, calendar: Calendar = .current) -> String {
        var time = Date.FormatStyle(locale: locale, calendar: calendar, timeZone: calendar.timeZone).hour().minute()
        if !calendar.isDate(self, inSameDayAs: now) {
            time = timeIntervalSince(now) < 6 * 86_400 ? time.weekday(.abbreviated) : time.month(.abbreviated).day()
        }
        return formatted(time)
    }
}
