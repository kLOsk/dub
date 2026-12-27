//
//  StripAxis.swift
//  Dub
//
//  Where a moment of the track sits on the strip, for one frame.
//

import Foundation

/// The strip's time axis for one frame: which slices of the track are on
/// it, and where. The waveform, the grid, the cues and the loop all ask
/// this one, so they cannot disagree.
///
/// The strip used to be two regions, before and after the play line, each
/// spread over its own number of whole columns. A column was placed by its
/// edge instead of its middle, so music still to come was drawn about 3 ms
/// early against its own grid lines and hopped as it crossed the line; and
/// each region's scale was off by up to a column over its length
/// (measured with a single hit, 2026-12-27). Now a column lies where the
/// middle of its audio belongs, on one straight scale.
struct StripAxis: Equatable {
    /// The play line, a quarter of the way in (PRD §9.1). Time runs from
    /// `+1` (oldest) to `-1` (newest); the horizontal strip mirrors it.
    static let playheadNDC: Double = 0.5

    /// The slice of the track under the play line, with its fraction.
    let playheadChunk: Double
    /// How far one chunk is, in clip-space units.
    let ndcPerChunk: Double
    /// Raw chunks folded into one drawn column.
    let chunksPerColumn: Int
    /// The first drawn column's first chunk: always a multiple of
    /// `chunksPerColumn`, so a column holds the same chunks in every frame
    /// and neither its height nor its colour flickers as it scrolls.
    let firstColumnChunk: Int64
    /// Drawn columns, one past each end of the strip.
    let columns: Int

    /// - Parameter chunksPerPixel: the zoom, `effectiveTimeAxisZoom`.
    init(
        playheadChunk: Double, chunksPerPixel: Double, timeAxisPixels: Int,
        chunksPerColumn: Int
    ) {
        let playhead = playheadChunk.isFinite
            ? min(max(playheadChunk, -1e12), 1e12) : 0
        let zoom = max(0.05, chunksPerPixel.isFinite ? chunksPerPixel : 1)
        let pixels = Double(max(1, timeAxisPixels))
        let agg = max(1, chunksPerColumn)
        self.playheadChunk = playhead
        self.chunksPerColumn = agg
        ndcPerChunk = 2 / (pixels * zoom)

        let first = playhead - (1 - Self.playheadNDC) / ndcPerChunk
        let last = playhead + (1 + Self.playheadNDC) / ndcPerChunk
        let firstColumn = (first / Double(agg)).rounded(.down) - 1
        let lastColumn = (last / Double(agg)).rounded(.down) + 1
        firstColumnChunk = Int64(firstColumn) * Int64(agg)
        columns = Int(lastColumn - firstColumn) + 1
    }

    /// Where `chunk` (fractions welcome) lies on the time axis.
    func ndc(chunk: Double) -> Double {
        Self.playheadNDC - (chunk - playheadChunk) * ndcPerChunk
    }

    /// Chunks on the strip before and after the play line.
    var chunksBehind: Double { (1 - Self.playheadNDC) / ndcPerChunk }
    var chunksAhead: Double { (1 + Self.playheadNDC) / ndcPerChunk }

    /// The middle of the first column, counted from the play line: small
    /// enough for the shader's `float` to hold to a thousandth of a chunk
    /// however long the track is.
    var firstColumnCentre: Double {
        Double(firstColumnChunk) + Double(chunksPerColumn) / 2 - playheadChunk
    }
}
