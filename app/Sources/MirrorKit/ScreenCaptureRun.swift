import AVFoundation
import Combine
import CoreMediaIO

/// Watches for one USB phone among the muxed screen sources. Control queue only, except for `onChange`.
final class ScreenCaptureDiscovery {
    private let session = AVCaptureDevice.DiscoverySession(
        deviceTypes: [.external], mediaType: .muxed, position: .unspecified)
    private var target: ScreenSourceTarget
    private var observers = Set<AnyCancellable>()

    /// `onChange` runs on any thread. `lost` is the source of a disconnect, even if it is already back.
    init(target: ScreenSourceTarget, onChange: @escaping @Sendable (_ lost: String?) -> Void) {
        self.target = target
        session.publisher(for: \.devices).sink { _ in onChange(nil) }.store(in: &observers)
        NotificationCenter.default.publisher(for: AVCaptureDevice.wasConnectedNotification)
            .sink { _ in onChange(nil) }
            .store(in: &observers)
        NotificationCenter.default.publisher(for: AVCaptureDevice.wasDisconnectedNotification)
            .compactMap { ($0.object as? AVCaptureDevice)?.uniqueID }
            .sink { onChange($0) }
            .store(in: &observers)
    }

    func findDevice() -> AVCaptureDevice? {
        let devices = session.devices.filter(\.isConnected)
        let id = target.pick(devices.map { .init(id: $0.uniqueID, name: $0.localizedName) })
        return id.flatMap { id in devices.first { $0.uniqueID == id } }
    }

    func isChosen(_ id: String) -> Bool { target.isChosen(id) }

    /// For the log: how many phones macOS offers, whoever they belong to.
    var sourceCount: Int { session.devices.count }

    /// macOS gives up on its capture service after 5 s and still reports success. A slow answer takes about 2 s.
    static let silence: TimeInterval = 4.5

    /// macOS hides phone screens from a process until it asks. Can block for seconds: never on the main thread.
    @discardableResult
    static func allowScreenDevices(_ allowed: Bool) -> OSStatus {
        var address = CMIOObjectPropertyAddress(
            mSelector: CMIOObjectPropertySelector(kCMIOHardwarePropertyAllowScreenCaptureDevices),
            mScope: CMIOObjectPropertyScope(kCMIOObjectPropertyScopeGlobal),
            mElement: CMIOObjectPropertyElement(kCMIOObjectPropertyElementMain))
        var allow: UInt32 = allowed ? 1 : 0
        return CMIOObjectSetPropertyData(CMIOObjectID(kCMIOObjectSystemObject), &address, 0, nil,
                                         UInt32(MemoryLayout<UInt32>.size), &allow)
    }
}

/// One AVCaptureSession from start to stop. Never reused.
final class ScreenCaptureRun: NSObject, AVCaptureVideoDataOutputSampleBufferDelegate, @unchecked Sendable {
    struct Callbacks: Sendable {
        /// Frames queue.
        var frame: @Sendable (CVPixelBuffer, CMTime) -> Void
        /// Frames queue: first frame and each change.
        var size: @Sendable (Int, Int) -> Void
        /// Any thread.
        var error: @Sendable (String) -> Void
    }

    private let session = AVCaptureSession()
    private let video = AVCaptureVideoDataOutput()
    private let frames: DispatchQueue
    private let callbacks: Callbacks
    private var errors: AnyCancellable?
    private var width = 0    // frames queue
    private var height = 0   // frames queue

    init(device: AVCaptureDevice, frames: DispatchQueue, callbacks: Callbacks) throws {
        self.frames = frames
        self.callbacks = callbacks
        super.init()

        let input = try AVCaptureDeviceInput(device: device)
        session.beginConfiguration()
        defer { session.commitConfiguration() }
        guard session.canAddInput(input) else { throw CocoaError(.featureUnsupported) }
        session.addInput(input)
        guard session.canAddOutput(video) else { throw CocoaError(.featureUnsupported) }
        session.addOutput(video)
        video.alwaysDiscardsLateVideoFrames = true
        video.videoSettings = [
            kCVPixelBufferPixelFormatTypeKey as String: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
        ]
        video.setSampleBufferDelegate(self, queue: frames)
        errors = NotificationCenter.default
            .publisher(for: AVCaptureSession.runtimeErrorNotification, object: session)
            .sink { callbacks.error(Self.message($0.userInfo?[AVCaptureSessionErrorKey] as? NSError)) }
    }

    /// Blocks until the session runs.
    func start() { session.startRunning() }

    /// Blocks until the session has ended and the last frame was delivered.
    func stop() {
        errors = nil
        video.setSampleBufferDelegate(nil, queue: nil)
        session.stopRunning()
        frames.sync {}
    }

    func captureOutput(_ output: AVCaptureOutput, didOutput sample: CMSampleBuffer,
                       from connection: AVCaptureConnection) {
        guard let buffer = CMSampleBufferGetImageBuffer(sample) else { return }
        callbacks.frame(buffer, CMSampleBufferGetPresentationTimeStamp(sample))
        let (width, height) = (CVPixelBufferGetWidth(buffer), CVPixelBufferGetHeight(buffer))
        guard (width, height) != (self.width, self.height) else { return }
        (self.width, self.height) = (width, height)
        callbacks.size(width, height)
    }

    static func message(_ error: NSError?) -> String {
        error.map { "\($0.domain) \($0.code): \($0.localizedDescription)" } ?? "unknown capture error"
    }
}
