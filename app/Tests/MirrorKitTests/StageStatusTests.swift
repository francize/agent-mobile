import Testing
@testable import MirrorKit

@Suite struct StageStatusTests {
    private let live = CaptureState.live(width: 1284, height: 2778)

    @Test(arguments: [
        CaptureState.idle, .waitingForDevice, .starting, .failed(.cameraDenied), .failed(.deviceNotFound),
    ])
    func noPictureYet(_ capture: CaptureState) {
        for control in [ControlState.closed, .connecting, .ready, .unavailable(.locked, detail: nil)] {
            #expect(StageStatus.derive(capture: capture, control: control, recordingSeconds: nil) == .starting)
        }
    }

    @Test func touchFollowsThePicture() {
        #expect(StageStatus.derive(capture: live, control: .closed, recordingSeconds: nil) == .touchConnecting)
        #expect(StageStatus.derive(capture: live, control: .connecting, recordingSeconds: nil) == .touchConnecting)
        #expect(StageStatus.derive(capture: live, control: .ready, recordingSeconds: nil) == .live)
    }

    @Test(arguments: [
        ControlUnavailable.developerModeOff, .ddiMissing, .ddiOutdated, .untrusted, .locked, .busy, .deviceGone, .error,
    ])
    func viewOnlyKeepsTheReason(_ reason: ControlUnavailable) {
        let status = StageStatus.derive(
            capture: live, control: .unavailable(reason, detail: "x"), recordingSeconds: nil)
        #expect(status == .viewOnly(reason))
    }

    @Test func recordingIsShownWhateverTouchDoes() {
        for control in [ControlState.closed, .connecting, .ready, .unavailable(.busy, detail: nil)] {
            #expect(StageStatus.derive(capture: live, control: control, recordingSeconds: 0) == .recording(seconds: 0))
            #expect(StageStatus.derive(capture: live, control: control, recordingSeconds: 74) == .recording(seconds: 74))
        }
    }

    @Test func aLostPictureIsMoreImportantThanTheRecording() {
        #expect(StageStatus.derive(capture: .reconnecting, control: .ready, recordingSeconds: 5) == .reconnecting)
        #expect(StageStatus.derive(capture: .reconnecting, control: .closed, recordingSeconds: nil) == .reconnecting)
    }
}
