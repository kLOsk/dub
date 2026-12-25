//
//  DeckColumn.swift
//  Dub
//
//  Performance's per-deck column: everything about one deck that is not
//  the playing waveform.
//
//  ## Why the header came down here
//
//  Performance used to spend a full-width 108 pt band on two blocks of
//  text and six numbers, stacked above both decks. That band was the
//  block making the vertical budget impossible — `deckHeaderHeight` 108
//  + `waveformMinHeight` 280 + `rackBarHeight` 92 + `libraryMinHeight`
//  200 is 680 pt of minimums inside a 600 pt minimum window — and it was
//  the only one of the four whose content had somewhere else to go.
//  Turning it ninety degrees is Scratch Live's own answer: deck identity
//  beside the record rather than above it, and the strip gets the height
//  back.
//
//  ## Why the column is not a fixed width
//
//  It used to be `performancePadColumnWidth` exactly, with the slack
//  left over from the capped waveform sitting unclaimed at each outer
//  edge — several hundred points of nothing on a laptop screen. The
//  column now takes that space, and the pads inside it use it.
//
//  ## The order, the same on both decks
//
//  Source and switches, the names, the times over the map, the hot cues,
//  the scratches, the loop. The column was mirrored until 2026-12-25 —
//  deck A's names hung left and its switch right, deck B's the other way —
//  so every row had to be read twice over; on the rig that turned out to be
//  the wrong trade. Only the padding is mirrored now, for the SIGNAL tab on
//  each deck's outer edge.
//
//  ## What it does not own
//
//  The playing waveform, and the tempo, key and pitch that stand over it
//  (`DeckTempoHeader`); the phase meter; the rack, which is shared across
//  decks (`GlobalRackBar`).
//

import DubCore
import SwiftUI

/// The height a deck column's blocks take, padding included — the taller
/// of the two decks. The Performance surface cuts the deck region to it:
/// the waveform strip is no longer than the columns beside it, and what
/// used to be empty space under them is the library's (Daniel,
/// 2026-11-14).
struct DeckColumnHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// Everything the column draws.
struct DeckColumnState: Equatable {
    var side: DeckSide = .a

    /// Only what the column draws — *not* the whole `DeckHeaderState`.
    ///
    /// It used to hold the header wholesale, which meant the column's
    /// equality check saw fields it never renders. `measureProgress` is
    /// a continuous 0…1 bar phase and `pitchPercent` moves with the
    /// platter, so while a deck played the state differed on every
    /// 10 Hz poll and `.equatable()` bought nothing: eight cue rows,
    /// the loop and the readouts were rebuilt ten times a second
    /// through a mix. Narrowing the state to the drawn fields is what
    /// makes the comparison mean something.
    var header: DeckColumnHeader
    var cues: [CueSlotState] = (0..<DeckState.hotCueCount).map { CueSlotState(index: $0) }
    /// `DeckState.hotCuesFrom`: the app the pads' cues came from.
    var cuesFrom: String?
    /// The last cue hit, for its pad to light.
    var cueHit: CueHit?
    /// The running loop's length, and the one LOOP starts when none runs.
    var activeLoopBeats: Double?
    var loopBeats: Double = 4
    var loopEngaged: Bool = false
    var loopLegends = LoopEngine.Legends()
    var echoEnabled: Bool = false
    var echoEngaged: Bool = false
    /// HOLD on the echo: the thrown beat sustains through a record swap.
    var echoHeld: Bool = false
    var hasTrack: Bool = false
    /// THRU: a live record with no track loaded. Echo out is the
    /// one-turntable throw, so it answers here too. The column then draws
    /// the record rather than a track — see `ThruDeck.swift`.
    var isThru: Bool = false
    /// THRU, and sound has come through since the needle last came up.
    var thruHasRecord: Bool = false
    /// Where a THRU deck's record comes in: the interface and its pair.
    var thruInput: String? = nil
    var isPlaying: Bool = false
    /// The four Quick Scratch pads (PRD §7.2), in pad order. An untagged
    /// pad is drawn dark and dead so the hand's positions never move.
    var scratch: [ScratchPadState] = (0..<SampleBank.quickScratchCount).map {
        ScratchPadState(pad: $0)
    }
    /// Whether the source switch grows its `DUB FX` position — the FX
    /// channel is a Preferences opt-in (F-38).
    var fxAvailable: Bool = false
    /// The key on KEY LOCK, from the map; `nil` until bound.
    var keyLockLegend: String?
    /// The key on ECHO OUT, from the map; `nil` until bound.
    var echoLegend: String?
    /// The key on HOLD, from the map; `nil` until bound.
    var echoHoldLegend: String?
}

/// One Quick Scratch pad as the column draws it.
struct ScratchPadState: Equatable, Identifiable {
    var pad: Int
    /// The tagged sample's name; `nil` when no sample answers to the pad.
    var name: String?
    /// The tagged sample's shape, as its SAMPLES pad draws it; empty
    /// until the engine has read it.
    var wave: [Float] = []
    /// `true` while this pad's sample is on the deck.
    var engaged: Bool = false
    /// The key that fires the pad, from the map; `nil` until bound.
    var legend: String?
    /// The tagged sample's file is gone or unreadable: the pad says so
    /// rather than showing a name with no shape that looks ready.
    var fault: SampleFault?

    var id: Int { pad }
}

/// The header's fields that the column actually renders.
struct DeckColumnHeader: Equatable {
    var trackTitle: String?
    var trackArtist: String?
    /// M14 key lock: what the DJ set, and what the engine is doing with
    /// it (0 off · 1 standby · 2 engaged).
    var keyLockOn: Bool = false
    var keyLockState: UInt8 = 0
    /// Steadying, as the engine has it (0 off · 1 on, nothing held for
    /// now · 2 held to its tempo).
    var steadyState: UInt8 = 0
    /// A THRU deck's tempo — the record's, tracked or tapped.
    var thruTempo: ThruTempoReadout?
    /// The grid follows the band: STEADY is offered only then.
    var gridMoves: Bool = false
    /// A track that goes with the one playing (`MatchSuggestion`), on the
    /// playing deck only; `nil` with none or with it off in Preferences.
    var suggestion: String?
    var sourceControl: SourceControlStatus?
    var sourceControlOverridden: Bool
    var timecodeReadiness: TimecodeReadiness
    /// Set while Quick Scratch has a sample on the deck: what is parked
    /// underneath and where it is. The identity block then shouts.
    var scratch: ScratchBadge?
    /// The master deck (PRD §6.4) — the one the crowd is hearing, the
    /// one the siren and sampler land on, the one Space-load avoids.
    var isMaster: Bool

    init(_ state: DeckHeaderState, suggestion: String? = nil, scratch: ScratchBadge? = nil) {
        trackTitle = state.trackTitle
        trackArtist = state.trackArtist
        keyLockOn = state.keyLockOn
        keyLockState = state.keyLockState
        steadyState = state.steadyState
        thruTempo = state.thruTempo
        gridMoves = state.followingGrid
        self.suggestion = suggestion
        sourceControl = state.sourceControl
        sourceControlOverridden = state.sourceControlOverridden
        timecodeReadiness = state.timecodeReadiness
        self.scratch = scratch
        isMaster = state.isMaster
    }
}

/// What the header says about a quick scratch in progress.
struct ScratchBadge: Equatable {
    /// The parked tune's title, or `nil` when the deck was empty.
    var parkedTitle: String?
    /// Where the parked tune is, whole seconds — it moves under slip,
    /// and whole seconds is what the `m:ss` readout can show, so the
    /// column is not rebuilt for a change it cannot draw.
    var parkedSecs: Int
    /// The deck the tune is playing on meanwhile, when it was doubled
    /// across; `nil` when it is parked silently underneath.
    var playingOn: DeckSide? = nil
}

/// Every write the column makes, as closures — the same shape as
/// `PrepRackCallbacks`, so the two surfaces wire up identically.
struct DeckColumnCallbacks {
    var onCue: (_ index: Int, _ clear: Bool) -> Void = { _, _ in }
    var onPreviewDown: (_ index: Int) -> Void = { _ in }
    var onPreviewUp: () -> Void = {}
    var onRenameCue: (_ index: Int) -> Void = { _ in }
    var onColorCue: (_ index: Int, _ token: String?) -> Void = { _, _ in }
    var onLoop: (_ beats: Double) -> Void = { _ in }
    var onScaleLoop: (_ double: Bool) -> Void = { _ in }
    var onExitLoop: () -> Void = {}
    /// LOOP: into the marked length, or out of the running loop.
    var onToggleLoop: () -> Void = {}
    var onEchoToggle: () -> Void = {}
    var onEchoHold: () -> Void = {}
    /// A tap on the BPM — THRU or track, `MainViewModel.tapBpm`.
    var onTapTempo: () -> Void = {}
    /// The track BPM's right-click, as in Prep's header: 2×, ½, back to
    /// the analysed grid, and the grid lock.
    var onDoubleBpm: () -> Void = {}
    var onHalveBpm: () -> Void = {}
    var onResetBpm: () -> Void = {}
    var onToggleGridLocked: () -> Void = {}
    var onSetGridFollow: (Bool?) -> Void = { _ in }
    /// A click on the suggested track: show it in the library, so Space
    /// loads it.
    var onSuggestion: () -> Void = {}
    /// The BPM's right-click on a THRU deck: scale the tempo (×2, ÷2 …).
    var onScaleTempo: (_ factor: Double) -> Void = { _ in }
    /// The BPM's right-click: back to the tempo the tracker hears.
    var onResetTempo: () -> Void = {}
    /// Quick Scratch pad `pad` pressed: engage its sample, swap to it,
    /// or — if it is the one on the deck — release.
    var onScratch: (_ pad: Int) -> Void = { _ in }
    /// Rename… on a Quick Scratch pad: renames the SAMPLES slot behind it.
    var onRenameScratch: (_ pad: Int) -> Void = { _ in }
    var onSetInternal: () -> Void = {}
    var onPause: () -> Void = {}
    var onSetTimecode: () -> Void = {}
    var onSetThru: () -> Void = {}
    var onSetFx: () -> Void = {}
    /// M14 key lock on / off. `nil` hides the button — Prep has no
    /// platter to hold a pitch against.
    var onToggleKeyLock: (() -> Void)? = nil
    /// Steadying on / off, for a deck whose grid follows its band.
    var onToggleSteady: (() -> Void)? = nil
}

/// Skippable: SwiftUI compares `state` and rebuilds only when it moved.
///
/// The model polls the engine ten times a second and republishes when
/// any field of `DeckState` changes — a pitch reading or a lock byte is
/// enough. Without this, each of those rebuilt both columns entire:
/// eight cue rows, the loop, the readouts, the lot. The callbacks and
/// the overview closure are deliberately not compared; they are rebuilt
/// every time by their call site and comparing them is impossible, but
/// they are pure forwarders into the model and carry no state of their
/// own.
extension DeckColumn: Equatable {
    static func == (lhs: DeckColumn, rhs: DeckColumn) -> Bool {
        lhs.state == rhs.state
    }
}

/// One deck's column.
///
/// The overview arrives as a closure rather than as state because it is
/// a Metal view driven by the model, and the rest of this file is
/// values-in / closures-out so it can be snapshot-tested. Tests pass a
/// placeholder of the same height.
struct DeckColumn<Overview: View>: View {
    let state: DeckColumnState
    /// Map mode draws its own cap on every pad; the pads' step aside.
    @Environment(\.dubMapping) private var mapping
    var callbacks = DeckColumnCallbacks()
    /// Elapsed and remaining tick once a second off the engine, so they
    /// come from a `TimelineView` subview rather than through state —
    /// the same `LiveDeckTimeText` the header band used. Previews and
    /// snapshots leave these nil and get a placeholder.
    var liveEngine: DubEngine?
    var liveDeckIdx: UInt64?
    @ViewBuilder var overview: () -> Overview

    var body: some View {
        // **No `ViewThatFits` here.** It was a scroll fallback for short
        // panes, and it cost a core: it builds *every* candidate to
        // measure it, and the cue bank inside had one of its own, so the
        // eight cues were built four times over on every layout pass. A
        // pane too short for the column clips — see
        // `PerformanceLayoutTests`.
        stack
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        // `surface1` — the signal panel's ground, traded with it: the
        // column is the larger, quieter surface of the two and wants
        // the lower step, while the panel slides *over* the column and
        // needs to sit above it. It has to paint something opaque
        // regardless: the deck region paints `DubColor.divider` behind
        // its children so the 1 pt seams between panes show through —
        // a seam colour, not a surface — and a child that paints
        // nothing reads as a grey slab the width of the column.
        .background(DubColor.surface1)
    }

    private var stack: some View {
        VStack(alignment: .leading, spacing: 0) {
            blocks
                // What the column draws, top to bottom: the height the
                // deck region is cut to, so the strip ends where the
                // trigger row does (`DeckColumnHeightKey`).
                .background(GeometryReader { geo in
                    Color.clear.preference(
                        key: DeckColumnHeightKey.self,
                        value: geo.size.height + DubSpacing.md * 2)
                })
            Spacer(minLength: 0)
        }
        // Tight, with the slack at the bottom. Distributing it between
        // the blocks was tried and read as five things drifting apart
        // rather than one instrument: a control surface wants its
        // groups close and the empty space in one place.
        .padding(.leading, state.side == .a ? signalTabInset : DubSpacing.md)
        .padding(.trailing, state.side == .a ? DubSpacing.md : signalTabInset)
        .padding(.vertical, DubSpacing.md)
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }

    private var blocks: some View {
        VStack(alignment: .leading, spacing: DubSpacing.sm) {
            header
            mapAndPads
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var mapAndPads: some View {
        VStack(alignment: .leading, spacing: DubLayout.deckColumnGroupGap) {
            VStack(alignment: .leading, spacing: DubSpacing.xs) {
                times
                // No `.frame(height:)` here. The overview pins its own
                // height and the inner frame wins, so a wrapper only
                // reserves space the view then draws outside of. It takes
                // the height as a parameter instead — see
                // `TrackOverviewView.height`.
                overview()
            }
            if state.isThru {
                // A live record has no cues, loops or quick scratch: its
                // signal and its tempo take their places (2026-11-14), at
                // their heights, so the source switch moves nothing.
                thruInputBlock
                    .frame(height: Self.cueBlockHeight, alignment: .top)
                thruTempoBlock
                    .frame(height: Self.scratchBlockHeight, alignment: .top)
            } else {
                cueBank
                scratchBlock
            }
            triggerRow
        }
    }

    private static var cueBlockHeight: CGFloat {
        labelRow + DubLayout.cueRowHeight * 2 + DubSpacing.xs
    }
    private static var scratchBlockHeight: CGFloat {
        labelRow + DubLayout.deckColumnScratchPadHeight
    }
    private static var labelRow: CGFloat {
        DubLayout.deckColumnLabelHeight + DubLayout.deckColumnLabelGap
    }

    /// The signal slide-out's tab sits on the deck's outer edge, over
    /// the column. Without this it printed straight through the names.
    private var signalTabInset: CGFloat { DubLayout.deckSignalTabWidth + DubSpacing.sm }

    // MARK: - Times

    /// Elapsed over the map's start, remaining over its end — where a DJ
    /// reads them off a Serato overview. Remaining is the "thirty seconds
    /// to mix" cue and the larger of the two.
    @ViewBuilder
    private var times: some View {
        if state.isThru {
            // How long the record has played, not where a file is:
            // there is no end to count down to.
            HStack(alignment: .lastTextBaseline, spacing: DubSpacing.sm) {
                thruClock
                Text(state.thruHasRecord ? "since the needle went down" : "needle up")
                    .font(DubFont.micro)
                    .foregroundStyle(DubColor.textSecondary)
                Spacer(minLength: 0)
            }
            .frame(height: Self.timesHeight, alignment: .bottom)
        } else {
            HStack(alignment: .lastTextBaseline, spacing: DubSpacing.md) {
                time(.elapsed, size: 20, weight: .medium, colour: DubColor.textSecondary)
                Spacer(minLength: 0)
                time(.remaining, size: 24, weight: .semibold, colour: DubColor.textPrimary)
            }
            .frame(height: Self.timesHeight, alignment: .bottom)
        }
    }

    private static var timesHeight: CGFloat { 24 }

    @ViewBuilder
    private func time(
        _ slot: LiveDeckTimeText.Slot, size: CGFloat, weight: NSFont.Weight, colour: Color
    ) -> some View {
        if let liveEngine, let liveDeckIdx, state.hasTrack {
            LiveDeckTimeText(
                engine: liveEngine, deckIdx: liveDeckIdx, slot: slot, size: size,
                weight: weight, color: colour)
        } else {
            clockPlaceholder(slot == .remaining ? "-00:00" : "00:00", size: size)
        }
    }

    private func clockPlaceholder(_ text: String, size: CGFloat) -> some View {
        Text(text)
            .font(.system(size: size, weight: .medium, design: .monospaced))
            .foregroundStyle(DubColor.textPlaceholder)
            .fixedSize()
    }

    @ViewBuilder
    private var thruClock: some View {
        if let liveEngine, let liveDeckIdx {
            ThruRecordClock(
                engine: liveEngine, deckIdx: liveDeckIdx, size: 24, color: DubColor.textPrimary)
                .fixedSize()
        } else {
            clockPlaceholder(state.thruHasRecord ? "00:00" : "--:--", size: 24)
        }
    }

    // MARK: - THRU

    /// The input, left and right, where the hot cues sit on a track: the
    /// one thing on a THRU deck that says a signal is coming in, and the
    /// first place a dead channel shows.
    private var thruInputBlock: some View {
        VStack(alignment: .leading, spacing: DubLayout.deckColumnLabelGap) {
            SectionHeading(
                title: "INPUT", accent: DubColor.deckTint(state.side),
                trailing: state.thruHasRecord ? "● SIGNAL" : "○ NO SIGNAL",
                trailingAccent: state.thruHasRecord
                    ? DubColor.deckTint(state.side) : DubColor.textPlaceholder,
                height: DubLayout.deckColumnLabelHeight)
            ThruMeterPair(
                engine: liveEngine, deckIdx: liveDeckIdx ?? 0,
                tint: DubColor.deckTint(state.side))
                .frame(height: 40)
                .accessibilityLabel("Input level, left and right")
        }
    }

    /// The beat lamp and what the tempo over the strip is based on.
    private var thruTempoBlock: some View {
        VStack(alignment: .leading, spacing: DubLayout.deckColumnLabelGap) {
            SectionHeading(
                title: "TEMPO", accent: DubColor.deckTint(state.side),
                trailing: thruTempoStatus,
                trailingAccent: state.header.thruTempo?.bpm == nil
                    ? DubColor.textPlaceholder : DubColor.deckTint(state.side),
                height: DubLayout.deckColumnLabelHeight)
            HStack(spacing: DubSpacing.sm) {
                ThruBeatLamp(
                    engine: liveEngine, deckIdx: liveDeckIdx ?? 0,
                    bpm: state.header.thruTempo?.tempo,
                    tint: DubColor.deckTint(state.side))
                    .frame(width: 14, height: 14)
                Text(thruTempoLine)
                    .font(.system(size: 13))
                    .foregroundStyle(DubColor.textSecondary)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .frame(height: 40, alignment: .leading)
        }
    }

    private var thruTempoStatus: String {
        guard let t = state.header.thruTempo, t.bpm != nil else { return "○ LISTENING" }
        if t.tapped { return "● YOUR TAP" }
        if let scale = t.scale { return "● HEARD " + ThruTempoReadout.scaleText(scale) }
        return t.locked ? "● LOCKED" : "◐ TENTATIVE"
    }

    private var thruTempoLine: String {
        guard let t = state.header.thruTempo, t.bpm != nil else {
            return state.thruHasRecord
                ? "Listening for the beat. Tap the BPM over the waveform to set it now."
                : "Drop the needle."
        }
        if t.tapped { return "Holds until the needle comes up. Right-click the BPM to go back." }
        if t.scale != nil { return "Follows what is heard. Right-click the BPM to change it." }
        return "Heard from the record. Tap the BPM to set it; right-click it for ×2 · ÷2 · ×1.5."
    }

    // MARK: - Source and names

    /// The switches and the names: the deck's header, and all of it the
    /// handle for an instant double — drag it onto the other deck, the same
    /// thing ⌘⇧← / ⌘⇧→ do (Daniel, 2026-11-26; it was the title and artist
    /// text alone, a small target).
    ///
    /// **Behind the header, not on it.** A drag source on the block takes
    /// the press before any control inside sees it: on the identity block
    /// it left the key lock inert (2026-09-22). Laid underneath, it gets
    /// the presses that land on nothing — gaps and names, which let them
    /// through (`allowsHitTesting(false)`) — while the switches answer
    /// their own.
    private var header: some View {
        VStack(alignment: .leading, spacing: DubSpacing.sm) {
            sourceRow
            names
        }
        .background {
            Color.clear
                .contentShape(Rectangle())
                .onDrag(if: state.hasTrack) {
                    DeckDoubleDrag.provider(for: state.side)
                } preview: { doubleDragChip }
                .help(state.hasTrack ? "Drag onto the other deck for an instant double" : "")
        }
    }

    private var doubleDragChip: some View {
        DeckDoubleDrag.chip(artist: state.header.trackArtist, title: state.header.trackTitle)
    }

    /// Which deck, what drives it, and how: the letter, INT · TC · THRU,
    /// KEY LOCK, STEADY on a grid that moves, MASTER.
    private var sourceRow: some View {
        HStack(spacing: 6) {
            deckTile
            sourceSwitch
            keyLockButton
            steadyButton
            masterChip
        }
        .frame(maxWidth: .infinity, minHeight: 24, maxHeight: 24, alignment: .leading)
    }

    private var deckTile: some View {
        Text(state.side == .a ? "A" : "B")
            .font(.system(size: 15, weight: .heavy))
            .foregroundStyle(DubColor.surface0)
            .frame(width: 24, height: 24)
            .background(DubColor.deckTint(state.side))
            .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
            .allowsHitTesting(false)
            .accessibilityLabel(state.side.label)
    }

    /// Drawn only on the master deck; the other deck keeps the space empty
    /// rather than printing a dimmed "not master".
    @ViewBuilder
    private var masterChip: some View {
        if state.header.isMaster {
            let tint = DubColor.deckTint(state.side)
            Text("MASTER")
                .font(DubFont.caps)
                .tracking(DubFont.capsTracking)
                .foregroundStyle(tint)
                .fixedSize()
                .padding(.horizontal, DubSpacing.sm)
                .frame(height: 20)
                .overlay(Capsule(style: .continuous).stroke(tint, lineWidth: 1))
                // Part of the header's drag handle, and it keeps its own
                // tooltip, so the drag is on it rather than through it.
                .onDrag(if: state.hasTrack) {
                    DeckDoubleDrag.provider(for: state.side)
                } preview: { doubleDragChip }
                .help("The master deck — the one the siren and samples land on, "
                    + "and the one Space-load avoids.")
        }
    }

    /// A track that goes with this one, at the end of the artist's line,
    /// where the two share the width: neither runs over anything. A click
    /// shows it in the Matching crate, where Space loads it. A scratch has
    /// the line for itself, and a live record is not in the library.
    @ViewBuilder
    private var suggestion: some View {
        if let track = state.header.suggestion, state.hasTrack, !state.isThru, state.header.scratch == nil {
            Button(action: callbacks.onSuggestion) {
                (Text("matching: ").foregroundColor(DubColor.textTertiary)
                    + Text(track).foregroundColor(DubColor.textSecondary))
                    .font(.system(size: 12))
                    .lineLimit(1)
                    .truncationMode(.tail)
            }
            .buttonStyle(.plain)
            .help("In key and tempo with this one. Show “\(track)” in the library — Space loads it.")
        }
    }

    private var sourceSwitch: some View {
        // Always drawn, and `.internalPlay` — not `.off` — when the
        // deck has no timecode input. A deck with no input *is* on its
        // internal clock; `.off` left the INT segment unlit, so it
        // called `onInternal` forever and never `onPause`. That is why
        // the play button did nothing and why a deck started by a hot
        // cue could not be stopped: the one control that pauses it was
        // permanently in its "start" state.
        SourceControlView(
            status: state.header.sourceControl ?? .internalPlay,
            readiness: state.header.timecodeReadiness,
            overridden: state.header.sourceControlOverridden,
            isPlaying: state.isPlaying,
            side: state.side,
            onInternal: callbacks.onSetInternal,
            onPause: callbacks.onPause,
            onTimecode: callbacks.onSetTimecode,
            onThru: callbacks.onSetThru,
            showFx: state.fxAvailable,
            onFx: callbacks.onSetFx)
            .fixedSize()
    }

    /// M14 key lock, in words beside the source (Daniel, 2026-12-25): it
    /// was a note symbol squeezed between the key and the pitch, and a
    /// switch does not belong between two numbers.
    ///
    /// **Two states, not one.** It lights from `keyLockOn` (the DJ's
    /// switch, immediate on tap); how strongly reports what the engine is
    /// doing — outlined while the platter sits at unity or a loop has it
    /// bypassed, filled once the stretcher is holding a pitch. A single lit
    /// state would claim work that is not happening at +0.0 %.
    @ViewBuilder
    private var keyLockButton: some View {
        if let toggle = callbacks.onToggleKeyLock, !state.isThru {
            let on = state.header.keyLockOn
            wordSwitch(
                "KEY LOCK", on: on, working: state.header.keyLockState == 2,
                legend: state.keyLockLegend, action: toggle)
                .help(on
                      ? "Key lock on — the pitch holds while the platter moves the tempo"
                      : "Key lock off — pitch rides the platter, like a record")
                .accessibilityLabel("Key lock")
                .accessibilityValue(on ? "on" : "off")
                .mappable(.keyLock(state.side))
        }
    }

    /// Steadying (Alpha): hold a record whose grid follows its band at one
    /// tempo while a second record is brought in, and let the band play as
    /// it played otherwise. Only on such a record — one with an even grid
    /// has one tempo already, and a switch that does nothing is a switch
    /// too many. Lit as the key lock is.
    @ViewBuilder
    private var steadyButton: some View {
        if let toggle = callbacks.onToggleSteady, !state.isThru,
           state.header.gridMoves || state.header.steadyState != 0 {
            let on = state.header.steadyState != 0
            wordSwitch(
                "STEADY", on: on, working: state.header.steadyState == 2, legend: nil,
                action: toggle)
                .help(on
                      ? "Steady on — the record is held to its tempo; turn it off to let the band play as it played"
                      : "Steady off — the band plays as it played. Turn it on to hold one tempo while you mix")
                .accessibilityLabel("Steady")
                .accessibilityValue(on ? "on" : "off")
        }
    }

    /// The control accent, not the deck's tint: a lit control means "on"
    /// on either deck (`DubColor.controlAccent`).
    private func wordSwitch(
        _ title: String, on: Bool, working: Bool, legend: String?, action: @escaping () -> Void
    ) -> some View {
        let tint = DubColor.controlAccent
        let filled = on && working
        return HStack(spacing: DubSpacing.xs) {
            Text(title)
                .font(DubFont.caps)
                .tracking(DubFont.controlTracking)
                .foregroundStyle(filled ? DubColor.surface0 : on ? tint : DubColor.textSecondary)
            if let legend, mapping == nil {
                DubKeycap(key: legend, lit: on)
            }
        }
        .fixedSize()
        // Map mode puts its cap at the leading end: the word moves over.
        .padding(.leading, mapping == nil ? 0 : DubSpacing.lg)
        .padding(.horizontal, 6)
        .frame(height: 22)
        .background(filled ? tint : on ? tint.opacity(0.16) : DubColor.surface2)
        .clipShape(RoundedRectangle(cornerRadius: 5, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: 5, style: .continuous)
                .strokeBorder(on ? tint : DubColor.divider, lineWidth: 1))
        .contentShape(Rectangle())
        .onPressDown(perform: action)
        .accessibilityAddTraits(.isButton)
    }

    /// One line each: the numbers that shared these rows are over the
    /// strip now. The names let presses through to the header's drag; the
    /// suggestion takes its own.
    private var names: some View {
        VStack(alignment: .leading, spacing: 0) {
            titleLine
                .frame(height: 25)
                .allowsHitTesting(false)
            HStack(spacing: 0) {
                Text(subtitle)
                    .font(DubFont.body)
                    .foregroundStyle(DubColor.textSecondary)
                    .lineLimit(1)
                    .allowsHitTesting(false)
                // Last in line for the width, or it takes what a name needs.
                Spacer(minLength: DubSpacing.lg)
                    .layoutPriority(-1)
                suggestion
            }
            .frame(height: 19)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var titleLine: some View {
        HStack(spacing: DubSpacing.sm) {
            // A quick scratch in progress is a latched state on stage, so
            // the title says so in the deck's own colour rather than
            // quietly showing a sample's name.
            if state.header.scratch != nil { scratchBadge }
            Text(state.header.trackTitle ?? emptyTitle)
                .font(.system(size: 20, weight: .semibold))
                .foregroundStyle(
                    state.header.trackTitle != nil || (state.isThru && state.thruHasRecord)
                        ? DubColor.textPrimary : DubColor.textTertiary)
                .lineLimit(1)
        }
    }

    /// What the title line says with no track: a THRU deck is not empty —
    /// the record on the platter is the source, it just has no name (rig,
    /// 2026-11-14).
    private var emptyTitle: String {
        guard state.isThru else { return "Drop a track here" }
        return state.thruHasRecord ? "Live record" : "Waiting for the needle"
    }

    private var scratchBadge: some View {
        Text("SCRATCH")
            .font(DubFont.caps)
            .tracking(DubFont.capsTracking)
            .foregroundStyle(DubColor.surface0)
            .fixedSize()
            .padding(.horizontal, 7)
            .frame(height: 18)
            .background(DubColor.deckTint(state.side))
            .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
    }

    /// Under a scratch this is the parked tune and where it waits, so the
    /// DJ can see it is still there.
    private var subtitle: String {
        guard let scratch = state.header.scratch else {
            if state.isThru, state.header.trackArtist == nil {
                return state.thruInput.map { "THRU · \($0)" } ?? "THRU"
            }
            return state.header.trackArtist ?? ""
        }
        guard let parked = scratch.parkedTitle else { return "The deck was empty" }
        let secs = scratch.parkedSecs
        let time = "\(secs / 60):\(String(format: "%02d", secs % 60))"
        if let on = scratch.playingOn {
            return "\(parked) plays on \(on == .a ? "A" : "B") · \(time)"
        }
        return "\(parked) waits at \(time)"
    }

    // MARK: - Hot cues

    private var cueBank: some View {
        CueRowBank(
            slots: state.cues,
            hasTrack: state.hasTrack,
            isPlaying: state.isPlaying,
            onCue: callbacks.onCue,
            onPreviewDown: callbacks.onPreviewDown,
            onPreviewUp: callbacks.onPreviewUp,
            onRename: callbacks.onRenameCue,
            onColor: callbacks.onColorCue,
            side: state.side,
            columns: 4,
            rowHeight: DubLayout.cueRowHeight,
            cuesFrom: state.cuesFrom,
            hit: state.cueHit,
            headingHeight: DubLayout.deckColumnLabelHeight,
            headingGap: DubLayout.deckColumnLabelGap)
    }

    // MARK: - Quick Scratch

    /// PRD §7.2: four Quick Scratch pads, on the hot cues' own columns.
    /// Press one and its sample is on the deck, under the needle; press it
    /// again and the tune comes back; press another while engaged and the
    /// sample swaps, the park untouched.
    ///
    /// A row of their own since 2026-12-25: they shared one with the loop
    /// and the echo, 42 pt wide with the names at 9 pt.
    private var scratchBlock: some View {
        VStack(alignment: .leading, spacing: DubLayout.deckColumnLabelGap) {
            SectionHeading(
                title: "QUICK SCRATCH", accent: DubColor.deckTint(state.side),
                height: DubLayout.deckColumnLabelHeight)
            HStack(spacing: DubSpacing.sm) {
                ForEach(state.scratch) { pad in
                    scratchPad(pad)
                }
            }
        }
    }

    /// The key and the sample's own shape — the one its SAMPLES pad draws —
    /// over its name. The one on the deck is lit in the deck's tint and
    /// draws the needle across that shape: played in the tint, still to come
    /// in white.
    private func scratchPad(_ pad: ScratchPadState) -> some View {
        let tint = DubColor.deckTint(state.side)
        let bound = pad.name != nil
        return scratchFace(pad, tint: tint)
            .frame(maxWidth: .infinity, alignment: .topLeading)
            .frame(height: DubLayout.deckColumnScratchPadHeight)
            .background(
                pad.engaged ? tint.opacity(0.26) : bound ? DubColor.surface0 : Color.clear)
            .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
            .overlay(
                RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
                    .strokeBorder(
                        pad.engaged ? tint
                            : pad.fault != nil ? DubColor.stateError.opacity(0.6) : DubColor.plateEdge,
                        style: StrokeStyle(lineWidth: pad.engaged ? 2 : 1, dash: bound ? [] : [3, 3])))
            .contentShape(Rectangle())
            .onPressDown(enabled: bound) { callbacks.onScratch(pad.pad) }
            // Only while it is off the deck: a right-click mid-scratch is a
            // hand that slipped, not a request for a dialog.
            .onSecondaryClick {
                guard bound, !pad.engaged else { return .handled }
                return .menu([
                    SecondaryMenuItem("Rename…") { callbacks.onRenameScratch(pad.pad) }
                ])
            }
            .help(scratchHelp(pad))
            .mappable(.quickScratch(state.side, pad.pad))
    }

    private func scratchFace(_ pad: ScratchPadState, tint: Color) -> some View {
        GeometryReader { geo in
            let width = geo.size.width - 14
            let fit = PadNameFit.fit(pad.name ?? "", width: width, oneLine: 13, twoLines: 11)
            let nameHeight: CGFloat = fit.lines == 2 ? 27 : 17
            VStack(alignment: .leading, spacing: 0) {
                HStack(spacing: 7) {
                    scratchCap(pad, tint: tint)
                    if let fault = pad.fault {
                        SampleFaultBadge(fault: fault)
                    } else if !pad.wave.isEmpty {
                        scratchShape(pad, tint: tint)
                    }
                    Spacer(minLength: 0)
                }
                .frame(height: 46 - nameHeight)
                if let name = pad.name {
                    Text(name)
                        .font(.system(size: fit.size, weight: .semibold))
                        .foregroundStyle(
                            pad.fault != nil ? DubColor.textTertiary : DubColor.textPrimary)
                        .lineLimit(fit.lines)
                        // Its own height, or two lines a fraction taller
                        // than their slot come out as one, cut.
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(width: width, height: nameHeight, alignment: .bottomLeading)
                }
            }
            .padding(.horizontal, 7)
            .padding(.vertical, 5)
        }
    }

    @ViewBuilder
    private func scratchCap(_ pad: ScratchPadState, tint: Color) -> some View {
        if let legend = pad.legend {
            DubKeycap(
                key: legend, size: .lead,
                fill: pad.engaged ? tint : pad.name == nil ? .clear : nil,
                ink: pad.engaged ? DubColor.surface0
                    : pad.name == nil ? DubColor.textSecondary : DubColor.textPrimary)
                .opacity(mapping == nil ? 1 : 0)
        } else if pad.name == nil {
            // No key and no sample: the pad's place is all there is to say.
            Text("\(pad.pad + 1)")
                .font(.system(size: 12, weight: .medium, design: .monospaced))
                .foregroundStyle(DubColor.textPlaceholder)
                .frame(width: DubKeycap.leadSide)
        }
    }

    /// The pad's sample shape. On the deck the needle is drawn across it,
    /// read off the engine's lock-free position snapshot every frame — the
    /// source the playhead uses — so it follows a scratch back and forth
    /// and stands still on a paused deck. Without an engine (snapshots,
    /// previews) it stands at the start.
    @ViewBuilder
    private func scratchShape(_ pad: ScratchPadState, tint: Color) -> some View {
        if pad.engaged, let liveEngine, let liveDeckIdx {
            TimelineView(.animation) { _ in
                let p = liveEngine.positionSnapshot(deckIdx: liveDeckIdx)
                ScratchShape(
                    bars: pad.wave, played: p.durationSecs > 0 ? p.elapsedSecs / p.durationSecs : 0,
                    tint: tint, onDeck: true)
            }
        } else {
            ScratchShape(bars: pad.wave, played: 0, tint: tint, onDeck: pad.engaged)
        }
    }

    private func scratchHelp(_ pad: ScratchPadState) -> String {
        guard let name = pad.name else {
            return "Quick Scratch \(pad.pad + 1) — tag a sample with it: right-click a "
                + "SAMPLES tile"
        }
        if let fault = pad.fault {
            return "\(name) — \(fault.sentence)"
        }
        return pad.engaged
            ? "\(name) is on the deck — press to bring the tune back"
            : "Put \(name) on the deck under the needle; the tune parks and comes back "
                + "when you press again"
    }

    // MARK: - Loop and echo

    /// The loop across the first three pads' columns, ECHO OUT in the
    /// fourth. The echo is the one-turntable throw, so a THRU deck has it
    /// in the same place and the loop's stays empty.
    private var triggerRow: some View {
        GeometryReader { geo in
            let pad = (geo.size.width - DubSpacing.sm * 3) / 4
            let echo = state.echoEnabled ? pad : 0
            HStack(spacing: DubSpacing.sm) {
                Group {
                    if state.isThru {
                        Color.clear
                    } else {
                        loop(compact: geo.size.width < 480)
                    }
                }
                .frame(width: geo.size.width - (echo > 0 ? echo + DubSpacing.sm : 0))
                if state.echoEnabled {
                    // HOLD belongs to the one-turntable dub set the DUB FX
                    // channel is for; without that opt-in the echo is the
                    // one ECHO OUT it always was (Daniel, 2026-10-06).
                    HStack(spacing: DubSpacing.xs) {
                        echoButton
                        if state.fxAvailable { holdButton }
                    }
                    .frame(width: echo)
                }
            }
        }
        .frame(height: DubLayout.deckColumnLoopHeight)
    }

    private func loop(compact: Bool) -> some View {
        LoopEngine(
            marked: state.loopEngaged ? state.activeLoopBeats : state.loopBeats,
            engaged: state.loopEngaged,
            hasTrack: state.hasTrack,
            side: state.side,
            legends: state.loopLegends,
            compact: compact,
            onToggle: callbacks.onToggleLoop,
            onLoop: callbacks.onLoop,
            onScale: callbacks.onScaleLoop,
            onExit: callbacks.onExitLoop)
    }

    private var echoButton: some View {
        echoFace(
            state.fxAvailable ? "OUT" : "ECHO OUT", legend: state.echoLegend,
            on: state.echoEngaged, live: state.hasTrack || state.isThru, tint: DubColor.controlAccent)
            .onPressDown(enabled: state.hasTrack || state.isThru) { callbacks.onEchoToggle() }
            .help("Echo out — cut the dry signal and hand the deck to the echo")
            .mappable(.echoOut(state.side))
    }

    /// HOLD — a toggle, live only while the echo is on. The thrown beat
    /// sustains just under endless, so it carries the room while the
    /// needle comes up and the next record goes down; HOLD again lets it
    /// decay, OUT cuts it. Violet, the echo's own colour, not the amber
    /// every "on" on the surface wears: a different state of the same
    /// sound, and the one you must not forget is on.
    private var holdButton: some View {
        echoFace(
            "HOLD", legend: state.echoHoldLegend, on: state.echoHeld, live: state.echoEngaged,
            tint: DubColor.echo)
            .onPressDown(enabled: state.echoEngaged) { callbacks.onEchoHold() }
            .help("Hold the echo through a record swap — tap again to let it go")
            .mappable(.echoHold(state.side))
    }

    /// The key beside the words, or under them when two buttons share the
    /// place — the way ÷2 and ×2 carry theirs.
    private func echoFace(
        _ title: String, legend: String?, on: Bool, live: Bool, tint: Color
    ) -> some View {
        let ink = on ? DubColor.surface0 : live ? DubColor.textPrimary : DubColor.textPlaceholder
        let split = state.fxAvailable
        let word = Text(title)
            .font(.system(size: split ? 12 : 13, weight: .bold))
            .tracking(0.4)
            .foregroundStyle(ink)
            .fixedSize()
        return Group {
            if split {
                VStack(spacing: 0) {
                    word
                    if let legend {
                        Text(legend)
                            .font(.system(size: 11, weight: .semibold, design: .monospaced))
                            .foregroundStyle(on ? DubColor.surface0 : DubColor.textSecondary)
                            .opacity(mapping == nil ? 1 : 0)
                    }
                }
            } else {
                HStack(spacing: DubSpacing.xs) {
                    word
                    if let legend {
                        DubKeycap(
                            key: legend, size: .lead, fill: on ? DubColor.surface0 : nil,
                            ink: on ? tint : live ? DubColor.textPrimary : DubColor.textSecondary)
                            .opacity(mapping == nil ? 1 : 0)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(on ? tint : DubColor.surface2)
        .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous))
        .overlay(
            RoundedRectangle(cornerRadius: DubRadius.panel, style: .continuous)
                .strokeBorder(on ? tint : DubColor.divider, lineWidth: 1))
        .contentShape(Rectangle())
        .accessibilityAddTraits(.isButton)
    }
}

extension View {
    /// `onDrag` that can be switched off: an empty deck has nothing to
    /// double, and a modifier that returns an empty provider still
    /// starts a drag image of the block.
    @ViewBuilder
    func onDrag(if enabled: Bool, _ data: @escaping () -> NSItemProvider) -> some View {
        if enabled {
            onDrag(data)
        } else {
            self
        }
    }

    /// The same, with what the drag shows under the pointer.
    @ViewBuilder
    func onDrag<Preview: View>(
        if enabled: Bool, _ data: @escaping () -> NSItemProvider,
        @ViewBuilder preview: () -> Preview
    ) -> some View {
        if enabled {
            onDrag(data, preview: preview)
        } else {
            self
        }
    }
}

/// A Quick Scratch pad's sample shape: one bar per slice, mirrored about
/// the middle. On the deck the bars the needle has passed take the deck's
/// tint and the rest are white; off it they are grey.
struct ScratchShape: View {
    let bars: [Float]
    /// How far the needle is through the sample, `0...1`.
    var played: Double = 0
    let tint: Color
    var onDeck: Bool = false

    var body: some View {
        Canvas { ctx, size in
            guard !bars.isEmpty else { return }
            let step = size.width / CGFloat(bars.count)
            let needle = min(max(played, 0), 1)
            for (i, a) in bars.enumerated() {
                let h = max(1.5, CGFloat(min(max(a, 0), 1)) * size.height)
                let rect = CGRect(
                    x: CGFloat(i) * step, y: (size.height - h) / 2,
                    width: max(1, step - 0.8), height: h)
                let ink: Color
                if onDeck {
                    ink = Double(i) / Double(bars.count) < needle ? tint : DubColor.textPrimary
                } else {
                    ink = DubColor.textSecondary
                }
                ctx.fill(Path(rect), with: .color(ink))
            }
        }
        .accessibilityHidden(true)
    }
}
