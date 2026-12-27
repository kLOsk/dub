import XCTest

@testable import Dub

final class StripAxisTests: XCTestCase {
    private func axis(
        at playhead: Double, zoom: Double = 2, pixels: Int = 872, agg: Int = 2
    ) -> StripAxis {
        StripAxis(
            playheadChunk: playhead, chunksPerPixel: zoom, timeAxisPixels: pixels,
            chunksPerColumn: agg)
    }

    private func columnCentreNDC(_ a: StripAxis, _ column: Int) -> Double {
        StripAxis.playheadNDC
            - (a.firstColumnCentre + Double(column * a.chunksPerColumn)) * a.ndcPerChunk
    }

    func testThePlayheadIsOnThePlayLine() {
        XCTAssertEqual(axis(at: 45_478.3).ndc(chunk: 45_478.3), 0.5, accuracy: 1e-12)
    }

    /// The waveform and the lines over it are one scale: a column's middle
    /// is where a grid line at that moment would be drawn.
    func testAColumnLiesWhereItsAudioBelongs() {
        for zoom in WaveformZoom.steps {
            let agg = Int(WaveformRenderer.columnAggregation(timeAxisZoom: zoom))
            let a = axis(at: 20_003.7, zoom: zoom, agg: agg)
            for column in [0, 1, a.columns / 2, a.columns - 1] {
                let middle = Double(a.firstColumnChunk) + (Double(column) + 0.5) * Double(agg)
                XCTAssertEqual(
                    columnCentreNDC(a, column), a.ndc(chunk: middle), accuracy: 1e-9,
                    "zoom \(zoom), column \(column)")
            }
        }
    }

    /// A hit moves by exactly the time that passed, across the play line
    /// too, where it used to hop.
    func testAHitScrollsSmoothlyThroughThePlayLine() {
        let hit = 20_000.5
        var last = axis(at: hit - 40).ndc(chunk: hit)
        for k in 1...320 {
            let now = axis(at: hit - 40 + Double(k) * 0.25).ndc(chunk: hit)
            XCTAssertEqual(now - last, 0.25 * 2 / (872 * 2), accuracy: 1e-12)
            last = now
        }
    }

    /// One pixel is `zoom` chunks over the whole strip, whatever the pitch
    /// makes of the zoom: two decks at one tempo stay together to the edge.
    func testTheScaleIsExactAtEveryZoom() {
        for zoom in stride(from: 0.5, through: 4.4, by: 0.037) {
            let a = axis(at: 1_000, zoom: zoom, pixels: 1_143)
            let px = (a.ndc(chunk: 1_000) - a.ndc(chunk: 1_000 + 500 * zoom)) * 1_143 / 2
            XCTAssertEqual(px, 500, accuracy: 1e-6)
        }
    }

    func testColumnsKeepTheirChunksWhileThePlayheadMoves() {
        for k in 0..<50 {
            for agg in [2, 4, 6] {
                let a = axis(at: -30 + Double(k) * 1.37, zoom: Double(agg), agg: agg)
                XCTAssertEqual(a.firstColumnChunk % Int64(agg), 0)
            }
        }
    }

    func testTheStripIsCoveredToBothEdges() {
        for zoom in WaveformZoom.steps {
            let agg = Int(WaveformRenderer.columnAggregation(timeAxisZoom: zoom))
            for playhead in [-500.3, 0, 7.9, 1_234_567.8] {
                let a = axis(at: playhead, zoom: zoom, pixels: 1_999, agg: agg)
                XCTAssertGreaterThanOrEqual(columnCentreNDC(a, 0), 1)
                XCTAssertLessThanOrEqual(columnCentreNDC(a, a.columns - 1), -1)
                XCTAssertLessThan(Double(a.columns), 1_999 * zoom / Double(agg) + 5)
            }
        }
    }

    func testNonsenseDoesNotReachTheGraphicsCard() {
        for bad in [Double.nan, .infinity, -.infinity] {
            let a = axis(at: bad, zoom: bad, pixels: 0, agg: 0)
            XCTAssertTrue(a.ndc(chunk: 0).isFinite)
            XCTAssertGreaterThan(a.columns, 0)
        }
    }
}
