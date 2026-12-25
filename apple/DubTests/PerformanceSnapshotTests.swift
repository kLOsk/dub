//
//  PerformanceSnapshotTests.swift
//  DubTests
//
//  C-31 — the first snapshot suite. Renders the app's internal SwiftUI
//  chrome to PNGs (in DubTests/__Snapshots__/) so visual changes are
//  reviewable and regression-checked without running the app. Covers
//  the deck header (states + the non-mirrored two-deck layout) and the
//  performance pads. Metal views (the waveform) can't snapshot and are
//  deliberately out of scope.
//
//  First run records new references and reports them as failures; the
//  committed PNGs make subsequent runs pass. Re-record intentionally
//  with `record: true` on a specific assertion.
//

import SnapshotTesting
import SwiftUI
import XCTest

@testable import Dub

final class PerformanceSnapshotTests: XCTestCase {

    /// Render a SwiftUI view at a fixed size to a deterministic PNG.
    private func snap(
        _ view: some View,
        width: CGFloat,
        height: CGFloat,
        named name: String,
        file: StaticString = #filePath,
        testName: String = #function,
        line: UInt = #line
    ) {
        let sized = view.frame(width: width, height: height)
        let host = NSHostingView(rootView: sized)
        host.frame = CGRect(x: 0, y: 0, width: width, height: height)
        host.layoutSubtreeIfNeeded()
        assertSnapshot(
        // Anti-aliasing is not reproducible across machines or OS
        // versions. Eight baselines here were failing with a *visually
        // identical* render — 310 differing bytes out of 1.25 MB, max
        // delta 16/255 — and were misdiagnosed as views that had moved.
        // `perceptualPrecision` tolerates that per-pixel noise; a real
        // layout change moves far more than this and still fails.
            of: host, as: .image(perceptualPrecision: 0.98), named: name,
            file: file, testName: testName, line: line)
    }

    private func deckBg<V: View>(_ v: V) -> some View {
        v.background(DubColor.surface0)
    }

    // MARK: - Deck header states

    func test_deckHeader_idle() {
        snap(deckBg(DeckHeader(side: .a, state: .idle)),
             width: 720, height: 108, named: "idle")
    }

    func test_deckHeader_fileTimecodePlaying() {
        // A timecode-driven file deck: PITCH shown (live pitch), live
        // BPM, key, green tracking dot (lock state 1).
        let state = DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: "Bow Down", trackArtist: "Westside Connection",
            bpm: 92.9, pitchPercent: -2.3, tempoPitchPercent: -2.3,
            timecodeLockState: 1,
            key: "7A",
            formatChip: "MP3 · 44.1 kHz · stereo",
            timeRow: .remainingOnly,
            isMaster: true, isPlaying: true,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)
        snap(deckBg(DeckHeader(side: .a, state: state)),
             width: 720, height: 108, named: "file-timecode-playing")
    }

    /// Prep while a rip is in review: the side on deck A is one
    /// temporary track, so its BPM and key say nothing a DJ keeps and
    /// the tap would set a grid encode throws away. Both columns are
    /// hidden in place — the header keeps its height, so entering or
    /// leaving a rip does not move anything under it.
    func test_deckHeader_prepWhileRipping() {
        let state = DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: "rip-2026-09-23", trackArtist: nil,
            bpm: 92.9, key: "7A",
            formatChip: "WAV · 48 kHz · stereo",
            timeRow: .elapsedAndRemaining,
            isMaster: true, isPlaying: false,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)
        snap(deckBg(DeckHeader(side: .a, state: state, prepMode: true,
                               hidesTempoAndKey: true)),
             width: 720, height: 108, named: "prep-while-ripping")
    }

    func test_deckHeader_loading() {
        let state = DeckHeaderState(
            isLive: true, source: .loading,
            trackTitle: "Cheddar", trackArtist: nil,
            bpm: nil, key: nil,
            formatChip: nil, timeRow: nil,
            isMaster: false, isPlaying: false,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)
        snap(deckBg(DeckHeader(side: .b, state: state)),
             width: 720, height: 108, named: "loading")
    }

    /// The headline change to verify: deck A and deck B headers are
    /// **identical left-to-right** (not mirrored).
    func test_deckHeaders_twoDeck_notMirrored() {
        func state(_ title: String, _ artist: String, _ bpm: Double, _ key: String, _ pitch: Double) -> DeckHeaderState {
            DeckHeaderState(
                isLive: true, source: .file,
                trackTitle: title, trackArtist: artist,
                bpm: bpm, pitchPercent: pitch, tempoPitchPercent: pitch,
                timecodeLockState: 1,
                key: key,
                formatChip: "MP3 · 44.1 kHz · stereo",
                timeRow: .remainingOnly,
                isMaster: true, isPlaying: true,
                isPanicPlay: false, useTimecodeToggle: false,
                gridLocked: false, gridDriftQuality: nil)
        }
        let row = HStack(spacing: 1) {
            DeckHeader(side: .a, state: state("Bow Down", "Westside Connection", 92.9, "7A", -2.3))
            DeckHeader(side: .b, state: state("Cheddar", "WC feat. Cube", 93.0, "7B", 1.4))
        }
        snap(deckBg(row), width: 1440, height: 108, named: "two-deck-not-mirrored")
    }

    // MARK: - The deck column

    // Sizes come from the layout tokens, never from a hand-picked
    // number. An earlier baseline rendered at 560 × 360 with the
    // struct's *defaults* — where the siren was off — so it was green
    // on a configuration nobody runs, while the real column needed
    // ~478 pt of a ~330 pt pane and spilled behind the FX bar. A
    // snapshot forced to `.frame(width:height:)` cannot catch an
    // overflow anyway; it just renders the smaller thing correctly.
    // `PerformanceLayoutTests` is what actually asserts fit.
    //
    // These now cover `DeckColumn`. The pad column they used to cover
    // is gone: the header band came down into the column and the
    // numbered cue pads became named rows, so a baseline of
    // `PerformancePadsView` would be a picture of something the app no
    // longer draws.

    /// The overview is a Metal view, so the column takes it as a
    /// closure and tests hand it a placeholder of the right height.
    private func columnFixture(
        _ state: DeckColumnState
    ) -> some View {
        // The placeholder is pinned to the height the real overview
        // renders at, and `test_overviewHonoursTheHeightItIsGiven`
        // holds those two together. Before that, the fixture was a bare
        // `Rectangle` — which accepts any frame — while the real view
        // pinned its own height and drew 24 pt outside the slot, over
        // the artist line above and the times below. Every baseline was
        // green on a component that did not behave like the real one.
        DeckColumn(
            state: state,
            callbacks: DeckColumnCallbacks(onToggleKeyLock: {}, onToggleSteady: {})
        ) {
            Rectangle()
                .fill(DubColor.surface0)
                .frame(height: DubLayout.deckColumnOverviewHeight)
        }
    }

    /// The same shape the deck headers use, with the source switch
    /// present — it is the one control the column inherited from the
    /// band, so a baseline without it would miss the thing that moved.
    private static func header(
        _ title: String?, _ artist: String?, _ bpm: Double?, _ key: String?, _ pitch: Double?
    ) -> DeckColumnHeader {
        var state = DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: title, trackArtist: artist,
            bpm: bpm, pitchPercent: pitch, tempoPitchPercent: pitch,
            timecodeLockState: 1,
            key: key,
            formatChip: "MP3 · 44.1 kHz · stereo",
            timeRow: .remainingOnly,
            isMaster: true, isPlaying: title != nil,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)
        state.sourceControl = .timecode
        return DeckColumnHeader(state)
    }

    private static func columnState(
        side: DeckSide = .a,
        cues: [CueSlotState]? = nil,
        loopBeats: Double? = nil,
        echoEngaged: Bool = false,
        echoHeld: Bool = false
    ) -> DeckColumnState {
        DeckColumnState(
            side: side,
            header: header(
                "Armed & Dangerous", "Oppidan, Cutty Ranks", 133.0, "6A", 0.4),
            cues: (cues ?? (0..<8).map { i in
                switch i {
                case 0:
                    return CueSlotState(
                        index: 0,
                        mark: CueMark(positionSecs: 0, name: "INTRO", color: "aqua"))
                case 1:
                    return CueSlotState(
                        index: 1,
                        mark: CueMark(
                            positionSecs: 102.3, name: "FIRST VERSE", color: "orange"))
                case 4:
                    return CueSlotState(
                        index: 4,
                        mark: CueMark(positionSecs: 190, name: "BREAK", color: "green"))
                default:
                    return CueSlotState(index: i)
                }
            }).map { slot in
                var slot = slot
                let keys = side == .a ? ["1", "2", "3", "4", "5"] : ["6", "7", "8", "9", "0"]
                slot.legend = slot.index < keys.count ? keys[slot.index] : nil
                return slot
            },
            activeLoopBeats: loopBeats,
            loopEngaged: loopBeats != nil,
            loopLegends: side == .a
                ? LoopEngine.Legends(toggle: "W", half: "E", double: "R")
                : LoopEngine.Legends(toggle: "O", half: "U", double: "I"),
            echoEnabled: true,
            echoEngaged: echoEngaged,
            echoHeld: echoHeld,
            hasTrack: true,
            isPlaying: true,
            scratch: [
                ScratchPadState(
                    pad: 0, name: "Horn", legend: side == .a ? "A" : "H", fault: .missing("horn.wav")),
                ScratchPadState(
                    pad: 1, name: "Rewind!", wave: DeckColumnState.waveFixture(1),
                    legend: side == .a ? "S" : "J"),
                ScratchPadState(pad: 2, legend: side == .a ? "D" : "K"),
                ScratchPadState(pad: 3),
            ],
            echoLegend: side == .a ? "T" : "Y")
    }

    private static func thruColumnState(
        _ tempo: ThruTempoReadout, hasRecord: Bool = true
    ) -> DeckColumnState {
        var header = DeckHeaderState(
            isLive: true, source: .timecode,
            trackTitle: nil, trackArtist: nil,
            bpm: nil, key: nil, formatChip: nil, timeRow: nil,
            isMaster: true, isPlaying: false,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)
        header.sourceControl = .thru
        header.thruTempo = tempo
        var state = columnState()
        state.header = DeckColumnHeader(header)
        state.hasTrack = false
        state.isThru = true
        state.thruHasRecord = hasRecord
        state.thruInput = "SL 3 · IN 3+4"
        state.isPlaying = false
        return state
    }

    /// A quick scratch in progress: pad 2 lit, the identity block in
    /// the deck tint with SCRATCH beside the sample's name, and the
    /// parked tune — playing on deck B meanwhile — with its position
    /// underneath. This is the latched state a DJ has to be able to see
    /// from across the booth.
    func test_deckColumn_quickScratchEngaged() {
        var state = Self.columnState(loopBeats: nil)
        var header = DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: "Rewind!", trackArtist: nil,
            bpm: nil, pitchPercent: 0.4, timecodeLockState: 1,
            key: nil, formatChip: "SAMPLE",
            timeRow: .remainingOnly,
            isMaster: true, isPlaying: true,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)
        header.sourceControl = .timecode
        state.header = DeckColumnHeader(
            header,
            scratch: ScratchBadge(
                parkedTitle: "Armed & Dangerous", parkedSecs: 102, playingOn: .b))
        state.cues = (0..<8).map { CueSlotState(index: $0, legend: $0 < 5 ? "\($0 + 1)" : nil) }
        state.scratch[1].engaged = true
        snap(deckBg(columnFixture(state)),
             width: 540, height: 436, named: "deck-column-quick-scratch")
    }

    /// The column at the width a 1792 pt window actually gives it —
    /// wide enough for two columns of cue rows.
    /// The echo thrown and HOLD on — the record swap: OUT lit, HOLD lit
    /// in the echo's violet, the heading reading `● HOLD`. HOLD is there
    /// only with DUB FX on; every other column fixture has it off and
    /// keeps the one ECHO OUT.
    func test_deckColumn_echoHeld() {
        var state = Self.columnState(echoEngaged: true, echoHeld: true)
        state.fxAvailable = true
        snap(deckBg(columnFixture(state)),
             width: 540, height: 436, named: "deck-column-echo-held")
    }

    /// A THRU deck: no track, the record's tempo in the BPM slot. Heard
    /// and not yet confirmed, it reads dim.
    func test_deckColumn_thruTentative() {
        snap(deckBg(columnFixture(Self.thruColumnState(ThruTempoReadout(bpm: 133.4)))),
             width: 540, height: 436, named: "deck-column-thru-tentative")
    }

    /// Tapped: solid, and the label says TAP in the deck's colour — the
    /// number is the DJ's until the needle comes up.
    func test_deckColumn_thruTapped() {
        snap(deckBg(columnFixture(Self.thruColumnState(
            ThruTempoReadout(bpm: 66.7, tapped: true, locked: true)))),
             width: 540, height: 436, named: "deck-column-thru-tapped")
    }

    /// Needle up on THRU: waiting for a record, not "No track loaded";
    /// no cues, loop or scratch — the input meters and the tempo instead.
    func test_deckColumn_thruWaiting() {
        snap(deckBg(columnFixture(Self.thruColumnState(
            ThruTempoReadout(bpm: nil), hasRecord: false))),
             width: 540, height: 436, named: "deck-column-thru-waiting")
    }

    /// A drum & bass record read at two-thirds, put right from the BPM's
    /// right-click: the label says ×1.5 in the deck's colour.
    func test_deckColumn_thruScaled() {
        snap(deckBg(columnFixture(Self.thruColumnState(
            ThruTempoReadout(bpm: 174.9, locked: true, scale: 1.5)))),
             width: 540, height: 436, named: "deck-column-thru-scaled")
    }

    func test_deckColumn_wideWindow() {
        snap(deckBg(columnFixture(Self.columnState(loopBeats: 2))),
             width: 540, height: 436, named: "deck-column-wide")
    }

    /// The suggested track shares the artist's line: it is cut short before
    /// it touches anything, and a long artist and a long suggestion each
    /// keep a half.
    func test_deckColumn_suggestion() {
        var state = Self.columnState()
        var header = DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: "Armed & Dangerous", trackArtist: "Oppidan, Cutty Ranks",
            bpm: 133.0, pitchPercent: 0.4, tempoPitchPercent: 0.4,
            timecodeLockState: 1, key: "6A", formatChip: nil,
            timeRow: .remainingOnly, isMaster: true, isPlaying: true,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)
        header.sourceControl = .timecode
        let track = "Baddadan (extended mix) (feat. IRah, Flowdan) · Chase & Status"
        state.header = DeckColumnHeader(header, suggestion: track)
        snap(deckBg(columnFixture(state)), width: 540, height: 436, named: "deck-column-suggestion")
        snap(deckBg(columnFixture(state)),
             width: DubLayout.performanceDeckColumnMinWidth, height: 436,
             named: "deck-column-suggestion-floor")
        state.header.trackArtist = "Oppidan, Cutty Ranks, Chase & Status, Bou, IRah, Flowdan & Trigga"
        snap(deckBg(columnFixture(state)),
             width: DubLayout.performanceDeckColumnMinWidth, height: 436,
             named: "deck-column-suggestion-long-artist")
    }

    /// A grid that follows its band brings STEADY; the tempo's own colour is
    /// over the strip (`test_tempoHeader_states`).
    func test_deckColumn_movingGridAccepted() {
        var header = DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: "Armed & Dangerous", trackArtist: "Oppidan, Cutty Ranks",
            bpm: 92.0, pitchPercent: 0.4, tempoPitchPercent: 0.4,
            timecodeLockState: 1, key: "6A", formatChip: nil,
            timeRow: .remainingOnly, isMaster: true, isPlaying: true,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: true, gridDriftQuality: nil)
        header.sourceControl = .timecode
        header.followingGrid = true
        var state = Self.columnState()
        state.header = DeckColumnHeader(header)
        snap(deckBg(columnFixture(state)),
             width: DubLayout.performanceDeckColumnMinWidth, height: 436,
             named: "deck-column-steady")
    }

    /// A track never touched in Dub shows Traktor's hot cues on the pads
    /// (FFI 88), and the heading says whose they are: "FROM TRAKTOR".
    func test_deckColumn_importedCues() {
        var state = Self.columnState()
        state.cuesFrom = "traktor"
        snap(deckBg(columnFixture(state)),
             width: DubLayout.performanceDeckColumnMinWidth, height: 436,
             named: "deck-column-imported-cues")
    }

    /// At its floor the bank drops to one column on its own. This is
    /// the arrangement a 960 pt window produces.
    func test_deckColumn_atItsFloor() {
        snap(deckBg(columnFixture(Self.columnState())),
             width: DubLayout.performanceDeckColumnMinWidth, height: 436,
             named: "deck-column-floor")
    }

    /// Deck B with a track: the readouts on the left, the title and
    /// artist right-aligned out to the window's edge — the mirror of
    /// deck A, so the numbers sit beside the strip on both.
    func test_deckColumn_deckB_wideWindow() {
        snap(deckBg(columnFixture(Self.columnState(side: .b, loopBeats: 2))),
             width: 540, height: 436, named: "deck-column-b-wide")
    }

    /// Deck B, nothing loaded, echo engaged — the empty state has to
    /// say what each section needs rather than sitting inert.
    func test_deckColumn_deckB_noTrack() {
        var state = Self.columnState(side: .b, echoEngaged: true)
        state.header = Self.header(nil, nil, nil, nil, nil)
        state.cues = (0..<8).map { CueSlotState(index: $0, legend: $0 < 5 ? "\($0 + 1)" : nil) }
        state.hasTrack = false
        state.isPlaying = false
        snap(deckBg(columnFixture(state)),
             width: 540, height: 436, named: "deck-column-b-no-track")
    }

    // MARK: - Global rack bar

    func test_globalRackBar_focusDeckA() {
        snap(deckBg(GlobalRackBar(state: .fixture(focus: .a))),
             width: 1440, height: DubLayout.rackBarHeight,
             named: "rack-bar-focus-deck-a")
    }

    /// Same state, focus moved. Pins that the `→ B` pill and its tint
    /// follow the master deck.
    func test_globalRackBar_focusDeckB() {
        snap(deckBg(GlobalRackBar(state: .fixture(focus: .b))),
             width: 1440, height: DubLayout.rackBarHeight,
             named: "rack-bar-focus-deck-b")
    }

    /// The narrowest window the layout supports.
    func test_globalRackBar_narrow() {
        snap(deckBg(GlobalRackBar(state: .fixture(focus: .a))),
             width: DubLayout.mainWindowMinWidth, height: DubLayout.rackBarHeight,
             named: "rack-bar-narrow")
    }

    /// Both racks pinned: the siren to `A+B`, the sampler to deck B
    /// while the master is A. A pinned pill draws filled so "set" and
    /// "following" read as different states across the booth.
    func test_globalRackBar_pinnedOutputs() {
        var state = GlobalRackBarState.fixture(focus: .a)
        state.siren?.output = RackOutputState(.both, focused: .a)
        state.sampler.output = RackOutputState(.b, focused: .a)
        snap(deckBg(GlobalRackBar(state: state)),
             width: 1440, height: DubLayout.rackBarHeight,
             named: "rack-bar-pinned-outputs")
    }

    /// FALL held: the key lights and the heading names it.
    func test_globalRackBar_sirenSounding() {
        var state = GlobalRackBarState.fixture(focus: .a)
        state.siren?.sounding = true
        snap(deckBg(GlobalRackBar(state: state)),
             width: 1440, height: DubLayout.rackBarHeight,
             named: "rack-bar-siren-sounding")
    }

    /// Fresh launch, knob at DRY: no shot yet, no echo rendered, and the
    /// display says so rather than pretending.
    func test_globalRackBar_sirenDry() {
        var state = GlobalRackBarState.fixture(focus: .a)
        state.siren?.lastShot = nil
        state.siren?.dubMacro = 0
        snap(deckBg(GlobalRackBar(state: state)),
             width: 1440, height: DubLayout.rackBarHeight,
             named: "rack-bar-siren-dry")
    }

    /// Folded: one line, chevron and the blocks' names, the library
    /// has the rest.
    func test_globalRackBar_folded() {
        snap(deckBg(GlobalRackBar(state: .fixture(focus: .a), folded: true)),
             width: 1440, height: DubLayout.rackBarFoldedHeight,
             named: "rack-bar-folded")
    }

    /// The siren gate off: the bar carries the sampler alone.
    func test_globalRackBar_noSiren() {
        var state = GlobalRackBarState.fixture(focus: .a)
        state.siren = nil
        snap(deckBg(GlobalRackBar(state: state)),
             width: 1440, height: DubLayout.rackBarHeight,
             named: "rack-bar-no-siren")
    }

    /// Key lock, three states (2026-09-22): off, on but standing by (unity
    /// pitch — nothing to hold yet) and holding. The words in the deck's top
    /// row since 2026-12-25.
    func test_deckColumn_keyLock() {
        for (name, on, engine) in [("standby", true, UInt8(1)), ("holding", true, 2)] {
            var state = Self.columnState()
            state.header.keyLockOn = on
            state.header.keyLockState = engine
            state.keyLockLegend = "K"
            snap(deckBg(columnFixture(state)), width: 540, height: 436, named: "key-lock-\(name)")
        }
    }

    /// The column as it is most of the night, on the common screen: every
    /// cue named, four scratches, a loop running.
    func test_deckColumn_full() {
        for side in [DeckSide.a, .b] {
            snap(deckBg(columnFixture(.loadedFixture(side: side))),
                 width: 641, height: 436, named: "deck-column-full-\(side == .a ? "a" : "b")")
        }
        snap(deckBg(columnFixture(.loadedFixture(side: .a))),
             width: DubLayout.performanceDeckColumnMinWidth, height: 436,
             named: "deck-column-full-floor")
    }

    /// A cue held down for a preview: the pad is its colour, its key and
    /// name dark on it. A hit looks the same for the moment it lasts.
    func test_deckColumn_cueLit() {
        var state = DeckColumnState.loadedFixture(side: .a)
        state.loopEngaged = false
        state.cueHit = CueHit(index: 1, held: true)
        snap(deckBg(columnFixture(state)), width: 641, height: 436, named: "deck-column-cue-lit")
    }

    /// Over the strip, at its cap and at its floor: a locked grid, a moving
    /// one, a pitch at its widest, two digits and three, no track, and a
    /// THRU record heard, tapped and scaled.
    func test_tempoHeader_states() {
        let states: [DeckTempoState] = [
            .fixture(locked: true),
            .fixture(side: .b, bpm: 70, key: "12B", pitch: -250.7),
            .fixture(bpm: 92, key: "6A", pitch: 0.4, locked: true, moves: true),
            .fixture(bpm: nil, key: nil, pitch: nil),
            .fixture(bpm: nil, thru: ThruTempoReadout(bpm: 133.4)),
            .fixture(side: .b, bpm: nil, thru: ThruTempoReadout(bpm: 66.7, tapped: true, locked: true)),
            .fixture(bpm: nil, thru: ThruTempoReadout(bpm: 174.9, locked: true, scale: 1.5)),
        ]
        let row = VStack(alignment: .leading, spacing: 12) {
            ForEach([DubLayout.performanceWaveformWidthCap, DubLayout.performanceWaveformMinWidth], id: \.self) { width in
                HStack(spacing: 12) {
                    ForEach(states.indices, id: \.self) { i in
                        DeckTempoHeader(state: states[i]).frame(width: width)
                    }
                }
            }
        }
        .padding()
        snap(row.background(DubColor.waveformLane), width: 940, height: 140, named: "tempo-header")
    }

    /// An open tap run counts in the padlock's place, in the deck's colour.
    @MainActor
    func test_tempoHeader_countsTaps() {
        let session = TapSessionViewModel()
        session.tapCount = 3
        snap(DeckTempoHeader(state: .fixture(), tapSession: session)
                .padding().background(DubColor.waveformLane),
             width: 152, height: 80, named: "tempo-header-tapping")
    }

    func test_deckHeader_withSourceControl() {
        // Auto-selected TIMECODE: the row-3 switch carries the source +
        // tracking dot, so the row-1 FILE pill is suppressed (no
        // duplicate source chrome).
        let state = DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: "Bow Down", trackArtist: "Westside Connection",
            bpm: 92.9, pitchPercent: -2.3, tempoPitchPercent: -2.3,
            timecodeLockState: 1,
            sourceControl: .timecode,
            key: "7A",
            formatChip: "MP3 · 44.1 kHz · stereo",
            timeRow: .remainingOnly,
            isMaster: true, isPlaying: true,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)
        snap(deckBg(DeckHeader(side: .a, state: state)),
             width: 720, height: 108, named: "with-source-control-timecode")
    }

    func test_deckHeader_withSourceControl_thru() {
        // THRU: a live record straight through. The third switch
        // position, added when auto-detection was deferred in favour of
        // an explicit INT · TC · THRU choice (PRD §5.1.1). This replaced
        // a "· PINNED" case that no longer renders differently —
        // `SourceControlView.overridden` is documented dead, because
        // with an explicit switch every mode is pinned.
        let state = DeckHeaderState(
            isLive: true, source: .file,
            trackTitle: "Bow Down", trackArtist: "Westside Connection",
            bpm: 92.9, pitchPercent: -2.3, tempoPitchPercent: -2.3,
            timecodeLockState: 1,
            sourceControl: .thru,
            sourceControlOverridden: false,
            key: "7A",
            formatChip: "MP3 · 44.1 kHz · stereo",
            timeRow: .remainingOnly,
            isMaster: true, isPlaying: true,
            isPanicPlay: false, useTimecodeToggle: false,
            gridLocked: false, gridDriftQuality: nil)
        snap(deckBg(DeckHeader(side: .a, state: state)),
             width: 720, height: 108, named: "with-source-control-thru")
    }

    // MARK: - Source control (Internal/Timecode switch + status)

    func test_sourceControl_allStates() {
        // One row per real state. `overridden` used to add a "· PINNED"
        // variant; the explicit switch retired it (every mode is pinned),
        // so a second `.timecode` row would render identically.
        let states: [(SourceControlStatus, Bool)] = [
            (.off, false), (.internalPlay, false), (.calibrating, false),
            (.timecode, false), (.thru, false),
        ]
        let stack = VStack(alignment: .leading, spacing: 12) {
            ForEach(0..<states.count, id: \.self) { i in
                SourceControlView(status: states[i].0, overridden: states[i].1)
            }
            // The stage rescue (P-33): INT playing over a needle being
            // measured, then over a record ready to take the deck back.
            SourceControlView(status: .internalPlay, readiness: .measuring, isPlaying: true)
            SourceControlView(status: .internalPlay, readiness: .ready, isPlaying: true)
        }
        .padding()
        snap(deckBg(stack), width: 440, height: 320, named: "source-control-states")
    }

    // MARK: - Waveform zoom control

    /// Every rung of the ladder, so the labels are checked as a set.
    /// `%.2g` used to format these and rounded to two *significant*
    /// digits — 1.75x came out "1.8x" and 1.25x came out "1.2x" — which
    /// is invisible in a test that only renders the 1x default. The
    /// readout also has a fixed `minWidth`, so a label that outgrows it
    /// widens the column past the gutter; rendering all seven catches
    /// that too. A row of columns: each control is one stacked pill
    /// sized to the 36 pt gutter.
    func test_waveformZoom_everyRung() {
        let row = HStack(alignment: .top, spacing: 10) {
            ForEach(0..<WaveformZoom.steps.count, id: \.self) { i in
                WaveformZoomControl(index: .constant(i), visible: true)
            }
        }
        .padding()
        snap(deckBg(row), width: 340, height: 90, named: "zoom-ladder")
    }

}
