import CoreMedia
import CoreVideo
import Foundation
import VideoToolbox
import os

/// One VideoToolbox session of a fixed input size. Annex-B out, SPS and PPS before every key frame.
/// `encode` and `finish` belong to one queue. `onPacket` runs on a VideoToolbox thread, in frame order, and must
/// return quickly: VideoToolbox stops taking frames while it runs.
final class H264Encoder: @unchecked Sendable {
    typealias PacketHandler = @Sendable (_ timestamp: UInt64, _ key: Bool, _ data: Data) -> Void

    static let framesPerSecond = 30
    static let longEdge = 1056
    static let bitRate = 2_500_000
    static let maxInFlight = 3

    let sourceWidth: Int
    let sourceHeight: Int
    let width: Int
    let height: Int

    private let session: VTCompressionSession
    private let scaler: H264FrameScaler
    private let inFlight = OSAllocatedUnfairLock(initialState: 0)
    private let onPacket: PacketHandler

    /// Hardware is preferred. Virtual machines have none and fall back to the software encoder.
    init(sourceWidth: Int, sourceHeight: Int, allowHardware: Bool = true, onPacket: @escaping PacketHandler) throws {
        self.sourceWidth = sourceWidth
        self.sourceHeight = sourceHeight
        self.onPacket = onPacket
        (width, height) = Self.outputSize(width: sourceWidth, height: sourceHeight)

        var created: VTCompressionSession?
        try check(VTCompressionSessionCreate(
            allocator: nil, width: Int32(width), height: Int32(height), codecType: kCMVideoCodecType_H264,
            encoderSpecification: [
                kVTVideoEncoderSpecification_EnableHardwareAcceleratedVideoEncoder: allowHardware,
            ] as CFDictionary,
            imageBufferAttributes: nil, compressedDataAllocator: nil, outputCallback: nil, refcon: nil,
            compressionSessionOut: &created))
        guard let created else { throw H264EncoderError(status: kVTAllocationFailedErr) }
        session = created
        scaler = try H264FrameScaler(width: width, height: height)
        try configure()
    }

    /// Rounded to even numbers, long edge at most 1056.
    static func outputSize(width: Int, height: Int) -> (width: Int, height: Int) {
        let scale = min(1, Double(longEdge) / Double(max(width, height)))
        func even(_ value: Int) -> Int { max(2, 2 * Int((Double(value) * scale / 2).rounded())) }
        return (even(width), even(height))
    }

    private func configure() throws {
        // These decide whether the receiver can decode the stream.
        try set(kVTCompressionPropertyKey_ProfileLevel, kVTProfileLevel_H264_Baseline_AutoLevel)
        try set(kVTCompressionPropertyKey_AllowFrameReordering, kCFBooleanFalse)
        // Hints: some encoders do not know all of them.
        try? set(kVTCompressionPropertyKey_RealTime, kCFBooleanTrue)
        try? set(kVTCompressionPropertyKey_ExpectedFrameRate, Self.framesPerSecond as CFNumber)
        try? set(kVTCompressionPropertyKey_MaxKeyFrameInterval, Self.framesPerSecond as CFNumber)
        // A still picture is sent twice per second, where 30 frames would be 15 s without a way in for a late decoder.
        try? set(kVTCompressionPropertyKey_MaxKeyFrameIntervalDuration, 1 as CFNumber)
        try? set(kVTCompressionPropertyKey_AverageBitRate, Self.bitRate as CFNumber)
        try check(VTCompressionSessionPrepareToEncodeFrames(session))
    }

    private func set(_ key: CFString, _ value: CFTypeRef) throws {
        try check(VTSessionSetProperty(session, key: key, value: value))
    }

    /// False = dropped, three frames are still being encoded.
    func encode(_ source: CVPixelBuffer, timestamp: UInt64, forceKey: Bool) throws -> Bool {
        let admitted = inFlight.withLock { count in
            guard count < Self.maxInFlight else { return false }
            count += 1
            return true
        }
        guard admitted else { return false }
        do {
            try submit(try scaler.scale(source), timestamp, forceKey)
        } catch {
            inFlight.withLock { $0 -= 1 }
            throw error
        }
        return true
    }

    private func submit(_ frame: CVPixelBuffer, _ timestamp: UInt64, _ forceKey: Bool) throws {
        let options = forceKey ? [kVTEncodeFrameOptionKey_ForceKeyFrame: true] as CFDictionary : nil
        try check(VTCompressionSessionEncodeFrame(
            session, imageBuffer: frame,
            presentationTimeStamp: CMTime(value: Int64(timestamp), timescale: 1_000_000_000),
            duration: .invalid, frameProperties: options, infoFlagsOut: nil
        ) { [inFlight, onPacket] status, _, sample in
            inFlight.withLock { $0 -= 1 }
            guard status == noErr, let sample, let unit = H264AccessUnit(sample) else { return }
            onPacket(timestamp, unit.isKey, unit.data)
        })
    }

    /// Returns after the last packet was delivered.
    func finish() {
        VTCompressionSessionCompleteFrames(session, untilPresentationTimeStamp: .invalid)
        VTCompressionSessionInvalidate(session)
    }
}

struct H264EncoderError: Error, Equatable {
    var status: OSStatus
}

private func check(_ status: OSStatus) throws {
    guard status == noErr else { throw H264EncoderError(status: status) }
}

/// Fits any frame into a fixed 420f size, with black bars when the shape differs. Used by encoder and recorder.
final class H264FrameScaler {
    private let transfer: VTPixelTransferSession
    private let pool: CVPixelBufferPool

    init(width: Int, height: Int) throws {
        var transfer: VTPixelTransferSession?
        try check(VTPixelTransferSessionCreate(allocator: nil, pixelTransferSessionOut: &transfer))
        guard let transfer else { throw H264EncoderError(status: kVTAllocationFailedErr) }
        try check(VTSessionSetProperty(transfer, key: kVTPixelTransferPropertyKey_ScalingMode,
                                       value: kVTScalingMode_Letterbox))
        self.transfer = transfer

        var pool: CVPixelBufferPool?
        try check(CVPixelBufferPoolCreate(nil, nil, [
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
            kCVPixelBufferWidthKey: width,
            kCVPixelBufferHeightKey: height,
            kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
        ] as CFDictionary, &pool))
        guard let pool else { throw H264EncoderError(status: kVTAllocationFailedErr) }
        self.pool = pool
    }

    func scale(_ source: CVPixelBuffer) throws -> CVPixelBuffer {
        var target: CVPixelBuffer?
        try check(CVPixelBufferPoolCreatePixelBuffer(nil, pool, &target))
        guard let target else { throw H264EncoderError(status: kVTAllocationFailedErr) }
        try check(VTPixelTransferSessionTransferImage(transfer, from: source, to: target))
        return target
    }
}

/// Converts a length-prefixed VideoToolbox sample to Annex-B.
struct H264AccessUnit {
    private static let startCode: [UInt8] = [0, 0, 0, 1]

    let isKey: Bool
    private(set) var data = Data()

    init?(_ sample: CMSampleBuffer) {
        guard let format = CMSampleBufferGetFormatDescription(sample),
              let block = CMSampleBufferGetDataBuffer(sample) else { return nil }
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sample, createIfNecessary: false)
            as? [[CFString: Any]]
        isKey = attachments?.first?[kCMSampleAttachmentKey_NotSync] as? Bool != true
        if isKey, !appendParameterSets(format) { return nil }
        guard appendUnits(block) else { return nil }
    }

    private mutating func append(_ unit: some Collection<UInt8>) {
        data.append(contentsOf: Self.startCode)
        data.append(contentsOf: unit)
    }

    private mutating func appendParameterSets(_ format: CMFormatDescription) -> Bool {
        var index = 0
        var count = 1
        while index < count {
            var bytes: UnsafePointer<UInt8>?
            var size = 0
            var prefix: Int32 = 0
            let status = CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                format, parameterSetIndex: index, parameterSetPointerOut: &bytes, parameterSetSizeOut: &size,
                parameterSetCountOut: &count, nalUnitHeaderLengthOut: &prefix)
            guard status == noErr, prefix == 4, let bytes else { return false }
            append(UnsafeBufferPointer(start: bytes, count: size))
            index += 1
        }
        return true
    }

    private mutating func appendUnits(_ block: CMBlockBuffer) -> Bool {
        guard let raw = try? block.dataBytes() else { return false }
        var offset = 0
        while offset < raw.count {
            guard raw.count - offset > 4 else { return false }
            let size = raw[offset..<offset + 4].reduce(0) { $0 << 8 | Int($1) }
            offset += 4
            guard size > 0, size <= raw.count - offset else { return false }
            append(raw[offset..<offset + size])
            offset += size
        }
        return true
    }
}
