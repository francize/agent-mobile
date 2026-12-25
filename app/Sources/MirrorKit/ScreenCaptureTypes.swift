import CoreMedia
import CoreVideo

public enum CaptureFailure: Equatable, Sendable {
    case cameraDenied
    case cameraRestricted
    /// Not found within 10 s, twice, or gone for more than 15 s.
    case deviceNotFound
    /// AVFoundation refused or broke. The text is diagnostic, not localised.
    case session(String)
}

public enum CaptureState: Equatable, Sendable {
    case idle
    /// Also covers the time the Camera permission prompt is on screen.
    case waitingForDevice
    case starting
    /// Reported again when the phone rotates.
    case live(width: Int, height: Int)
    /// The phone went away. Stays until the picture is back or a failure is reported.
    case reconnecting
    case failed(CaptureFailure)
}

public protocol FrameSource: AnyObject {
    /// Called on the capture queue. Set before `start`.
    var onFrame: (@Sendable (CVPixelBuffer, CMTime) -> Void)? { get set }
    /// Called on a private serial queue, in order. Set before `start`.
    var onState: (@Sendable (CaptureState) -> Void)? { get set }
    /// `name` is the name of the phone, or nil if another connected phone has the same one.
    func start(deviceID: String, name: String?)
    /// Idempotent. No frame is delivered after `completion`.
    func stop(completion: (@Sendable () -> Void)?)
}
