import CoreMedia
import CoreVideo
import Foundation
import os

/// What `AndroidCapture` needs from the app besides a place for its frames.
public protocol AndroidSource: FrameSource {
    /// Asks the helper. Set before `start`.
    var send: (@Sendable (HelperCommand) -> Void)? { get set }
    /// Which turn of the phone the last frame shows. Right after the first one of each turn. Set before `start`.
    var onTurn: (@Sendable (Int) -> Void)? { get set }
    /// The helper says how it goes.
    func handle(_ state: AndroidScreenState)
    /// A new helper knows nothing of the last one.
    func helperStarted()
}

/// The picture of an Android phone. The helper gets it from the phone, this decodes it.
public final class AndroidCapture: AndroidSource, @unchecked Sendable {
    /// A decoder that fails starts over with the next key frame. Not forever.
    private static let mostRetries = 5

    public var onFrame: (@Sendable (CVPixelBuffer, CMTime) -> Void)?
    public var onState: (@Sendable (CaptureState) -> Void)?
    public var onTurn: (@Sendable (Int) -> Void)?
    public var send: (@Sendable (HelperCommand) -> Void)?

    private let queue = DispatchQueue(label: "mirror.android", qos: .userInteractive)

    // Queue only.
    private var deviceID: String?
    private var stream: AndroidStream?
    private var wasLive = false
    private var retries = 0
    /// Stops that the helper has not confirmed. Until then its events are about the phone before.
    private var stops = 0

    public init() {}

    public func start(deviceID: String, name: String?) {
        queue.async { [self] in
            end()
            self.deviceID = deviceID
            onState?(.waitingForDevice)
            send?(.screenStart(id: deviceID))
        }
    }

    public func stop(completion: (@Sendable () -> Void)? = nil) {
        queue.async { [self] in
            if deviceID != nil {
                sendStop()
                end()
                onState?(.idle)
            }
            completion?()
        }
    }

    public func helperStarted() {
        queue.async { [self] in
            stops = 0
            guard let deviceID else { return }
            interrupted()
            send?(.screenStart(id: deviceID))
        }
    }

    public func handle(_ state: AndroidScreenState) {
        queue.async { [self] in
            if state == .closed { stops = max(0, stops - 1) }
            guard deviceID != nil, stops == 0 else { return }
            switch state {
            case .connecting: interrupted()
            case .ready(let socket): open(socket)
            case .unavailable(let reason, let detail):
                end()
                onState?(.failed(reason == .deviceGone ? .deviceNotFound : .session(detail ?? reason.rawValue)))
            // Our own stop, which has been handled already.
            case .closed: break
            }
        }
    }

    private func sendStop() {
        stops += 1
        send?(.screenStop)
    }

    private func interrupted() {
        hangUp()
        onState?(wasLive ? .reconnecting : .starting)
    }

    private func end() {
        hangUp()
        deviceID = nil
        wasLive = false
        retries = 0
    }

    /// No frame arrives after this.
    private func hangUp() {
        stream?.close()
        stream = nil
    }

    private func open(_ socket: String) {
        hangUp()
        // A socket that is gone belonged to a program that ended. The helper is about to say so.
        guard let stream = AndroidStream(path: socket) else { return }
        self.stream = stream
        stream.start { [weak self] picture in
            self?.show(picture, of: stream)
        } onEnd: { [weak self] failed in
            self?.queue.async { [weak self] in self?.ended(stream, failed: failed, socket: socket) }
        }
    }

    // The main actor can still show the previous turn while the pipeline has its successor.
    private static let turnKey = "AgentMobile.AndroidTurn" as CFString

    public static func matches(_ moment: FrameMoment, turn: Int) -> Bool {
        let tag = CVBufferCopyAttachment(moment.now, turnKey, nil) as? NSNumber
        return tag?.intValue == turn
    }

    /// On the thread of the stream, so one after the other.
    private func show(_ picture: AndroidStream.Picture, of stream: AndroidStream) {
        // The clock of this Mac, like the capture of an iPhone. The phone's own means nothing here.
        CVBufferSetAttachment(picture.buffer, Self.turnKey, NSNumber(value: picture.turn), .shouldNotPropagate)
        onFrame?(picture.buffer, CMClockGetTime(CMClockGetHostTimeClock()))
        // Not before: the phone refuses touches of an old turn, but believes those of the new one.
        if let turn = picture.newTurn { onTurn?(turn) }
        guard picture.isNewSize else { return }
        let size = CaptureState.live(width: CVPixelBufferGetWidth(picture.buffer),
                                     height: CVPixelBufferGetHeight(picture.buffer))
        queue.async { [weak self] in
            guard let self, self.stream === stream else { return }
            wasLive = true
            retries = 0
            onState?(size)
        }
    }

    private func ended(_ stream: AndroidStream, failed: Bool, socket: String) {
        guard self.stream === stream else { return }
        self.stream = nil
        // The helper closed it, and says what comes next.
        guard failed else { return }
        retries += 1
        guard retries <= Self.mostRetries else {
            end()
            sendStop()
            onState?(.failed(.session("the picture cannot be decoded")))
            return
        }
        open(socket)   // starts with a new key frame
    }
}

/// One connection to the socket of the helper, read and decoded on a thread of its own.
private final class AndroidStream: @unchecked Sendable {
    struct Picture {
        let buffer: CVPixelBuffer
        /// Set on the first frame of each turn.
        let turn: Int
        let newTurn: Int?
        let isNewSize: Bool
    }

    private let descriptor: Int32
    private let finished = DispatchSemaphore(value: 0)
    private let logger = Logger(subsystem: "AgentMobile", category: "android")

    init?(path: String) {
        descriptor = socket(AF_UNIX, SOCK_STREAM, 0)
        guard descriptor >= 0 else { return nil }
        guard Self.connect(descriptor, path) else {
            Darwin.close(descriptor)
            return nil
        }
    }

    deinit { Darwin.close(descriptor) }

    /// `onEnd` comes once, unless `close` was called: true when the picture could not be decoded.
    func start(onPicture: @escaping (Picture) -> Void, onEnd: @escaping (Bool) -> Void) {
        let thread = Thread { [self] in
            let failed = run(onPicture)
            finished.signal()
            onEnd(failed)
        }
        thread.name = "mirror.android.stream"
        thread.qualityOfService = .userInteractive
        thread.start()
    }

    /// Returns when the last frame has been delivered.
    func close() {
        shutdown(descriptor, SHUT_RDWR)
        finished.wait()
        finished.signal()   // for a second call
    }

    private func run(_ onPicture: (Picture) -> Void) -> Bool {
        let decoder = H264Decoder()
        var turn: Int?, shownTurn: Int?
        var size: CGSize?
        while let packet = next() {
            switch packet {
            case .other: break
            case .format(_, _, let next): turn = next
            case .frame(_, let data):
                do {
                    guard let buffer = try decoder.decode(data) else { continue }
                    let newSize = CVImageBufferGetEncodedSize(buffer)
                    onPicture(Picture(buffer: buffer, turn: turn ?? 0, newTurn: turn == shownTurn ? nil : turn, isNewSize: newSize != size))
                    (shownTurn, size) = (turn, newSize)
                } catch {
                    logger.error("frame of \(data.count) bytes: \(String(describing: error))")
                    return true
                }
            }
        }
        return false
    }

    private func next() -> AndroidPacket? {
        guard let head = read(AndroidPacket.lengthSize), let length = AndroidPacket.length(head),
              let message = read(length) else { return nil }
        return AndroidPacket(message)
    }

    private func read(_ count: Int) -> Data? {
        var data = Data(count: count)
        let isWhole = data.withUnsafeMutableBytes { buffer in
            var filled = 0
            while filled < count {
                let got = Darwin.read(descriptor, buffer.baseAddress! + filled, count - filled)
                if got < 0, errno == EINTR { continue }
                guard got > 0 else { return false }
                filled += got
            }
            return true
        }
        return isWhole ? data : nil
    }

    private static func connect(_ descriptor: Int32, _ path: String) -> Bool {
        var address = sockaddr_un()
        address.sun_family = sa_family_t(AF_UNIX)
        let bytes = Array(path.utf8)
        guard bytes.count < MemoryLayout.size(ofValue: address.sun_path) else { return false }
        withUnsafeMutableBytes(of: &address.sun_path) { $0.copyBytes(from: bytes) }
        return withUnsafePointer(to: &address) { pointer in
            pointer.withMemoryRebound(to: sockaddr.self, capacity: 1) {
                Darwin.connect(descriptor, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) == 0
            }
        }
    }
}
