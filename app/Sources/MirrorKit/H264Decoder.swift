import CoreMedia
import CoreVideo
import VideoToolbox

/// H.264 with start codes in, one picture out for each frame, at once. Use it from one queue.
final class H264Decoder {
    enum Failure: Error, Equatable {
        /// Nothing can be decoded before a key frame.
        case noParameterSets
        case system(OSStatus)
    }

    private var sets: [Data] = []
    private var format: CMVideoFormatDescription?
    private var session: VTDecompressionSession?

    deinit { invalidate() }

    /// A key frame brings its parameter sets. Nil: the decoder had nothing to show for this one.
    func decode(_ frame: Data) throws -> CVPixelBuffer? {
        var sets: [Data] = [], slices: [Data] = []
        for unit in Self.units(frame) {
            switch unit[unit.startIndex] & 31 {
            case 7, 8: sets.append(unit)
            case 1, 5: slices.append(unit)
            default: break
            }
        }
        if sets.count >= 2, sets != self.sets { try configure(sets) }
        guard let session, let format else { throw Failure.noParameterSets }
        guard !slices.isEmpty else { return nil }
        let sample = try Self.sample(slices, format: format)
        var picture: CVPixelBuffer?
        var failure = noErr
        // Without the asynchronous flag the handler runs before this returns.
        let status = VTDecompressionSessionDecodeFrame(session, sampleBuffer: sample, flags: [], infoFlagsOut: nil) {
            status, _, image, _, _ in
            failure = status
            picture = image
        }
        for status in [status, failure] where status != noErr {
            invalidate()
            throw Failure.system(status)
        }
        return picture
    }

    private func configure(_ sets: [Data]) throws {
        invalidate()
        let format = try CMVideoFormatDescription(h264ParameterSets: sets)
        var session: VTDecompressionSession?
        let status = VTDecompressionSessionCreate(
            allocator: nil, formatDescription: format, decoderSpecification: nil,
            imageBufferAttributes: [
                // What the capture of an iPhone delivers, so that everything after it is the same.
                kCVPixelBufferPixelFormatTypeKey: kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,
                kCVPixelBufferIOSurfacePropertiesKey: [:] as CFDictionary,
            ] as CFDictionary,
            outputCallback: nil, decompressionSessionOut: &session)
        guard status == noErr, let session else { throw Failure.system(status) }
        VTSessionSetProperty(session, key: kVTDecompressionPropertyKey_RealTime, value: kCFBooleanTrue)
        (self.sets, self.format, self.session) = (sets, format, session)
    }

    private func invalidate() {
        if let session { VTDecompressionSessionInvalidate(session) }
        (sets, format, session) = ([], nil, nil)
    }

    /// VideoToolbox wants a length in front of each unit instead of a start code.
    private static func sample(_ units: [Data], format: CMVideoFormatDescription) throws -> CMSampleBuffer {
        var bytes = Data()
        for unit in units {
            withUnsafeBytes(of: UInt32(unit.count).bigEndian) { bytes.append(contentsOf: $0) }
            bytes.append(unit)
        }
        let block = try CMBlockBuffer(length: bytes.count)
        try bytes.withUnsafeBytes { try block.replaceDataBytes(with: $0) }
        return try CMSampleBuffer(dataBuffer: block, formatDescription: format, numSamples: 1,
                                  sampleTimings: [], sampleSizes: [bytes.count])
    }

    /// The units between the start codes 00 00 01 and 00 00 00 01.
    static func units(_ stream: Data) -> [Data] {
        let bytes = [UInt8](stream)
        var units: [Data] = []
        var start: Int?
        var index = 0
        while index + 3 <= bytes.count {
            guard bytes[index] == 0, bytes[index + 1] == 0, bytes[index + 2] == 1 else { index += 1; continue }
            if let start { units.append(Data(bytes[start..<endOfUnit(bytes, start, index)])) }
            index += 3
            start = index
        }
        if let start { units.append(Data(bytes[start...])) }
        return units.filter { !$0.isEmpty }
    }

    /// The zero before a long start code does not belong to the unit.
    private static func endOfUnit(_ bytes: [UInt8], _ start: Int, _ code: Int) -> Int {
        code > start && bytes[code - 1] == 0 ? code - 1 : code
    }
}
