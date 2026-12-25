import VideoToolbox
import XCTest
@testable import MirrorKit

/// What arrives in the window: every pixel, at the 8 Mbps that `ScreenMediaFormat` asks of an Android phone. That is
/// little for the many pixels of an iPhone or an iPad.
func streamed(_ frames: [CVPixelBuffer]) throws -> [CVPixelBuffer] {
    var created: VTCompressionSession?
    VTCompressionSessionCreate(
        allocator: nil, width: Int32(CVPixelBufferGetWidth(frames[0])), height: Int32(CVPixelBufferGetHeight(frames[0])),
        codecType: kCMVideoCodecType_H264, encoderSpecification: nil, imageBufferAttributes: nil,
        compressedDataAllocator: nil, outputCallback: nil, refcon: nil, compressionSessionOut: &created)
    let session = try XCTUnwrap(created)
    defer { VTCompressionSessionInvalidate(session) }
    for (key, value) in [(kVTCompressionPropertyKey_RealTime, true), (kVTCompressionPropertyKey_AllowFrameReordering, false),
                         (kVTCompressionPropertyKey_AverageBitRate, 8_000_000), (kVTCompressionPropertyKey_ExpectedFrameRate, 60),
                         (kVTCompressionPropertyKey_MaxKeyFrameInterval, 10)] as [(CFString, Any)] {
        VTSessionSetProperty(session, key: key, value: value as CFTypeRef)
    }
    let packets = Log<Data>()
    for (index, frame) in frames.enumerated() {
        VTCompressionSessionEncodeFrame(
            session, imageBuffer: frame, presentationTimeStamp: CMTime(value: Int64(index), timescale: 60),
            duration: .invalid, frameProperties: nil, infoFlagsOut: nil
        ) { _, _, sample in
            if let sample, let unit = H264AccessUnit(sample) { packets.add(unit.data) }
        }
        VTCompressionSessionCompleteFrames(session, untilPresentationTimeStamp: .invalid)
    }
    let decoder = H264Decoder()
    let seen = try packets.all.map { try XCTUnwrap(try decoder.decode($0)) }
    XCTAssertEqual(seen.count, frames.count)
    return seen
}
