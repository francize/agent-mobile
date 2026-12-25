import Foundation

/// One allowance of the ChatGPT plan. Which ones exist depends on the plan, so nothing here names one.
public struct LimitWindow: Equatable, Sendable {
    /// How long it runs: 18 000 is five hours, 604 800 a week.
    public var seconds: Int
    /// Percent, 0 to 100.
    public var used: Double
    public var resetsAt: Date?

    public init(seconds: Int, used: Double, resetsAt: Date?) {
        self.seconds = seconds; self.used = used; self.resetsAt = resetsAt
    }

    /// Whole percent. 0 only when nothing is left.
    public var remaining: Int { max(0, min(100, Int((100 - used).rounded(.up)))) }
    public var isLow: Bool { remaining <= 10 }
}

extension LimitWindow: Decodable {
    enum CodingKeys: String, CodingKey {
        case seconds, used
        case resetsAt = "resets_at"
    }

    public init(from decoder: Decoder) throws {
        let line = try decoder.container(keyedBy: CodingKeys.self)
        self.init(seconds: try line.decode(Int.self, forKey: .seconds), used: try line.decode(Double.self, forKey: .used),
                  resetsAt: try line.decodeIfPresent(Double.self, forKey: .resetsAt).map(Date.init(timeIntervalSince1970:)))
    }
}

/// What the service last said. Codex and ChatGPT Work use the same allowances, so it ages even while Skydive rests.
public struct PlanLimits: Equatable, Sendable {
    static let staleAfter: TimeInterval = 600
    static let restingInterval: TimeInterval = 300
    static let streamingInterval: TimeInterval = 55

    public var windows: [LimitWindow]
    public var readAt: Date

    public init(windows: [LimitWindow], readAt: Date) {
        self.windows = windows; self.readAt = readAt
    }

    /// Without the ones that have started over since: their old percentage is wrong.
    public func current(at now: Date) -> [LimitWindow] {
        windows.filter { $0.resetsAt.map { $0 > now } ?? true }
    }

    /// The one that ends a session first. Of two alike the longer, which takes longer to come back.
    public func tightest(at now: Date) -> LimitWindow? {
        current(at: now).max { ($0.used, $0.seconds) < ($1.used, $1.seconds) }
    }

    /// When every used up allowance is back. Nil if none is used up.
    public func blockedUntil(at now: Date) -> Date? {
        current(at: now).filter { $0.remaining == 0 }.compactMap(\.resetsAt).max()
    }

    public func isStale(at now: Date) -> Bool { now.timeIntervalSince(readAt) > Self.staleAfter }

    public func isDue(at now: Date, streaming: Bool) -> Bool {
        let age = now.timeIntervalSince(readAt)
        return age >= (streaming ? Self.streamingInterval : Self.restingInterval) || current(at: now).count < windows.count
    }
}
