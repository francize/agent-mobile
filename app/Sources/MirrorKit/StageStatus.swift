/// What the bottom status capsule says.
public enum StageStatus: Equatable, Sendable {
    case starting, touchConnecting, live
    case viewOnly(ControlUnavailable)
    case reconnecting
    case recording(seconds: Int)

    /// The picture comes first: without it, neither touch nor a recording is worth reporting.
    /// A failed capture has its own card on the stage and counts as `starting` here.
    public static func derive(capture: CaptureState, control: ControlState, recordingSeconds: Int?) -> StageStatus {
        switch capture {
        case .idle, .waitingForDevice, .starting, .failed: return .starting
        case .reconnecting: return .reconnecting
        case .live: break
        }
        if let recordingSeconds { return .recording(seconds: recordingSeconds) }
        switch control {
        case .ready: return .live
        case .unavailable(let reason, _): return .viewOnly(reason)
        // Closed until the first frame lets the app connect.
        case .connecting, .closed: return .touchConnecting
        }
    }
}
