//
//  ScratchRecordTests.swift
//  DubTests
//
//  The record a Quick Scratch puts on the deck: where on it the needle is,
//  what gets written down of the hand, and by which beat.
//

import DubCore
import SwiftUI
import XCTest

@testable import Dub

final class ScratchRecordTests: XCTestCase {

    // MARK: - The record

    func test_justBeforeTheStart_isBeforeIt_notLongAfterTheEnd() {
        let word = ScratchPrint.fixture(soundSecs: 0.6)
        XCTAssertEqual(word.place(0.3), 0.3, accuracy: 1e-9)
        XCTAssertEqual(word.place(1.8 + 0.3), 0.3, accuracy: 1e-9)
        XCTAssertEqual(word.place(1.7), -0.1, accuracy: 1e-9)
        XCTAssertEqual(word.place(-0.1), -0.1, accuracy: 1e-9)
        XCTAssertEqual(word.place(-1.8 * 40 + 0.5), 0.5, accuracy: 1e-6)
        XCTAssertEqual(ScratchPrint.fixture(soundSecs: 0.6, everyTurn: false).place(2.1), 2.1)
    }

    func test_theLoudestPlaceFillsTheRing_whateverLevelTheSampleCameAt() {
        let quiet = ScratchPrint.columns([-0.02, 0.01, 0, -0.04, 0.04, 0, -0.04, 0.04, 0, -0.04, 0.04, 0])
        XCTAssertEqual(quiet.map(\.reach).max() ?? 0, 1, accuracy: 1e-6)
        XCTAssertEqual(quiet[0].peak, 0.02)
        XCTAssertEqual(quiet[0].reach, 0.5, accuracy: 1e-6, "joined to its neighbours")
    }

    /// A first launch waited 31 s for macOS to compile the record's shader,
    /// with the window standing still (2026-12-28).
    @MainActor
    func test_theWindowNeverWaitsForARecordToBeMade() throws {
        let asked = expectation(description: "a picture is made")
        var onMain: Bool?
        let pane = ScratchPane(engine: DubEngine(), id: "test") { _ in
            onMain = Thread.isMainThread
            asked.fulfill()
            throw ScratchPaneError.noImage
        }
        let window = NSWindow(
            contentRect: CGRect(x: 0, y: 0, width: 100, height: 100), styleMask: .borderless,
            backing: .buffered, defer: true)
        window.contentView = NSHostingView(rootView: pane)
        window.contentView?.layoutSubtreeIfNeeded()
        wait(for: [asked], timeout: 5)
        XCTAssertEqual(onMain, false)
    }

    func test_levelIsSilentOffTheSound() {
        let word = ScratchPrint.fixture(soundSecs: 0.6)
        XCTAssertEqual(word.level(at: -0.05), 0)
        XCTAssertEqual(word.level(at: 0.61), 0)
        XCTAssertGreaterThan(word.level(at: 0.1), 0.3)
    }

    /// The orange marker is where the sound starts. On a sound of two turns it
    /// passes the needle once where there is none, and is an outline then.
    func test_theMarkerIsSolidOnlyWhereTheSoundStarts() {
        let long = ScratchPrint.fixture(soundSecs: 2.5, turns: 2)
        func solid(_ secs: Double) -> UInt32 {
            ScratchRecordPicture.uniforms(long, secs: secs).markerIsStart
        }
        XCTAssertEqual([solid(0.2), solid(1.8), solid(3.5), solid(3.6 * 900), solid(-1.8)], [1, 0, 1, 1, 0])

        let once = ScratchPrint.fixture(soundSecs: 2.5, everyTurn: false)
        XCTAssertEqual(ScratchRecordPicture.uniforms(once, secs: 0.3).markerIsStart, 1)
        XCTAssertEqual(ScratchRecordPicture.uniforms(once, secs: 1.9).markerIsStart, 0)
        XCTAssertEqual(ScratchRecordPicture.uniforms(once, secs: 3.6).markerIsStart, 0)
    }

    func test_anHourLater_theRecordStillStandsWhereItIs() {
        let word = ScratchPrint.fixture(soundSecs: 0.6)
        let u = ScratchRecordPicture.uniforms(word, secs: 1.8 * 2000 + 0.45)
        XCTAssertEqual(u.turned, 0.25, accuracy: 1e-5)
        XCTAssertEqual(u.playhead, 0.45, accuracy: 1e-5)
    }

    /// The strips draw a record that comes round as often as it fits.
    func test_aRecordThatComesRound_isOnTheStripWhole() {
        XCTAssertEqual(
            WaveformRenderer.ingestWindow(
                playhead: 900_000, behind: 200, ahead: 200, len: 1350, liveEdge: false,
                comesRound: true),
            0..<1350)
    }

    // MARK: - The bar

    func test_theBarIsCountedFromTheOne_andGoesOnPastTheEnds() {
        // 120 BPM, the first beat at 0.1 s, the 1 on the third.
        let grid = ScratchTuneGrid(
            beats: (0..<64).map { 0.1 + Double($0) * 0.5 }, beatsPerBar: 4, barPhase: 2)
        XCTAssertEqual(grid.bars(at: 1.1), 0, accuracy: 1e-9)
        XCTAssertEqual(grid.bars(at: 1.35), 0.125, accuracy: 1e-9)
        XCTAssertEqual(grid.bars(at: 3.1), 1, accuracy: 1e-9)
        XCTAssertEqual(grid.bars(at: 0.1 - 1), -1, accuracy: 1e-9)
        XCTAssertEqual(grid.bars(at: 0.1 + 32 + 1), 16, accuracy: 1e-9)
    }

    // MARK: - The line

    private func now(_ bars: Double, beats: Int = 4) -> ScratchBarClock.Now {
        ScratchBarClock.Now(bars: bars, beats: beats, secs: bars * 2)
    }

    private func strokes(_ pen: ScratchPen) -> [ScratchLinePicture.Stroke] {
        var all: [ScratchLinePicture.Stroke] = []
        pen.forEachStroke(on: ScratchPage(size: SIMD2(300, 80), numbered: true)) { all.append($0) }
        return all
    }

    func test_aPushGoesUp_aPullComesDown() {
        let word = ScratchPrint.fixture(soundSecs: 0.6)
        var pen = ScratchPen()
        for i in 0...10 { pen.move(to: Double(i) * 0.03, at: now(0.1 + Double(i) * 0.01), on: word) }
        XCTAssertTrue(strokes(pen).allSatisfy { $0.b.y < $0.a.y && $0.b.x > $0.a.x })
        var back = ScratchPen()
        for i in 0...10 { back.move(to: 0.5 - Double(i) * 0.03, at: now(0.1 + Double(i) * 0.01), on: word) }
        XCTAssertTrue(strokes(back).allSatisfy { $0.b.y > $0.a.y && $0.b.x > $0.a.x })
    }

    func test_theOldBarIsGone_andTheNewOneDoesNotRunBackAcrossThePage() {
        let word = ScratchPrint.fixture(soundSecs: 0.6)
        var pen = ScratchPen()
        for i in 0...300 { pen.move(to: 0.2, at: now(Double(i) * 0.01), on: word) }
        XCTAssertLessThanOrEqual(pen.bars - (pen.points.first?.bars ?? 0), 1.000001)
        XCTAssertTrue(strokes(pen).allSatisfy { abs($0.b.x - $0.a.x) < 10 })
    }

    func test_aJumpInTheTuneIsANewPage_aHairBackIsNot() {
        let word = ScratchPrint.fixture(soundSecs: 0.6)
        var pen = ScratchPen()
        for i in 0..<20 { pen.move(to: 0.2, at: now(5 + Double(i) * 0.01), on: word) }
        pen.move(to: 0.2, at: now(5.185), on: word)
        XCTAssertEqual(pen.points.count, 21)
        XCTAssertEqual(pen.bars, 5.19, accuracy: 1e-9)
        pen.move(to: 0.2, at: now(9), on: word)
        XCTAssertEqual(pen.points.count, 1)
    }

    /// A phrase of ten seconds would be a flat line at its own scale: a
    /// scratch moves a part of a turn.
    func test_aLongSampleTakesATurnToAHeight() {
        let phrase = ScratchPrint.fixture(soundSecs: 9, everyTurn: false)
        XCTAssertEqual(ScratchPen.height(of: 0.9, on: phrase), 0.5, accuracy: 1e-6)
        XCTAssertEqual(ScratchPen.height(of: 1.8 + 0.9, on: phrase), 0.5, accuracy: 1e-6)
        let word = ScratchPrint.fixture(soundSecs: 0.6)
        XCTAssertEqual(ScratchPen.height(of: 0.6, on: word), 1, accuracy: 1e-6)
        XCTAssertLessThan(ScratchPen.height(of: -0.05, on: word), 0)
    }

    // MARK: - What a pad keeps

    func test_aPadKeepsItsTurnAndItsTone_andOldPadsOpenAsTheyWere() throws {
        var bank = SampleBank(urls: [URL(fileURLWithPath: "/a.wav"), URL(fileURLWithPath: "/b.wav")])
        bank.setQuickScratch(0, for: 0)
        XCTAssertEqual(bank.pressing(0), SampleBank.Pressing(everyTurn: nil, tone: 0))
        XCTAssertNil(bank.pressing(1), "nobody scratches it")
        bank.setEveryTurn(false, for: 0)
        bank.setTone(-40, for: 0)
        XCTAssertEqual(bank.pressing(0), SampleBank.Pressing(everyTurn: false, tone: -12))
        XCTAssertEqual(SampleBank(persisted: bank.persisted).pressing(0), bank.pressing(0))

        let slot = try JSONDecoder().decode(
            SampleSlot.self, from: Data(#"{"url":"file:///a.wav","quickScratch":2}"#.utf8))
        XCTAssertNil(slot.everyTurn)
        XCTAssertNil(slot.tone)
    }

    // MARK: - The deck

    /// The same height as what it stands in for: nothing under it moves, and
    /// both decks end on one line.
    func test_theDeckKeepsItsHeight_withTheRecordOn() {
        let tune = DeckColumnState.loadedFixture(side: .a)
        for width: CGFloat in [DubLayout.performanceDeckColumnMinWidth, 560, 660, 820] {
            let heights = [tune, .scratchFixture(line: true), .scratchFixture(line: false)].map { state in
                let host = NSHostingView(rootView: DeckColumn(state: state) {
                    Color.clear.frame(height: state.record == nil
                        ? DubLayout.deckColumnOverviewHeight
                        : ScratchDeckLayout.mapHeight(line: state.record?.line == true))
                }.frame(width: width))
                host.layoutSubtreeIfNeeded()
                return host.fittingSize.height
            }
            XCTAssertEqual(heights[1], heights[0], accuracy: 0.5, "at \(width)")
            XCTAssertEqual(heights[2], heights[0], accuracy: 0.5, "at \(width)")
        }
    }

    func test_theRecordLeavesTheNamesTheirRoom() {
        XCTAssertEqual(ScratchDeckLayout.disc(columnWidth: 660), ScratchDeckLayout.height)
        XCTAssertGreaterThanOrEqual(
            440 - ScratchDeckLayout.disc(columnWidth: 440) - DubSpacing.lg, 240)
    }
}

extension ScratchPrint {
    /// A made-up word: a hit, a vowel that wavers, and a tail.
    static func fixture(soundSecs: Double, turns: Int = 1, everyTurn: Bool = true) -> ScratchPrint {
        var printed = ScratchPrint()
        printed.chunkSecs = 64.0 / 48_000
        printed.soundSecs = soundSecs
        printed.turns = turns
        printed.everyTurn = everyTurn
        let count = Int((everyTurn ? Double(turns) * printed.turnSecs : soundSecs) / printed.chunkSecs)
        var seed: UInt32 = 1
        var peaks: [Float] = []
        for i in 0..<count {
            seed = seed &* 1_664_525 &+ 1_013_904_223
            let rough = 0.6 + 0.4 * Float(seed >> 8) / Float(1 << 24)
            let at = Double(i) * printed.chunkSecs / soundSecs
            let body = at < 1 ? Float(min(1, at * 14) * pow(1 - at, 0.7) * (0.75 + 0.25 * sin(at * 40))) : 0
            let peak = 0.8 * body * rough
            peaks += [-peak, peak, peak * 0.5]
        }
        printed.columns = columns(peaks)
        for slot in 0..<max(1, count / 8) {
            let at = Double(slot * 8) * printed.chunkSecs / soundSecs
            let loud = at < 1 ? Float(pow(1 - at, 0.7)) : 0
            let high = Float(max(0, 1 - at * 6))
            // As `ln(1 + λ·|X|)`: a chest under it, a vowel in the middle,
            // breath at the front.
            printed.bands += [8, 9, 9.5, 10, 9.6, 8 + 2 * high, 6 + 4 * high, 5 + 5 * high].map { $0 * loud }
        }
        return printed
    }
}

extension DeckColumnState {
    /// A deck scratching a word while its tune goes on on B.
    static func scratchFixture(
        side: DeckSide = .a, line: Bool = true, everyTurn: Bool = true, turns: Int = 1,
        semitones: Int = 0, playingOn: DeckSide? = .b
    ) -> DeckColumnState {
        var state = loadedFixture(side: side)
        var header = DeckHeaderState(
            isLive: true, source: .file, trackTitle: "Ahh", trackArtist: nil,
            bpm: nil, pitchPercent: 0, timecodeLockState: 1, key: nil, formatChip: "SAMPLE",
            timeRow: .remainingOnly, isMaster: false, isPlaying: true, isPanicPlay: false,
            useTimecodeToggle: false, gridLocked: false, gridDriftQuality: nil)
        header.sourceControl = .timecode
        state.header = DeckColumnHeader(
            header,
            scratch: ScratchBadge(
                parkedTitle: "Speaker Box", parkedSecs: 29, playingOn: playingOn, parkedLength: 114))
        state.loopEngaged = false
        state.record = ScratchRecordState(
            name: "Ahh", pad: 0, everyTurn: everyTurn, turns: turns, semitones: semitones,
            soundSecs: 0.95, line: line)
        state.scratch = [("Ahh", 0.95), ("Fresh", 0.7), ("Ah Yeah", 0.9), ("Bass", 0.6)].enumerated().map {
            ScratchPadState(
                pad: $0.offset, name: $0.element.0,
                engaged: $0.offset == 0,
                legend: (side == .a ? ["A", "S", "D", "F"] : ["H", "J", "K", "L"])[$0.offset],
                cover: cover(secs: $0.element.1))
        }
        return state
    }

    static func cover(secs: Double) -> CGImage? {
        ScratchCover.image(.fixture(soundSecs: secs))
    }
}
