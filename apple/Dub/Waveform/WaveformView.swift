//
//  WaveformView.swift
//  Dub
//
//  M10-B SwiftUI wrapper around a `CAMetalLayer`-backed
//  `WaveformMetalHostView` driven by a per-deck
//  `WaveformRenderThread`. The view holds a single `DubEngine`
//  reference (passed in by `MainView`) and pushes appearance + a
//  one-shot redraw request whenever SwiftUI re-evaluates the body
//  with a relevant prop change.
//
//  Threading (M11d.6 round 5): the renderer now draws on a
//  dedicated `userInteractive` serial queue driven by a
//  `CVDisplayLink`. SwiftUI's `updateNSView` runs on the main actor
//  and pushes appearance via the renderer's thread-safe setters.
//  No main-thread work can stall the waveform pipeline.
//

import SwiftUI
import MetalKit
import QuartzCore
import DubCore

/// **B-24 beat-grid master switch (SwiftUI Canvas path).**
///
/// `false` — beat grid renders in Metal inside `WaveformRenderer`
/// (production default since M11d.5 round 6). `true` re-enables
/// the legacy SwiftUI `Canvas` overlay for A/B comparison only. It still
/// works out the strip's old two-region geometry; the renderer's is
/// `StripAxis` since 2026-12-27.
private let beatGridOverlayEnabled = false

/// M10.5s vinyl-style scratch callbacks for the zoomed waveform.
/// Replaces the M10.5r seek-and-play loop with a rate-driven
/// scratch: the view reports the cursor's running offset from the
/// drag start (in audio seconds) and the host
/// (`WaveformAppModel.scratch*`) integrates that into a playback
/// rate. Mouse-still ⇒ offset stops changing ⇒ rate falls to 0 ⇒
/// silence, exactly like a stylus on a stationary platter.
///
/// Constructed as a value type so SwiftUI's diffing treats it as
/// stable across renders (the captured closures may differ, but
/// the surrounding `WaveformView` already rebuilds them per render
/// via `scrubHandler`-style factories, which is fine).
struct WaveformScrubHandler {
    /// Called on the first `onChanged` event of a drag, before any
    /// `onOffsetChanged`. Host captures pre-scratch transport,
    /// engages Panic Play in Timecode mode, freezes the playhead.
    let onBegan: () -> Void
    /// Called on every subsequent `onChanged` event with the
    /// cursor's running offset (in audio seconds) from the drag's
    /// start point. Positive = forward; negative = reverse. Host
    /// integrates these via a polling timer into a rate.
    let onOffsetChanged: (TimeInterval) -> Void
    /// Called on `onEnded`. Host stops the polling timer, restores
    /// pre-scratch transport, cancels Panic Play if engaged.
    let onEnded: () -> Void
}

/// SwiftUI host for the broadband waveform. The `engine` parameter is
/// the shared `DubEngine` from `MainView`; this view never starts /
/// stops the engine — that's the picker's job.
///
/// M10.4 — the view is now a *vertical* column (PRD §9.1). The Metal
/// pipeline renders past peaks in the top 25 % of the drawable; this
/// wrapper overlays a deck-tinted playhead hairline at 25 % from the
/// top to mark the "now playing" position.
///
/// M10.5c-b — accepts an `orientation` parameter (defaults to
/// `.vertical` so every existing call site renders unchanged). The
/// `.horizontal` variant lays the same waveform out left → right
/// with the playhead 25 % from the left edge, in preparation for
/// the Prep-mode shell shipping in M10.8.
struct WaveformView: View {

    let engine: DubEngine
    let deckIdx: UInt64
    /// Display scale of the host window's screen. Read from the
    /// SwiftUI environment so the B-24 beat-grid overlay can map
    /// the renderer's drawable-pixel cadence into the logical
    /// pixels SwiftUI's `Canvas` paints with. The Metal renderer
    /// addresses time in drawable pixels (via `drawableSize`); the
    /// overlay paints in logical pixels, so the two have to be
    /// reconciled per-frame to keep the grid locked to the
    /// waveform under it across mixed-DPI displays. Defaults to
    /// the environment value (2.0 on Retina, 1.0 on legacy 1×
    /// displays, fractional on scaled-mode external monitors).
    @Environment(\.displayScale) private var displayScale
    /// Shared snapshot the Metal renderer writes after each draw.
    /// The B-24 beat-grid overlay reads playhead, peak duration,
    /// and the cached beats list out of this snapshot rather than
    /// hitting the engine directly. Two effects: (1) both layers
    /// agree on `chunkF` for every frame (no more wobble from
    /// staggered `engine.position` reads), and (2) the per-frame
    /// engine.beatGrid FFI call — which clones a `Vec<f64>` across
    /// UniFFI — drops to "once per track load". The latter
    /// removes a noticeable contributor to the main-thread load
    /// that competed with Metal's draw callback and showed up as
    /// the waveform "blinking/jittering a bit" in Prep mode.
    /// `@StateObject` keeps the instance alive across SwiftUI body
    /// rebuilds; the snapshot itself has no `@Published` fields so
    /// writes don't bounce out of SwiftUI's diff machinery.
    @StateObject private var renderSnapshot = WaveformRenderSnapshot()
    /// M10.2: current palette. Changes flow into the renderer via
    /// `updateNSView`; the renderer reads it on the next frame.
    let palette: WaveformPalette
    /// M10.4: which deck this view belongs to. Drives playhead tint
    /// + future affordances. Defaults to deck A so the existing
    /// preview & single-deck call sites keep working.
    let side: DeckSide
    /// M10.5c-b: time-axis orientation. Vertical is the Performance-
    /// mode default; horizontal is reserved for Prep mode (M10.8)
    /// and other inspector surfaces.
    let orientation: WaveformOrientation
    /// M10.6a / M10.5r continuous-scrub handler (PRD §6.1).
    ///
    /// When non-nil, the view installs a `DragGesture` on top of the
    /// Metal layer that fires on every `onChanged` event — the
    /// pointer's offset from the playhead is converted to a signed
    /// seconds-offset and forwarded to the host, which feeds the
    /// engine via `WaveformAppModel.scrubAudioSeek`. The host owns
    /// the play/pause-around-scrub bookkeeping so audio plays under
    /// the cursor.
    ///
    /// The pre-M10.5r single-tap-only behaviour (fire on `onEnded`)
    /// felt unresponsive because the waveform didn't move with the
    /// mouse. Continuous drag fixes that and is the user-asked-for
    /// "find the exact position of a kick" workflow. Set to `nil`
    /// when the host doesn't want a scrub gesture (e.g. Thru-mode
    /// panes where there's no track to scrub).
    let scrubHandler: WaveformScrubHandler?

    /// Whether the Metal view should run a continuous 60 Hz draw
    /// loop. `false` when the deck is paused and not being
    /// scratched — the MTKView switches to on-demand redraw so
    /// the main thread is free for instant click / transport
    /// response instead of spending every vsync inside
    /// `WaveformRenderer.draw`.
    let continuouslyRendering: Bool

    /// Mirrors `DeckState.seekGeneration`. Any successful seek
    /// bumps this so `updateNSView` runs while paused and can
    /// issue a one-shot `setNeedsDisplay`.
    let seekGeneration: UInt64

    /// Mirrors `DeckState.peaksGeneration`. Bumps when offline
    /// peaks land after load so a paused deck redraws its zoomed
    /// waveform without waiting for Play.
    let peaksGeneration: UInt64

    /// Time-axis zoom. Prep mode passes `prepModeTimeAxisZoom` (1.2)
    /// so the horizontal strip shows 20 % more audio.
    let timeAxisZoom: Double
    /// The rate the time axis is scaled by (1.0 = unity), putting it in
    /// room-seconds so two beatmatched decks scroll at one speed and
    /// draw their beats at one spacing; see
    /// `WaveformRenderer.effectiveTimeAxisZoom`. `nil` follows the
    /// fader and holds through a hand's nudge (`PlatterAxisFollower`).
    let platterRate: Double?
    let displayGain: Float

    /// Hot cue positions (track-seconds) for this deck's set CUE
    /// pads, in any order. Pushed into the renderer each
    /// `updateNSView` so the waveform draws a marker per cue. `nil`
    /// slots in `DeckState.hotCues` are filtered out before they
    /// reach here.
    let hotCues: [HotCueMarker]

    /// Active reverse loop, mirrored from `DeckState`. `loopActive`
    /// gates the band; `loopInSecs` / `loopOutSecs` are track seconds.
    /// Pushed into the renderer each `updateNSView`.
    let loopActive: Bool
    let loopInSecs: Double
    let loopOutSecs: Double

    /// Stand at this moment of the track instead of following the deck, and
    /// draw no playhead: the still strip a sample is cut on.
    let heldSecs: Double?

    /// How far in the play line lies; see
    /// `RendererAppearance.playheadFraction`.
    let playheadFraction: Double

    /// Not on a side being recorded (Daniel, 2026-12-31): what is heard now
    /// is the end of the strip itself, and a line on it says nothing.
    var showsPlayhead: Bool { heldSecs == nil && playheadFraction < 1 }

    init(engine: DubEngine, deckIdx: UInt64 = 0,
         palette: WaveformPalette = .serato,
         side: DeckSide = .a,
         orientation: WaveformOrientation = .vertical,
         scrubHandler: WaveformScrubHandler? = nil,
         continuouslyRendering: Bool = true,
         seekGeneration: UInt64 = 0,
         peaksGeneration: UInt64 = 0,
         timeAxisZoom: Double = 1.0,
         platterRate: Double? = 1.0,
         displayGain: Float = 1.0,
         hotCues: [HotCueMarker] = [],
         loopActive: Bool = false,
         loopInSecs: Double = 0,
         loopOutSecs: Double = 0,
         heldSecs: Double? = nil,
         playheadFraction: Double = WaveformRenderer.pastRegionFraction) {
        self.engine = engine
        self.deckIdx = deckIdx
        self.palette = palette
        self.side = side
        self.orientation = orientation
        self.scrubHandler = scrubHandler
        self.continuouslyRendering = continuouslyRendering
        self.seekGeneration = seekGeneration
        self.peaksGeneration = peaksGeneration
        self.timeAxisZoom = timeAxisZoom
        self.platterRate = platterRate
        self.displayGain = displayGain
        self.hotCues = hotCues
        self.loopActive = loopActive
        self.loopInSecs = loopInSecs
        self.loopOutSecs = loopOutSecs
        self.heldSecs = heldSecs
        self.playheadFraction = playheadFraction
    }

    var body: some View {
        GeometryReader { geo in
            ZStack(alignment: .topLeading) {
                WaveformMetalView(
                    engine: engine, deckIdx: deckIdx,
                    palette: palette, orientation: orientation,
                    side: side,
                    continuouslyRendering: continuouslyRendering,
                    seekGeneration: seekGeneration,
                    peaksGeneration: peaksGeneration,
                    timeAxisZoom: timeAxisZoom,
                    platterRate: platterRate,
                    displayGain: displayGain,
                    hotCues: hotCues,
                    loopActive: loopActive,
                    loopInSecs: loopInSecs,
                    loopOutSecs: loopOutSecs,
                    heldSecs: heldSecs,
                    playheadFraction: playheadFraction)
                if let handler = scrubHandler {
                    scrubGestureOverlay(in: geo.size, handler: handler)
                }
                if beatGridOverlayEnabled {
                    beatGridOverlay(in: geo.size)
                }
                if showsPlayhead { playheadOverlay(in: geo.size) }
            }
        }
    }
    /// Transparent hit-test layer that drives the M10.5s vinyl-
    /// style scratch. We report the cursor's running offset (in
    /// audio seconds) from the drag's start position; the host
    /// (`WaveformAppModel.scratch*`) derives a smoothed playback
    /// rate from the per-event Δoffset / Δt (M10.5t rework — the
    /// earlier 60 Hz timer polled snapshots of the offset, which
    /// aliased against the typical 60–120 Hz cursor-event rate
    /// and produced audible "jumping" on a steady drag). When the
    /// mouse is held still the cursor stops emitting events; the
    /// host's stall watchdog ramps the deck rate toward zero
    /// within ~25 ms, so a stationary mouse plays silence just
    /// like a record under a stationary stylus.
    ///
    /// Sits *under* the playhead overlay in the ZStack so the 1-px
    /// hairline doesn't eat gesture pixels (it has
    /// `allowsHitTesting(false)` anyway, but the order keeps the
    /// rendering intuition clean: gesture surface below, chrome on
    /// top).
    @ViewBuilder
    private func scrubGestureOverlay(
        in size: CGSize,
        handler: WaveformScrubHandler
    ) -> some View {
        // The same axis the renderer draws: a point is a slice of the
        // room's time, so at +5 % it is a little more of the track.
        // Without the rate here a mouse scratch would move the stylus
        // a different distance than the waveform under it. It came from
        // the interface's sample rate once and fell 8 % short of the
        // picture at 48 kHz (2026-12-27).
        let secsPerPoint = WaveformRenderer.secsPerPoint(
            timeAxisZoom: timeAxisZoom, displayScale: Double(displayScale))
        Color.clear
            .contentShape(Rectangle())
            .gesture(
                DragGesture(minimumDistance: 0)
                    .onChanged { value in
                        let deltaPx: CGFloat
                        switch orientation {
                        case .vertical:
                            // Forward play scrolls the strip upward —
                            // the future rises from below through the
                            // playhead — so pushing the waveform *up*
                            // moves the music the way it already moves:
                            // up = forward, the hand with the content,
                            // as the horizontal strip does. It was down
                            // = forward, which the DJ found backwards
                            // (rig, 2026-09-25).
                            deltaPx = value.startLocation.y - value.location.y
                        case .horizontal:
                            // Past = left, future = right, and forward
                            // playback scrolls the waveform leftward
                            // through the playhead (PRD §9.6). So a
                            // leftward drag mirrors a platter being
                            // pushed forward: the user's finger moves
                            // with the content, and the audio under
                            // the playhead advances. Invert the sign
                            // here so leftward = positive offset =
                            // forward rate.
                            deltaPx = value.startLocation.x - value.location.x
                        }
                        let offsetSecs = Double(deltaPx) * secsPerPoint
                            * (platterRate ?? WaveformRenderer.drawnAxisRate(deckIdx: deckIdx))
                        // `onBegan` is idempotent on the host side
                        // (the model's `scratchBegin` ignores
                        // repeats), so we don't need to dedupe
                        // here — the lazy-begin pattern fires it
                        // on every `onChanged` until the host has
                        // captured pre-scratch state.
                        handler.onBegan()
                        handler.onOffsetChanged(offsetSecs)
                    }
                    .onEnded { _ in
                        handler.onEnded()
                    }
            )
    }

    /// **B-24 (M11d.5) — beat grid overlay on the playing strip.**
    ///
    /// The Metal renderer (`WaveformRenderer`) draws the broadband
    /// envelope only — no rhythmic structure. The Stage-1 BPM
    /// estimator (M7.5, `dub-bpm::analyze_beat_grid`) is invoked on
    /// every `loadTrack` call and the result is exposed via
    /// `DubEngine.beatGrid(deckIdx:)`; this overlay turns that data
    /// into the per-beat ticks the eye uses to count bars and align
    /// transients.
    ///
    /// The overlay is rendered in SwiftUI rather than as a second
    /// Metal pass so we don't have to grow the renderer's shader
    /// pipeline + vertex buffers. The cost is one CPU-side Canvas
    /// draw at the TimelineView's 30 Hz cadence — a few dozen line
    /// segments per frame, well below any perceptible budget on
    /// Apple Silicon. If the per-frame cost ever starts showing in
    /// Instruments traces, fold the pass into Metal with a thin
    /// "ticks" vertex buffer keyed off `engine.beatGrid`.
    ///
    /// **Cadence math (must mirror `WaveformRenderer.draw`).** The
    /// initial pass of this overlay computed `secsPerPx` from the
    /// static `WaveformRenderer.secsPerPixel(sampleRate:)` helper,
    /// which proved wrong twice:
    ///
    /// 1. The helper uses the *engine* sample rate, but the Metal
    ///    pipeline addresses peak chunks at the **track** sample
    ///    rate via `engine.peaksChunkDurationSecs(deckIdx:)`. For
    ///    the canonical 44.1 kHz track on a 48 kHz engine that
    ///    introduces a ~8.8 % systematic error and the grid
    ///    visibly scrolls at the wrong speed relative to the
    ///    waveform under it.
    /// 2. The helper bakes a `chunksPerPixel = 2` constant that
    ///    assumed the M10.5e cadence; the M10.5f 2× zoom-in (which
    ///    inserted `pixelsPerDrawnColumn = 2`) effectively halved
    ///    the per-drawable-pixel time, but the helper was never
    ///    updated. It happens to land on the correct *logical*-
    ///    pixel value on Retina (`displayScale = 2`) because the
    ///    two factors of 2 cancel — but on a scaled external
    ///    display the cancellation collapses and the helper is
    ///    off by another constant factor.
    ///
    /// Both problems disappear if we use the live values the
    /// renderer itself uses. The formula now is:
    ///
    ///   secsPerDrawablePx = chunksPerColumn × peakDur
    ///                       ÷ pixelsPerDrawnColumn
    ///   secsPerLogicalPx  = secsPerDrawablePx × displayScale
    ///   visibleSecs       = size.dim × secsPerLogicalPx
    ///   pastSecs          = visibleSecs × pastRegionFraction
    ///   visibleStartSec   = playhead − pastSecs
    ///
    /// Both `chunksPerColumn` (= 2) and `pixelsPerDrawnColumn`
    /// (= 2, hard-coded inside `WaveformRenderer.draw`) cancel out
    /// to `secsPerDrawablePx = peakDur` in the current shipping
    /// pipeline — we keep both terms in the formula above so a
    /// future zoom-level change to either constant updates this
    /// overlay in lockstep just by mirroring the values.
    ///
    /// **Downbeat heuristic.** Beats are indexed off `beats[0]`
    /// modulo `beats_per_bar`; the BPM estimator doesn't track
    /// absolute 4/4 phase today (M11e Serato importer will land
    /// anchored grids), so the first detected beat is the best
    /// zero we have. Pre-track and post-track empty-groove regions
    /// (PRD §9.6) are intrinsically clamped because the beat list
    /// only spans the loaded audio span.
    ///
    /// **Hidden conditions** (return early from `drawBeatGrid`):
    ///   • `grid.confidence == 0` (estimator didn't lock — drawing
    ///      would be misleading; B-24 spec #4).
    ///   • `grid.beats` empty (defensive across the FFI).
    ///   • `pos.hasTrack == false` (Thru capture, idle deck — no
    ///      track means no grid anchor).
    ///   • `playheadSecsUnclamped` not finite (defensive against a
    ///      mid-frame engine-state read race during load).
    ///   • `peakDur <= 0` (engine hasn't yet reported the chunk
    ///      cadence — happens for a single frame after `loadTrack`
    ///      before the peaks pipeline produces its first row; the
    ///      Metal renderer's own `if peakChunkDurationSecs > 0`
    ///      guard mirrors this).
    @ViewBuilder
    private func beatGridOverlay(in size: CGSize) -> some View {
        // **Cap at 60 Hz to match the Metal pipeline.** `MTKView`
        // is configured with `isPaused = false` +
        // `preferredFramesPerSecond = 60`, so the waveform layer
        // commits a new frame every 16.67 ms. We pin the overlay's
        // `TimelineView` to the same `1/60 s` so:
        //
        //   1. Each Canvas tick has a matching Metal tick within
        //      the same vsync interval. Both layers read the same
        //      `lastDrawnPlayheadSecsUnclamped` out of
        //      `renderSnapshot` and end up at the same `chunkF`.
        //   2. On ProMotion 120 Hz displays the Canvas doesn't
        //      get scheduled at 120 Hz against a 60 Hz Metal —
        //      that's the previous-revision behaviour that caused
        //      half of every Canvas tick to read a stale snapshot
        //      and wobble against the waveform.
        //   3. Every-other vsync that the Canvas skips becomes
        //      pure Metal time, which removes a contributor to
        //      the main-thread contention the user observed as
        //      "waveform blinking/jittering a bit" in Prep mode.
        //
        // Combined with the chunk-grid quantization inside
        // `drawBeatGrid` (snaps `playhead` to `floor(playhead /
        // peakDur) × peakDur` mirroring the Metal renderer) and
        // the shared `renderSnapshot` as the single source of
        // truth, the overlay and the waveform now share both
        // cadence and per-frame state. Wobble cannot exceed the
        // visual quantum of one drawable pixel = 0.5 logical
        // pixel on Retina, which is below the perceptual
        // threshold.
        // **Paused with the renderer.** This ran unconditionally, so a
        // mounted waveform redrew this Canvas sixty times a second
        // whether or not anything moved. In Performance both decks
        // mount one as soon as the engine runs — a timecode deck shows
        // its strip before a track is loaded — so two 60 Hz canvases
        // ran permanently on an idle surface, each invalidating layout
        // and dragging a full window layout pass behind it. The Metal
        // side already gated on `continuouslyRendering`; the overlay
        // drawn on top of it did not. A paused `TimelineView` still
        // re-renders when its inputs change, so a seek on a stopped
        // deck still lands.
        TimelineView(
            .animation(minimumInterval: 1.0 / 60.0, paused: !continuouslyRendering)
        ) { context in
            Canvas(opaque: false) { ctx, canvasSize in
                // **Critical** — referencing `context.date` inside
                // the Canvas closure is what forces SwiftUI to
                // re-invoke this draw block on every TimelineView
                // tick. Without the read, Canvas treats the closure
                // as input-stable across body re-evaluations and
                // caches the draw output, so the snapshot's
                // updated playhead never re-renders and the grid
                // appears frozen on the screen even though the
                // Metal waveform underneath is scrolling. The read
                // is otherwise unused — the snapshot is the real
                // data source — but it pins the Canvas to the
                // animation schedule (same idiom Apple's
                // TimelineView + Canvas examples document).
                _ = context.date
                drawBeatGrid(into: ctx, size: canvasSize)
            }
            .frame(width: size.width, height: size.height)
            .allowsHitTesting(false)
        }
        .frame(width: size.width, height: size.height)
    }

    /// One-shot beat tick draw, called per TimelineView tick.
    /// Pulled out of the Canvas closure so the overlay's body stays
    /// readable and the math is easy to test in isolation when we
    /// add a snapshot test for B-24 alignment.
    ///
    /// **All inputs come from `renderSnapshot`, never from the
    /// engine FFI directly.** This is the fix for the wobble that
    /// survived the original chunk-quantization pass: the Metal
    /// renderer and the SwiftUI Canvas used to read
    /// `engine.position` at slightly different points in the
    /// main-thread runloop and occasionally landed on different
    /// continuous playhead values. By piping both through a
    /// shared snapshot that the Metal renderer writes on every
    /// draw, the two layers always agree on the playhead.
    /// Worst case the Canvas renders one Metal frame stale
    /// (16.67 ms ≈ 11 chunks at 60 fps) which is a *static*
    /// offset, not a varying wobble, and invisible at the chunk-
    /// sized pixel granularity. The same snapshot also caches the
    /// beats list so we don't pay the per-frame FFI cost of
    /// cloning `Vec<f64>` across the UniFFI boundary.
    private func drawBeatGrid(into ctx: GraphicsContext, size: CGSize) {
        guard renderSnapshot.hasTrack else { return }
        let playheadContinuous = renderSnapshot.lastDrawnPlayheadSecsUnclamped
        guard playheadContinuous.isFinite else { return }
        guard renderSnapshot.beatsConfidence > 0,
              !renderSnapshot.beats.isEmpty
        else { return }
        let peakDur = renderSnapshot.peakDurSecs
        guard peakDur > 0 else { return }

        // **Reproduce the renderer's geometry exactly.** The Metal
        // shader maps `chunkInWindow ∈ [0, chunksVisible - 1]` to
        // NDC linearly using `(chunksVisible - 1)` intervals across
        // the region's NDC span. That `-1` means the renderer's
        // effective secs-per-drawable-pixel is
        //   secsPerDrawablePxPast   = chunksPerColumn × peakDur
        //                           × (drawnAbove - 1) / pastPixels
        //   secsPerDrawablePxFuture = chunksPerColumn × peakDur
        //                           × (drawnBelow - 1) / futurePixels
        // which is ≈ peakDur × (1 − 1/N) per region. The naive
        // overlay rate `chunksPerColumn × peakDur / pixelsPerDrawn
        // Column = peakDur` (i.e. ignoring the off-by-one) is
        // *slightly* faster, so as the playhead advances the grid
        // drifts against the waveform by ~1.27 % per second in the
        // past region and ~0.42 % in the future — the "looks like
        // wobble but the grid is moving at a different speed"
        // symptom. Past and future rates differ from each other
        // too, so a single shared rate can't fix it; we mirror
        // the shader's piecewise NDC math instead.
        //
        // Convention recap (matches `Shaders.metal::waveformVertex`
        // and `WaveformRenderer.draw`):
        //   • `drawnAbove`  drawn columns in the past region, each
        //     spanning `chunksPerColumn` raw peak chunks.
        //   • Past column `chunkInWindow = drawnAbove - 1` is the
        //     column nearest the playhead; its rightmost chunk is
        //     index `playheadChunkSnapped`. Past column 0 is the
        //     oldest, at audio time
        //     `(playheadChunkSnapped + 1 - drawnAbove × chunksPer
        //     Column) × peakDur`.
        //   • Future column `chunkInWindow = 0` is the column just
        //     after the playhead; its leftmost chunk is index
        //     `playheadChunkSnapped + 1`.
        //   • Snapped chunk is `floor(continuousChunkF / chunksPer
        //     Column) × chunksPerColumn` (deterministic from the
        //     continuous playhead, no shared state required).
        //   • `subChunkOffsetNDC` adds the continuous sub-chunk
        //     slide; we reproduce it here so the grid floats
        //     forward with the waveform's geometry inside each
        //     chunk-pair quantum.
        let chunksPerColumn = Int(WaveformRenderer.chunksPerColumn)
        let pixelsPerDrawnColumn =
            WaveformRenderer.effectivePixelsPerDrawnColumn(
                timeAxisZoom: timeAxisZoom)
        let pastFrac = WaveformRenderer.pastRegionFraction
        let axisLengthLogical: Double
        switch orientation {
        case .vertical:
            axisLengthLogical = Double(size.height)
        case .horizontal:
            axisLengthLogical = Double(size.width)
        }
        guard axisLengthLogical > 1 else { return }
        let scale = Double(displayScale)
        let timeAxisDrawablePixels = max(1, Int((axisLengthLogical * scale).rounded()))
        let pastPixels = max(
            1, Int((Double(timeAxisDrawablePixels) * pastFrac).rounded()))
        let futurePixels = max(
            0, Int((Double(timeAxisDrawablePixels) * (1.0 - pastFrac)).rounded()))
        let drawnAbove = max(
            2, Int((Double(pastPixels) / pixelsPerDrawnColumn).rounded(.down)))
        let drawnBelow = max(
            2, Int((Double(futurePixels) / pixelsPerDrawnColumn).rounded(.down)))

        // Snap to the chunk-pair the renderer's data path uses.
        // `chunksPerColumn = 2` ⇒ snap to multiples of 2 chunks.
        let continuousChunkF = playheadContinuous / peakDur
        let snappedChunkF =
            (continuousChunkF / Double(chunksPerColumn)).rounded(.down)
            * Double(chunksPerColumn)
        let epsChunks = max(0.0, continuousChunkF - snappedChunkF)
        // Past region: NDC span 0.5 (top=+1.0 → playhead boundary=+0.5).
        let pastChunksDenom = max(Double(drawnAbove - 1) * Double(chunksPerColumn), 1.0)
        let futureChunksDenom = max(Double(drawnBelow - 1) * Double(chunksPerColumn), 1.0)
        let pastSubChunkOffsetNDC = epsChunks * 0.5 / pastChunksDenom
        let futureSubChunkOffsetNDC = epsChunks * 1.5 / futureChunksDenom

        // NDC → logical-pixel conversion. The drawable spans NDC
        // `[-1, +1]` along the time axis, with `+1` at the leading
        // edge (top in vertical, left in horizontal under the
        // shader's `xNDC = -timeNDC` mirror). Drawable pixel from
        // top/left: `(1 - timeNDC) × axisDrawablePx / 2`.
        let axisDrawablePx = Double(timeAxisDrawablePixels)

        // Visible-window early-out so the per-beat loop doesn't
        // walk every beat in the whole track. The audio time at
        // the leading edge of the past region (`chunkInWindow = 0`,
        // `frac = 0`, `NDC = 1.0 + pastSubChunkOffsetNDC`) is the
        // first past chunk's start; symmetrically the trailing
        // edge of the future region is the last future chunk's
        // end. Conservative ±1 column padding so beats touching
        // the edges still render.
        let pastFirstChunkSigned =
            Int64(snappedChunkF) + 1 - Int64(drawnAbove * chunksPerColumn)
        let futureLastChunkSigned =
            Int64(snappedChunkF) + Int64(drawnBelow * chunksPerColumn)
        let visibleStart =
            Double(pastFirstChunkSigned - Int64(chunksPerColumn)) * peakDur
        let visibleEnd =
            Double(futureLastChunkSigned + Int64(chunksPerColumn)) * peakDur

        let bpb = renderSnapshot.beatsPerBar
        let beats = renderSnapshot.beats
        let barPhase = max(0, min(renderSnapshot.barPhase, max(0, bpb - 1)))
        let tint = DubColor.deckTint(side)
        let beatStroke = GraphicsContext.Shading.color(tint.opacity(0.35))
        let barStroke = GraphicsContext.Shading.color(tint.opacity(0.85))
        let beatLineWidth: CGFloat = 1
        let barLineWidth: CGFloat = 2

        for (idx, beat) in beats.enumerated() {
            if beat < visibleStart { continue }
            if beat > visibleEnd { break }
            // Continuous chunk index for the beat. Compute on the
            // same f64 path the renderer uses so the rounding is
            // bit-for-bit identical.
            let beatChunkF = beat / peakDur
            let chunksFromSnapped = beatChunkF - snappedChunkF
            // **Derivation of the chunkInWindow continuous embedding
            // (M11d.5 round 5 attempt 3).** This is the formula that
            // is C¹-continuous against the renderer's snap+slide
            // motion at BOTH the snap boundary (epsChunks→2 ⇒
            // snapped advances by 2) AND the past/future region
            // boundary (chunksFromSnapped = 1).
            //
            // Anchor points (no slide, no fractional beat positions):
            //   • Beat at chunk = snapped (chunksFromSnapped = 0) →
            //     past column `drawnAbove - 1` → NDC = 0.5 (the
            //     playhead overlay's NDC). The grid line sits on
            //     the playhead hairline. ✓
            //   • Beat at chunk = snapped + 2 (chunksFromSnapped = 2)
            //     → future column 1 ≈ NDC `0.5 − 1.5/(drawnBelow−1)`.
            //
            // Linearly extending those anchor points back into
            // fractional chunksFromSnapped values gives:
            //   chunkInWindow_past   = (drawnAbove − 1)
            //                        + chunksFromSnapped / chunksPerColumn
            //   chunkInWindow_future = chunksFromSnapped / chunksPerColumn
            //
            // Region cut at chunksFromSnapped = 1 (= playhead
            // boundary between past-last column and future-first
            // column). At the cut the two formulas evaluate to
            // NDC = 0.5 − 0.25/(drawnAbove − 1) (past side) and
            // NDC = 0.5 − 0.75/(drawnBelow − 1) (future side). With
            // `drawnBelow = 3 × drawnAbove` (from the 25 %/75 %
            // past/future split that the renderer enforces) those
            // two expressions are algebraically identical → the
            // boundary is C⁰ exactly, C¹ up to the `drawnAbove`
            // rounding that the renderer also pays.
            //
            // At the snap boundary (epsChunks crosses 2 ⇒ snapped
            // advances by `chunksPerColumn`), `chunksFromSnapped`
            // jumps down by 2, `chunkInWindow_past` correspondingly
            // jumps down by 1, and `pastSubChunkOffsetNDC` resets
            // from `0.5 · 2 / (drawnAbove − 1) / chunksPerColumn`
            // back to 0. Those two jumps exactly cancel: the +1
            // column step contributes +0.5 / (drawnAbove − 1) to
            // NDC, while the slide drop contributes
            // −0.5/(drawnAbove − 1) — net 0 visible motion across
            // the snap. Same algebra on the future side with the
            // 1.5 NDC span coefficient. The previous M11d.5
            // attempts ("first fix" with +0.5/−1.5 numerator
            // offsets, "second fix" with −2 future offset) each
            // broke one of these two cancellations and produced a
            // ~1-logical-pixel snap-boundary or region-boundary
            // jump that the user perceives as flicker / drift.
            let inFuture = chunksFromSnapped > 1.0

            let timeNDC: Double
            if inFuture {
                let chunkInWindow =
                    chunksFromSnapped / Double(chunksPerColumn)
                let frac = chunkInWindow / Double(drawnBelow - 1)
                timeNDC = 0.5 - 1.5 * frac + futureSubChunkOffsetNDC
            } else {
                let chunkInWindow =
                    Double(drawnAbove - 1)
                    + chunksFromSnapped / Double(chunksPerColumn)
                let frac = chunkInWindow / Double(drawnAbove - 1)
                timeNDC = 1.0 - 0.5 * frac + pastSubChunkOffsetNDC
            }

            let drawablePixel = (1.0 - timeNDC) * axisDrawablePx * 0.5
            let logicalPixel = drawablePixel / scale
            let isDownbeat = bpb > 0 && (idx % bpb == barPhase)
            switch orientation {
            case .vertical:
                let y = CGFloat(logicalPixel)
                let path = Path { p in
                    p.move(to: CGPoint(x: 0, y: y))
                    p.addLine(to: CGPoint(x: size.width, y: y))
                }
                ctx.stroke(
                    path,
                    with: isDownbeat ? barStroke : beatStroke,
                    lineWidth: isDownbeat ? barLineWidth : beatLineWidth)
            case .horizontal:
                let x = CGFloat(logicalPixel)
                let path = Path { p in
                    p.move(to: CGPoint(x: x, y: 0))
                    p.addLine(to: CGPoint(x: x, y: size.height))
                }
                ctx.stroke(
                    path,
                    with: isDownbeat ? barStroke : beatStroke,
                    lineWidth: isDownbeat ? barLineWidth : beatLineWidth)
            }
        }
    }

    /// 1-px deck-tinted hairline marking the "now playing" position
    /// the Metal renderer addresses (PRD §9.1 / §9.6). Vertical
    /// orientation draws a horizontal hairline at 25 % from the top;
    /// horizontal orientation draws a vertical hairline at 25 % from
    /// the left. Tinted in the deck's accent colour so the two
    /// columns stay disambiguated at a glance.
    @ViewBuilder
    private func playheadOverlay(in size: CGSize) -> some View {
        PlayheadMarker(
            orientation: orientation, size: size, axisFraction: CGFloat(playheadFraction))
    }
}

extension WaveformView {
    /// The GPU a waveform view starts on, for the others that draw one.
    static func preferredDevice() -> MTLDevice? { WaveformMetalView.preferredDevice() }
}

/// SwiftUI bridge that hosts a `CAMetalLayer`-backed
/// `WaveformMetalHostView` and a per-deck `WaveformRenderThread`.
/// Separated from `WaveformView` so the playhead overlay can live
/// in pure SwiftUI without forcing the `NSViewRepresentable` to
/// host both layers.
///
/// ## SwiftUI ↔ AppKit bridge contract
///
/// **Snapshot props** (read at `updateNSView` time, pushed into
/// the renderer via thread-safe setters):
///
/// * `engine`, `deckIdx`, `side` — Rust-FFI handle and identity.
///   Plumbed straight to the `WaveformRenderer` on init; not
///   re-read post-make.
/// * `palette`, `orientation`, `timeAxisZoom` — visual style.
///   Pushed via lock-protected `setPalette` / `setOrientation` /
///   `setTimeAxisZoom`.
/// * `continuouslyRendering: Bool` — flips the render thread
///   between `CVDisplayLink`-driven continuous mode and idle.
///   Generation-prop changes against a paused deck trigger a
///   `requestOneShot()` instead.
/// * `seekGeneration: UInt64` — bumped by the model whenever the
///   playhead jumps (seek, scratch end, set-the-1, library grid
///   patch). Triggers an on-demand repaint.
/// * `peaksGeneration: UInt64` — bumped when the per-deck peak
///   buffer is rebuilt (track load, file replace). Triggers a
///   peaks-texture re-upload + repaint.
///
/// **Lifecycle**: `dismantleNSView` calls
/// `WaveformRenderThread.shutdown()` which stops the
/// `CVDisplayLink`, drains the serial render queue, and releases
/// the renderer's Metal resources.
///
/// **Threading**: `updateNSView` runs on the main actor.
/// `WaveformRenderer.drawIfPossible(...)` runs on a dedicated
/// `userInteractive` serial queue driven by `CVDisplayLink` — no
/// main-actor work can stall the waveform pipeline.
///
/// **Edge cases** (covered by the host view + render thread):
///
/// * **Display migration.** `WaveformMetalHostView` observes
///   `NSWindow.didChangeScreenNotification` and fires
///   `onDisplayChange`. The render thread retargets its
///   `CVDisplayLink` via `setCurrentDisplay(_:)` so mixed-rate
///   setups (e.g. 120 Hz internal + 60 Hz external) clock the
///   waveform at the new display's refresh.
/// * **Hidden / minimised window.** `CAMetalLayer.nextDrawable()`
///   returns `nil`; the renderer drops the frame silently. No
///   allocation, no crash.
/// * **Live resize.** `WaveformMetalHostView.layout()` keeps
///   `drawableSize` in sync with `bounds × backingScaleFactor`.
///   The renderer rebuilds its MSAA texture from
///   `currentDrawable.texture` whenever the dimensions change.
/// * **Track unload during scratch.**
///   `positionSnapshot(deckIdx:)` reports `has_track = false` as
///   soon as the audio thread clears the source; the renderer's
///   ring-buffer ingest path early-returns and no artifacts
///   leak through.
/// * **Deck swap between prep and timecode modes.**
///   `dismantleNSView` calls `WaveformRenderThread.shutdown()`
///   which stops the link, marks shutdown, and drains the queue.
///   `WaveformRenderThread.deinit` is defensive but never blocks
///   the deallocating thread.
struct WaveformMetalView: NSViewRepresentable {

    let engine: DubEngine
    let deckIdx: UInt64
    let palette: WaveformPalette
    let orientation: WaveformOrientation
    let side: DeckSide
    /// When `false`, the render thread stops its `CVDisplayLink`
    /// and only redraws on `requestOneShot()` calls.
    let continuouslyRendering: Bool
    let seekGeneration: UInt64
    let peaksGeneration: UInt64
    let timeAxisZoom: Double
    let platterRate: Double?
    let displayGain: Float
    let hotCues: [HotCueMarker]
    let loopActive: Bool
    let loopInSecs: Double
    let loopOutSecs: Double
    let heldSecs: Double?
    let playheadFraction: Double

    @MainActor
    final class Coordinator: NSObject {
        var renderer: WaveformRenderer?
        var renderThread: WaveformRenderThread?
        weak var hostView: WaveformMetalHostView?
        /// What a rebuild needs that the stamps do not carry.
        var engine: DubEngine?
        var deckIdx: UInt64 = 0
        /// The display the host view is on, once it is in a window.
        private var displayID: CGDirectDisplayID?

        /// Build the renderer and its thread on `device`, stamped with
        /// the last values `stampRenderer` recorded. Used at creation
        /// and again whenever the strip has to move GPUs.
        func build(device: MTLDevice) {
            guard let hostView, let engine else { return }
            hostView.metalLayer.device = device
            // Drawable size is owned by the host view's `layout` hook;
            // this just keeps the first frame off a 1×1 drawable.
            hostView.metalLayer.drawableSize = hostView.currentDrawableSize
            let renderer: WaveformRenderer
            do {
                renderer = try WaveformRenderer(device: device, engine: engine, deckIdx: deckIdx)
            } catch {
                NSLog("WaveformView: renderer init failed: \(error.localizedDescription)")
                return
            }
            if let lastPalette { renderer.setPalette(lastPalette) }
            if let lastOrientation { renderer.setOrientation(lastOrientation) }
            if let lastSide { renderer.setSide(lastSide) }
            if let lastTimeAxisZoom { renderer.setTimeAxisZoom(lastTimeAxisZoom) }
            if case .some(let rate) = lastPlatterRate { renderer.setPlatterRate(rate) }
            if let lastDisplayGain { renderer.setDisplayGain(lastDisplayGain) }
            renderer.setBeatGridEnabled(true)
            if let lastHotCues { renderer.setHotCues(lastHotCues) }
            renderer.setLoopRegion(
                active: lastLoopActive ?? false,
                inSecs: lastLoopInSecs ?? 0, outSecs: lastLoopOutSecs ?? 0)
            renderer.setHeld(lastHeldSecs)
            if let lastPlayheadFraction { renderer.setPlayheadFraction(lastPlayheadFraction) }
            self.renderer = renderer

            // M11d.6 round 11 — capture the mach_absolute_time ↔
            // engine-host-time-ns offset once per renderer so the
            // CVDisplayLink callback can translate vsync display times
            // into the FFI's host_time_ns domain. See
            // `EngineHostTimeMapping` for the clock-domain rationale.
            let thread = WaveformRenderThread(
                metalLayer: hostView.metalLayer,
                renderer: renderer,
                hostTimeMapping: EngineHostTimeMapping(engine: engine),
                label: "dub.waveform.render.\(deckIdx)")
            // Paused-deck repaint hook: when the async beat-grid fetch
            // commits a fresh grid, ask the render thread for one more
            // draw so "set the 1" / re-analyze shows on a stopped deck.
            // Weak, so the renderer → thread reference does not retain
            // the thread.
            renderer.setRedrawRequest { [weak thread] in
                thread?.requestOneShot()
            }
            if let displayID { thread.setCurrentDisplay(displayID) }
            if lastContinuous == true { thread.setContinuous(true) }
            renderThread = thread
            thread.requestOneShot()
        }

        /// The host view is on a new display, or its display's GPU
        /// changed. Pace the frame clock to it, and move the renderer
        /// to the GPU that drives it.
        ///
        /// **Render on the GPU the display is on.** The strip starts
        /// on the low-power GPU (`WaveformView.preferredDevice`), which
        /// is what keeps macOS from switching GPUs at launch — 2.6 s
        /// on the main thread at engine start, 8.6 s cold. But on a
        /// MacBook Pro 16 an external display is wired to the discrete
        /// GPU, so a strip rendered on the integrated one had every
        /// frame copied across before it could be shown, and sat in
        /// `nextDrawable` waiting for the copy: 3 424 of 3 494 busy
        /// samples in eight seconds on an LG DualUp, and the strip
        /// jumped (2026-09-23). Plugging in that display has already
        /// switched the discrete GPU on, so rendering there costs no
        /// switch — `CGDirectDisplayCopyCurrentMetalDevice` returns
        /// the GPU *currently* driving the display, and so can never
        /// be the one that triggers a switch.
        func displayChanged(_ id: CGDirectDisplayID) {
            displayID = id
            renderThread?.setCurrentDisplay(id)
            guard let current = renderer?.device,
                  let wanted = CGDirectDisplayCopyCurrentMetalDevice(id),
                  wanted.registryID != current.registryID
            else { return }
            NSLog("WaveformView: deck \(deckIdx) moves to \(wanted.name) — the GPU driving its display")
            renderThread?.shutdown()
            renderThread = nil
            renderer = nil
            build(device: wanted)
        }

        // Last-stamped prop snapshot for the idempotent
        // `updateNSView` path. SwiftUI fires `updateNSView` on
        // every body re-eval, which happens on every unrelated
        // `@Published` write across the model. Compare-then-stamp
        // turns the no-op cascade into actually-zero work.
        private var lastPalette: WaveformPalette?
        private var lastOrientation: WaveformOrientation?
        private var lastSide: DeckSide?
        private var lastTimeAxisZoom: Double?
        /// Doubly optional: `.none` is "not stamped yet", `.some(nil)`
        /// is "follow the platter".
        private var lastPlatterRate: Double?? = .none
        private var lastDisplayGain: Float?
        private var lastSeekGeneration: UInt64?
        private var lastPeaksGeneration: UInt64?
        private var lastContinuous: Bool?
        private var lastHotCues: [HotCueMarker]?
        private var lastLoopActive: Bool?
        private var lastLoopInSecs: Double?
        private var lastLoopOutSecs: Double?
        private var lastHeldSecs: Double?
        private var lastPlayheadFraction: Double?

        /// Push the new SwiftUI prop values into the renderer
        /// through its thread-safe setters and report whether a
        /// one-shot redraw is warranted (generation tick or a
        /// visible prop change while paused). The render thread
        /// snapshots `RendererAppearance` at the top of each
        /// draw, so each setter only acquires a brief unfair lock
        /// — they are cheap to call every body re-eval.
        func stampRenderer(
            palette: WaveformPalette,
            orientation: WaveformOrientation,
            side: DeckSide,
            timeAxisZoom: Double,
            platterRate: Double?,
            displayGain: Float,
            seekGeneration: UInt64,
            peaksGeneration: UInt64,
            hotCues: [HotCueMarker],
            loopActive: Bool,
            loopInSecs: Double,
            loopOutSecs: Double,
            heldSecs: Double?,
            playheadFraction: Double
        ) -> Bool {
            guard let renderer else {
                lastPalette = palette
                lastOrientation = orientation
                lastSide = side
                lastTimeAxisZoom = timeAxisZoom
                lastPlatterRate = platterRate
                lastDisplayGain = displayGain
                lastSeekGeneration = seekGeneration
                lastPeaksGeneration = peaksGeneration
                lastHotCues = hotCues
                lastLoopActive = loopActive
                lastLoopInSecs = loopInSecs
                lastLoopOutSecs = loopOutSecs
                lastHeldSecs = heldSecs
                lastPlayheadFraction = playheadFraction
                return false
            }

            var rendererChanged = false
            if lastPalette != palette {
                renderer.setPalette(palette)
                lastPalette = palette
                rendererChanged = true
            }
            if lastOrientation != orientation {
                renderer.setOrientation(orientation)
                lastOrientation = orientation
                rendererChanged = true
            }
            if lastSide != side {
                renderer.setSide(side)
                lastSide = side
                rendererChanged = true
            }
            if lastDisplayGain != displayGain {
                renderer.setDisplayGain(displayGain)
                lastDisplayGain = displayGain
                rendererChanged = true
            }
            if lastTimeAxisZoom != timeAxisZoom {
                renderer.setTimeAxisZoom(timeAxisZoom)
                lastTimeAxisZoom = timeAxisZoom
                rendererChanged = true
            }
            // Fixed (Prep) or `nil` (follow the platter): this changes
            // with the mode, never per frame — the following is the
            // renderer's own.
            if lastPlatterRate != platterRate {
                renderer.setPlatterRate(platterRate)
                lastPlatterRate = platterRate
                rendererChanged = true
            }
            if lastHotCues != hotCues {
                renderer.setHotCues(hotCues)
                lastHotCues = hotCues
                rendererChanged = true
            }
            if lastLoopActive != loopActive
                || lastLoopInSecs != loopInSecs
                || lastLoopOutSecs != loopOutSecs
            {
                renderer.setLoopRegion(
                    active: loopActive, inSecs: loopInSecs, outSecs: loopOutSecs)
                lastLoopActive = loopActive
                lastLoopInSecs = loopInSecs
                lastLoopOutSecs = loopOutSecs
                rendererChanged = true
            }
            if lastHeldSecs != heldSecs {
                renderer.setHeld(heldSecs)
                lastHeldSecs = heldSecs
                rendererChanged = true
            }
            if lastPlayheadFraction != playheadFraction {
                renderer.setPlayheadFraction(playheadFraction)
                lastPlayheadFraction = playheadFraction
                rendererChanged = true
            }

            var generationChanged = false
            if lastSeekGeneration != seekGeneration {
                lastSeekGeneration = seekGeneration
                generationChanged = true
            }
            if lastPeaksGeneration != peaksGeneration {
                lastPeaksGeneration = peaksGeneration
                generationChanged = true
            }

            return rendererChanged || generationChanged
        }

        func applyContinuous(_ active: Bool) {
            guard lastContinuous != active else { return }
            lastContinuous = active
            renderThread?.setContinuous(active)
        }
    }

    func makeCoordinator() -> Coordinator {
        Coordinator()
    }

    /// One device for every waveform view, resolved once: the low-power
    /// GPU when the machine has one, else the default. A device is
    /// shared safely across layers, and resolving it per view would
    /// enumerate the GPUs on every deck build.
    private static let sharedDevice: MTLDevice? = {
        let all = MTLCopyAllDevices()
        return all.first(where: { $0.isLowPower && !$0.isRemovable })
            ?? MTLCreateSystemDefaultDevice()
    }()

    static func preferredDevice() -> MTLDevice? { sharedDevice }

    func makeNSView(context: Context) -> WaveformMetalHostView {
        let hostView = WaveformMetalHostView(frame: .zero)
        let coordinator = context.coordinator
        coordinator.hostView = hostView
        coordinator.engine = engine
        coordinator.deckIdx = deckIdx

        // Record the initial values without a renderer to stamp, so
        // `build` — here and on every later rebuild — applies them.
        _ = coordinator.stampRenderer(
            palette: palette,
            orientation: orientation,
            side: side,
            timeAxisZoom: timeAxisZoom,
            platterRate: platterRate,
            displayGain: displayGain,
            seekGeneration: seekGeneration,
            peaksGeneration: peaksGeneration,
            hotCues: hotCues,
            loopActive: loopActive,
            loopInSecs: loopInSecs,
            loopOutSecs: loopOutSecs,
            heldSecs: heldSecs,
            playheadFraction: playheadFraction)

        // The integrated GPU to start with, where there is a choice. On
        // a dual-GPU MacBook Pro the system default is the discrete
        // one, and the first layer bound to it makes macOS switch GPUs
        // — 2.6 s on the main thread at engine start here, 8.6 s at a
        // cold launch on Daniel's — for a renderer that is a handful of
        // draw calls. `NSSupportsAutomaticGraphicsSwitching` in
        // Info.plist is the other half: without it the OS switches
        // anyway. Once the view knows its display, `displayChanged`
        // moves the strip to whichever GPU drives it.
        guard let device = Self.preferredDevice() else {
            NSLog("WaveformView: no Metal device")
            return hostView
        }
        coordinator.build(device: device)

        // Display migration drives both the frame clock and the GPU.
        // Fires on `viewDidMoveToWindow`, on
        // `NSWindow.didChangeScreenNotification`, and on screen
        // parameter changes (which is how a GPU switch arrives).
        hostView.onDisplayChange = { [weak coordinator] displayID in
            coordinator?.displayChanged(displayID)
        }
        return hostView
    }

    func updateNSView(_ nsView: WaveformMetalHostView, context: Context) {
        let rendererDirty = context.coordinator.stampRenderer(
            palette: palette,
            orientation: orientation,
            side: side,
            timeAxisZoom: timeAxisZoom,
            platterRate: platterRate,
            displayGain: displayGain,
            seekGeneration: seekGeneration,
            peaksGeneration: peaksGeneration,
            hotCues: hotCues,
            loopActive: loopActive,
            loopInSecs: loopInSecs,
            loopOutSecs: loopOutSecs,
            heldSecs: heldSecs,
            playheadFraction: playheadFraction)

        context.coordinator.applyContinuous(continuouslyRendering)

        // Paused deck + generation / appearance bump ⇒ schedule a
        // single repaint. The render thread queues it on its
        // serial queue, so it lands after any in-flight draw
        // without blocking the main thread.
        if !continuouslyRendering && rendererDirty {
            context.coordinator.renderThread?.requestOneShot()
        }
    }

    /// AppKit calls this when the SwiftUI subtree containing the
    /// `WaveformMetalView` is removed (deck mode swap, window
    /// close, model rebuild). Tearing down the render thread
    /// here guarantees no `CVDisplayLink` keeps the renderer
    /// alive past the SwiftUI lifetime.
    static func dismantleNSView(_ nsView: WaveformMetalHostView, coordinator: Coordinator) {
        coordinator.renderThread?.shutdown()
        coordinator.renderThread = nil
        coordinator.renderer = nil
        coordinator.hostView = nil
        nsView.onDisplayChange = nil
    }
}
