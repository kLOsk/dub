import XCTest

@testable import Dub

/// The playing strip either side of the music (Daniel, 2026-12-05): the
/// beat grid carried on through the empty groove before the track's start
/// and after its end, and the lead-in's run-in groove (option C of the
/// three drawn up). The drawing itself is Metal and is judged on the rig;
/// what is pinned here is *where* things go, which is all pure arithmetic.
final class WaveformLeadInTests: XCTestCase {

    // MARK: - Bar phase through the extension

    /// A bar's 1 is where it always was inside the grid: index modulo
    /// the bar length equals the bar phase.
    func testDownbeatsInsideTheGridAreUnchanged() {
        for index in 0..<16 {
            XCTAssertEqual(
                WaveformRenderer.isGridDownbeat(index: index, beatsPerBar: 4, barPhase: 1),
                index % 4 == 1, "index \(index)")
        }
    }

    /// Before the grid's first beat the indices go negative, and the bars
    /// have to keep their phase: four beats back from a 1 is a 1. A plain
    /// `%` gives −3 for −3 % 4, never the phase, and every extended bar
    /// line would vanish.
    func testBarPhaseRunsOnBeforeTheFirstBeat() {
        // Phase 0: the 1s are at …, −8, −4, 0, 4, …
        XCTAssertTrue(WaveformRenderer.isGridDownbeat(index: -4, beatsPerBar: 4, barPhase: 0))
        XCTAssertTrue(WaveformRenderer.isGridDownbeat(index: -8, beatsPerBar: 4, barPhase: 0))
        for index in [-1, -2, -3, -5] {
            XCTAssertFalse(
                WaveformRenderer.isGridDownbeat(index: index, beatsPerBar: 4, barPhase: 0),
                "index \(index)")
        }
        // Phase 1: −3 is a 1, because −3 ≡ 1 (mod 4).
        XCTAssertTrue(WaveformRenderer.isGridDownbeat(index: -3, beatsPerBar: 4, barPhase: 1))
        XCTAssertFalse(WaveformRenderer.isGridDownbeat(index: -1, beatsPerBar: 4, barPhase: 1))
    }

    /// No bar length, no bars.
    func testNoBarLengthMeansNoDownbeats() {
        XCTAssertFalse(WaveformRenderer.isGridDownbeat(index: 0, beatsPerBar: 0, barPhase: 0))
        XCTAssertFalse(WaveformRenderer.isGridDownbeat(index: -4, beatsPerBar: 0, barPhase: 0))
    }

    // MARK: - The grid carried on past the music

    /// 19 beats, 1.0 … 10.0 s at 0.5 s (120 BPM), the 1 on index 0.
    private let grid: [Double] = stride(from: 1.0, through: 10.0, by: 0.5).map { $0 }
    private let peakDur = 64.0 / 48_000.0

    private func extended(
        _ beats: [Double], from start: Double, to end: Double, barPhase: Int = 0
    ) -> [(secs: Double, isDownbeat: Bool)] {
        var out: [(Double, Bool)] = []
        WaveformRenderer.forEachExtendedBeat(
            beats: beats, beatsPerBar: 4, barPhase: barPhase, peakDur: peakDur,
            visibleStart: start, visibleEnd: end
        ) { out.append(($0, $1)) }
        return out.map { (secs: $0.0, isDownbeat: $0.1) }
    }

    /// The window over the track's start, into the lead-in: the beats
    /// before the first carry on at the grid's spacing, and the one four
    /// beats back from the first 1 is a 1 again.
    func testTheGridCarriesOnIntoTheLeadIn() {
        let beats = extended(grid, from: -1.0, to: 3.0)
        XCTAssertEqual(beats.map(\.secs), [0.5, 0.0, -0.5, -1.0], accuracy: 1e-9)
        XCTAssertEqual(beats.map(\.isDownbeat), [false, false, false, true])
    }

    /// The window over the track's end: beats after the last carry on, and
    /// the bar phase with them (index 20 is a 1: 20 % 4 == 0).
    func testTheGridCarriesOnPastTheEnd() {
        let beats = extended(grid, from: 9.0, to: 12.0)
        XCTAssertEqual(beats.map(\.secs), [10.5, 11.0, 11.5, 12.0], accuracy: 1e-9)
        XCTAssertEqual(beats.map(\.isDownbeat), [false, true, false, false])
    }

    /// In the middle of the track the grid has its own beats; nothing is
    /// added there.
    func testNothingIsAddedInsideTheTrack() {
        XCTAssertTrue(extended(grid, from: 4.0, to: 6.0).isEmpty)
    }

    /// A window wholly before the music, far into the empty groove, gets
    /// only the beats that land in it — not every beat back from the first.
    func testAWindowFarBeforeTheMusicGetsOnlyItsOwnBeats() {
        let beats = extended(grid, from: -3.0, to: -2.0)
        XCTAssertEqual(beats.map(\.secs), [-2.0, -2.5, -3.0], accuracy: 1e-9)
    }

    /// Fewer than two beats have no spacing to carry; a "grid" spaced
    /// closer than one peak chunk is not one. Neither draws anything.
    func testADegenerateGridIsNotCarriedOn() {
        XCTAssertTrue(extended([], from: -1, to: 20).isEmpty)
        XCTAssertTrue(extended([1.0], from: -1, to: 20).isEmpty)
        XCTAssertTrue(extended([1.0, 1.0 + peakDur / 2], from: -1, to: 20).isEmpty)
    }

    // MARK: - The lead-in groove

    private func grooveTimes(from visibleStart: Double, spacing: Double, max: Int = 128)
        -> [Double]
    {
        var out: [Double] = []
        WaveformRenderer.forEachLeadInGrooveTime(
            visibleStart: visibleStart, spacingSecs: spacing, maxLines: max
        ) { out.append($0) }
        return out
    }

    /// The groove lies only before the track's first frame, anchored to
    /// the start so it scrolls with the record, and reaches as far back as
    /// the strip shows.
    func testTheGrooveFillsOnlyTheLeadIn() {
        let times = grooveTimes(from: -1.0, spacing: 0.25)
        XCTAssertEqual(times, [-0.25, -0.5, -0.75, -1.0], accuracy: 1e-12)
        XCTAssertTrue(times.allSatisfy { $0 < 0 })
    }

    /// With the track's start off the back of the strip there is no lead-in
    /// on screen and no groove.
    func testNoLeadInOnScreenMeansNoGroove() {
        XCTAssertTrue(grooveTimes(from: 0.0, spacing: 0.25).isEmpty)
        XCTAssertTrue(grooveTimes(from: 12.0, spacing: 0.25).isEmpty)
    }

    /// Zoomed far out, the lead-in could ask for hundreds of lines; the
    /// render thread draws a bounded number.
    func testTheGrooveIsBounded() {
        XCTAssertEqual(grooveTimes(from: -1_000.0, spacing: 0.01, max: 128).count, 128)
        XCTAssertTrue(grooveTimes(from: -1.0, spacing: 0).isEmpty)
    }

    // MARK: - Clip space

    /// Vertical strips run time up the Y axis; the horizontal (Prep) strip
    /// mirrors time across X, as the waveform's own vertex shader does —
    /// a line placed any other way would sit on the wrong side of the
    /// playhead.
    func testClipPointFollowsTheOrientation() {
        XCTAssertEqual(
            WaveformRenderer.clipPoint(orientation: .vertical, timeNDC: 0.3, crossNDC: -1),
            SIMD2<Float>(-1, 0.3))
        XCTAssertEqual(
            WaveformRenderer.clipPoint(orientation: .horizontal, timeNDC: 0.3, crossNDC: -1),
            SIMD2<Float>(-0.3, -1))
    }
}

private func XCTAssertEqual(
    _ a: [Double], _ b: [Double], accuracy: Double,
    file: StaticString = #filePath, line: UInt = #line
) {
    XCTAssertEqual(a.count, b.count, "\(a) vs \(b)", file: file, line: line)
    for (x, y) in zip(a, b) {
        XCTAssertEqual(x, y, accuracy: accuracy, "\(a) vs \(b)", file: file, line: line)
    }
}
