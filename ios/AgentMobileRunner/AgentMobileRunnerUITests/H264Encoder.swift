import CoreImage
import Foundation
import UIKit
import VideoToolbox
import XCTest

final class H264Encoder {
    var onFrame: ((Data) -> Void)?

    private let queue = DispatchQueue(label: "com.francize.agent-mobile.runner.video")
    private var session: VTCompressionSession?
    private var sessionWidth = 0
    private var sessionHeight = 0
    private var timer: DispatchSourceTimer?
    private var startedAt = DispatchTime.now().uptimeNanoseconds
    private var forceKeyframe = true
    private let context = CIContext(options: nil)

    func start() {
        queue.async { [weak self] in
            guard let self, timer == nil else { return }
            startedAt = DispatchTime.now().uptimeNanoseconds
            let timer = DispatchSource.makeTimerSource(queue: queue)
            timer.schedule(deadline: .now(), repeating: .milliseconds(100), leeway: .milliseconds(10))
            timer.setEventHandler { [weak self] in self?.captureFrame() }
            self.timer = timer
            timer.resume()
        }
    }

    func stop() {
        queue.async { [weak self] in
            guard let self else { return }
            timer?.cancel()
            timer = nil
            resetSession()
        }
    }

    func requestKeyframe() {
        queue.async { [weak self] in self?.forceKeyframe = true }
    }

    private func captureFrame() {
        let png: Data = DispatchQueue.main.sync {
            XCUIScreen.main.screenshot().pngRepresentation
        }
        guard let image = UIImage(data: png)?.cgImage,
              let pixelBuffer = makePixelBuffer(image: image) else { return }
        if session == nil || sessionWidth != image.width || sessionHeight != image.height {
            resetSession()
            createSession(width: image.width, height: image.height)
        }
        guard let session else { return }
        let ptsMicros = (DispatchTime.now().uptimeNanoseconds - startedAt) / 1_000
        let pts = CMTime(value: CMTimeValue(ptsMicros), timescale: 1_000_000)
        let requestedKeyframe = forceKeyframe
        let properties: CFDictionary? = requestedKeyframe
            ? [kVTEncodeFrameOptionKey_ForceKeyFrame: true] as CFDictionary
            : nil
        let status = VTCompressionSessionEncodeFrame(
            session,
            imageBuffer: pixelBuffer,
            presentationTimeStamp: pts,
            duration: .invalid,
            frameProperties: properties,
            sourceFrameRefcon: nil,
            infoFlagsOut: nil
        )
        if requestedKeyframe && status == noErr { forceKeyframe = false }
    }

    private func createSession(width: Int, height: Int) {
        var created: VTCompressionSession?
        let refcon = UnsafeMutableRawPointer(Unmanaged.passUnretained(self).toOpaque())
        let status = VTCompressionSessionCreate(
            allocator: kCFAllocatorDefault,
            width: Int32(width),
            height: Int32(height),
            codecType: kCMVideoCodecType_H264,
            encoderSpecification: nil,
            imageBufferAttributes: nil,
            compressedDataAllocator: nil,
            outputCallback: compressionOutputCallback,
            refcon: refcon,
            compressionSessionOut: &created
        )
        guard status == noErr, let created else { return }
        VTSessionSetProperty(created, key: kVTCompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        VTSessionSetProperty(created, key: kVTCompressionPropertyKey_ProfileLevel, value: kVTProfileLevel_H264_Baseline_AutoLevel)
        VTSessionSetProperty(created, key: kVTCompressionPropertyKey_MaxKeyFrameInterval, value: NSNumber(value: 20))
        VTSessionSetProperty(created, key: kVTCompressionPropertyKey_ExpectedFrameRate, value: NSNumber(value: 10))
        guard VTCompressionSessionPrepareToEncodeFrames(created) == noErr else {
            VTCompressionSessionInvalidate(created)
            return
        }
        session = created
        sessionWidth = width
        sessionHeight = height
    }

    private func resetSession() {
        if let session { VTCompressionSessionInvalidate(session) }
        session = nil
        sessionWidth = 0
        sessionHeight = 0
        forceKeyframe = true
    }

    private func makePixelBuffer(image: CGImage) -> CVPixelBuffer? {
        var pixelBuffer: CVPixelBuffer?
        let attributes: [CFString: Any] = [
            kCVPixelBufferCGImageCompatibilityKey: true,
            kCVPixelBufferCGBitmapContextCompatibilityKey: true,
            kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_32BGRA,
        ]
        guard CVPixelBufferCreate(
            kCFAllocatorDefault,
            image.width,
            image.height,
            kCVPixelFormatType_32BGRA,
            attributes as CFDictionary,
            &pixelBuffer
        ) == kCVReturnSuccess, let pixelBuffer else { return nil }
        context.render(CIImage(cgImage: image), to: pixelBuffer)
        return pixelBuffer
    }

    fileprivate func consume(sampleBuffer: CMSampleBuffer) {
        guard CMSampleBufferDataIsReady(sampleBuffer),
              let block = CMSampleBufferGetDataBuffer(sampleBuffer) else { return }
        let attachments = CMSampleBufferGetSampleAttachmentsArray(sampleBuffer, createIfNecessary: false)
        let first = (attachments as? [[CFString: Any]])?.first
        let isKeyframe = first?[kCMSampleAttachmentKey_NotSync] == nil
        var annexB = Data()
        if isKeyframe, let format = CMSampleBufferGetFormatDescription(sampleBuffer) {
            for index in 0..<2 {
                var pointer: UnsafePointer<UInt8>?
                var size = 0
                CMVideoFormatDescriptionGetH264ParameterSetAtIndex(
                    format,
                    parameterSetIndex: index,
                    parameterSetPointerOut: &pointer,
                    parameterSetSizeOut: &size,
                    parameterSetCountOut: nil,
                    nalUnitHeaderLengthOut: nil
                )
                if let pointer { appendStartCode(to: &annexB); annexB.append(pointer, count: size) }
            }
        }
        var totalLength = 0
        var dataPointer: UnsafeMutablePointer<Int8>?
        guard CMBlockBufferGetDataPointer(
            block,
            atOffset: 0,
            lengthAtOffsetOut: nil,
            totalLengthOut: &totalLength,
            dataPointerOut: &dataPointer
        ) == kCMBlockBufferNoErr, let dataPointer else { return }
        let bytes = UnsafeRawPointer(dataPointer).assumingMemoryBound(to: UInt8.self)
        var offset = 0
        while offset + 4 <= totalLength {
            let length = (UInt32(bytes[offset]) << 24)
                | (UInt32(bytes[offset + 1]) << 16)
                | (UInt32(bytes[offset + 2]) << 8)
                | UInt32(bytes[offset + 3])
            offset += 4
            guard offset + Int(length) <= totalLength else { break }
            appendStartCode(to: &annexB)
            annexB.append(UnsafeRawPointer(dataPointer.advanced(by: offset)).assumingMemoryBound(to: UInt8.self), count: Int(length))
            offset += Int(length)
        }
        var frame = Data([isKeyframe ? 0x03 : 0x00])
        var littleEndianPts = UInt64(CMTimeGetSeconds(CMSampleBufferGetPresentationTimeStamp(sampleBuffer)) * 1_000_000).littleEndian
        withUnsafeBytes(of: &littleEndianPts) { frame.append(contentsOf: $0) }
        frame.append(annexB)
        onFrame?(frame)
    }

    private func appendStartCode(to data: inout Data) {
        data.append(contentsOf: [0, 0, 0, 1])
    }
}

private let compressionOutputCallback: VTCompressionOutputCallback = { refcon, _, status, _, sampleBuffer in
    guard status == noErr, let refcon, let sampleBuffer else { return }
    Unmanaged<H264Encoder>.fromOpaque(refcon).takeUnretainedValue().consume(sampleBuffer: sampleBuffer)
}
