import Foundation

/// Decides when `ScreenCapture` starts, stops and restarts. No AVFoundation and no clock, so every path is testable.
struct ScreenCaptureMachine: Equatable {
    static let discoveryTimeout: TimeInterval = 10
    /// launchd starts the capture service of macOS at most once in 10 s, and it quits with its last user. Opened again
    /// too early, it does not answer, and asking on only prolongs that. After a rest it answers at once.
    static let serviceRest: TimeInterval = 11
    /// The service connects to a phone once, when it is plugged in. A phone that was locked or not paired at that moment
    /// stays unknown to it. Without users it quits, and the next one starts over.
    static let serviceRestart: TimeInterval = 1
    static let firstFrameTimeout: TimeInterval = 10
    static let reconnectWindow: TimeInterval = 15
    /// Starting a capture makes the phone leave USB for a moment. A longer gap is a disconnect. After a shorter one
    /// the session gets as long again to deliver, because a restart would make the phone leave once more.
    static let startGap: TimeInterval = 2
    /// Unplugging can surface as a session error just before the device disappears.
    static let errorGrace: TimeInterval = 1

    enum Input: Equatable {
        case start
        case stop
        /// nil = granted.
        case permission(CaptureFailure?)
        /// `discover` got no answer from macOS.
        case serviceSilent
        /// Whether the wanted phone is currently listed.
        case present(Bool)
        case frame(width: Int, height: Int)
        case sessionError(String)
        /// Send at `nextDeadline`.
        case tick
    }

    enum Effect: Equatable {
        case requestPermission
        case discover
        /// Takes the request of `discover` back, or the next one would do nothing.
        case withdraw
        /// Replaces a running session.
        case startSession
        case stopSession
        case stopDiscovery
        case report(CaptureState)
    }

    private struct Gap: Equatable {
        /// When the phone left, or came back.
        var since: TimeInterval
        var over = false
    }

    private enum Phase: Equatable {
        case idle
        case authorizing
        case discovering(until: TimeInterval, rested: Bool)
        case resting(until: TimeInterval)
        case starting(until: TimeInterval, gap: Gap?)
        case live(width: Int, height: Int)
        case faulted(message: String, until: TimeInterval)
        case reconnecting(until: TimeInterval)
        case failed
    }

    private var phase = Phase.idle

    var nextDeadline: TimeInterval? {
        switch phase {
        case .idle, .authorizing, .live, .failed: return nil
        case .discovering(let until, _), .resting(let until), .faulted(_, let until), .reconnecting(let until):
            return until
        case .starting(let until, let gap): return min(until, gap.map { $0.since + Self.startGap } ?? until)
        }
    }

    mutating func handle(_ input: Input, now: TimeInterval) -> [Effect] {
        switch input {
        case .start: return start()
        case .stop: return stop()
        case .permission(let failure): return permission(failure, now)
        case .serviceSilent: return serviceSilent(now)
        case .present(true): return appeared(now)
        case .present(false): return disappeared(now)
        case .frame(let width, let height): return frame(width, height)
        case .sessionError(let message): return sessionError(message, now)
        case .tick: return tick(now)
        }
    }

    private mutating func start() -> [Effect] {
        let teardown = teardown
        phase = .authorizing
        return teardown + [.report(.waitingForDevice), .requestPermission]
    }

    private mutating func stop() -> [Effect] {
        guard phase != .idle else { return [] }
        let teardown = teardown
        phase = .idle
        return teardown + [.report(.idle)]
    }

    private mutating func fail(_ failure: CaptureFailure) -> [Effect] {
        let teardown = teardown
        phase = .failed
        return teardown + [.report(.failed(failure))]
    }

    private var teardown: [Effect] {
        phase == .idle || phase == .failed ? [] : [.stopSession, .stopDiscovery]
    }

    private mutating func permission(_ failure: CaptureFailure?, _ now: TimeInterval) -> [Effect] {
        guard phase == .authorizing else { return [] }
        if let failure { return fail(failure) }
        phase = .discovering(until: now + Self.discoveryTimeout, rested: false)
        return [.discover]
    }

    private mutating func serviceSilent(_ now: TimeInterval) -> [Effect] {
        guard case .discovering(_, let rested) = phase else { return [] }
        if rested { return notFound() }
        phase = .resting(until: now + Self.serviceRest)
        return [.withdraw]
    }

    private mutating func nothingFound(rested: Bool, _ now: TimeInterval) -> [Effect] {
        if rested { return notFound() }
        phase = .resting(until: now + Self.serviceRestart)
        return [.withdraw]
    }

    /// Withdraws, so that the next `start` gets a new service too.
    private mutating func notFound() -> [Effect] {
        [.withdraw] + fail(.deviceNotFound)
    }

    private mutating func discoverAgain(_ now: TimeInterval) -> [Effect] {
        phase = .discovering(until: now + Self.discoveryTimeout, rested: true)
        return [.discover]
    }

    private mutating func appeared(_ now: TimeInterval) -> [Effect] {
        switch phase {
        case .discovering:
            phase = .starting(until: now + Self.firstFrameTimeout, gap: nil)
            return [.report(.starting), .startSession]
        case .starting(let until, .some(let gap)) where !gap.over:
            phase = .starting(until: until, gap: Gap(since: now, over: true))
            return []
        case .reconnecting:
            phase = .starting(until: now + Self.firstFrameTimeout, gap: nil)
            return [.startSession]
        default:
            return []
        }
    }

    private mutating func disappeared(_ now: TimeInterval) -> [Effect] {
        switch phase {
        case .starting(let until, let gap) where gap?.over ?? true:
            phase = .starting(until: until, gap: Gap(since: now))
            return []
        case .live, .faulted:
            return reconnect(since: now)
        default:
            return []
        }
    }

    private mutating func reconnect(since lostAt: TimeInterval) -> [Effect] {
        phase = .reconnecting(until: lostAt + Self.reconnectWindow)
        return [.stopSession, .report(.reconnecting)]
    }

    /// The session did not survive the gap. The deadline stays, so this cannot go on forever.
    private mutating func restart(until: TimeInterval) -> [Effect] {
        phase = .starting(until: until, gap: nil)
        return [.startSession]
    }

    private mutating func frame(_ width: Int, _ height: Int) -> [Effect] {
        switch phase {
        case .starting, .live:
            let next = Phase.live(width: width, height: height)
            guard phase != next else { return [] }
            phase = next
            return [.report(.live(width: width, height: height))]
        default:
            return []
        }
    }

    private mutating func sessionError(_ message: String, _ now: TimeInterval) -> [Effect] {
        switch phase {
        case .starting(_, .some(let gap)) where !gap.over:
            return reconnect(since: gap.since)
        case .starting(let until, .some):
            return restart(until: until)
        case .starting, .live:
            phase = .faulted(message: message, until: now + Self.errorGrace)
            return []
        default:
            return []
        }
    }

    private mutating func tick(_ now: TimeInterval) -> [Effect] {
        guard let deadline = nextDeadline, now >= deadline else { return [] }
        switch phase {
        case .discovering(_, let rested): return nothingFound(rested: rested, now)
        case .reconnecting: return notFound()
        case .resting: return discoverAgain(now)
        case .faulted(let message, _): return fail(.session(message))
        case .starting(_, .some(let gap)) where !gap.over: return reconnect(since: gap.since)
        case .starting(let until, .some) where now < until: return restart(until: until)
        case .starting: return fail(.session("no picture within \(Int(Self.firstFrameTimeout)) s"))
        case .idle, .authorizing, .live, .failed: return []
        }
    }
}
