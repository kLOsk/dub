//
//  PhaseMeterTests.swift
//  DubTests
//
//  The phase meter's maths (round 4): the incoming deck's beat against
//  the master's, wrapped to half a beat either side, in beats and in
//  the room's milliseconds; and the canvas in its states.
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
        let on = PhaseMeter.frame(a: deck(at: 10.0), b: band, masterIsA: true)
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
        let frame = PhaseMeter.frame(a: deck(at: 20.0), b: moved, masterIsA: true)
        XCTAssertEqual(frame.phaseBeats ?? 1, 0, accuracy: 1e-9)

        // And a grid whose anchor the model never took still has a phase.
        var unanchored = PhaseMeterInputs()
        unanchored.hasTrack = true
        unanchored.gridBeats = [0.0, 0.5, 1.0]
        unanchored.playheadSecs = 0.75
        XCTAssertTrue(unanchored.hasGrid)
        XCTAssertEqual(unanchored.beatPhase ?? 0, 0.5, accuracy: 1e-9)
    }

    /// The old tune echoed out under the new one keeps the new one's time.
    func testEchoOutKeepsTheMastersTime() {
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: 92, master: 96, tapped: nil), 96)
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: 92, master: nil, tapped: 100), 92)
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: nil, master: nil, tapped: 100), 100)
        XCTAssertEqual(WaveformAppModel.echoOutTempo(own: nil, master: 0, tapped: nil), 120)
    }

    func testInPhaseReadsZeroAndLocks() {
        let f = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 4.5), masterIsA: true)
        XCTAssertEqual(f.phaseBeats ?? 1, 0, accuracy: 1e-9)
        XCTAssertEqual(f.phaseMs ?? 1, 0, accuracy: 1e-6)
        XCTAssertTrue(f.locked)
        XCTAssertFalse(f.incomingIsA, "A is the master, so the marker is B's")
    }

    /// B a tenth of a beat behind A: late, negative, 50 ms at 120 BPM.
    func testLateIsNegativeInBeatsAndMilliseconds() {
        let f = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.95), masterIsA: true)
        XCTAssertEqual(f.phaseBeats ?? 0, -0.1, accuracy: 1e-9)
        XCTAssertEqual(f.phaseMs ?? 0, -50, accuracy: 1e-6)
        XCTAssertFalse(f.locked)
    }

    /// Past half a beat the nearer beat is the other one: 0.7 ahead reads
    /// as 0.3 behind, and exactly half a beat is +0.5, never −0.5.
    func testWrapsToTheNearerBeat() {
        let ahead = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 10.35), masterIsA: true)
        XCTAssertEqual(ahead.phaseBeats ?? 0, -0.3, accuracy: 1e-9)
        let half = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 10.25), masterIsA: true)
        XCTAssertEqual(half.phaseBeats ?? 0, 0.5, accuracy: 1e-9)
        let behindHalf = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.75), masterIsA: true)
        XCTAssertEqual(behindHalf.phaseBeats ?? 0, 0.5, accuracy: 1e-9)
    }

    /// The beat phase comes from the grid in track time; the platter's
    /// pitch changes only the milliseconds a beat is worth in the room.
    func testPitchScalesMillisecondsNotBeats() {
        let flat = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.9), masterIsA: true)
        let fast = PhaseMeter.frame(a: deck(at: 10.0, pitch: 10), b: deck(at: 9.9), masterIsA: true)
        XCTAssertEqual(flat.phaseBeats ?? 0, fast.phaseBeats ?? 1, accuracy: 1e-9)
        XCTAssertEqual(flat.phaseMs ?? 0, -100, accuracy: 1e-6)
        XCTAssertEqual(fast.phaseMs ?? 0, -100 / 1.1, accuracy: 1e-6)
    }

    /// The master is the reference: swap it and the sign flips, and the
    /// marker changes hands.
    func testMasterIsTheReference() {
        let aMaster = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.95), masterIsA: true)
        let bMaster = PhaseMeter.frame(a: deck(at: 10.0), b: deck(at: 9.95), masterIsA: false)
        XCTAssertEqual(aMaster.phaseBeats ?? 0, -(bMaster.phaseBeats ?? 0), accuracy: 1e-9)
        XCTAssertFalse(aMaster.incomingIsA)
        XCTAssertTrue(bMaster.incomingIsA)
    }

    /// No grid on either side, no phase — and a paused deck cannot lock,
    /// however close it sits.
    func testNoGridNoPhaseAndPausedNeverLocks() {
        var ungridded = deck(at: 3)
        ungridded.gridAnchorSecs = nil
        XCTAssertNil(PhaseMeter.frame(a: ungridded, b: deck(at: 3), masterIsA: true).phaseBeats)
        var empty = PhaseMeterInputs()
        empty.hasTrack = false
        XCTAssertNil(PhaseMeter.frame(a: deck(at: 3), b: empty, masterIsA: true).phaseBeats)
        let paused = PhaseMeter.frame(a: deck(at: 10), b: deck(at: 10, playing: false), masterIsA: true)
        XCTAssertEqual(paused.phaseBeats ?? 1, 0, accuracy: 1e-9)
        XCTAssertFalse(paused.locked)
    }

    /// The live marker is a layer over a canvas drawn once, so the two
    /// must agree on where the track is: in phase sits on the line, half
    /// a beat either way at an end of the track.
    func test_markerGeometry_sitsOnTheDrawnTrack() {
        let g = PhaseMeterCanvas.geometry(CGSize(width: DubLayout.phaseMeterGutterWidth, height: 560))
        XCTAssertEqual(g.markerRect(phi: 0).midY, g.lineY, accuracy: 1e-9)
        XCTAssertEqual(g.markerRect(phi: -0.5).midY, g.track.maxY, accuracy: 1e-9)
        XCTAssertEqual(g.markerRect(phi: 0.5).midY, g.track.minY, accuracy: 1e-9)
        XCTAssertEqual(g.markerRect(phi: 0).midX, g.track.midX, accuracy: 1e-9)
    }

    /// The marker stands where the other deck's beat line does. The strips
    /// scroll up, so a late deck's line is still below the playhead when the
    /// master's is on it (Daniel, 2026-12-23: the meter ran against them).
    func test_theMarkerIsOnTheSideOfTheLateDecksBeatLine() throws {
        let master = deck(at: 10.0)
        let late = deck(at: 9.9)
        let frame = PhaseMeter.frame(a: master, b: late, masterIsA: true)
        let phi = try XCTUnwrap(frame.phaseBeats)
        XCTAssertLessThan(phi, 0)
        let nextLateBeat = 10.0
        XCTAssertGreaterThan(nextLateBeat, late.playheadSecs, "its beat is still to come: below the playhead")
        let g = PhaseMeterCanvas.geometry(CGSize(width: DubLayout.phaseMeterGutterWidth, height: 560))
        XCTAssertGreaterThan(g.markerRect(phi: phi).midY, g.lineY)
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
        assertSnapshot(of: host, as: .image(perceptualPrecision: 0.98), named: name,
                       file: file, testName: testName, line: line)
    }

    /// No grid: the track and the line, nothing on it.
    func test_canvas_empty() {
        snap(PhaseMeterFrame(), named: "empty")
    }

    /// B late by a fifth of a beat: the marker below the line in B's tint.
    func test_canvas_lateB() {
        snap(PhaseMeterFrame(phaseBeats: -0.2, phaseMs: -100, incomingIsA: false), named: "late-b")
    }

    /// Locked: on the line, green.
    func test_canvas_locked() {
        snap(PhaseMeterFrame(phaseBeats: 0.01, phaseMs: 5, incomingIsA: false, locked: true), named: "locked")
    }

    /// A early by nearly half a beat: the marker at the top end of the
    /// track in A's tint, one frame from wrapping to the bottom.
    func test_canvas_nearWrapA() {
        snap(PhaseMeterFrame(phaseBeats: 0.45, phaseMs: 225, incomingIsA: true), named: "near-wrap-a")
    }
}
