//
//  PhaseMeterTests.swift
//  DubTests
//
//  The phase meter's maths (round 4): deck B's beat against deck A's,
//  wrapped to half a beat either side, in beats and in the room's
//  milliseconds; the mark each deck gets; and the canvas in its states.
//

import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

final class PhaseMeterTests: XCTestCase {

    /// A deck on a 120 BPM grid anchored at 0 — one beat every 500 ms.
    private func deck(at secs: Double, bpm: Double = 120, pitch: Double? = nil, playing: Bool = true) -> PhaseMeterInputs {
        var d = PhaseMeterInputs()
        d.hasTrack = true
        d.isPlaying = playing
        d.bpm = bpm
        d.gridAnchorSecs = 0
        d.pitchPercent = pitch
        d.playheadSecs = secs
        return d
    }

    /// A band that speeds up: beats 0.50 s apart, then 0.48, then 0.46.
    /// The phase is read inside the beat the playhead is in, whatever
    /// its length — an even grid at the band's average tempo would put
    /// the same playhead a tenth of a beat out by the third beat.
    func testAFollowedGridIsReadBeatByBeat() {
        var band = deck(at: 0, bpm: 125)
        band.gridBeats = [1.00, 1.50, 1.98, 2.44, 2.90]
        band.playheadSecs = 1.98
        XCTAssertEqual(band.beatPhase ?? 1, 0, accuracy: 1e-9, "on its third beat")
        band.playheadSecs = 1.98 + 0.23
        XCTAssertEqual(band.beatPhase ?? 0, 0.5, accuracy: 1e-9, "half way through a 0.46 s beat")
        XCTAssertEqual(band.beatMs ?? 0, 460, accuracy: 1e-6)

        // Against a steady master on its beat: in phase on the band's
        // beat, half a beat out between two.
        band.playheadSecs = 2.44
        let on = PhaseMeter.frame(a: deck(at: 10.0), b: band)
        XCTAssertEqual(on.phaseBeats ?? 1, 0, accuracy: 1e-9)
        XCTAssertTrue(on.locked)
    }

    /// Before the first beat and past the last the grid carries on at its
    /// average spacing — the lines the strip draws through the lead-in
    /// and the run-out (`WaveformRenderer.forEachExtendedBeat`), so the
    /// marker and the lines agree there too.
    func testOutsideTheGridTheMarkerReadsTheLinesTheStripCarriesOn() {
        var band = deck(at: 0, bpm: 125)
        band.gridBeats = [1.00, 1.50, 1.98, 2.44, 2.90]
        let spacing = (2.90 - 1.00) / 4
        var drawn: [Double] = []
        WaveformRenderer.forEachExtendedBeat(
            beats: band.gridBeats ?? [], beatsPerBar: 4, barPhase: 0, peakDur: 0.001,
            visibleStart: -2, visibleEnd: 6
        ) { secs, _ in drawn.append(secs) }
        XCTAssertFalse(drawn.isEmpty)
        for line in drawn {
            band.playheadSecs = line
            let phase = band.beatPhase ?? 0.5
            XCTAssertEqual(min(phase, 1 - phase), 0, accuracy: 1e-9, "on the line drawn at \(line)")
        }
        band.playheadSecs = 1.00 - spacing / 2
        XCTAssertEqual(band.beatPhase ?? 0, 0.5, accuracy: 1e-9)
        band.playheadSecs = 2.90 + spacing * 1.25
        XCTAssertEqual(band.beatPhase ?? 0, 0.25, accuracy: 1e-9)
        XCTAssertEqual(band.beatMs ?? 0, spacing * 1_000, accuracy: 1e-6)
    }

    /// The marker reads the lines the strip draws: the grid's own beats.
    /// The model's anchor is taken once at load, and a grid moved since —
    /// the 1 set again, a tempo tapped — left the marker off the playhead
    /// line with the two strips' lines side by side (Daniel, 2026-12-06).
    func testTheGridsOwnBeatsWinOverTheAnchorTakenAtLoad() {
        var moved = deck(at: 10.1)
        XCTAssertEqual(moved.beatPhase ?? 0, 0.2, accuracy: 1e-9, "by the stale anchor")
        moved.gridBeats = (0..<200).map { 0.1 + Double($0) * 0.5 }
        XCTAssertEqual(moved.beatPhase ?? 1, 0, accuracy: 1e-9, "on the grid's own beat")
        let frame = PhaseMeter.frame(a: deck(at: 20.0), b: moved)
        XCTAssertEqual(frame.phaseBeats ?? 1, 0, accuracy: 1e-9)

        // And a grid whose anchor the model never took still has a phase.
        var unanchored = PhaseMeterInputs()
        unanchored.hasTrack = true
        unanchored.gridBeats = [0.0, 0.5, 1.0]
        unanchored.playheadSecs = 0.75
        XCTAssertTrue(unanchored.hasGrid)
        XCTAssertEqual(unanchored.beatPhase ?? 0, 0.5, accuracy: 1e-9)
    }

    func testInPhaseReadsZeroAndLocks() {
        let f = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 4.5))
        XCTAssertEqual(f.phaseBeats ?? 1, 0, accuracy: 1e-9)
        XCTAssertEqual(f.phaseMs ?? 1, 0, accuracy: 1e-6)
        XCTAssertTrue(f.locked)
    }

    /// B a tenth of a beat behind A: late, negative, 50 ms at 120 BPM.
    func testLateIsNegativeInBeatsAndMilliseconds() {
        let f = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.95))
        XCTAssertEqual(f.phaseBeats ?? 0, -0.1, accuracy: 1e-9)
        XCTAssertEqual(f.phaseMs ?? 0, -50, accuracy: 1e-6)
        XCTAssertFalse(f.locked)
    }

    /// Past half a beat the nearer beat is the other one: 0.7 ahead reads
    /// as 0.3 behind, and exactly half a beat is +0.5, never −0.5.
    func testWrapsToTheNearerBeat() {
        let ahead = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 10.35))
        XCTAssertEqual(ahead.phaseBeats ?? 0, -0.3, accuracy: 1e-9)
        let half = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 10.25))
        XCTAssertEqual(half.phaseBeats ?? 0, 0.5, accuracy: 1e-9)
        let behindHalf = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.75))
        XCTAssertEqual(behindHalf.phaseBeats ?? 0, 0.5, accuracy: 1e-9)
    }

    /// The beat phase comes from the grid in track time; the platter's
    /// pitch changes only the milliseconds a beat is worth in the room.
    func testPitchScalesMillisecondsNotBeats() {
        let flat = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.9))
        let fast = PhaseMeter.frame(a: deck(at: 10.0, pitch: 10), b: deck(at: 9.9, pitch: 10))
        XCTAssertEqual(flat.phaseBeats ?? 0, fast.phaseBeats ?? 1, accuracy: 1e-9)
        XCTAssertEqual(flat.phaseMs ?? 0, -100, accuracy: 1e-6)
        XCTAssertEqual(fast.phaseMs ?? 0, -100 / 1.1, accuracy: 1e-6)
    }

    /// Two tempos, two beat lengths: the milliseconds are the longer
    /// beat's, so green never claims more than is there.
    func testUnequalTemposAreReadByTheLongerBeat() {
        let f = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.95, pitch: -10))
        XCTAssertEqual(f.phaseMs ?? 0, -0.1 * 500 / 0.9, accuracy: 1e-6)
    }

    /// Each deck reads its own mark: the late record's is above the line,
    /// the other's as far below it, and swapping the records swaps the
    /// marks. Which deck was started last, the master, changes nothing —
    /// it did, and the mark read the wrong way round for the record just
    /// brought in (Daniel, 2026-12-28).
    func testEachDeckHasItsOwnMarkAndTheyStandLikeASeesaw() throws {
        let g = PhaseMeterCanvas.geometry(CGSize(width: DubLayout.phaseMeterGutterWidth, height: 560))
        for lateSide in [DeckSide.a, .b] {
            let f = lateSide == .a
                ? PhaseMeter.frame(a: deck(at: 9.95), b: deck(at: 10.0))
                : PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.95))
            let earlySide: DeckSide = lateSide == .a ? .b : .a
            XCTAssertEqual(try XCTUnwrap(f.ownPhase(lateSide)), -0.1, accuracy: 1e-9)
            XCTAssertEqual(try XCTUnwrap(f.ownPhase(earlySide)), 0.1, accuracy: 1e-9)
            let phi = try XCTUnwrap(f.phaseBeats)
            let late = g.markRect(lateSide, phi: phi).midY - g.lineY
            XCTAssertLessThan(late, 0, "the late record's mark is above the line")
            XCTAssertEqual(g.markRect(earlySide, phi: phi).midY - g.lineY, -late, accuracy: 1e-9)
        }
    }

    /// Pushing a late record brings its own mark down onto the line, on
    /// whichever deck the hand is.
    func testPushingARecordBringsItsOwnMarkDown() throws {
        let g = PhaseMeterCanvas.geometry(CGSize(width: DubLayout.phaseMeterGutterWidth, height: 560))
        let before = try XCTUnwrap(PhaseMeter.frame(a: deck(at: 9.90), b: deck(at: 10.0)).phaseBeats)
        let after = try XCTUnwrap(PhaseMeter.frame(a: deck(at: 9.95), b: deck(at: 10.0)).phaseBeats)
        XCTAssertGreaterThan(g.markRect(.a, phi: after).midY, g.markRect(.a, phi: before).midY)
        let beforeB = try XCTUnwrap(PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.90)).phaseBeats)
        let afterB = try XCTUnwrap(PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.95)).phaseBeats)
        XCTAssertGreaterThan(g.markRect(.b, phi: afterB).midY, g.markRect(.b, phi: beforeB).midY)
    }

    /// No grid on either side, no phase — and a paused deck cannot lock,
    /// however close it sits.
    func testNoGridNoPhaseAndPausedNeverLocks() {
        var ungridded = deck(at: 3)
        ungridded.gridAnchorSecs = nil
        XCTAssertNil(PhaseMeter.frame(a: ungridded, b: deck(at: 3)).phaseBeats)
        var empty = PhaseMeterInputs()
        empty.hasTrack = false
        XCTAssertNil(PhaseMeter.frame(a: deck(at: 3), b: empty).phaseBeats)
        let paused = PhaseMeter.frame(a: deck(at: 10), b: deck(at: 10, playing: false))
        XCTAssertEqual(paused.phaseBeats ?? 1, 0, accuracy: 1e-9)
        XCTAssertFalse(paused.locked)
        XCTAssertFalse(paused.bothPlaying, "and its marks are faint")
        XCTAssertTrue(PhaseMeter.frame(a: deck(at: 10), b: deck(at: 10)).bothPlaying)
    }

    /// The live marks are layers over a canvas drawn once, so the two
    /// must agree on where the track is: in phase both sit on the line,
    /// half a beat apart they are at its two ends, and each keeps to its
    /// own deck's side of the middle, inside the gutter.
    func test_markGeometry_sitsOnTheDrawnTrack() {
        let width = DubLayout.phaseMeterGutterWidth
        let g = PhaseMeterCanvas.geometry(CGSize(width: width, height: 560))
        for side in [DeckSide.a, .b] {
            XCTAssertEqual(g.markRect(side, phi: 0).midY, g.lineY, accuracy: 1e-9)
        }
        XCTAssertEqual(g.markRect(.b, phi: -0.5).midY, g.track.minY, accuracy: 1e-9)
        XCTAssertEqual(g.markRect(.a, phi: -0.5).midY, g.track.maxY, accuracy: 1e-9)
        XCTAssertLessThan(g.markRect(.a, phi: 0).maxX, g.track.midX)
        XCTAssertGreaterThan(g.markRect(.b, phi: 0).minX, g.track.midX)
        XCTAssertGreaterThanOrEqual(g.markRect(.a, phi: 0).minX, 4)
        XCTAssertLessThanOrEqual(g.markRect(.b, phi: 0).maxX, width - 4)
    }

    /// The layers do what the canvas draws: placed, coloured, faint while
    /// one record stands, gone without a grid.
    @MainActor
    func test_theLiveMarksFollowTheFrame() throws {
        let view = PhaseMeterMarksView(
            frame: NSRect(x: 0, y: 0, width: DubLayout.phaseMeterGutterWidth, height: 560))
        var frame = PhaseMeterFrame()
        view.read = { frame }
        view.refresh()
        let layers = try XCTUnwrap(view.layer?.sublayers)
        XCTAssertEqual(layers.count, 2)
        XCTAssertTrue(layers.allSatisfy { $0.isHidden })

        frame = PhaseMeterFrame(phaseBeats: -0.2, phaseMs: -100, bothPlaying: true)
        view.refresh()
        let g = PhaseMeterCanvas.geometry(view.bounds.size)
        for (layer, side) in zip(layers, [DeckSide.a, .b]) {
            XCTAssertFalse(layer.isHidden)
            XCTAssertEqual(layer.opacity, 1)
            XCTAssertEqual(layer.frame.midY, g.markRect(side, phi: -0.2).midY, accuracy: 1e-6)
        }
        XCTAssertNotEqual(layers[0].backgroundColor, layers[1].backgroundColor)

        frame = PhaseMeterFrame(phaseBeats: 0, phaseMs: 0, bothPlaying: true, locked: true)
        view.refresh()
        XCTAssertEqual(layers[0].backgroundColor, layers[1].backgroundColor, "both green")

        frame = PhaseMeterFrame(phaseBeats: 0.1, phaseMs: 50)
        view.refresh()
        XCTAssertLessThan(layers[0].opacity, 0.5)
    }

    // MARK: - Canvas

    private func snap(_ frame: PhaseMeterFrame, named name: String,
                      file: StaticString = #filePath, testName: String = #function, line: UInt = #line) {
        let view = PhaseMeterCanvas(frame: frame)
            .frame(width: DubLayout.phaseMeterGutterWidth, height: 560)
            .background(DubColor.surface0)
        let host = NSHostingView(rootView: view)
        host.frame = CGRect(x: 0, y: 0, width: DubLayout.phaseMeterGutterWidth, height: 560)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(of: host, as: PixelDiff.view(), named: name,
                       file: file, testName: testName, line: line)
    }

    /// No grid: the track and the line, nothing on it.
    func test_canvas_empty() {
        snap(PhaseMeterFrame(), named: "empty")
    }

    /// B late by a fifth of a beat: its mark above the line on the right,
    /// A's as far below it on the left.
    func test_canvas_lateB() {
        snap(PhaseMeterFrame(phaseBeats: -0.2, phaseMs: -100, bothPlaying: true), named: "late-b")
    }

    /// Locked: both on the line, green, one bar across.
    func test_canvas_locked() {
        snap(PhaseMeterFrame(phaseBeats: 0.01, phaseMs: 5, bothPlaying: true, locked: true), named: "locked")
    }

    /// A late by nearly half a beat: at the top end of the track, one
    /// frame from wrapping to the bottom.
    func test_canvas_nearWrap() {
        snap(PhaseMeterFrame(phaseBeats: 0.45, phaseMs: 225, bothPlaying: true), named: "near-wrap")
    }

    /// One record standing: the marks are there and faint.
    func test_canvas_oneStopped() {
        snap(PhaseMeterFrame(phaseBeats: -0.2, phaseMs: -100), named: "one-stopped")
    }
}
