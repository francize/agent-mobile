import Accelerate
import CoreVideo

/// Whether something visible happened between two frames of the phone.
public enum PictureChange {
    /// The clock and the signs next to it end above this line, and the titles of apps begin below it.
    public static let belowStatusBar = CGRect(x: 0, y: 0.055, width: 1, height: 0.945)

    /// One answer for each area. Areas are fractions of the picture, with the origin at the top left.
    ///
    /// Everything counts as changed when the frames have different sizes: the phone was turned, and nothing is where it
    /// was. A text cursor that blinks inside an area is a change too, because it is often all that a tap on a field does.
    public static func between(_ before: CVPixelBuffer, _ after: CVPixelBuffer, in areas: [CGRect]) -> [Bool] {
        guard let before = PictureSample(before), let after = PictureSample(after) else { return areas.map { _ in true } }
        return between(before, after, in: areas)
    }

    static func between(_ before: PictureSample, _ after: PictureSample, in areas: [CGRect]) -> [Bool] {
        guard after.fits(before) else { return areas.map { _ in true } }
        let difference = after.difference(from: before)
        return areas.map { difference.isVisible(in: $0) }
    }
}

/// How a frame is divided into cells. Their size is in pixels and the same for every frame, because the strokes of
/// letters and the blocks of the video codec do not grow with the screen.
private struct PictureGrid: Equatable {
    let format: OSType
    let width: Int
    let height: Int
    /// Even, because the colour of a 420 frame has half the resolution.
    var cell = 2
    var columns: Int { width / cell }
    var rows: Int { height / cell }

    init(_ frame: CVPixelBuffer) {
        format = CVPixelBufferGetPixelFormatType(frame)
        width = CVPixelBufferGetWidth(frame)
        height = CVPixelBufferGetHeight(frame)
    }
}

/// Two small copies of a frame. One is fine enough for the strokes of letters, the other finds a faint change of a
/// larger area, which drowns in the noise of the fine one.
struct PictureSample: Sendable {
    private let fine: PictureLayer
    private let coarse: PictureLayer

    var width: Int { fine.grid.width }
    var height: Int { fine.grid.height }

    /// Nil for a pixel format that no source of this app delivers, and for a frame of less than 16 pixels.
    init?(_ frame: CVPixelBuffer) {
        CVPixelBufferLockBaseAddress(frame, .readOnly)
        defer { CVPixelBufferUnlockBaseAddress(frame, .readOnly) }
        let grid = PictureGrid(frame)
        guard min(grid.width, grid.height) >= 16, let planes = Plane.all(of: frame, cell: grid.cell) else { return nil }
        fine = PictureLayer(grid: grid, channels: planes.flatMap { $0.means(columns: grid.columns, rows: grid.rows) })
        coarse = fine.shrunk(by: 4)
    }

    func fits(_ other: PictureSample) -> Bool { fine.grid == other.fine.grid }

    /// The same without a look at the pixels.
    func fits(_ frame: CVPixelBuffer) -> Bool { fine.grid == PictureGrid(frame) }

    /// Only for a sample that fits.
    func difference(from other: PictureSample) -> PictureDifference {
        PictureDifference(strokes: LayerDifference(fine, other.fine, visible: PictureDifference.visibleStroke),
                          shades: LayerDifference(coarse, other.coarse, visible: PictureDifference.visibleShade))
    }
}

/// The mean colour of each cell, one list for each channel.
private struct PictureLayer: Sendable {
    let grid: PictureGrid
    let channels: [[UInt8]]

    func shrunk(by times: Int) -> PictureLayer {
        var small = grid
        small.cell *= times
        let means = channels.flatMap { channel in
            channel.withUnsafeBufferPointer { cells in
                Plane(cells.baseAddress!, grid.columns, cell: times, values: 1, channels: 1)
                    .means(columns: small.columns, rows: small.rows)
            }
        }
        return PictureLayer(grid: small, channels: means)
    }
}

/// What a person would see between two frames.
///
/// The video codec draws the edges of letters a little differently in each key frame, so that a still picture moves
/// too: blocks of 4 pixels by up to 29 of 255, and blocks of 16 pixels by up to 7.5. That is from pages full of text in
/// the sizes that phones and tablets deliver, at 8 Mbps, which is little for an iPhone or an iPad. What a person sees
/// moves a block more. The least change of a small gray digit moves a small block by 45 on an iPhone, an iPad and an
/// Android phone, and white and the lightest gray behind a list are 13 apart. `PictureChangeTests` holds both ends.
struct PictureDifference {
    fileprivate static let visibleStroke: Float = 34
    fileprivate static let visibleShade: Float = 10

    fileprivate let strokes: LayerDifference
    fileprivate let shades: LayerDifference

    func isVisible(in area: CGRect) -> Bool { shades.isVisible(in: area) || strokes.isVisible(in: area) }

    /// Nothing changed visibly, or only a text cursor came or went.
    func isStill(in area: CGRect) -> Bool {
        guard let box = strokes.box(in: area) else { return !shades.isVisible(in: area) }
        guard strokes.isCursor(box) else { return false }
        // The larger blocks see the cursor too, but nothing farther away than their own size.
        return shades.box(in: area).map { box.insetBy(dx: -16, dy: -16).contains($0) } ?? true
    }
}

/// How much the colour of each block differs between two layers. A block is 2 x 2 cells, and one begins at every cell.
private struct LayerDifference {
    private let grid: PictureGrid
    /// Of the sum of four cells.
    private let visible: Float
    /// Of each cell, without its sign, in the channel that differs most.
    private var cells: [Float]
    /// Sums, and as many as there are cells. The last of each row and the whole last row mean nothing.
    private var blocks: [Float]

    init(_ after: PictureLayer, _ before: PictureLayer, visible: Float) {
        grid = after.grid
        self.visible = 4 * visible
        blocks = [Float](repeating: 0, count: grid.columns * grid.rows)
        cells = blocks
        let count = vDSP_Length(blocks.count)
        // With room for what the last cells have next to them and below them, which is nothing.
        let empty = [Float](repeating: 0, count: blocks.count + grid.columns)
        var (new, old, signed, pairs, sums) = (empty, empty, empty, empty, empty)
        for (after, before) in zip(after.channels, before.channels) {
            vDSP_vfltu8(after, 1, &new, 1, count)
            vDSP_vfltu8(before, 1, &old, 1, count)
            vDSP_vsub(old, 1, new, 1, &signed, 1, count)
            signed.withUnsafeBufferPointer { signed in
                vDSP_vadd(signed.baseAddress!, 1, signed.baseAddress! + 1, 1, &pairs, 1, count)
            }
            pairs.withUnsafeBufferPointer { pairs in
                vDSP_vadd(pairs.baseAddress!, 1, pairs.baseAddress! + grid.columns, 1, &sums, 1, count)
            }
            Self.keepLarger(of: signed, in: &cells)
            Self.keepLarger(of: sums, in: &blocks)
        }
    }

    /// Of two values, without their signs.
    private static func keepLarger(of values: [Float], in kept: inout [Float]) {
        kept.withUnsafeMutableBufferPointer { kept in
            vDSP_vmaxmg(kept.baseAddress!, 1, values, 1, kept.baseAddress!, 1, vDSP_Length(kept.count))
        }
    }

    func isVisible(in area: CGRect) -> Bool {
        guard let (columns, rows) = blocks(in: area) else { return false }
        return rows.contains { most(in: columns, of: $0) >= visible }
    }

    /// Around all blocks inside an area that changed visibly, in pixels. Nil: there is none.
    func box(in area: CGRect) -> CGRect? {
        guard let (columns, rows) = blocks(in: area) else { return nil }
        var box: CGRect?
        for row in rows where most(in: columns, of: row) >= visible {
            let line = columns.filter { blocks[row * grid.columns + $0] >= visible }
            let found = CGRect(x: line[0] * grid.cell, y: row * grid.cell,
                               width: (line[line.count - 1] - line[0] + 2) * grid.cell, height: 2 * grid.cell)
            box = box?.union(found) ?? found
        }
        return box
    }

    private func most(in columns: ClosedRange<Int>, of row: Int) -> Float {
        var most: Float = 0
        blocks.withUnsafeBufferPointer { blocks in
            vDSP_maxv(blocks.baseAddress! + row * grid.columns + columns.lowerBound, 1, &most, vDSP_Length(columns.count))
        }
        return most
    }

    /// Whether the change in a box is one upright bar, evenly filled from end to end. A cursor in an empty field fills it
    /// by 0.95 and more, whatever the size of a point, and a little less where it touches the letters beside it. A digit
    /// that became another does not: there is a flag, a bend or a gap. Only a letter that is a bar itself, like l, or
    /// that got one, like a small c that became a d, can look the same.
    func isCursor(_ box: CGRect) -> Bool {
        let (left, top) = (Int(box.minX) / grid.cell, Int(box.minY) / grid.cell)
        let (width, height) = (Int(box.width) / grid.cell, Int(box.height) / grid.cell)
        guard height <= 80, 2 * width <= height else { return false }
        var columns = [Float](repeating: 0, count: width)
        var rows = [Float](repeating: 0, count: height)
        for row in 0..<height {
            for column in 0..<width {
                let cell = cells[(top + row) * grid.columns + left + column]
                columns[column] += cell
                rows[row] += cell
            }
        }
        guard let longest = columns.max(), let widest = rows.max(), longest >= 3.5 * widest else { return false }
        // A block sees the bar when only half of it is there, so the box is a cell too large at each end.
        return rows.reduce(0, +) >= 0.8 * widest * Float(height - 2)
    }

    /// Only blocks that lie inside as a whole, because what happens next to an area is none of its business. An area
    /// smaller than that gets the block around its middle.
    private func blocks(in area: CGRect) -> (columns: ClosedRange<Int>, rows: ClosedRange<Int>)? {
        let area = area.intersection(CGRect(x: 0, y: 0, width: 1, height: 1))
        guard !area.isEmpty else { return nil }
        func range(_ from: Double, _ to: Double, of cells: Int, in size: Int) -> ClosedRange<Int> {
            let scale = Double(size) / Double(grid.cell)
            let (first, last) = (Int((from * scale).rounded(.up)), min(Int(to * scale), cells) - 2)
            let middle = min(max(Int(((from + to) / 2 * scale).rounded()) - 1, 0), cells - 2)
            return first <= last ? first...last : middle...middle
        }
        return (range(area.minX, area.maxX, of: grid.columns, in: grid.width),
                range(area.minY, area.maxY, of: grid.rows, in: grid.height))
    }
}

/// One plane of a picture, in which the values of its colour channels take turns.
private struct Plane {
    let base: UnsafePointer<UInt8>
    let lineStep: Int
    /// Side of a cell in this plane.
    let cell: Int
    /// Values of a pixel, and how many of them, from the first, are worth a look.
    let values: Int
    let channels: Int

    static func all(of frame: CVPixelBuffer, cell: Int) -> [Plane]? {
        switch CVPixelBufferGetPixelFormatType(frame) {
        case kCVPixelFormatType_420YpCbCr8BiPlanarFullRange, kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange:
            guard let light = CVPixelBufferGetBaseAddressOfPlane(frame, 0),
                  let color = CVPixelBufferGetBaseAddressOfPlane(frame, 1) else { return nil }
            return [Plane(bytes(light), CVPixelBufferGetBytesPerRowOfPlane(frame, 0), cell: cell, values: 1, channels: 1),
                    Plane(bytes(color), CVPixelBufferGetBytesPerRowOfPlane(frame, 1), cell: cell / 2, values: 2, channels: 2)]
        // The simulated phone draws in this one.
        case kCVPixelFormatType_32BGRA:
            guard let base = CVPixelBufferGetBaseAddress(frame) else { return nil }
            return [Plane(bytes(base), CVPixelBufferGetBytesPerRow(frame), cell: cell, values: 4, channels: 3)]
        default:
            return nil
        }
    }

    private static func bytes(_ base: UnsafeMutableRawPointer) -> UnsafePointer<UInt8> {
        UnsafePointer(base.assumingMemoryBound(to: UInt8.self))
    }

    init(_ base: UnsafePointer<UInt8>, _ lineStep: Int, cell: Int, values: Int, channels: Int) {
        (self.base, self.lineStep, self.cell, self.values, self.channels) = (base, lineStep, cell, values, channels)
    }

    /// The mean of each cell, one list for each channel. First the lines of a row of cells are added up, then the
    /// values within each cell. All of it is done by vDSP, or it would take a second in a debug build.
    func means(columns: Int, rows: Int) -> [[UInt8]] {
        let side = cell * values
        let filters = (0..<channels).map { channel in
            (0..<side).map { $0 % values == channel ? 1 / Float(cell * cell) : 0 }
        }
        let width = vDSP_Length(columns * side)
        var (line, sum) = ([Float](repeating: 0, count: Int(width)), [Float](repeating: 0, count: Int(width)))
        var cells = [Float](repeating: 0, count: columns)
        var means = filters.map { _ in [UInt8](repeating: 0, count: columns * rows) }
        for row in 0..<rows {
            vDSP_vfltu8(base + row * cell * lineStep, 1, &sum, 1, width)
            for y in row * cell + 1..<(row + 1) * cell {
                vDSP_vfltu8(base + y * lineStep, 1, &line, 1, width)
                vDSP_vadd(sum, 1, line, 1, &sum, 1, width)
            }
            for (channel, filter) in filters.enumerated() {
                vDSP_desamp(sum, side, filter, &cells, vDSP_Length(columns), vDSP_Length(side))
                means[channel].withUnsafeMutableBufferPointer { means in
                    vDSP_vfixru8(cells, 1, means.baseAddress! + row * columns, 1, vDSP_Length(columns))
                }
            }
        }
        return means
    }
}
