//
//  PerformanceView+DeckPane.swift
//  Dub
//
//  One deck's pane: the Metal waveform column, its overview strip, the
//  performance pads, and the idle placeholder that stands in when the
//  deck has no source.
//
//  Split out of `PerformanceView`, which was over a thousand lines and
//  holding both surfaces plus every deck internal — against
//  `.cursor/rules/swift.mdc`'s "views are small, extract subviews when
//  a body exceeds ~30 lines". Mechanical move; no behaviour change.
//  Members the pane needs from the parent lose `private` because Swift
//  scopes that to a single file.
//

import AppKit
import DubCore
import SwiftUI

extension PerformanceView {
    /// **M11d.6 round 13 jitter-isolation toggle.** Set to `false`
    /// to bypass `TrackOverviewView` entirely. Used to confirm
    /// that the round-13 Canvas split (static bars + markers
    /// separated from per-tick playhead overlay) actually
    /// removed the 4 Hz CoreAnimation contention that previously
    /// stole ~12 ms from the Metal render thread every 250 ms.
    /// With the overview off the trace showed σ Δplayhead =
    /// 0.0465 ms (= the noise floor) and zero vsync misses, so
    /// the residual user-visible jitter wasn't in playhead
    /// timing — it was in the beat-tick rasterisation width
    /// (see `beatHalfNDC` in `drawBeatGrid`). Toggle preserved
    /// for future regression isolation.
    static let overviewEnabled: Bool = true

    /// Orientation of the playing waveform for the current engine
    /// mode. Performance (Timecode) mode keeps the canonical PRD
    /// §9.1 vertical scroll; Prep mode rotates 90° to a horizontal
    /// strip so a single-deck workflow can spread the whole audible
    /// window across the screen width.
    var waveformOrientation: WaveformOrientation {
        model.engineMode == .prep ? .horizontal : .vertical
    }


    /// One deck's pane — Metal waveform when the deck has any
    /// source, idle placeholder otherwise. The pane (drop target,
    /// background, error-flash zone) spans the full half-window
    /// width, but the waveform *strip* itself is width-capped and
    /// centred. The remaining horizontal space is reserved for the
    /// M10.5c Track-Overview waveform and per-deck info chips.
    /// PRD §5.5: the pane is the drop target for Finder-drag file
    /// loads; PRD §6.4: the pane surfaces the 200 ms red flash when
    /// a load fails because the target deck is currently playing.
    @ViewBuilder
    func deckPane(
        side: DeckSide, deckIdx: UInt64, enabled: Bool,
        columnWidth: CGFloat? = nil, zoom: Double = 1.0
    ) -> some View {
        let deckState = (side == .a) ? model.deckA : model.deckB
        // R-41: while a rip captures, deck A is a Thru deck with the
        // live peaks stream attached (`start_thru_for_rip`), so the
        // strip draws the record building up instead of the idle
        // placeholder it sat on before.
        let ripCapturing = side == .a && model.ripPhase == .capture
        let hasSource = enabled && (deckState.hasTrack
                                    || (model.engineMode == .timecode && model.isRunning)
                                    || ripCapturing)
        ZStack {
            if deckState.isDubFx, waveformOrientation == .vertical {
                // The deck is the DUB FX rig: its controls are the table
                // beside the surface, and here is only its strip — what the
                // rig itself is sending, echoes on the record's grid.
                // No tempo over it: the grid is the record's, on the other deck.
                playingColumn(side: side, deckIdx: deckIdx, hasSource: hasSource, zoom: zoom)
                    .overlay(alignment: .bottom) { RigStripLabel(rig: model.rig) }
            } else {
                switch waveformOrientation {
                case .vertical:
                    // Per-deck vertical-mode row layout (PRD §9.2 /
                    // §9.6.1):
                    //   Deck A: [overview] [gap] [filler] [playing] [filler]
                    //   Deck B: [filler] [playing] [filler] [gap] [overview]
                    // The overview sits on each deck's **outer** edge —
                    // window-left for deck A, window-right for deck B —
                    // matching Serato Scratch Live, Traktor Scratch, and
                    // rekordbox DVS. Pre-fix, both overviews were pinned
                    // against the centre divider, which crowded the
                    // beatmatch surface and read as "deck B is mirrored
                    // wrong" at glance distance. Filler regions remain
                    // reserved for forthcoming info chips (RPM toggle,
                    // key-lock, beatgrid offset) and the M10.7 centre-
                    // gutter Phase-Drift Trail.
                    // M11d.5: the overview always renders, even with
                    // no track loaded — its empty-state path draws a
                    // faint dashed midline so the strip reads as
                    // chrome the user can drop a track onto rather
                    // than as "where did my overview go?". Pre-fix
                    // the overview was conditional on
                    // `deckState.hasTrack`, which left the strip
                    // invisible at cold launch and made the deck
                    // pane look bare in screenshots.
                    // Redesign: a single outer `Spacer` pulls each deck's
                    // waveform toward the **centre** so the two decks form
                    // one tight cluster with the phase clock between them
                    // (where the eyes converge during a mix), and the
                    // overview sits on the deck's outer edge. Pre-redesign
                    // two Spacers centred each waveform in its own half,
                    // leaving the two strips marooned far apart in dead
                    // space.
                    // Scratch-Live-style deck pane. Inner→outer:
                    //   waveform (hugs the centre phase clock) · deck column
                    //   out to the window edge.
                    //
                    // There is no outer `Spacer` any more, and the column is
                    // no longer a fixed 224. The waveform is capped at
                    // `performanceWaveformWidthCap`, so on any real window
                    // several hundred points were left over — and a Spacer
                    // held them empty at each outer edge. The column takes
                    // that width instead, and the overview has room to be a
                    // map rather than a 26 pt sliver.
                    //
                    // `layoutPriority` on the waveform is still load-bearing
                    // — without it the HStack splits the slack evenly and
                    // the strip never reaches its cap.
                    HStack(spacing: 0) {
                        if side == .a {
                            deckColumn(side: side, deckIdx: deckIdx, width: columnWidth)
                            playingColumn(
                                side: side, deckIdx: deckIdx,
                                hasSource: hasSource, zoom: zoom)
                                .overlay(alignment: .top) { tempoHeader(side: side, deckIdx: deckIdx) }
                                .layoutPriority(1)
                        } else {
                            playingColumn(
                                side: side, deckIdx: deckIdx,
                                hasSource: hasSource, zoom: zoom)
                                .overlay(alignment: .top) { tempoHeader(side: side, deckIdx: deckIdx) }
                                .layoutPriority(1)
                            deckColumn(side: side, deckIdx: deckIdx, width: columnWidth)
                        }
                    }
                case .horizontal:
                    // Prep-mode horizontal strip — playing waveform
                    // fills the full pane width, no side spacers, no
                    // overview (the Track Overview lives on a separate
                    // surface in Prep mode). Stops the SwiftUI
                    // `Spacer(minLength: 0)` siblings from competing
                    // with `playingColumn`'s `maxWidth: .infinity` and
                    // collapsing the strip.
                    if model.isCuttingSample {
                        SampleCutPane(
                            model: model, cutter: model.sampleCutter, deck: deckState)
                    } else {
                        playingColumn(
                            side: side, deckIdx: deckIdx,
                            hasSource: hasSource, zoom: zoom)
                    }
                }
            }
            loadErrorOverlay(side: side, deckState: deckState)
        }
        .frame(
            maxWidth: deckState.isDubFx && waveformOrientation == .vertical
                ? DubLayout.performanceWaveformWidthCap : .infinity,
            maxHeight: .infinity)
        // Timecode signal health, on the deck instead of buried in
        // Preferences: a slim SIGNAL tab on the deck's outer edge slides
        // the per-deck scope over the deck column, and opens by itself
        // while the deck first calibrates. An `.overlay`, not a sibling in
        // the stack: it takes the pane's size and never sets it. As a
        // sibling, an open panel taller than the pane stretched its whole
        // deck row and pushed the other deck down (2026-11-26). Prep mode
        // is file-only — no timecode chrome there, and a controller has no
        // needle to look after.
        .overlay {
            if waveformOrientation == .vertical, !deckState.isDubFx, !model.isOnController {
                DeckSignalSlideOut(
                    engine: model.engine, side: side, deckIdx: deckIdx,
                    drawer: model.signalDrawer(for: side),
                    tabTop: DubLayout.deckSignalTabTop)
            }
        }
        .modifier(DeckDropTarget(model: model, side: side))
    }

    /// One deck's column: the old header band's contents, the whole-
    /// track overview turned flat, and the two things you play.
    ///
    /// `maxWidth: .infinity` with a floor rather than a fixed width —
    /// see the layout note in `deckPane`. The floor is what the cue
    /// rows and the loop need side by side; below it the bank drops to
    /// one column on its own.
    /// The track overview in a deck column — the record so far on a THRU deck.
    @ViewBuilder
    func overviewBand(side: DeckSide, deckIdx: UInt64) -> some View {
        // A THRU deck's map is the record so far, not a file's whole.
        if (side == .a ? model.deckA : model.deckB).quickScratch?.record != nil {
            scratchedTuneMap(side: side)
        } else if (side == .a ? model.deckA : model.deckB).isThru {
            ThruSideOverview(
                engine: model.engine, deckIdx: deckIdx,
                tint: DubColor.deckTint(side),
                height: DubLayout.deckColumnOverviewHeight)
        } else {
            // The button sits beside the overview, not inside it: the
            // overview's click-to-seek maps its own full width, and Prep's
            // rip markers share that geometry.
            HStack(spacing: DubSpacing.xs) {
                OverviewJumpToStart(
                    height: DubLayout.deckColumnOverviewHeight,
                    enabled: (side == .a ? model.deckA : model.deckB).hasTrack,
                    legend: DubKeymap.legend(for: .toStart(side))
                ) {
                    model.perform(.toStart(side))
                }
                .mappable(.toStart(side))
                TrackOverviewView(
                    model: model, side: side, deckIdx: deckIdx,
                    orientation: .horizontal,
                    height: DubLayout.deckColumnOverviewHeight)
            }
        }
    }

    /// The map over a scratch record is the tune's: on the deck it went on
    /// to, or as it lies parked underneath.
    @ViewBuilder
    private func scratchedTuneMap(side: DeckSide) -> some View {
        let height = ScratchDeckLayout.mapHeight(line: model.scratchLineEnabled)
        let state = deckColumnState(side: side)
        if let other = state.header.scratch?.playingOn {
            TrackOverviewView(
                model: model, side: other, deckIdx: other.ffiDeckIdx, orientation: .horizontal,
                height: height)
                .allowsHitTesting(false)
        } else {
            let parked = model.quickScratchParkedDeck(side) ?? DeckState()
            TrackOverviewView(
                model: model, side: side, deckIdx: side.ffiDeckIdx, orientation: .horizontal,
                height: height,
                parked: TrackOverviewView.Parked(
                    deck: parked, map: model.scratchTunes[side]?.map ?? [],
                    fraction: { [engine = model.engine, long = parked.durationSecs] in
                        let at = engine.deckTelemetry(deckIdx: side.ffiDeckIdx).quickScratchParkedSecs
                        return long > 0 ? min(max(at / long, 0), 1) : nil
                    }))
                .allowsHitTesting(false)
        }
    }

    @ViewBuilder
    func deckColumn(side: DeckSide, deckIdx: UInt64, width: CGFloat?) -> some View {
        DeckColumn(
            state: deckColumnState(side: side),
            callbacks: deckColumnCallbacks(side: side),
            liveEngine: model.engine,
            liveDeckIdx: deckIdx,
            scratchParts: ScratchParts(
                engine: model.engine, deckIdx: deckIdx, side: side,
                parked: model.scratchTunes[side]?.grid)
        ) {
            if Self.overviewEnabled {
                overviewBand(side: side, deckIdx: deckIdx)
                    // Browse mode raises the library to just under here.
                    .anchorPreference(key: LibraryPlacementKey.self, value: .bottom) {
                        LibraryPlacement(overviewBottoms: [$0])
                    }
            }
        }
        .equatable()
        // A resolved width, handed down from the one `GeometryReader`
        // over the deck row — see `PerformanceView.perfColumnWidth`.
        // `nil` only in Prep, which does not draw this column.
        .frame(width: width ?? DubLayout.performanceDeckColumnMinWidth, alignment: .leading)
    }

    /// Tempo, key and pitch over the deck's own strip.
    func tempoHeader(side: DeckSide, deckIdx: UInt64) -> some View {
        let deck = side == .a ? model.deckA : model.deckB
        var state = DeckTempoState(headerState(side: side), side: side, hasTrack: deck.hasTrack)
        state.fromFader = model.isOnController
        state.onScratchRecord = deck.quickScratch?.record != nil
        return DeckTempoHeader(
            state: state,
            live: DeckTempoLive(engine: model.engine, deckIdx: deckIdx),
            callbacks: deckColumnCallbacks(side: side),
            tapSession: model.tapSession(for: side))
            .equatable()
    }

    /// The width-capped centre column inside a `deckPane` —
    /// either the playing waveform (Metal `WaveformView`) or the
    /// idle placeholder. Pulled out of `deckPane` so the two
    /// row-layouts (deck A vs deck B mirror) share the same
    /// rendering.
    @ViewBuilder
    func playingColumn(
        side: DeckSide, deckIdx: UInt64, hasSource: Bool, zoom: Double = 1.0
    ) -> some View {
        let deckState = (side == .a) ? model.deckA : model.deckB
        let orientation = waveformOrientation
        // Deck A holds the captured side during review, and the strip
        // shows its splits rather than the spill's (absent) hot cues.
        let ripReviewing = side == .a && model.ripPhase == .review
        let content = Group {
            if hasSource {
                WaveformView(
                    engine: model.engine, deckIdx: deckIdx,
                    palette: model.palette, side: side,
                    orientation: orientation,
                    scrubHandler: scrubHandler(side: side),
                    // A THRU deck never "plays" — there is no file to
                    // advance — but its record arrives every frame; without
                    // it here the strip drew once and froze (rig, 2026-11-14).
                    continuouslyRendering:
                        deckState.isPlaying || deckState.isThru || deckState.isDubFx
                        || model.scratchingDeck == side
                        || (side == .a && model.ripPhase == .capture),
                    seekGeneration: deckState.seekGeneration,
                    peaksGeneration: deckState.peaksGeneration,
                    timeAxisZoom: model.engineMode == .prep
                        ? WaveformRenderer.prepModeTimeAxisZoom
                        : zoom,
                    // Room-time axis, so two beatmatched decks scroll at
                    // one speed whatever their grids and sample rates are.
                    // `nil` = the renderer follows the platter itself,
                    // stretching with the fader — through the model it
                    // would rebuild the window on every frame of a move.
                    // Prep has no platter.
                    platterRate: model.engineMode == .prep ? 1.0 : nil,
                    // Drawn as decoded, not at the deck's auto-gain. The
                    // renderer can fold the load gain into the picture
                    // (`RendererAppearance.displayGain`); it is off at
                    // the DJ's request, so the lane shows the file.
                    // Split markers ride the cue-marker pass during rip
                    // review: they are the same thing to the renderer —
                    // a full-height line at a track position — and the
                    // DJ was placing splits against an overview band
                    // while the strip beside it, the one with the
                    // detail, showed nothing (2026-09-23).
                    hotCues: ripReviewing
                        ? model.ripSplits.map {
                            HotCueMarker(secs: $0.secs, colorToken: "aqua")
                        }
                        : deckState.hotCues.compactMap { cue in
                            cue.map { HotCueMarker(secs: $0.positionSecs, colorToken: $0.color) }
                        },
                    loopActive: deckState.loopActive,
                    loopInSecs: deckState.loopInSecs,
                    loopOutSecs: deckState.loopOutSecs,
                    // Nothing is to come on a side being recorded: what was
                    // heard last lies at the far end, not a quarter in with
                    // the rest of the strip empty, and no line is drawn.
                    playheadFraction: side == .a && model.ripPhase == .capture
                        ? 1 : WaveformRenderer.pastRegionFraction)
                    .background(DubColor.waveformLane)
            } else {
                idlePane(side: side)
            }
        }
        let hoverTracked = content
            .onHover { waveformHovered = $0 }
        switch orientation {
        case .vertical:
            // Fixed, moderate width (Scratch-Live-style): the overview
            // hugs the waveform's outer edge and the remaining outer
            // space holds the performance pads. Full-bleed was wrong —
            // a vertical scratch waveform wants time-history, not a
            // metre of horizontal peak detail.
            hoverTracked
                .frame(
                    minWidth: DubLayout.performanceWaveformMinWidth,
                    idealWidth: DubLayout.performanceWaveformWidth,
                    maxWidth: DubLayout.performanceWaveformWidthCap)
                .frame(maxHeight: .infinity)
        case .horizontal:
            // Horizontal Prep-mode strip: full window width, fixed
            // height. The deckPane's outer `.frame(height:)` already
            // constrains the vertical extent so we just let the
            // strip expand horizontally to fill its parent.
            content
                .frame(maxWidth: .infinity)
                .frame(maxHeight: .infinity)
        }
    }

    /// M10.5s vinyl-style scratch on the zoomed waveform. Returns
    /// a handler in both Prep and Performance modes — the user's
    /// "find the exact start of the kick" workflow needs audio
    /// under the cursor regardless of engine mode (PRD §1 update;
    /// rate-driven mouse scratching for cueing is allowed as a
    /// usability gesture). Returns `nil` only when the deck has no
    /// track loaded (the WaveformView still renders, but the
    /// gesture would have nothing to scratch).
    ///
    /// The handler shape (`onBegan` + `onOffsetChanged` + `onEnded`)
    /// lets the host own the rate-from-velocity polling timer + the
    /// Panic-Play-around-scratch bookkeeping in
    /// `WaveformAppModel.scratch*`. The view only reports raw
    /// pointer offsets in audio seconds; the host does all the
    /// derivative maths.
    func scrubHandler(side: DeckSide) -> WaveformScrubHandler? {
        let deck = (side == .a) ? model.deckA : model.deckB
        guard deck.hasTrack else { return nil }
        return WaveformScrubHandler(
            onBegan: { [weak modelRef = model] in
                modelRef?.scratchBegin(side: side)
            },
            onOffsetChanged: { [weak modelRef = model] offsetSecs in
                modelRef?.scratchPointerOffset(
                    side: side, offsetSecs: offsetSecs)
            },
            onEnded: { [weak modelRef = model] in
                modelRef?.scratchEnd(side: side)
            })
    }

    /// A refused load: a red hit on the strip and the reason, readable
    /// for `WaveformAppModel.loadFlashSecs`. Expiry lives on
    /// `DeckState.errorFlashUntil`; the model's poll clears it.
    @ViewBuilder
    func loadErrorOverlay(side: DeckSide, deckState: DeckState) -> some View {
        if let until = deckState.errorFlashUntil, until > Date() {
            LoadRefusedFlash(
                message: deckState.errorFlashMessage ?? "DECK IS PLAYING — LIFT THE NEEDLE",
                until: until)
                .id(until)
                .allowsHitTesting(false)
                .transition(.opacity.animation(.easeOut(duration: 0.4)))
        }
    }

    /// Is deck A enabled for the current engine mode?
    var deckAEnabled: Bool {
        switch model.engineMode {
        case .timecode: return model.isRunning
        case .prep:     return model.isRunning
        }
    }

    /// Is deck B enabled for the current engine mode? In Prep mode
    /// deck B is intentionally off (PRD §3.1 — Prep is a
    /// single-deck shell).
    var deckBEnabled: Bool {
        switch model.engineMode {
        case .timecode: return model.isRunning && model.twoDeckMode
        case .prep:     return false
        }
    }

    /// Idle pane content — a 1-px deck-tinted playhead hairline at
    /// 25 % from the top (so the canonical orientation reads from
    /// the moment the app launches, even before any audio plays),
    /// plus a context-appropriate hint. Mirrors `WaveformView`'s
    /// `playheadOverlay` orientation logic: vertical mode draws a
    /// horizontal hairline at y = 25 % from the top, horizontal
    /// mode draws a vertical hairline at x = 25 % from the left.
    func idlePane(side: DeckSide) -> some View {
        let orientation = waveformOrientation
        return GeometryReader { geo in
            ZStack(alignment: .topLeading) {
                // The lane's colour, not the app's ground — an empty
                // deck and a loaded one are the same surface.
                DubColor.waveformLane
                PlayheadMarker(
                    orientation: orientation,
                    size: geo.size,
                    subdued: true)
                VStack(spacing: DubSpacing.sm) {
                    // Prep is single-deck, so naming the deck on its own
                    // empty pane says nothing the surface does not.
                    if model.engineMode != .prep {
                        Text(side.label)
                            .font(DubFont.caps)
                            .tracking(1.2)
                            .foregroundStyle(DubColor.deckTint(side).opacity(0.7))
                    }
                    Text(idleCaption(side: side))
                        .font(DubFont.caps)
                        .tracking(0.6)
                        .foregroundStyle(DubColor.textSecondary)
                    let hint = idleHint(side: side)
                    if !hint.isEmpty {
                        Text(hint)
                            .font(DubFont.body)
                            .foregroundStyle(DubColor.textPlaceholder)
                            .multilineTextAlignment(.center)
                            // U-19 — let the cue wrap and scale down on
                            // narrow windows (≲840 px) instead of
                            // truncating mid-word.
                            .lineLimit(nil)
                            .minimumScaleFactor(0.8)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(.horizontal, DubSpacing.lg)
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .center)
            }
        }
    }

    func idleCaption(side: DeckSide) -> String {
        Self.idleCaption(
            side: side, running: model.isRunning, mode: model.engineMode,
            awaitingMicrophone: model.awaitingInputPermission)
    }

    func idleHint(side: DeckSide) -> String {
        Self.idleHint(
            side: side, running: model.isRunning, mode: model.engineMode,
            awaitingMicrophone: model.awaitingInputPermission, lastError: model.lastError)
    }

    /// The idle deck's caption. Static so its wording is tested without
    /// an engine (`MicrophoneWaitTests`).
    static func idleCaption(
        side: DeckSide, running: Bool, mode: EngineMode, awaitingMicrophone: Bool
    ) -> String {
        if !running, awaitingMicrophone { return "WAITING FOR MICROPHONE ACCESS" }
        switch side {
        case .a:
            guard running else { return "ENGINE STOPPED" }
            return mode == .prep ? "NO TRACK LOADED" : "DECK STOPPED"
        case .b:
            if !running { return "ENGINE STOPPED" }
            switch mode {
            case .timecode: return "SINGLE-DECK MODE"
            case .prep:     return "PREP MODE — DECK B OFF"
            }
        }
    }

    static func idleHint(
        side: DeckSide, running: Bool, mode: EngineMode, awaitingMicrophone: Bool,
        lastError: String?
    ) -> String {
        switch side {
        case .a:
            if !running {
                // macOS's prompt first: until it is answered nothing in
                // Preferences can start the engine.
                if awaitingMicrophone {
                    return "macOS is asking whether Dub may use the microphone: that is how "
                        + "your interface's inputs reach it. Click Allow in its window."
                }
                // Surface the real reason the engine is stopped (a
                // start failure / mic denial) so the user sees the
                // actual error instead of a generic "configure" nudge.
                if let err = lastError {
                    return err
                }
                return "Open Preferences (⌘,) to pick an input device and start."
            }
            return "Drag an audio file here, or press Space to load the browser selection."
        case .b:
            if !running {
                // U-20 — deck A already carries the engine-stopped
                // "Open Preferences" nudge (or the real start error).
                // Repeating it on deck B is the one genuinely
                // duplicated cue across the two panes, so deck B stays
                // quiet here; its caption ("ENGINE STOPPED") is enough.
                return ""
            }
            switch mode {
            case .timecode:
                return "Drag a file here, or configure deck B's channels in Preferences (⌘,) for Thru."
            case .prep:
                return "Prep mode shows a single deck. Switch to Performance in Preferences for two decks."
            }
        }
    }
}

/// The red wash hits and clears within half a second — a playing deck's
/// strip is not covered for long — while the reason stays up to be read.
private struct LoadRefusedFlash: View {
    let message: String
    let until: Date
    @State private var washed = true

    var body: some View {
        ZStack {
            DubColor.stateError.opacity(washed ? 0.5 : 0)
            Text(message)
                .font(DubFont.caps)
                .tracking(1.5)
                .multilineTextAlignment(.center)
                .foregroundStyle(.white)
                .padding(DubSpacing.lg)
                .background(DubColor.stateError.opacity(0.95))
                .clipShape(RoundedRectangle(cornerRadius: DubRadius.panel))
                .padding(DubSpacing.md)
        }
        .onAppear {
            withAnimation(.easeOut(duration: 0.5).delay(0.2)) { washed = false }
        }
    }
}
