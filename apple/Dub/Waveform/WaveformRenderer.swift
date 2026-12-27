//
//  WaveformRenderer.swift
//  Dub
//
//  Metal renderer for the deck waveform — Serato-faithful baseline.
//
//  Owns:
//    • `MTLDevice` + `MTLCommandQueue`
//    • one render pipeline state (vertex + fragment from `Shaders.metal`)
//    • triple-buffered uniforms (one slot per inflight frame, two
//      regions packed per slot for the past + future draws)
//    • two append-only ring buffers — `chunks` (broadband peaks)
//      and `bandChunks` (8 × f32 RMS per FFT hop) — written each
//      frame from `DubEngine.peaksExtend` / `bandPeaksExtend`
//
//  Renders directly into a `CAMetalLayer`'s next drawable from a
//  per-deck dedicated render thread (`WaveformRenderThread`). The
//  renderer is `@unchecked Sendable`; all SwiftUI-pushed state
//  (palette, orientation, side, time-axis zoom, beat-grid enable)
//  lives behind an `OSAllocatedUnfairLock`-protected
//  `RendererAppearance` snapshot that the draw entry point reads
//  once per frame. The beat-grid array is similarly lock-protected
//  so a background fetch can publish a new grid without the
//  render thread ever taking the main actor.
//
//  M11d.6 round 5 — pre-round-5 the renderer was `@MainActor`
//  isolated and drew on the main thread via `MTKView`'s delegate
//  callback. That made every SwiftUI body re-eval and every
//  library FFI call on main a potential vsync drop. The new
//  architecture moves the draw onto a dedicated `userInteractive`
//  serial queue driven by `CVDisplayLink`, so the waveform stays
//  smooth regardless of what the main thread is doing.
//

import AppKit
import Foundation
import Metal
import MetalKit
import os
import QuartzCore
import simd

import DubCore

/// CPU-side mirror of `Shaders.metal`'s `Uniforms` struct. Field
/// order, type, and padding match exactly so we `memcpy` it into
/// the uniforms buffer with no per-frame allocation.
///
/// Fifteen 4-byte fields = 60 bytes total. Padded out to 64 bytes by
/// the per-region stride below (see `uniformStridePerRegion`).
private struct WaveformUniforms {
    /// First *raw* broadband chunk for this region (ring offset).
    /// The shader multiplies `chunkInWindow × chunksPerColumn` and
    /// adds this base to address its aggregation window.
    var chunkOffset: UInt32
    /// Number of *drawn columns* in this region's strip. Each
    /// drawn column emits 2 vertices and aggregates
    /// `chunksPerColumn` raw chunks under the hood.
    var chunksVisible: UInt32
    /// `> 0` ⇒ past region draw; `0` ⇒ future region draw. Mirrors
    /// `chunksAbove` on the host so the shader can pick the right
    /// time-→-NDC mapping without an extra flag.
    var chunksAbovePlayhead: UInt32
    var yScale: Float
    var samplesPerPeakChunk: UInt32
    /// First *raw* band chunk for this region (ring offset).
    var bandChunkOffset: UInt32
    var samplesPerBandChunk: UInt32
    var bandCapacity: UInt32
    /// 0 = vertical (PRD §9.1 default), 1 = horizontal (Prep mode).
    var orientation: UInt32
    /// Raw broadband chunks aggregated into one drawn column. ≥ 1.
    /// Set to `chunksPerPixel` (= 2) so each drawn column maps to
    /// exactly one drawable pixel along the time axis — the
    /// trapezoidal strip slices are then ≥ 1 px tall and don't
    /// stair-step into a sub-pixel comb pattern.
    var chunksPerColumn: UInt32
    /// **Band-slot phase offset, in samples**, of the visible
    /// region's first peak chunk relative to its containing band
    /// chunk's left edge. Computed as
    /// `(pastFirstGlobalChunk × samplesPerPeakChunk) mod
    /// samplesPerBandChunk` (the Euclidean-mod variant for
    /// negative empty-groove indices).
    ///
    /// The shader uses this to compute the correct band slot for
    /// any column inside the region:
    ///
    ///   bandIdx = bandChunkOffset
    ///           + (bandStartPhaseSamples + localSampleIdx)
    ///             / samplesPerBandChunk
    ///
    /// Without this field, columns past the first
    /// `(samplesPerBandChunk − bandStartPhaseSamples) /
    /// samplesPerPeakChunk` boundary inside the visible region
    /// read the band slot *one earlier* than the one that actually
    /// contains them, which on consecutive frames produced the
    /// visible colour flicker on transients — the same audio
    /// position alternated between two band slots whose
    /// dominant-band ratios differed.
    var bandStartPhaseSamples: UInt32
    /// **Sub-chunk geometry shift, in NDC units**, that slides the
    /// entire region's vertices to compensate for the chunk-pair
    /// snap of `playheadChunkSigned`.
    ///
    /// **Motivation.** The data ring is addressed by integer peak-
    /// chunk indices, and `playheadChunkSigned` is pair-snapped so
    /// the column-to-chunk pair stays stable across frames (needed
    /// for stable peak-amplitude aggregation). The natural side
    /// effect is that the displayed playhead moves in integer-chunk
    /// jumps of 0/2/4/... per frame, and at 60 fps + 44.1 kHz the
    /// per-frame jump alternates 10 → 12 → 10 → 12 chunks (5/6
    /// columns each). The eye reads that 5/6-column-per-frame
    /// stepped motion as a low-refresh-rate scroll even though
    /// the Metal pipeline runs at the full display refresh.
    ///
    /// **What this offset does.** The host computes the *continuous*
    /// playhead chunk (`pos.playheadSecsUnclamped / peakDur`) and
    /// subtracts the snapped integer playhead, yielding a fractional
    /// ε ∈ [0, chunksPerColumn). Converted into NDC for this region
    /// (using its own `chunksVisible`/`NDC span` ratio so past and
    /// future shift by the same physical amount), this offset is
    /// added to every vertex's `timeNDC` in the shader. Net effect:
    /// the data still snaps to integer-chunk positions inside the
    /// ring (so colours and amplitude are stable, see the bandStart
    /// PhaseSamples field for the colour story) but the *visible*
    /// position of every chunk is rendered at its true continuous
    /// playhead-relative location. Per-frame visual advance becomes
    /// the constant continuous rate (~5.75 logical pixels at 60 fps
    /// + 44.1 kHz on a Retina deck column) instead of alternating
    /// 5 ↔ 6 logical-pixel jumps, which is what the eye wants for
    /// "smooth at display refresh rate" scrolling.
    var subChunkOffsetNDC: Float
    /// **Fraction of this region's NDC span that actually holds
    /// content** — `1.0` in the common case. Below `1.0` only when the
    /// playhead is close enough to a track edge that the region has
    /// fewer chunks than its pixel budget *and* the empty-groove
    /// zero-pad doesn't fit (tracks longer than the ring, > ~25 min).
    /// The shader anchors the filled columns at the playhead at native
    /// density and leaves the unfilled remainder as background, instead
    /// of stretching the few available chunks across the whole region
    /// (which warped + wobbled the lead-in on long tracks). `1.0`
    /// reproduces the original full-span mapping exactly.
    var regionFillFrac: Float
    /// The track's own chunk index of this region's first raw chunk
    /// (negative in the lead-in), and the track's chunk count. The shader
    /// draws a column outside `[0, peaksLen)` as silence whatever its
    /// ring slot holds — `reset()` does not clear the ring, so the slots
    /// either side of a track keep the last source's peaks: the "ghost
    /// waveform" before a track's start and after its end (Daniel,
    /// 2026-12-06).
    var firstGlobalChunk: Int32
    var peaksLen: UInt32
}

/// Renderer orientation. Vertical is the Performance-mode default
/// (PRD §9.1, time → y, playhead 25 % from the top); horizontal is
/// Prep mode (M10.8, time → x, playhead 25 % from the left).
public enum WaveformOrientation: UInt32 {
    case vertical = 0
    case horizontal = 1
}

/// Visible palette options. Collapsed to a single Serato-faithful
/// look for the post-strip-down baseline. The enum is kept (vs.
/// removing the field entirely from the public API) so a future
/// polish phase can add variants back without churning every call
/// site that passes a `WaveformPalette` parameter through.
public enum WaveformPalette: UInt32, CaseIterable, Identifiable {
    case serato = 0

    public var id: UInt32 { rawValue }
    public var displayName: String { "Serato-faithful" }
}

/// **B-24 / M11d.5 — shared synchronization snapshot between the
/// Metal renderer and the SwiftUI beat-grid overlay.**
///
/// Two independent draw paths used to walk their own way to the
/// engine for state (`engine.position`, `engine.peaksChunkDuration
/// Secs`, `engine.beatGrid`):
///
///   • The Metal renderer reads them inside `WaveformRenderer.draw`
///     from MTKView's `CADisplayLink` callback.
///   • The SwiftUI Canvas overlay reads them inside `drawBeatGrid`
///     from a TimelineView tick.
///
/// CADisplayLink and TimelineView are tied to the same display
/// refresh rate, but their *phase* inside the main-thread runloop
/// is unspecified and may alternate frame-to-frame. When they
/// alternate, the two layers end up reading `playheadSecsUnclamped`
/// at points one chunk apart in audio time, and the beat ticks
/// wobble against the waveform by ±1 chunk = ±0.5 logical pixel
/// at 60 fps on Retina. Snapping the overlay's playhead to the
/// chunk grid (the prior fix) made each layer self-consistent
/// frame-by-frame but didn't resolve the inter-layer disagreement.
///
/// This snapshot makes the renderer the sole source of truth for
/// the values both layers care about. After computing `chunkF` for
/// a Metal draw the renderer writes `lastDrawnPlayheadSecsUn
/// clamped`, `peakDurSecs`, `hasTrack`, and (on track-load
/// generation bumps) the cached `beats` / `beatsPerBar` /
/// `beatsConfidence`. The Canvas reads from the snapshot only —
/// it never calls back into the engine. Worst case the Canvas
/// renders one Metal-frame stale; that is a *constant* one-frame
/// offset, not a wobbling 0-or-1-frame offset, and 16.67 ms at
/// 60 fps is far below the visual jitter threshold.
///
/// **Why the beats are cached here too.** Every Canvas frame used
/// to call `engine.beatGrid(deckIdx:)`, which clones a `Vec<f64>`
/// of up to ~900 beat positions across the UniFFI boundary. At
/// 60 Hz that's ~280 KB/s of allocation churn on the same main
/// thread that drives the Metal pipeline. Folding the beats into
/// the snapshot collapses the FFI traffic to "once per track load"
/// (gated on the engine's peaks-generation counter) and removes
/// a noticeable contributor to the per-frame work, which the user
/// observed as the waveform "blinking/jittering a bit" on Prep-
/// mode horizontal layout.
///
/// Race safety: every read and write is `@MainActor`; the main
/// actor is single-threaded so the writes done by Metal's `draw`
/// and the reads done by SwiftUI's Canvas closure cannot
/// interleave. We deliberately do *not* `@Published` any of the
/// fields — the consumer (Canvas inside a `TimelineView`) re-runs
/// every refresh-tick on its own, so a property-wrapper-driven
/// re-render would cost a redundant pass per frame.
@MainActor
final class WaveformRenderSnapshot: ObservableObject {
    /// Continuous, sample-accurate playhead in track-seconds, as
    /// captured by the most recent `WaveformRenderer.draw` call.
    /// `0` if no draw has run yet.
    ///
    /// Holds `pos.playheadSecsUnclamped` directly — not the
    /// chunk-pair-snapped variant the renderer uses to address
    /// peak columns. The snap is an *addressing* choice (which
    /// chunk-pair the column shader reads); the *visible* playhead
    /// in the Metal output is the snap plus the continuous
    /// `subChunkOffsetNDC` slide, which together resolve to this
    /// same `pos.playheadSecsUnclamped`. Publishing the continuous
    /// value here lets the SwiftUI beat-grid overlay's
    /// `(beat - playhead) / secsPerLogicalPx` math land on the
    /// exact pixel the renderer's geometry slides to, so the
    /// grid lines and the waveform move byte-identically rather
    /// than the grid drifting in chunk-pair steps. See the
    /// snapshot-write block in `WaveformRenderer.draw` for the
    /// matched comment.
    var lastDrawnPlayheadSecsUnclamped: Double = 0
    /// Peak-chunk duration in seconds. Cadenced in **track**
    /// sample-rate frames per the engine — see
    /// `WaveformRenderer.peakChunkDurationSecs`. `0` until the
    /// first non-empty peak ingest reports a cadence.
    var peakDurSecs: Double = 0
    /// Whether the deck reports a loaded file source. Mirrors
    /// `engine.position(deckIdx:).hasTrack`. Drives the early-out
    /// in the Canvas overlay.
    var hasTrack: Bool = false
    /// Beats in track-seconds from sample 0. Refreshed when the
    /// renderer observes a peaks-generation bump (= a fresh
    /// `loadTrack`). Empty when no track is loaded or the BPM
    /// estimator returned `confidence == 0`.
    var beats: [Double] = []
    /// Beats per bar from the BPM estimator. v0 always reports
    /// `4` but a future time-signature-aware estimator may emit
    /// other values; the overlay's downbeat phase reads this
    /// rather than hard-coding 4.
    var beatsPerBar: Int = 4
    /// PRD-BEATS C2 (round 4) — explicit bar-phase scalar. The
    /// downbeat is the beat at index `i` such that
    /// `i % beatsPerBar == barPhase`. Mirrors the Rust
    /// `dub_bpm::BeatGrid::bar_phase` field. Updated on every
    /// `set the 1` tap without moving `beats[]`, so the grid
    /// lines stay locked to the audible kick while the yellow
    /// downbeat rotates with the user's tap.
    var barPhase: Int = 0
    /// `confidence > 0` ⇒ draw the grid; `confidence == 0` ⇒ the
    /// estimator didn't lock and the overlay paints nothing
    /// (B-24 spec point 4).
    var beatsConfidence: Float = 0
    /// `peaksGeneration` value at the time `beats` was refreshed.
    /// Compared against the engine's current generation on every
    /// draw; a mismatch triggers a re-fetch.
    var beatsGeneration: UInt64 = 0
}

/// 12-byte mirror of `PeakChunk` for memory-layout assertions.
/// Generated UniFFI bindings return chunks as `Data`; we treat that
/// Data as `[PeakChunk]` via `withUnsafeBytes(_:)`.
private struct PeakChunkLayout {
    var minSample: Float
    var maxSample: Float
    var rms: Float
}

/// 32-byte mirror of `BandPeakChunk`. Matches
/// `#[repr(C)] pub struct BandPeakChunk { pub rms_per_band: [f32; 8] }`.
private struct BandPeakChunkLayout {
    var b0: Float; var b1: Float; var b2: Float; var b3: Float
    var b4: Float; var b5: Float; var b6: Float; var b7: Float
}

/// Which global chunk indices one GPU ring buffer holds valid data
/// for, and what to fetch to cover a window. Pure, so it tests.
///
/// **Why this exists.** Every frame the renderer keeps a window of
/// `maxChunksIngestPerFrame` chunks around the playhead in the ring.
/// It used to re-copy the *whole* window — across the FFI, into a
/// `Data`, into the `MTLBuffer` — whenever the playhead crossed a
/// chunk. A colour-band chunk is 512 samples, ~11 ms, so that was
/// ~87 s of band data re-fetched nearly every frame to gain one new
/// chunk, and profiled in rip review it was 79 % of what the render
/// thread did (2026-09-23). A chunk's data never changes within one
/// source — a new source bumps the peaks generation, which clears
/// every coverage — so the only chunks worth fetching are the ones
/// the buffer has not got: a sliver at the leading edge in steady
/// play, the whole window after a seek.
///
/// **Why a buffer can hold more than the window.** The ring is far
/// larger than the window, so the chunks behind the playhead stay
/// valid after it moves on. Coverage grows as the union of what was
/// fetched, which makes a rewind or a scratch-back free as well. It
/// never exceeds the ring's capacity: past that, a slot would be
/// holding a different chunk than the one it is credited with, so
/// the plan falls back to fetching the window whole.
struct PeakRingCoverage: Equatable {
    /// Half-open `[lo, hi)`. Empty when `hi <= lo`.
    var lo: UInt64 = 0
    var hi: UInt64 = 0

    var isEmpty: Bool { hi <= lo }

    /// The ranges to fetch so `window` is covered, and the coverage
    /// once they have been. At most two ranges — the window can only
    /// stick out past either end of what is held.
    func plan(
        window: Range<UInt64>, capacity: UInt64
    ) -> (fetch: [Range<UInt64>], after: PeakRingCoverage) {
        guard !window.isEmpty else { return ([], self) }
        let whole = ([window], PeakRingCoverage(lo: window.lowerBound, hi: window.upperBound))
        // Nothing held, or the window is elsewhere: a seek.
        if isEmpty || window.upperBound < lo || window.lowerBound > hi {
            return whole
        }
        let union = PeakRingCoverage(lo: min(lo, window.lowerBound), hi: max(hi, window.upperBound))
        // Past the ring's capacity a slot would be credited with a
        // chunk it no longer holds.
        if union.hi - union.lo > capacity { return whole }
        var fetch: [Range<UInt64>] = []
        if window.lowerBound < lo { fetch.append(window.lowerBound..<lo) }
        if window.upperBound > hi { fetch.append(hi..<window.upperBound) }
        return (fetch, union)
    }
}

/// CPU-side mirror of `Shaders.metal`'s `BeatGridVertex`.
/// Includes the analytic-AA fields (`signedTimeAxisDistNDC`,
/// `visibleHalfNDC`); field order + types must match the Metal
/// struct exactly — the buffer is `memcpy`'d straight into
/// shared storage.
private struct BeatGridVertexLayout {
    var position: SIMD2<Float>
    var color: SIMD4<Float>
    /// Signed distance from the line's time-axis centre, in NDC.
    /// Set by `appendCrossAxisStrip` to ±`quadHalfNDC` depending
    /// on whether this vertex is on the leading or trailing edge.
    var signedTimeAxisDistNDC: Float
    /// Half the *visible* line width in NDC. Same for all 4
    /// vertices of a quad. The fragment shader uses this with
    /// `fwidth` to compute a 1-pixel anti-aliased fade.
    var visibleHalfNDC: Float
}

/// The pitch the time axis is drawn at: the fader's, and not the hand's.
///
/// The axis is in room seconds, so it has to know how fast the record
/// runs. Three rules have picked that speed:
///
/// - *The held pitch* (to 2026-09-23) moved once the platter had been
///   still for a third of a second: a −8 → +8 sweep scrolled at the old
///   scale and then jumped into the new one.
/// - *The platter, live* (to 2026-12-22) followed the sweep, and every
///   brake at the spindle with it. A brake of 3 % for two seconds moves
///   the beat 60 ms; the stretch alone moved a line two seconds ahead
///   another 60 ms the same way and took it back on release, so a DJ
///   matching two strips by eye saw more correction than they had made.
/// - *This one* follows a slow change and holds the scale through a quick
///   one, until the speed is back or has settled somewhere else. Then it
///   glides. While it holds, the picture says where the beats will fall
///   when the hand lets go.
///
/// **What parts them is how still the speed sits afterwards.** How fast
/// it changes does not: a brake and a fader thrown to a new tempo both
/// run at 10–30 %/s. But a finger dragging on a platter does not hold it
/// inside ±0.35 % for a second, and a fader does. On the first set (23
/// hand nudges, 31 fader moves) see `docs/history/CURRENT.md`.
///
/// STOP, START, a scratch and a needle in the air are quick, out of the
/// band, or no reading at all, so they hold the scale the same way.
struct PlatterAxisFollower {
    /// A turntable fader's widest range; past it is a hand on the record.
    static let band: Double = 50
    /// Pitch-% a second. Slower than this is followed as it goes.
    static let followSlew: Double = 3
    /// How far behind the platter the axis follows: long enough for the
    /// start of a brake to show its speed before it reaches the picture.
    static let lagSecs: Double = 0.3
    /// What one reading may stray from the next on a steady record.
    static let jitter: Double = 1.2
    /// A new speed is the fader's once it has sat this long…
    static let settleSecs: Double = 1
    /// …inside plus or minus this much.
    static let settleWithin: Double = 0.35
    /// This near the scale already drawn, the hand has let go.
    static let backWithin: Double = 0.4
    static let glideSecs: Double = 0.2
    /// The fastest the picture rescales, pitch-% a second.
    static let maxGlide: Double = 40

    /// Readings are averaged into slices, so the rule sees the same
    /// history at 60 frames a second and at 120.
    private static let sliceSecs: Double = 0.025
    private static let lagSlices = Int((lagSecs / sliceSecs).rounded())
    private static let settleSlices = Int((settleSecs / sliceSecs).rounded())
    /// The slices a speed is read off at either end of the lag.
    private static let edge = 3

    private(set) var axisPitch: Double = 0
    private var target: Double = 0
    private var holding = true
    /// Newest at `head - 1`; `nil` = not a tempo (stopped or out of
    /// band). A fixed ring — this runs on the render thread.
    private var slices = [Double?](repeating: nil, count: settleSlices)
    private var head = 0
    private var sliceSum: Double = 0
    private var sliceTime: Double = 0
    private var sliceIsATempo = true

    mutating func step(livePitch: Double?, dt: Double) -> Double {
        let dt = min(max(dt.isFinite ? dt : 0, 0), 0.1)
        if let live = livePitch, live.isFinite, abs(live) <= Self.band {
            sliceSum += live * dt
        } else {
            sliceIsATempo = false
        }
        sliceTime += dt
        if sliceTime >= Self.sliceSecs {
            slices[head] = sliceIsATempo ? sliceSum / sliceTime : nil
            head = (head + 1) % slices.count
            (sliceSum, sliceTime, sliceIsATempo) = (0, 0, true)
            judge()
        }
        guard !holding else { return axisPitch }
        let eased = (target - axisPitch) * (1 - exp(-dt / Self.glideSecs))
        let cap = Self.maxGlide * dt
        axisPitch += min(max(eased, -cap), cap)
        return axisPitch
    }

    /// Whether the newest slice leaves the axis following or holding.
    private mutating func judge() {
        guard let recent = spread(back: 0, count: Self.lagSlices),
              let now = spread(back: 0, count: Self.edge)?.mean,
              let was = spread(back: Self.lagSlices - Self.edge, count: Self.edge)?.mean
        else {
            holding = true
            return
        }
        let slow = Self.followSlew * Self.lagSecs
        if abs(now - was) > slow || recent.high - recent.low > slow + Self.jitter {
            holding = true
        } else if holding, abs(recent.mean - axisPitch) <= Self.backWithin || hasSettled() {
            holding = false
        }
        if !holding { target = was }
    }

    /// The last `settleSecs`, a quarter at a time, all at one speed.
    private func hasSettled() -> Bool {
        let quarter = slices.count / 4
        var low = Double.infinity
        var high = -Double.infinity
        for k in 0..<4 {
            guard let mean = spread(back: k * quarter, count: quarter)?.mean else { return false }
            low = min(low, mean)
            high = max(high, mean)
        }
        return high - low <= 2 * Self.settleWithin
    }

    /// `count` slices ending `back` before the newest; `nil` if any of
    /// them was not a tempo.
    private func spread(back: Int, count: Int) -> (mean: Double, low: Double, high: Double)? {
        var sum = 0.0
        var low = Double.infinity
        var high = -Double.infinity
        for k in 1...count {
            guard let v = slices[(head - back - k + 2 * slices.count) % slices.count] else {
                return nil
            }
            sum += v
            low = min(low, v)
            high = max(high, v)
        }
        return (sum / Double(count), low, high)
    }
}

/// Lock-protected snapshot of every SwiftUI-pushed renderer
/// property (M11d.6 round 5). The main thread updates this via
/// the per-field setters at `updateNSView` time; the render
/// thread snapshots the whole struct once per draw with a single
/// lock acquisition.
struct RendererAppearance {
    var palette: WaveformPalette = .serato
    var orientation: WaveformOrientation = .vertical
    var side: DeckSide = .a
    var timeAxisZoom: Double = 1.0
    /// The rate the time axis is scaled by (1.0 = unity), putting it in
    /// *room* seconds — see `WaveformRenderer.effectiveTimeAxisZoom`.
    /// `nil` follows the fader (`PlatterAxisFollower`), which is what
    /// Performance does; Prep has no platter and passes 1.0.
    var platterRate: Double? = 1.0
    var beatGridEnabled: Bool = true

    /// A gain folded into the drawn amplitude — the deck's load gain,
    /// so the picture matches the sound.
    ///
    /// Peaks are decimated from the file's *raw* samples
    /// (`compute_offline_peaks`), while the deck plays it through
    /// `auto_gain` from the library's loudness pass. So a track
    /// mastered with headroom sounded normalised and drew at 80 % of
    /// the lane — the two were describing different signals. Serato
    /// folds its Auto Gain into the drawn waveform for the same
    /// reason.
    ///
    /// **Currently unity.** The deck pane stopped feeding the load gain
    /// at the DJ's request (2026-09-11); the lane draws the file as
    /// decoded. The plumbing stays so it is one line to turn back on.
    var displayGain: Float = 1.0
}

/// Lock-protected beat-grid cache (M11d.6 round 5). The
/// background `Task.detached` triggered by
/// `refreshBeatGridIfNeeded` publishes its result here; the
/// render thread reads it at the top of each draw. Removes the
/// pre-round-5 `MainActor.run` commit hop, which contended with
/// the main thread on every track-load / tap-to-grid commit.
struct BeatGridSnapshot {
    var beats: [Double] = []
    var bpm: Double = 0
    var beatsPerBar: Int = 4
    /// PRD-BEATS C2 (round 4) — see
    /// `WaveformRenderSnapshot.barPhase`.
    var barPhase: Int = 0
    var confidence: Float = 0
    /// `peaksGeneration` value at the time `beats` was refreshed.
    var peaksGeneration: UInt64 = 0
    /// `beatGridGeneration` value at the time `beats` was
    /// refreshed.
    var beatGridGeneration: UInt64 = 0
    /// `true` while a `Task.detached` fetch is in flight. The
    /// render thread gates `refreshBeatGridIfNeeded` on this
    /// flag, and the background task clears it on completion —
    /// keeping the state machine entirely inside the lock.
    var fetchInFlight: Bool = false
}

final class WaveformRenderer: NSObject, @unchecked Sendable {

    // MARK: Configuration

    /// Maximum broadband / band chunks copied from the engine into
    /// the GPU ring per draw call. A whole-track ingest after
    /// `reset()` was blocking scrub clicks for hundreds of ms on
    /// load / jump; the visible column only needs the neighbourhood
    /// around the playhead anyway.
    static let maxChunksIngestPerFrame: Int = 8192

    /// Power-of-two number of broadband chunks the GPU ring buffer
    /// can hold. 2^20 ≈ 23 min of audio at 48 kHz / 64-sample
    /// chunks — sized so the entire offline-decoded peak set of
    /// any realistically-long DJ track fits without head-wrap
    /// collisions during a seek back to start. Power-of-two so the
    /// shader's modulo compiles to a bitmask. **Keep in sync with
    /// the `(1048576u - 1u)` mask in `Shaders.metal`.**
    static let chunkCapacity: Int = 1_048_576

    /// Power-of-two number of band chunks. 2^17 → ~1 400 s at
    /// 48 kHz / 512-sample band chunks, matching the broadband
    /// ring's coverage.
    static let bandChunkCapacity: Int = 131_072

    /// Standard Metal "three frames in flight" CPU queue depth.
    static let maxFramesInFlight: Int = 3

    /// Amplitude scale in NDC. 0.95 leaves a small gutter so peaks
    /// don't kiss the deck-column edge.
    private static let yScale: Float = 0.95

    /// Ceiling on `displayGain`. A very quiet transfer can carry a
    /// large normalisation gain, and multiplying its noise floor up to
    /// full lane height would draw a solid block rather than a
    /// waveform. Four is about 12 dB, past which the source is the
    /// problem and no drawing fixes it.
    private static let maxDisplayGain: Float = 4.0

    /// `yScale` with the deck's load gain folded in, clamped so a
    /// hot master shrinks honestly and a quiet one cannot run away.
    private static func scaledYScale(_ gain: Float) -> Float {
        guard gain.isFinite, gain > 0 else { return yScale }
        return yScale * min(gain, maxDisplayGain)
    }

    /// Fraction of the deck column reserved for the *past* region
    /// (above the playhead per PRD §9.1).
    static let pastRegionFraction: Double = 0.25

    /// Raw broadband chunks per drawable pixel along the time axis.
    /// ~2.67 ms / px at 48 kHz / 64-sample chunks → a typical
    /// ~640 px-tall deck column shows ≈ 1.7 s of audio.
    nonisolated private static let chunksPerPixel: Double = 2.0

    /// Raw chunks aggregated into one drawn column. Set equal to
    /// `chunksPerPixel` so the geometry emits one trapezoidal
    /// slice per drawable pixel — the Mixxx-style per-pixel `max()`
    /// over a `chunksPerColumn`-sized data window happens in the
    /// vertex shader. This eliminates the sub-pixel comb pattern
    /// the un-aggregated strip produced when the raw chunk
    /// cadence is finer than 1 chunk per pixel.
    ///
    /// **Public for the B-24 beat-grid overlay** so it can mirror
    /// the renderer's exact secs-per-drawable-pixel cadence without
    /// duplicating the constant. Any zoom-level change must update
    /// both this constant *and* `pixelsPerDrawnColumn` together so
    /// the overlay's `drawBeatGrid` stays in lockstep with the
    /// Metal pipeline.
    nonisolated public static let chunksPerColumn: UInt32 = 2

    /// Peak chunks folded into one drawn column at a given zoom.
    ///
    /// Zooming out normally works by giving each drawn column *fewer*
    /// pixels — `effectivePixelsPerDrawnColumn` is `2 / zoom`. That
    /// stops at one device pixel per column: below the floor a column
    /// cannot get narrower, so asking for a narrower one draws the
    /// identical picture and the button reads as broken. Past the
    /// floor the only way to fit more audio on screen is to make each
    /// column *cover* more of it, which is what this returns.
    ///
    /// The two levers multiply, so seconds-per-pixel stays
    /// proportional to zoom across the whole ladder:
    ///
    ///     secsPerPixel = chunksPerColumn * peakDur / pixelsPerColumn
    ///
    /// Above the floor `chunksPerColumn` stays at the base 2 and the
    /// pixel axis carries the zoom. Below it the pixels are pinned at
    /// 1 and this carries the remainder: at `zoom = 4` (0.25x) that is
    /// 4 chunks in a 1 px column — twice the audio of 0.5x, which is
    /// what the rung is asking for.
    ///
    /// **Kept even.** The band-colour stabiliser snaps the playhead to
    /// a multiple of this value so a transient chunk is always paired
    /// with the same neighbour; an odd aggregation would re-pair them
    /// frame to frame and bring back the colour flicker that snap
    /// exists to prevent.
    /// **The pixels follow from this, not the other way round.** A
    /// column has to be a whole (even) number of chunks — the shader
    /// takes a per-band max over them — but its *width* is a Double
    /// and can absorb whatever is left over. So this picks the
    /// aggregation and `effectivePixelsPerDrawnColumn` divides, which
    /// makes seconds-per-pixel exactly `zoom × referenceSecsPerPixel`
    /// at every rung and every platter rate. The two used to be
    /// computed independently from the zoom and rounded separately;
    /// with the integer rungs that was exact, but once the rate folded
    /// into the zoom (2026-09-22) the rounding left the zoomed-out
    /// rungs up to 6 % off — which is the beat-spacing mismatch this
    /// whole change exists to remove, reappearing at 0.5× and 0.25×.
    /// Every canonical rung resolves to the same pair it always did.
    nonisolated public static func columnAggregation(
        timeAxisZoom: Double
    ) -> UInt32 {
        let zoom = max(0.05, timeAxisZoom)
        // A column is at least the base pair, and never narrower than
        // one drawable pixel — past that it takes more audio instead.
        let needed = max(Double(chunksPerColumn), zoom)
        let even = (needed / 2.0).rounded(.up) * 2.0
        return UInt32(max(Double(chunksPerColumn), min(even, 4096)))
    }

    /// How far past a step the zoom may sit before a held aggregation
    /// is given up.
    nonisolated public static let aggregationHold: Double = 0.06

    /// `columnAggregation`, staying on the aggregation the strip is
    /// already drawn with while the zoom is only just across a step.
    ///
    /// The steps sit at the even zooms, and `0.5×` — the default — is
    /// zoom 2.0 exactly. The zoom handed in is the DJ's times the
    /// platter's rate, so a 44.1 kHz record played at zero pitch lands
    /// on the step and every wobble of the rate re-drew the strip with
    /// columns twice or half as wide ("alternating between a wide and a
    /// narrow one", Daniel, 2026-11-22). Holding costs a column at most
    /// 6 % under one pixel, which the 4× MSAA resolves.
    nonisolated public static func columnAggregation(
        timeAxisZoom: Double, holding held: UInt32?
    ) -> UInt32 {
        let wanted = columnAggregation(timeAxisZoom: timeAxisZoom)
        guard let held, held != wanted, held >= UInt32(chunksPerColumn), held % 2 == 0
        else { return wanted }
        let zoom = max(0.05, timeAxisZoom)
        let upper = Double(held) * (1 + aggregationHold)
        let lower = Double(held) <= Double(chunksPerColumn)
            ? 0 : (Double(held) - 2) * (1 - aggregationHold)
        return zoom <= upper && zoom > lower ? held : wanted
    }

    /// How far the platter may run from the record's own speed before
    /// the strip changes how much audio a column holds: 45 on a 33 is
    /// 1.35, so nothing a pitch fader does reaches it.
    nonisolated public static let aggregationRateSpan: Double = 1.5

    /// The aggregation a strip draws with: the one its zoom asks for at
    /// the record's own speed, kept whatever the pitch fader does.
    ///
    /// A change of aggregation redraws every column twice or half as
    /// wide, which the DJ sees as the waveform turning into another
    /// one. Pitch must not cause that, so the column's *width* takes
    /// the pitch instead — down to two thirds of a pixel, which the 4×
    /// MSAA resolves. Only a platter far outside any fader's range
    /// falls back to the zoom-with-rate aggregation, held as above.
    nonisolated public static func columnAggregation(
        timeAxisZoom: Double, restZoom: Double, holding held: UInt32?
    ) -> UInt32 {
        let ratio = timeAxisZoom / max(0.05, restZoom)
        if ratio <= aggregationRateSpan, ratio >= 1 / aggregationRateSpan {
            return columnAggregation(timeAxisZoom: restZoom)
        }
        return columnAggregation(timeAxisZoom: timeAxisZoom, holding: held)
    }

    /// Drawable pixels spanned by one drawn column along the time
    /// axis. M10.5f set this to 2 (the "2× zoom-in") so each
    /// trapezoidal slice covers 2 drawable pixels and the total
    /// visible time halves to ≈ 0.93 s (≈ 2 beats at 128 BPM).
    /// Mirror of the `pixelsPerDrawnColumn` local inside
    /// `draw(in:)`; promoted to a static so the B-24 beat-grid
    /// overlay (`WaveformView.drawBeatGrid`) can derive the same
    /// secs-per-drawable-pixel cadence the Metal pipeline produces.
    /// **Keep in sync with the local in `draw(in:)`** — the local
    /// is preserved for code locality next to its consumer; this
    /// static is the public contract.
    nonisolated public static let pixelsPerDrawnColumn: Int = 2

    /// Prep-mode horizontal waveform shows 20 % more audio than the
    /// performance default (`timeAxisZoom = 1.0`). Values > 1.0
    /// divide `pixelsPerDrawnColumn` so more drawn columns fit in
    /// the same viewport.
    nonisolated public static let prepModeTimeAxisZoom: Double = 1.2

    /// Effective drawable pixels per drawn column for a given
    /// time-axis zoom. Values above 1.0 show *more* seconds, below 1.0
    /// fewer.
    ///
    /// The lower bound used to be `max(1.0, timeAxisZoom)`, from when
    /// the only caller was Prep asking for 20 % more audio. That
    /// silently discarded every zoom-*in* the new control can ask for —
    /// 0.5 and 0.7 both resolved to 1.0 and drew the same picture.
    ///
    /// The floor that remains is real: a drawn column cannot be
    /// narrower than one drawable pixel. `columnAggregation` is what
    /// enforces it — it widens the column in *chunks* once the pixels
    /// would go under one — and this just divides, so the product of
    /// the two is always the requested scale.
    nonisolated public static func effectivePixelsPerDrawnColumn(
        timeAxisZoom: Double
    ) -> Double {
        let zoom = max(0.05, timeAxisZoom)
        return Double(columnAggregation(timeAxisZoom: zoom)) / zoom
    }

    /// Default broadband samples-per-chunk emitted by `dub-peaks`'s
    /// stream tap (M9.5b). Used for the host-side gesture-→-secs
    /// helper; the actual cadence the renderer uses is captured
    /// lazily from the first non-empty FFI payload.
    nonisolated public static let defaultSamplesPerPeakChunk: UInt32 = 64

    /// 4× MSAA on the drawable. The waveform geometry is a stack of
    /// trapezoid slices with sub-pixel edge slopes at high zoom;
    /// MSAA stops them stair-stepping into a "venetian blind"
    /// pattern. 4 samples is cheap on Apple Silicon.
    nonisolated public static let sampleCount: Int = 4

    /// Audio seconds represented by one pixel along the time axis,
    /// given the engine's current sample rate. Mirror of the
    /// renderer's `chunksPerPixel × samplesPerPeakChunk / sampleRate`
    /// formula so a click-scrub gesture lands on the same chunk
    /// the user clicked.
    nonisolated public static func secsPerPixel(
        sampleRate: UInt32,
        samplesPerPeakChunk: UInt32 = defaultSamplesPerPeakChunk
    ) -> Double {
        let sr = max(1.0, Double(sampleRate))
        return chunksPerPixel * Double(samplesPerPeakChunk) / sr
    }

    /// Room-seconds per drawable pixel at `timeAxisZoom == 1` — the
    /// axis both decks share. It is the cadence the renderer has
    /// always drawn a 44.1 kHz track at unity pitch with (one 64-sample
    /// chunk per pixel), kept as the anchor so that configuration looks
    /// exactly as it did.
    nonisolated public static let referenceSecsPerPixel: Double =
        Double(defaultSamplesPerPeakChunk) / 44_100.0

    /// The zoom the geometry is actually built at: the DJ's zoom,
    /// scaled so a pixel is a fixed slice of the **room's** time rather
    /// than the track's.
    ///
    /// **Why this exists.** The axis used to be laid out in chunks, and
    /// a chunk is 64 samples *of the track*. Two things fall out of
    /// that, and both were found on the rig (2026-09-22):
    ///
    /// 1. **Pitch was ignored.** Beats were drawn `60 / gridBpm` track
    ///    seconds apart whatever the platter was doing, so an 88 BPM
    ///    record pitched up to 92 still drew its beats 92/88 = 4.5 %
    ///    further apart than a 92 BPM record beside it — aligned at the
    ///    playhead, diverging away from it, which is exactly what the
    ///    DJ reported. The two strips did not scroll at the same pixel
    ///    speed when beatmatched either, which is the premise PRD §9.4
    ///    rests the phase meter on.
    /// 2. **Sample rate leaked into the picture.** A 64-sample chunk is
    ///    1.45 ms at 44.1 kHz and 1.33 ms at 48 kHz, both drawn one
    ///    pixel wide, so a 48 kHz file drew 8.8 % wider than a 44.1 kHz
    ///    one at the same BPM with no pitch at all.
    ///
    /// Both are the same error — a track-time axis where a room-time
    /// one belongs — and both cancel here. A pixel is
    /// `referenceSecsPerPixel × zoom` of the room; equal effective
    /// tempo ⇒ equal beat spacing, and equal scroll speed, on both
    /// decks.
    ///
    /// **`rate` is the fader, not the hand.** It comes from
    /// `PlatterAxisFollower`, never the instantaneous rate: the smoothed rate swings past ±100 % under a
    /// scratch and goes negative on a pull-back, and feeding that in
    /// would zoom the picture in and out on every cut. Clamped anyway,
    /// so a bad value degrades to a slightly wrong scale rather than a
    /// collapsed or exploded one.
    nonisolated public static func effectiveTimeAxisZoom(
        timeAxisZoom: Double,
        platterRate: Double,
        peakDurSecs: Double
    ) -> Double {
        guard peakDurSecs > 0, peakDurSecs.isFinite else { return timeAxisZoom }
        let rate = min(max(platterRate.isFinite ? platterRate : 1.0, 0.25), 4.0)
        return timeAxisZoom * rate * (referenceSecsPerPixel / peakDurSecs)
    }

    /// Byte stride between the past-region and future-region
    /// uniform slots inside one per-frame uniform buffer. The
    /// `Uniforms` struct itself is 52 bytes naturally; we round to
    /// 64 to satisfy the 32-byte `setVertexBuffer(offset:)`
    /// constant-buffer alignment Metal guarantees on every Apple
    /// GPU family.
    nonisolated public static let uniformStridePerRegion: Int = 64

    // MARK: Dependencies

    let device: MTLDevice
    private let commandQueue: MTLCommandQueue

    /// Single render pipeline: `waveformVertex` + `waveformFragment`
    /// writing straight to the MTKView's `bgra8Unorm` drawable
    /// (with MSAA resolve).
    private let waveformPipeline: MTLRenderPipelineState

    /// Alpha-blended line quads for the B-24 beat grid. Drawn in
    /// the same render pass after the waveform geometry so the
    /// ticks share the waveform's exact NDC mapping without a
    /// second SwiftUI Canvas on the main thread.
    private let beatGridPipeline: MTLRenderPipelineState

    /// Dynamic upload buffer for beat-grid tick quads (6 vertices
    /// per tick × up to a few dozen visible ticks per frame).
    ///
    /// **Triple-buffered against the in-flight semaphore.** With
    /// `maxFramesInFlight = 3` the GPU can still be reading the
    /// previous frame's grid vertices when the CPU writes the
    /// current frame's vertices into the same memory. A single
    /// shared `MTLBuffer` would let the GPU's read for frame N
    /// land on memory the CPU has already advanced to frame N+1,
    /// rendering the grid at one-frame-ahead positions for one
    /// vsync and then snapping back — visible as a forward-
    /// flash-then-snap-back jump on every grid line, every few
    /// seconds, only during playback.
    ///
    /// Each frame writes to and binds
    /// `beatGridVertexBuffers[uniformIndex]`; the semaphore
    /// guarantees the GPU has finished with that slot before the
    /// CPU touches it again. The waveform's uniform buffers and
    /// the chunks/band rings are triple-buffered for the same
    /// reason; the grid vertex buffer was the asymmetric one and
    /// the source of the residual jitter.
    private var beatGridVertexBuffers: [MTLBuffer?]
    private var beatGridVertexCapacities: [Int]

    /// Reused each frame to avoid `[BeatGridVertexLayout]` heap
    /// churn on the main thread during playback.
    private var beatGridScratchVertices: [BeatGridVertexLayout] = []

    /// Bounded queue depth via semaphore. Prevents the CPU from
    /// writing into a uniform buffer the GPU is still reading.
    private let inflightSemaphore = DispatchSemaphore(value: maxFramesInFlight)

    /// Triple-buffered uniforms — one slot per inflight frame, two
    /// regions (past + future) packed per buffer at offsets 0 and
    /// `uniformStridePerRegion`.
    private var uniformBuffers: [MTLBuffer] = []
    private var uniformIndex: Int = 0

    /// Append-only ring buffer of `PeakChunk`s. Shared storage so
    /// we memcpy directly from the FFI `Data` blob.
    ///
    /// **Triple-buffered.** One buffer per `maxFramesInFlight`
    /// slot, gated by the in-flight semaphore. Eliminates the
    /// unified-memory CPU↔GPU contention that would otherwise
    /// happen when the CPU's ingest write into the chunks ring
    /// races the GPU reading the same slots for an earlier
    /// in-flight frame.
    private let chunksBuffers: [MTLBuffer]

    /// Append-only ring buffer of `BandPeakChunk`s. Parallel to
    /// `chunksBuffers`; the vertex shader looks up the matching
    /// band chunk for each broadband instance. Same triple-buffer
    /// rationale.
    private let bandChunksBuffers: [MTLBuffer]

    // MARK: Engine binding

    private let engine: DubEngine
    private let deckIdx: UInt64

    /// Cached `peaks_len()` from the previous poll.
    private var lastSeenPeaksLen: UInt64 = 0

    /// Cached `band_peaks_len()` from the previous poll. Tracked
    /// independently because the two streams advance at different
    /// cadences (one band chunk per 8 broadband chunks).
    private var lastSeenBandPeaksLen: UInt64 = 0

    /// Cached `peaks_generation()` from the previous poll. When the
    /// engine swaps a deck's `PeakSource` (Thru → File on load,
    /// File → File on reload) this bumps; the renderer wipes its
    /// ring + cadence cache and re-ingests from chunk 0.
    private var lastSeenPeaksGeneration: UInt64 = 0

    /// Cached chunk cadences (samples per chunk). Read once on the
    /// first non-empty poll; broadband / band lookup ratio in the
    /// shader depends on these.
    ///
    /// **Unit warning**: peak chunks are originally cadenced in
    /// **track** frames (e.g. 64 frames at 44.1 kHz). When the
    /// engine SR ≠ track SR, `round(peakDurSecs × engineSR)`
    /// introduces a ~0.5 %-per-chunk systematic error that
    /// compounds over the track length. We avoid that by using
    /// `peakChunkDurationSecs` (f64, exact) directly for the
    /// cumulative `elapsed_secs → playhead_chunk` mapping. The
    /// integer fields below are kept only for the band cross-ref
    /// math, which sees small visible-region chunk indices where
    /// the rounded error stays imperceptible.
    private var samplesPerPeakChunk: UInt32 = 64
    private var samplesPerBandChunk: UInt32 = 512

    /// Real-time duration of one broadband peak chunk in seconds —
    /// the **exact** value as reported by the engine. The
    /// authoritative source for `elapsed_secs → playhead_chunk`.
    private var peakChunkDurationSecs: Double = 0.0

    /// Lock-protected snapshot of every property SwiftUI pushes
    /// in (palette, orientation, side, timeAxisZoom,
    /// beatGridEnabled). Read once per draw on the render thread
    /// via a single `withLock { $0 }` copy; written from the
    /// main thread via the per-field setters below.
    private let appearance = OSAllocatedUnfairLock(
        initialState: RendererAppearance())

    /// Lock-protected beat-grid cache. Background fetch
    /// publishes here; the draw entry reads at the top of each
    /// frame.
    private let beatGridState = OSAllocatedUnfairLock(
        initialState: BeatGridSnapshot())

    /// Lock-protected hot cue positions (track-seconds) for the
    /// deck's set CUE pads. Unlike the beat grid these don't come
    /// from the engine — they're authored in Swift (`DeckState`)
    /// and pushed in via `setHotCues`. Drawn as full-height
    /// markers in the beat-grid pass so they share the waveform's
    /// exact time→NDC mapping; they render even when the beat grid
    /// is hidden or unconfident.
    private let hotCues = OSAllocatedUnfairLock<[HotCueMarker]>(initialState: [])

    /// Active loop region (track seconds) as `(in, out)`, or `nil`
    /// when no loop is engaged. Drawn in the beat-grid pass as a
    /// translucent green band + bright edges, sharing the waveform's
    /// exact time→NDC mapping. Pushed in via `setLoopRegion`.
    private let loopRegion = OSAllocatedUnfairLock<(Double, Double)?>(initialState: nil)

    /// Where the strip stands while a sample is cut on it; `nil` follows the
    /// deck. Pushed in via `setHeld`.
    private let heldSecs = OSAllocatedUnfairLock<Double?>(initialState: nil)

    /// One-shot repaint request, set once by `WaveformView` after
    /// the render thread exists. The beat-grid fetch in
    /// `refreshBeatGridIfNeeded` is async, so the frame that
    /// *triggers* it paints the OLD grid; on a PAUSED deck nothing
    /// would repaint with the freshly-committed grid until the next
    /// Play frame. Invoking this after the fetch commits schedules
    /// exactly one more draw so "set the 1" / re-analyze shows
    /// immediately on a stopped deck. Stored behind a lock because
    /// it is read on the render thread and written on main.
    private let redrawRequest =
        OSAllocatedUnfairLock<(@Sendable () -> Void)?>(initialState: nil)

    /// Wire the paused-deck repaint hook (see `redrawRequest`).
    func setRedrawRequest(_ request: @escaping @Sendable () -> Void) {
        redrawRequest.withLock { $0 = request }
    }

    /// Countdown between `engine.beatGrid` FFI calls while
    /// analysis is still pending. Render-thread-only; no locking
    /// needed.
    private var beatGridFetchCooldown: Int = 0

    /// Frames since the last peak-source swap. Beat-grid Metal
    /// work is skipped briefly so the first post-load scrubs aren't
    /// queued behind tick vertex generation.
    private var framesSinceSourceSwap: Int = 0

    /// Which chunks each GPU buffer already holds, for this source.
    /// Per buffer because the rings are triple-buffered: what buffer 0
    /// holds says nothing about buffers 1 and 2. See
    /// `PeakRingCoverage` for why this replaced re-copying the window.
    private var broadbandCoverage: [PeakRingCoverage]
    private var bandCoverage: [PeakRingCoverage]

    // MARK: Init

    init(device: MTLDevice, engine: DubEngine, deckIdx: UInt64 = 0) throws {
        self.device = device
        self.engine = engine
        self.deckIdx = deckIdx

        guard let queue = device.makeCommandQueue() else {
            throw NSError(
                domain: "WaveformRenderer", code: 1,
                userInfo: [NSLocalizedDescriptionKey: "Metal command queue allocation failed"])
        }
        self.commandQueue = queue
        self.commandQueue.label = "dub.waveform.cmdqueue"

        let library: MTLLibrary
        do {
            library = try device.makeDefaultLibrary(bundle: Bundle.main)
        } catch {
            throw NSError(
                domain: "WaveformRenderer", code: 2,
                userInfo: [
                    NSLocalizedDescriptionKey: "Default Metal library load failed: \(error)"
                ])
        }
        guard let vertexFn = library.makeFunction(name: "waveformVertex"),
              let fragmentFn = library.makeFunction(name: "waveformFragment")
        else {
            throw NSError(
                domain: "WaveformRenderer", code: 3,
                userInfo: [
                    NSLocalizedDescriptionKey:
                        "Metal functions (waveformVertex / waveformFragment) not found in default library"
                ])
        }

        // Single pass: waveform → MTKView drawable (bgra8Unorm,
        // 4× MSAA). MTKView allocates the multisample texture
        // when its `sampleCount` matches this pipeline's
        // `rasterSampleCount` and `framebufferOnly == false`.
        let waveformDescriptor = MTLRenderPipelineDescriptor()
        waveformDescriptor.label = "dub.waveform.pipeline"
        waveformDescriptor.vertexFunction = vertexFn
        waveformDescriptor.fragmentFunction = fragmentFn
        waveformDescriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
        waveformDescriptor.colorAttachments[0].isBlendingEnabled = false
        waveformDescriptor.rasterSampleCount = WaveformRenderer.sampleCount
        self.waveformPipeline = try device.makeRenderPipelineState(
            descriptor: waveformDescriptor)

        guard let beatGridVertexFn = library.makeFunction(name: "beatGridVertex"),
              let beatGridFragmentFn = library.makeFunction(name: "beatGridFragment")
        else {
            throw NSError(
                domain: "WaveformRenderer", code: 6,
                userInfo: [
                    NSLocalizedDescriptionKey:
                        "Metal functions (beatGridVertex / beatGridFragment) not found"
                ])
        }
        let beatGridDescriptor = MTLRenderPipelineDescriptor()
        beatGridDescriptor.label = "dub.beatgrid.pipeline"
        beatGridDescriptor.vertexFunction = beatGridVertexFn
        beatGridDescriptor.fragmentFunction = beatGridFragmentFn
        beatGridDescriptor.colorAttachments[0].pixelFormat = .bgra8Unorm
        beatGridDescriptor.colorAttachments[0].isBlendingEnabled = true
        beatGridDescriptor.colorAttachments[0].rgbBlendOperation = .add
        beatGridDescriptor.colorAttachments[0].alphaBlendOperation = .add
        beatGridDescriptor.colorAttachments[0].sourceRGBBlendFactor = .sourceAlpha
        beatGridDescriptor.colorAttachments[0].destinationRGBBlendFactor = .oneMinusSourceAlpha
        beatGridDescriptor.colorAttachments[0].sourceAlphaBlendFactor = .one
        beatGridDescriptor.colorAttachments[0].destinationAlphaBlendFactor = .oneMinusSourceAlpha
        beatGridDescriptor.rasterSampleCount = WaveformRenderer.sampleCount
        self.beatGridPipeline = try device.makeRenderPipelineState(
            descriptor: beatGridDescriptor)

        // No explicit zero fill on these rings: `makeBuffer(length:options:)`
        // returns a zero-filled buffer (pinned by
        // `MetalBufferZeroFillTests`), and filling it by hand forced every
        // page of tens of megabytes in at once — ~0.5 s per strip on the
        // main thread, paid again at every SL3 connect (rig, 2026-09-23).
        let chunkBytes = WaveformRenderer.chunkCapacity * MemoryLayout<PeakChunkLayout>.stride
        var chunksList: [MTLBuffer] = []
        chunksList.reserveCapacity(WaveformRenderer.maxFramesInFlight)
        for idx in 0..<WaveformRenderer.maxFramesInFlight {
            guard let buf = device.makeBuffer(
                length: chunkBytes, options: .storageModeShared)
            else {
                throw NSError(
                    domain: "WaveformRenderer", code: 4,
                    userInfo: [
                        NSLocalizedDescriptionKey:
                            "Chunks MTLBuffer allocation failed"
                    ])
            }
            buf.label = "dub.waveform.chunks[\(idx)]"
            chunksList.append(buf)
        }
        self.chunksBuffers = chunksList

        let bandChunkBytes =
            WaveformRenderer.bandChunkCapacity * MemoryLayout<BandPeakChunkLayout>.stride
        var bandChunksList: [MTLBuffer] = []
        bandChunksList.reserveCapacity(WaveformRenderer.maxFramesInFlight)
        for idx in 0..<WaveformRenderer.maxFramesInFlight {
            guard let buf = device.makeBuffer(
                length: bandChunkBytes, options: .storageModeShared)
            else {
                throw NSError(
                    domain: "WaveformRenderer", code: 4,
                    userInfo: [
                        NSLocalizedDescriptionKey:
                            "Band chunks MTLBuffer allocation failed"
                    ])
            }
            buf.label = "dub.waveform.bandChunks[\(idx)]"
            bandChunksList.append(buf)
        }
        self.bandChunksBuffers = bandChunksList

        self.broadbandCoverage = Array(
            repeating: PeakRingCoverage(), count: WaveformRenderer.maxFramesInFlight)
        self.bandCoverage = Array(
            repeating: PeakRingCoverage(), count: WaveformRenderer.maxFramesInFlight)
        self.beatGridVertexBuffers = Array(
            repeating: nil, count: WaveformRenderer.maxFramesInFlight)
        self.beatGridVertexCapacities = Array(
            repeating: 0, count: WaveformRenderer.maxFramesInFlight)

        let uniformStride = WaveformRenderer.uniformStridePerRegion
        let uniformBytesPerBuffer = uniformStride * 2
        var uniforms: [MTLBuffer] = []
        for idx in 0..<WaveformRenderer.maxFramesInFlight {
            guard let buf = device.makeBuffer(
                length: uniformBytesPerBuffer, options: .storageModeShared)
            else {
                throw NSError(
                    domain: "WaveformRenderer", code: 5,
                    userInfo: [NSLocalizedDescriptionKey: "Uniform MTLBuffer allocation failed"])
            }
            buf.label = "dub.waveform.uniforms[\(idx)]"
            uniforms.append(buf)
        }
        self.uniformBuffers = uniforms

        super.init()
    }

    // MARK: - Thread-safe appearance setters

    /// All five setters take the appearance lock briefly. Called
    /// from the main thread by `WaveformMetalView.updateNSView`'s
    /// idempotent stamp helper, at most a few times per second.
    func setPalette(_ value: WaveformPalette) {
        appearance.withLock { $0.palette = value }
    }

    func setOrientation(_ value: WaveformOrientation) {
        appearance.withLock { $0.orientation = value }
    }

    func setSide(_ value: DeckSide) {
        appearance.withLock { $0.side = value }
    }

    /// A fixed axis rate, or `nil` to follow the platter. Pushed from
    /// `WaveformView.updateNSView`, like the zoom.
    func setPlatterRate(_ value: Double?) {
        appearance.withLock { $0.platterRate = value }
    }

    /// Render-thread state for following the platter.
    private var axisFollower = PlatterAxisFollower()
    private var axisFollowedAtNs: UInt64?
    /// The aggregation the last frame drew with (render thread).
    private var drawnAggregation: UInt32?

    /// The axis rate each deck's strip last drew with, for the mouse
    /// scrub: a pixel dragged has to be the same slice of track as the
    /// pixel drawn under it, and with a followed axis only the
    /// renderer knows that rate.
    private static let drawnAxisRates = OSAllocatedUnfairLock(
        initialState: [Double](repeating: 1.0, count: 8))

    nonisolated static func drawnAxisRate(deckIdx: UInt64) -> Double {
        drawnAxisRates.withLock { deckIdx < $0.count ? $0[Int(deckIdx)] : 1.0 }
    }

    /// Each THRU deck's tempo as the DJ is using it — heard, tapped or
    /// scaled — written by the model's poll, read on the render thread.
    /// `nil` off THRU or before a tempo is known.
    private static let thruTempos = OSAllocatedUnfairLock(
        initialState: [Double?](repeating: nil, count: 8))

    nonisolated static func setThruTempo(deckIdx: UInt64, bpm: Double?) {
        thruTempos.withLock { if deckIdx < $0.count { $0[Int(deckIdx)] = bpm } }
    }

    /// Where the DJ tapped the 1 on each THRU deck, in live-waveform
    /// seconds — written by the model's poll, read on the render thread.
    /// `nil` when nobody has tapped this record.
    private static let thruOnes = OSAllocatedUnfairLock(
        initialState: [Double?](repeating: nil, count: 8))

    nonisolated static func setThruOne(deckIdx: UInt64, waveSecs: Double?) {
        thruOnes.withLock { if deckIdx < $0.count { $0[Int(deckIdx)] = waveSecs } }
    }

    /// A THRU deck's beats, refetched a few times a second, and the tempo
    /// they were asked at. The engine follows the beat from look to look,
    /// so it is asked on a clock, not every frame — even when it found
    /// nothing, or every new onset would count as a look.
    private var thruPhase: PredictedBeats?
    /// The tapped 1 the bar was last taken from, and the bar: a beat that
    /// is a 1, kept rolling forward with the record (`PredictedBeats.roll`).
    private var thruOneTap: Double?
    private var thruBar: Double?
    private var thruPhaseBpm: Double?
    private var thruPhaseFetchedAt: CFTimeInterval = 0
    /// The last bar heard on a THRU deck, refetched with the phase.
    private var thruGhost: ThruGhost?

    /// Where a THRU deck's beats fall, for the strip to draw: the newest
    /// one and the period. `nil` with a track loaded (it has a grid), off
    /// THRU, or while the onsets do not settle on a phase — no line is
    /// better than a wrong one.
    private func thruBeats(hasTrack: Bool) -> PredictedBeats? {
        let idx = deckIdx
        guard !hasTrack,
              let bpm = Self.thruTempos.withLock({ idx < $0.count ? $0[Int(idx)] : nil }),
              bpm > 0
        else {
            thruPhase = nil
            thruPhaseBpm = nil
            thruGhost = nil
            thruOneTap = nil
            thruBar = nil
            return nil
        }
        let now = CACurrentMediaTime()
        if now - thruPhaseFetchedAt > 0.25 || thruPhaseBpm != bpm {
            thruPhaseFetchedAt = now
            thruPhaseBpm = bpm
            let found = engine.thruBeatPhase(deckIdx: deckIdx, bpm: bpm)
            thruPhase = found.found && found.periodSecs > 0
                ? PredictedBeats(lastBeatSecs: found.lastBeatSecs, periodSecs: found.periodSecs)
                : nil
            thruGhost = fetchGhost(bpm: bpm)
            let tap = Self.thruOnes.withLock { idx < $0.count ? $0[Int(idx)] : nil }
            if tap != thruOneTap {
                thruOneTap = tap
                thruBar = nil
            }
            if let phase = thruPhase, let tap {
                thruBar = thruBar.map { phase.roll(bar: $0) } ?? phase.snap(tap: tap)
            }
            thruPhase?.barSecs = thruBar
        }
        return thruPhase
    }

    /// The last bar of a THRU deck's record, plus half a second, as one
    /// amplitude per chunk. Four times a second, not per frame: a bar is
    /// ~1 500 chunks, and the copy allocates.
    private func fetchGhost(bpm: Double) -> ThruGhost? {
        let peakDur = peakChunkDurationSecs
        guard peakDur > 0 else { return nil }
        let barChunks = 4 * 60 / bpm / peakDur
        let want = UInt64((barChunks + 0.5 / peakDur).rounded(.up))
        let len = engine.peaksLen(deckIdx: deckIdx)
        guard len > want else { return nil }
        let start = len - want
        let data = engine.peaksExtend(deckIdx: deckIdx, startIdx: start, maxChunks: want)
        let stride = MemoryLayout<Float>.size * 3
        let count = data.count / stride
        guard count > 0 else { return nil }
        var amps = [Float](repeating: 0, count: count)
        data.withUnsafeBytes { (raw: UnsafeRawBufferPointer) in
            guard let base = raw.baseAddress else { return }
            for i in 0..<count {
                let p = base.advanced(by: i * stride).assumingMemoryBound(to: Float.self)
                amps[i] = max(abs(p[0]), abs(p[1]))
            }
        }
        return ThruGhost(startChunk: Double(start), amps: amps, barChunks: barChunks)
    }

    /// A THRU deck's last bar, to draw forward below the playhead: music
    /// repeats by the bar, so the bar just heard is the best cheap guess
    /// at the one coming — its kicks land where the next ones will. Not a
    /// prediction of the record, a shape to read ahead against.
    struct ThruGhost: Equatable {
        /// The chunk index `amps[0]` is.
        var startChunk: Double
        var amps: [Float]
        /// A bar, in chunks.
        var barChunks: Double

        /// The amplitude the ghost draws at `chunk` (a future one): the
        /// same place in the newest whole bar heard, the loudest of the
        /// `span` chunks from there. `nil` before a bar has been heard.
        func amplitude(atChunk chunk: Double, span: Int) -> Float? {
            guard barChunks >= 1, !amps.isEmpty else { return nil }
            let end = startChunk + Double(amps.count - span)
            var source = chunk
            if source > end {
                source -= ((source - end) / barChunks).rounded(.up) * barChunks
            }
            let i = Int((source - startChunk).rounded(.down))
            guard i >= 0, i + span <= amps.count else { return nil }
            var a: Float = 0
            for j in i..<(i + span) where amps[j] > a { a = amps[j] }
            return a
        }
    }

    /// A THRU deck's beats: one heard, and the period they repeat at.
    struct PredictedBeats: Equatable {
        var lastBeatSecs: Double
        var periodSecs: Double
        /// A beat that is a 1, once the DJ has tapped one; every fourth
        /// beat from it is drawn as a bar line.
        var barSecs: Double?

        static let beatsPerBar = 4

        /// The beat nearest a tap: the tap says which beat is the 1, the
        /// onsets say exactly where it fell — as a track's set-the-1 snaps
        /// to the kick.
        func snap(tap: Double) -> Double {
            lastBeatSecs + ((tap - lastBeatSecs) / periodSecs).rounded() * periodSecs
        }

        /// The newest 1 at or before `lastBeatSecs`, counted from `bar` in
        /// whole beats. Rolled forward on every look rather than counted
        /// from the tap, so the period's drift over a long record never
        /// adds up past a fraction of a beat.
        func roll(bar: Double) -> Double {
            let beats = Int(((lastBeatSecs - bar) / periodSecs).rounded())
            let n = Self.beatsPerBar
            let into = ((beats % n) + n) % n
            return lastBeatSecs - Double(into) * periodSecs
        }

        /// Whether the beat at `beat` is a 1.
        func isOne(_ beat: Double) -> Bool {
            guard let barSecs, periodSecs > 0 else { return false }
            let n = Self.beatsPerBar
            let k = Int(((beat - barSecs) / periodSecs).rounded())
            return ((k % n) + n) % n == 0
        }

        /// The beats inside `[start, end]`, oldest first, capped so a
        /// nonsense period can never fill the vertex buffer.
        func beats(from start: Double, to end: Double, cap: Int = 128) -> [Double] {
            guard periodSecs > 0.05, end >= start else { return [] }
            let first = ((start - lastBeatSecs) / periodSecs).rounded(.up)
            var out: [Double] = []
            var k = first
            while out.count < cap {
                let t = lastBeatSecs + k * periodSecs
                if t > end { break }
                out.append(t)
                k += 1
            }
            return out
        }
    }

    /// The axis rate for this frame: the fixed one, or the platter's
    /// followed pitch.
    private func axisRate(fixed: Double?, pos: PositionInfo, targetNs: UInt64?) -> Double {
        let rate: Double
        if let fixed {
            rate = fixed
        } else {
            var dt = 1.0 / 60.0
            if let targetNs, let last = axisFollowedAtNs, targetNs > last {
                dt = Double(targetNs - last) / 1e9
            }
            axisFollowedAtNs = targetNs
            let live = pos.isPlaying && pos.debugAdvanceRate.isFinite
                ? (pos.debugAdvanceRate - 1) * 100 : nil
            rate = 1 + axisFollower.step(livePitch: live, dt: dt) / 100
        }
        let idx = deckIdx
        Self.drawnAxisRates.withLock { if idx < $0.count { $0[Int(idx)] = rate } }
        return rate
    }

    func setTimeAxisZoom(_ value: Double) {
        appearance.withLock { $0.timeAxisZoom = value }
    }

    func setDisplayGain(_ value: Float) {
        appearance.withLock { $0.displayGain = value }
    }

    func setBeatGridEnabled(_ value: Bool) {
        appearance.withLock { $0.beatGridEnabled = value }
    }

    /// Push the deck's set hot cue positions (track-seconds, any
    /// order). Empty clears the markers. Cheap enough to call on
    /// every `updateNSView` — the render thread copies the array
    /// once per draw.
    func setHotCues(_ markers: [HotCueMarker]) {
        hotCues.withLock { $0 = markers }
    }

    /// Push the deck's active loop region (track seconds). `active ==
    /// false` clears the band. Cheap to call every `updateNSView`.
    func setLoopRegion(active: Bool, inSecs: Double, outSecs: Double) {
        loopRegion.withLock { $0 = (active && outSecs > inSecs) ? (inSecs, outSecs) : nil }
    }

    /// Stand at `secs` of the track, or follow the deck again with `nil`.
    func setHeld(_ secs: Double?) {
        heldSecs.withLock { $0 = secs }
    }

    /// Drop cached beat-grid state on source swap. GPU ring slots
    /// are overwritten on the next playhead-centred ingest — no
    /// full-buffer zero (that was ~16 MB on the main thread and
    /// caused the post-load scrub click lag).
    func reset() {
        lastSeenPeaksLen = 0
        lastSeenBandPeaksLen = 0
        lastSeenPeaksGeneration = 0
        samplesPerPeakChunk = 64
        samplesPerBandChunk = 512
        peakChunkDurationSecs = 0.0
        beatGridFetchCooldown = 0
        beatGridState.withLock { state in
            // Don't touch `fetchInFlight`: a Task that's already
            // in flight will commit on its own; clearing the flag
            // here would let `refreshBeatGridIfNeeded` race a
            // second fetch into the same cache fields.
            state.beats = []
            state.bpm = 0
            state.beatsPerBar = 4
            state.barPhase = 0
            state.confidence = 0
            state.peaksGeneration = 0
            state.beatGridGeneration = 0
        }
        framesSinceSourceSwap = 0
        // A new source: nothing any buffer holds is valid for it.
        for idx in 0..<WaveformRenderer.maxFramesInFlight {
            broadbandCoverage[idx] = PeakRingCoverage()
            bandCoverage[idx] = PeakRingCoverage()
        }
    }

    // MARK: - Off-main entry point (M11d.6 round 5)

    /// Cached multisample resolve texture. `MTKView` allocated one
    /// for us automatically; with `CAMetalLayer` we own this. The
    /// texture is recreated whenever the drawable size or sample
    /// count changes (in practice only on display migration or
    /// live resize).
    private var msaaTexture: MTLTexture?
    private var msaaTextureSize: CGSize = .zero

    // MARK: - Jitter trace (Instruments → Logging / signposts)
    //
    // Per-deck `OSLog` for the grid-jitter investigation. When no
    // Instruments subscriber is active these calls compile to a
    // single branch + `os_signpost_enabled` check; zero file I/O,
    // zero allocation. Subsystem / category match the existing
    // render-thread logger so a single Instruments filter captures
    // both.
    //
    // Capture procedure:
    //   1. Run Dub from Xcode (Debug build keeps signposts on by
    //      default; Release builds also emit them — `os_signpost`
    //      is not stripped).
    //   2. In Instruments pick the "Logging" template (or
    //      "System Trace"); set the subsystem filter to
    //      "com.klos.dub.waveform".
    //   3. Play a track long enough to reproduce the
    //      intermittent grid step. Stop the recording.
    //   4. Look at the "draw" interval markers on the timeline.
    //      Each interval carries the metadata fields (playhead,
    //      snap, eps, drawnAbove/Below, peakDur, drawableSize)
    //      via an in-interval `os_signpost(.event, ..., "data=…")`
    //      call. The frame where the grid stepped will be the
    //      one whose drawn-column counts or peakDur changed, or
    //      whose continuousChunkF / 2 just crossed an integer.
    private let traceLog = OSLog(
        subsystem: "com.klos.dub.waveform", category: "GridTrace")

    /// One render pass. Pulls peaks from the engine, advances the
    /// rings, and draws into the layer's next drawable. Called by
    /// `WaveformRenderThread.drawIfNeeded()` from a dedicated
    /// `userInteractive` queue — *not* the main thread.
    ///
    /// `nextDrawable()` can return `nil` (window hidden,
    /// minimised, or off-screen). In that case the frame is
    /// silently dropped; the next vsync tries again.
    ///
    /// `targetEngineHostTimeNs` is the upcoming-vsync display
    /// time of this frame, expressed in the same engine-relative
    /// nanosecond domain that
    /// `DubEngine.positionSnapshotAtHostTime` consumes.
    /// `WaveformRenderThread` computes it from
    /// `CVTimeStamp.hostTime` via the per-renderer
    /// `EngineHostTimeMapping`. Pass `nil` for non-vsync-driven
    /// paths (one-shot warm-up draws, generation-bump repaints
    /// of a paused deck); the renderer then falls back to
    /// reading the playhead at "right now" inside the FFI.
    ///
    /// `targetPresentSeconds` was the same vsync in
    /// `CACurrentMediaTime()` units; kept on the signature for
    /// API stability but currently unused (see the present-at-
    /// next-vsync note below the encoder).
    func drawIfPossible(
        into metalLayer: CAMetalLayer,
        drawableSize: CGSize,
        targetEngineHostTimeNs: UInt64? = nil,
        targetPresentSeconds: CFTimeInterval? = nil
    ) {
        // Never block the render queue waiting for the GPU. When
        // the GPU is busy, drop the frame; the next vsync covers
        // for it. We don't need the elaborate
        // `pendingRedraw` + completion-handler dance the old
        // main-thread path used because the display link drives
        // continuous redraws on its own schedule.
        guard inflightSemaphore.wait(timeout: .now()) != .timedOut else {
            return
        }
        // **Capture the semaphore, not `self`.** This was
        // `[weak self] in self?.inflightSemaphore.signal()`, which
        // drops the signal entirely if the renderer is gone by the
        // time the GPU's completion handler runs — and then the
        // semaphore is disposed holding fewer counts than it was
        // created with, which libdispatch traps on
        // (`_dispatch_semaphore_dispose.cold.1`, SIGILL). Tearing the
        // view down with a frame in flight is not exotic: it is what
        // `dismantleNSView` does every time a deck swaps mode or a
        // track loads and `hasSource` flips.
        //
        // `DispatchSemaphore` is a class, so capturing it strongly
        // keeps *it* alive until the last handler has signalled,
        // without keeping the renderer alive with it. The balance is
        // then guaranteed by construction rather than by lifetime.
        let semaphore = inflightSemaphore
        let releaseSemaphore: () -> Void = { semaphore.signal() }
        // `pendingRelease` is the one-way "we still own the
        // semaphore" flag. `drawImpl` flips it to `false` once it
        // hands ownership to the command buffer's completion
        // handler. Any early return below this point releases the
        // semaphore via the `defer`; the completion handler
        // releases on the success path.
        var pendingRelease = true
        defer {
            if pendingRelease {
                releaseSemaphore()
            }
        }

        let appearanceSnapshot = appearance.withLock { $0 }
        let beatsSnapshot = beatGridState.withLock { $0 }
        drawImpl(
            metalLayer: metalLayer,
            drawableSize: drawableSize,
            appearance: appearanceSnapshot,
            beats: beatsSnapshot,
            targetEngineHostTimeNs: targetEngineHostTimeNs,
            targetPresentSeconds: targetPresentSeconds,
            releaseSemaphore: releaseSemaphore,
            pendingRelease: &pendingRelease)
    }

    /// The actual draw body. Pulled out so `drawIfPossible` owns
    /// the semaphore + lock-acquisition discipline cleanly and
    /// this function can use `appearance` / `beats` as plain
    /// locals throughout.
    private func drawImpl(
        metalLayer: CAMetalLayer,
        drawableSize: CGSize,
        appearance: RendererAppearance,
        beats: BeatGridSnapshot,
        targetEngineHostTimeNs: UInt64?,
        targetPresentSeconds: CFTimeInterval?,
        releaseSemaphore: @escaping () -> Void,
        pendingRelease: inout Bool
    ) {
        // One signpost interval per draw call. `traceID` is unique
        // per call so concurrent recordings don't tangle when
        // both decks render. Emitted on every frame; the
        // sub-microsecond cost is paid only when an Instruments
        // subscriber is attached.
        let traceID = OSSignpostID(log: traceLog, object: self)
        os_signpost(.begin, log: traceLog, name: "draw",
                    signpostID: traceID,
                    "deck=%llu w=%.0f h=%.0f",
                    deckIdx, drawableSize.width, drawableSize.height)
        defer {
            os_signpost(.end, log: traceLog, name: "draw",
                        signpostID: traceID)
        }

        // 0. Detect a PeakSource swap on this deck. When the engine
        //    swaps Thru → File (drag-and-drop load) or File → File
        //    (reload) the per-deck generation counter bumps; we
        //    wipe the ring and re-ingest the new source from
        //    chunk 0. Doing this before the ingest pull is critical:
        //    the new source's chunk count is typically smaller than
        //    what we last observed from Thru, so the length-
        //    monotonicity check in `ingestNewChunks` would
        //    otherwise silently no-op and the renderer would keep
        //    drawing stale Thru capture forever.
        let currentGeneration = engine.peaksGeneration(deckIdx: deckIdx)
        let beatGridGeneration = engine.beatGridGeneration(deckIdx: deckIdx)
        if currentGeneration != lastSeenPeaksGeneration {
            reset()
            lastSeenPeaksGeneration = currentGeneration
        }
        framesSinceSourceSwap &+= 1

        // Read playhead once up front — drives playhead-centred
        // peak ingest so a post-load / post-seek scrub doesn't wait
        // for a whole-track GPU upload. Lock-free FFI: never
        // contends with main-thread engine work.
        //
        // When `targetEngineHostTimeNs` is supplied (= CVDisplay-
        // Link-driven path), extrapolate the playhead to the
        // upcoming vsync's display time rather than "right now".
        // CVDisplayLink schedules vsyncs on the panel's crystal-
        // locked refresh interval, so consecutive frames see
        // Δnow_ns exactly equal to that interval with no CPU-
        // scheduling jitter. The fallback "now" path keeps
        // generation-bump repaints and one-shots working when
        // there is no vsync to target.
        var pos: PositionInfo
        if let targetEngineHostTimeNs {
            pos = engine.positionSnapshotAtHostTime(
                deckIdx: deckIdx, hostTimeNs: targetEngineHostTimeNs)
        } else {
            pos = engine.positionSnapshot(deckIdx: deckIdx)
        }
        if let held = heldSecs.withLock({ $0 }) {
            pos.playheadSecsUnclamped = held
        }
        // A deck with no track (THRU, a rip capture) has no playhead: the
        // strip draws the newest chunk, so that is where the ring must be.
        ingestNewChunks(
            playheadSecs: pos.playheadSecsUnclamped, liveEdge: !pos.hasTrack,
            bufferIndex: uniformIndex)
        ingestNewBandChunks(
            playheadSecs: pos.playheadSecsUnclamped, liveEdge: !pos.hasTrack,
            bufferIndex: uniformIndex)

        // 2. Compute the visible window.
        //
        // Piecewise layout: the time axis is whichever drawable
        // dimension time flows along. Vertical → height; Horizontal
        // → width. The playhead lives at 25 % from the leading edge
        // (top in vertical, left in horizontal) with a past region
        // covering 25 % of the axis and a future region the
        // remaining 75 %.
        let timeAxisPixels: Int
        switch appearance.orientation {
        case .vertical:
            timeAxisPixels = max(1, Int(drawableSize.height))
        case .horizontal:
            timeAxisPixels = max(1, Int(drawableSize.width))
        }
        let pastPixels =
            max(1, Int((Double(timeAxisPixels) * WaveformRenderer.pastRegionFraction).rounded()))
        let futurePixels =
            max(0, Int((Double(timeAxisPixels)
                * (1.0 - WaveformRenderer.pastRegionFraction)).rounded()))
        // Zoom: each drawn column spans `effectivePixelsPerDrawnColumn`
        // drawable pixels along the time axis. Performance mode uses
        // the base `pixelsPerDrawnColumn` (= 2); prep mode divides
        // by `timeAxisZoom` (1.2) so ~20 % more audio is visible.
        // The axis is in room-seconds, so the deck's pitch and the
        // track's sample rate both fold into the zoom here — see
        // `effectiveTimeAxisZoom`.
        let axisZoom = Self.effectiveTimeAxisZoom(
            timeAxisZoom: appearance.timeAxisZoom,
            platterRate: axisRate(
                fixed: appearance.platterRate, pos: pos, targetNs: targetEngineHostTimeNs),
            peakDurSecs: peakChunkDurationSecs)
        // Zoom-dependent: past the one-pixel column floor this
        // grows so the column covers more audio instead.
        let restZoom = Self.effectiveTimeAxisZoom(
            timeAxisZoom: appearance.timeAxisZoom, platterRate: 1.0,
            peakDurSecs: peakChunkDurationSecs)
        let heldAgg = Self.columnAggregation(
            timeAxisZoom: axisZoom, restZoom: restZoom, holding: drawnAggregation)
        drawnAggregation = heldAgg
        let agg = Int(heldAgg)
        let pixelsPerDrawnColumn = Double(agg) / max(0.05, axisZoom)
        let drawnAbovePixels = max(
            0, Int((Double(pastPixels) / pixelsPerDrawnColumn).rounded(.down)))
        let drawnBelowPixels = max(
            0, Int((Double(futurePixels) / pixelsPerDrawnColumn).rounded(.down)))

        // Playhead chunk + chunks past it. In File mode this is
        // computed off the *unclamped* playhead seconds so a hard
        // mouse-scratch can push the playhead into the empty-groove
        // region before `t = 0` or after `t = duration_secs` and
        // the bars slide past the playhead naturally (PRD §9.6
        // "Empty-groove rendering at track edges"). The variable
        // is signed so that the ring-offset math below stays
        // well-defined on negative global chunk indices.
        let peaksLenGlobal = engine.peaksLen(deckIdx: deckIdx)
        let hasFuture = pos.hasTrack

        let playheadChunkSigned: Int64
        if hasFuture {
            if peakChunkDurationSecs > 0 {
                // **Pair-aligned chunk index.** The fragment shader
                // colours each drawn column from the per-band max
                // over `chunksPerColumn` (= 2) consecutive raw
                // chunks anchored at `chunkOffset`. `chunkOffset`
                // is derived directly from `playheadChunkSigned`
                // (via `pastFirstGlobalSigned`), so its **parity**
                // tracks `playheadChunkSigned`'s parity.
                //
                // Audio-frame cadence at 60 fps + 44.1 kHz / 64-
                // sample broadband chunks lands the playhead-chunk
                // advance around 11.4 chunks/frame on average,
                // alternating roughly 11 → 12 → 11 → 12 across
                // frames. With agg = 2 this flips the parity of
                // `chunkOffset` every other frame, which in turn
                // re-pairs every transient chunk K with `K-1` or
                // `K+1` alternately. The neighbor chunk dominates
                // the mid / high band max for that column, so a
                // sharp kick whose mid/high tails decay across
                // ±1 chunk flickers between a low+mid mix (orange/
                // yellow) and a pure low (red) at frame rate.
                //
                // The fix is to round `playheadChunkSigned` down
                // to the nearest multiple of `chunksPerColumn`.
                // The visible playhead position then advances in
                // 2-chunk steps (≈ 2.9 ms at 44.1 kHz = 2 drawable
                // px = 1 logical px on Retina, well below the
                // perceptual motion threshold at 60 fps) but each
                // transient chunk is always paired with the same
                // neighbor, so the column's band aggregate is
                // stable across frames and the colour stops
                // flickering.
                //
                // `floor` semantics (not "round to nearest even")
                // are essential: the existing chunk-ring math
                // downstream uses `floor`-style indexing too, and
                // the empty-groove negative-chunk path (PRD §9.6)
                // relies on the unchanged floor monotonicity.
                let chunkFRaw =
                    (pos.playheadSecsUnclamped / peakChunkDurationSecs).rounded(.down)
                let aggD = Double(agg)
                let chunkFSnapped = (chunkFRaw / aggD).rounded(.down) * aggD
                playheadChunkSigned = Int64(max(-Double(Int64.max / 2),
                                                min(Double(Int64.max / 2), chunkFSnapped)))
            } else {
                playheadChunkSigned = peaksLenGlobal == 0 ? 0 : Int64(peaksLenGlobal &- 1)
            }
        } else {
            playheadChunkSigned = peaksLenGlobal == 0 ? 0 : Int64(peaksLenGlobal &- 1)
        }

        // The off-main render thread cannot safely write to a
        // `@MainActor`-isolated `ObservableObject` without a
        // `DispatchQueue.main.async` hop that would re-couple us
        // to the main thread, so the renderer does not publish
        // into `WaveformRenderSnapshot` from inside `draw`. If
        // the SwiftUI grid overlay is ever re-enabled, the writer
        // will be a throttled main-thread hop driven by a
        // per-renderer atomic generation, not the hot draw path.
        if appearance.beatGridEnabled {
            refreshBeatGridIfNeeded(
                peaksGeneration: currentGeneration,
                beatGridGeneration: beatGridGeneration,
                hasTrack: pos.hasTrack)
        }

        // Legacy unsigned variant for code paths that only ever
        // address inside `[0, peaksLen)` (e.g. the
        // chunksAvailableBehind / Ahead fall-back). Clamped here
        // so the legacy paths never see a negative chunk index.
        let playheadChunkClamped: UInt64
        if playheadChunkSigned <= 0 {
            playheadChunkClamped = 0
        } else if UInt64(playheadChunkSigned) >= peaksLenGlobal && peaksLenGlobal > 0 {
            playheadChunkClamped = peaksLenGlobal &- 1
        } else {
            playheadChunkClamped = UInt64(playheadChunkSigned)
        }

        let chunksAvailableBehind: Int
        let chunksAvailableAhead: Int
        if peaksLenGlobal == 0 {
            chunksAvailableBehind = 0
            chunksAvailableAhead = 0
        } else {
            chunksAvailableBehind =
                min(Int(playheadChunkClamped) + 1, WaveformRenderer.chunkCapacity)
            if hasFuture {
                chunksAvailableAhead = min(
                    Int(peaksLenGlobal &- 1 &- playheadChunkClamped),
                    WaveformRenderer.chunkCapacity)
            } else {
                chunksAvailableAhead = 0
            }
        }

        // Empty groove (PRD §9.6): the past and future regions draw
        // their full pixel extent however close the playhead is to a
        // track edge — and past it — so the lead-in before a track's
        // first frame and the run-out after its last scroll by like a
        // real platter's, and the regions never collapse. The columns
        // off the track are silence because the shader says so
        // (`WaveformUniforms.firstGlobalChunk` / `peaksLen`), not
        // because their ring slots happen to be zero: `reset()` does not
        // clear the ring, and those slots keep the last source's peaks.
        // That also frees this of the ring's size — a track longer than
        // the ring (~25 min) used to fall back to collapsing at its
        // edges rather than risk a wrapped column drawing real data.
        let drawnAboveFull = max(0, drawnAbovePixels)
        let drawnBelowFull = max(0, drawnBelowPixels)
        let zeroPadFits = hasFuture && peaksLenGlobal > 0

        let drawnAbove: Int
        let drawnBelow: Int
        if zeroPadFits {
            drawnAbove = drawnAboveFull
            drawnBelow = drawnBelowFull
        } else {
            drawnAbove = max(0, min(drawnAbovePixels, chunksAvailableBehind / agg))
            drawnBelow = max(0, min(drawnBelowPixels, chunksAvailableAhead / agg))
        }
        // Raw chunk count behind the playhead — needed to derive
        // the past region's `chunkOffset`. The future region starts
        // at `playheadChunk + 1` regardless of aggregation, so no
        // analogous quantity is needed there.
        let rawAbove = drawnAbove * agg
        let hasContent = peaksLenGlobal > 0 && (drawnAbove + drawnBelow) > 0

        // Acquire next drawable + manually build the render-pass
        // descriptor. `CAMetalLayer` (unlike `MTKView`) doesn't
        // pre-build either, so we own the MSAA texture and the
        // attachment configuration here.
        guard let drawable = metalLayer.nextDrawable() else {
            // Hidden / minimised window. Drop this frame.
            return
        }
        let msaaTex = ensureMSAATexture(matching: drawable.texture)
        let passDescriptor = MTLRenderPassDescriptor()
        passDescriptor.colorAttachments[0].clearColor = MTLClearColor(
            red: Double(Self.laneClearRGB.x),
            green: Double(Self.laneClearRGB.y),
            blue: Double(Self.laneClearRGB.z),
            alpha: 1.0)
        passDescriptor.colorAttachments[0].loadAction = .clear
        if let msaaTex {
            passDescriptor.colorAttachments[0].texture = msaaTex
            passDescriptor.colorAttachments[0].resolveTexture = drawable.texture
            passDescriptor.colorAttachments[0].storeAction = .multisampleResolve
        } else {
            passDescriptor.colorAttachments[0].texture = drawable.texture
            passDescriptor.colorAttachments[0].storeAction = .store
        }

        // Per-region chunk + band offsets. The shader's vertex
        // stage addresses raw chunks as `chunkOffset + chunkInWindow
        // × chunksPerColumn`, so `chunkOffset` is in *raw* units
        // here. The signed-Int64 arithmetic + Euclidean modulo keeps the
        // ring offset well-defined for negative global chunk indices
        // (playhead before the start of the file) and overshoot indices
        // (playhead past the end); what those slots hold does not
        // matter, the shader draws columns off the track as silence.
        let capacitySigned = Int64(WaveformRenderer.chunkCapacity)
        let bandCapacitySigned = Int64(WaveformRenderer.bandChunkCapacity)
        let bandPerSampleSigned = max(Int64(samplesPerBandChunk), 1)
        let samplesPerPeakSigned = Int64(samplesPerPeakChunk)

        func euclideanMod(_ value: Int64, _ modulus: Int64) -> Int {
            let raw = value % modulus
            return Int(raw < 0 ? raw + modulus : raw)
        }

        let pastFirstGlobalSigned: Int64 =
            (playheadChunkSigned &+ 1) &- Int64(rawAbove)
        let pastFirstRingOffset =
            euclideanMod(pastFirstGlobalSigned, capacitySigned)
        let futureFirstGlobalSigned: Int64 = playheadChunkSigned &+ 1
        let futureFirstRingOffset =
            euclideanMod(futureFirstGlobalSigned, capacitySigned)

        let pastFirstSampleSigned =
            pastFirstGlobalSigned &* samplesPerPeakSigned
        // Signed `/` rounds toward zero, but we need floor for the
        // band index so a negative `pastFirstSampleSigned` maps to
        // the band chunk *containing* it (the slot the ring would
        // hold if the band stream extended into negative time).
        // Without the floor adjustment we'd round toward 0 and
        // sample one slot *closer* to 0 than the broadband region
        // does, breaking the band ↔ broadband alignment by one
        // chunk on the very first column of the empty-groove
        // region.
        let pastFirstBandGlobalSigned: Int64 = {
            let q = pastFirstSampleSigned / bandPerSampleSigned
            let r = pastFirstSampleSigned % bandPerSampleSigned
            return (r < 0) ? (q - 1) : q
        }()
        let pastFirstBandRingOffset =
            euclideanMod(pastFirstBandGlobalSigned, bandCapacitySigned)
        let futureFirstSampleSigned =
            futureFirstGlobalSigned &* samplesPerPeakSigned
        let futureFirstBandGlobalSigned: Int64 = {
            let q = futureFirstSampleSigned / bandPerSampleSigned
            let r = futureFirstSampleSigned % bandPerSampleSigned
            return (r < 0) ? (q - 1) : q
        }()
        let futureFirstBandRingOffset =
            euclideanMod(futureFirstBandGlobalSigned, bandCapacitySigned)

        // Band-slot phase offset (samples) for each region. This
        // is the misalignment between the region's first peak-
        // chunk-aligned sample and its containing band chunk's
        // left edge. The shader uses it to correctly compute the
        // band slot for every column in the region (vs. only the
        // first one). See the doc comment on
        // `WaveformUniforms.bandStartPhaseSamples` for the bug
        // this closes — without this offset, columns past the
        // first internal band-chunk boundary read one band slot
        // earlier than they should, and the off-by-one alternates
        // frame-to-frame as `pastFirstSampleSigned mod
        // samplesPerBandChunk` cycles. That alternation was the
        // root cause of the per-frame colour flicker on
        // transients (e.g. purple ↔ light-blue on hats).
        //
        // Euclidean mod so negative empty-groove starts (PRD §9.6)
        // map to a positive offset inside `[0, samplesPerBandChunk)`.
        let pastBandPhase =
            euclideanMod(pastFirstSampleSigned, bandPerSampleSigned)
        let futureBandPhase =
            euclideanMod(futureFirstSampleSigned, bandPerSampleSigned)

        // Sub-chunk geometry shift. The pair-snap (above) keeps the
        // column-to-chunk-pair mapping stable across frames, which
        // means the playhead's displayed position advances in
        // integer multiples of `chunksPerColumn` peak chunks per
        // frame. On a 44.1 kHz track at 60 fps the per-frame advance
        // alternates between 10 and 12 peak chunks (5 and 6 columns,
        // ~5 and 6 logical pixels on Retina), which the eye perceives
        // as low-rate stepped motion regardless of the actual draw
        // refresh rate. The fix here is to render the data at its
        // chunk-quantized position (preserves stable colours and
        // amplitude) *and* shift the entire region's geometry by
        // the sub-chunk fraction of the continuous playhead so each
        // displayed frame lands at exactly the continuous true
        // position. See `WaveformUniforms.subChunkOffsetNDC`.
        //
        // ε is the continuous-vs-snap residual in *peak chunks*,
        // always ≥ 0 because the snap rounds down. Bounded above by
        // `chunksPerColumn`. We translate ε into NDC per region by
        // multiplying by that region's NDC-per-chunk factor; the
        // factors differ between past (0.5 NDC span) and future
        // (1.5 NDC span) but the *physical* shift in drawable pixels
        // works out the same as long as the past/future column
        // counts respect the 0.25/0.75 PRD §9.1 split.
        //
        // We use the continuous playhead (`pos.playheadSecsUn
        // clamped / peakChunkDurationSecs`) here, not any post-snap
        // value. That keeps ε in lockstep with the audio engine's
        // actual playback position so the visual scroll velocity
        // matches the audio's playback velocity exactly, even when
        // the engine's rate is non-1.0× (e.g. timecode scratch,
        // hi-tempo / lo-tempo dial). The Float cast at the end is
        // intentional — the resulting NDC offset is well within
        // single-precision range (≤ 2 NDC units worst case at very
        // narrow deck columns) and uniforms are Float-typed.
        let continuousChunkF =
            pos.playheadSecsUnclamped / peakChunkDurationSecs
        let epsChunks = max(0.0, continuousChunkF - Double(playheadChunkSigned))
        let pastChunksDenom = max(Double(drawnAbove - 1) * Double(agg), 1.0)
        let futureChunksDenom = max(Double(drawnBelow - 1) * Double(agg), 1.0)

        // Region fill fraction (see `WaveformUniforms.regionFillFrac`).
        // `drawnAbove`/`drawnBelow` are clamped at or below their pixel
        // budgets, so this is `1.0` unless the playhead is near a track
        // edge on a track too long for the empty-groove zero-pad — the
        // only case that warped. At `1.0` the scaling below and the
        // shader mapping reduce to the original full-span behaviour.
        let pastFillFrac =
            drawnAbovePixels > 0 ? Float(drawnAbove) / Float(drawnAbovePixels) : 1.0
        let futureFillFrac =
            drawnBelowPixels > 0 ? Float(drawnBelow) / Float(drawnBelowPixels) : 1.0

        // The sub-chunk slide is an NDC distance, so it must shrink in
        // step with the compressed region or the lead-in wobbles.
        let pastSubChunkOffsetNDC = Float(epsChunks * 0.5 / pastChunksDenom) * pastFillFrac
        let futureSubChunkOffsetNDC = Float(epsChunks * 1.5 / futureChunksDenom) * futureFillFrac

        // Per-frame trace event — every quantity the grid math
        // depends on, in one record. Subscribe via Instruments
        // (Logging template, subsystem `com.klos.dub.waveform`).
        // Two consecutive frames whose `drawnAbove`/`drawnBelow`
        // differ point at a layout-driven jitter; two whose
        // `peakDur` differs point at a load-track / source-swap
        // race; two whose `eps` jumps but `snap` did not point at
        // audio-thread playhead non-monotonicity.
        os_signpost(.event, log: traceLog, name: "grid",
                    signpostID: traceID,
                    """
                    playhead=%.6f pubSecs=%.6f elapsedNs=%llu rate=%.4f \
                    peakDur=%.6f contChunkF=%.4f \
                    snap=%lld eps=%.4f ndcPast=%.6f ndcFuture=%.6f \
                    drawnAbove=%d drawnBelow=%d peaksLen=%llu hasTrack=%d
                    """,
                    pos.playheadSecsUnclamped,
                    pos.debugPublishSecs,
                    pos.debugElapsedNs,
                    pos.debugAdvanceRate,
                    peakChunkDurationSecs,
                    continuousChunkF,
                    playheadChunkSigned,
                    epsChunks,
                    pastSubChunkOffsetNDC,
                    futureSubChunkOffsetNDC,
                    drawnAbove, drawnBelow,
                    peaksLenGlobal,
                    pos.hasTrack ? 1 : 0)

        #if DEBUG
        // The same frame for `dub draw-check`, when Dub was started with
        // `DUB_DRAW_LOG` (see `DrawLog`). Vsync-driven frames only: the
        // one-off warm-up draws have no target time on the engine clock.
        if let drawLog = DrawLog.shared, let targetNs = targetEngineHostTimeNs {
            let secsPerPixel = peakChunkDurationSecs * max(0.05, axisZoom)
            var nextBeatPixels = Double.nan
            if beats.confidence > 0, !beats.beats.isEmpty, secsPerPixel > 0 {
                let i = Self.firstBeatIndex(in: beats.beats, atOrAfter: pos.playheadSecsUnclamped)
                if i < beats.beats.count {
                    nextBeatPixels = (beats.beats[i] - pos.playheadSecsUnclamped) / secsPerPixel
                }
            }
            drawLog.record(
                deck: deckIdx, targetNs: targetNs, hasTrack: pos.hasTrack,
                playheadSecs: pos.playheadSecsUnclamped, rate: pos.debugAdvanceRate,
                secsPerPixel: secsPerPixel, aggregation: agg, nextBeatPixels: nextBeatPixels,
                drawnAbove: drawnAbove, drawnBelow: drawnBelow)
        }
        #endif

        // 3. Fill both region slots in the per-frame uniform buffer.
        //
        // Past draw sets `chunksAbovePlayhead = chunksAbove` (> 0).
        // Future draw sets `chunksAbovePlayhead = 0`. The shader
        // picks the right time-axis mapping from this flag.
        let pastUniforms = WaveformUniforms(
            chunkOffset: UInt32(pastFirstRingOffset),
            chunksVisible: UInt32(drawnAbove),
            chunksAbovePlayhead: UInt32(drawnAbove),
            yScale: WaveformRenderer.scaledYScale(appearance.displayGain),
            samplesPerPeakChunk: samplesPerPeakChunk,
            bandChunkOffset: UInt32(pastFirstBandRingOffset),
            samplesPerBandChunk: samplesPerBandChunk,
            bandCapacity: UInt32(WaveformRenderer.bandChunkCapacity),
            orientation: appearance.orientation.rawValue,
            chunksPerColumn: UInt32(agg),
            bandStartPhaseSamples: UInt32(pastBandPhase),
            subChunkOffsetNDC: pastSubChunkOffsetNDC,
            regionFillFrac: pastFillFrac,
            firstGlobalChunk: Int32(clamping: pastFirstGlobalSigned),
            peaksLen: UInt32(clamping: peaksLenGlobal))
        let futureUniforms = WaveformUniforms(
            chunkOffset: UInt32(futureFirstRingOffset),
            chunksVisible: UInt32(drawnBelow),
            chunksAbovePlayhead: 0,
            yScale: WaveformRenderer.scaledYScale(appearance.displayGain),
            samplesPerPeakChunk: samplesPerPeakChunk,
            bandChunkOffset: UInt32(futureFirstBandRingOffset),
            samplesPerBandChunk: samplesPerBandChunk,
            bandCapacity: UInt32(WaveformRenderer.bandChunkCapacity),
            orientation: appearance.orientation.rawValue,
            chunksPerColumn: UInt32(agg),
            bandStartPhaseSamples: UInt32(futureBandPhase),
            subChunkOffsetNDC: futureSubChunkOffsetNDC,
            regionFillFrac: futureFillFrac,
            firstGlobalChunk: Int32(clamping: futureFirstGlobalSigned),
            peaksLen: UInt32(clamping: peaksLenGlobal))
        let uniformBuffer = uniformBuffers[uniformIndex]
        let uniformStride = WaveformRenderer.uniformStridePerRegion
        let bufBase = uniformBuffer.contents()
        bufBase.withMemoryRebound(to: WaveformUniforms.self, capacity: 1) { ptr in
            ptr.pointee = pastUniforms
        }
        bufBase.advanced(by: uniformStride).withMemoryRebound(
            to: WaveformUniforms.self, capacity: 1) { ptr in
            ptr.pointee = futureUniforms
        }

        // 4. Record one render pass.
        guard let commandBuffer = commandQueue.makeCommandBuffer() else {
            return
        }
        commandBuffer.label = "dub.waveform.commandBuffer"
        commandBuffer.addCompletedHandler { _ in
            releaseSemaphore()
        }
        // Transfer ownership of the semaphore release to the
        // completion handler. Subsequent early returns no longer
        // need to call `releaseSemaphore()` from the `defer`.
        pendingRelease = false

        guard let encoder = commandBuffer.makeRenderCommandEncoder(descriptor: passDescriptor)
        else {
            return
        }
        encoder.label = "dub.waveform.pass"
        encoder.setRenderPipelineState(waveformPipeline)
        if hasContent {
            encoder.setVertexBuffer(
                chunksBuffers[uniformIndex], offset: 0, index: 1)
            encoder.setVertexBuffer(
                bandChunksBuffers[uniformIndex], offset: 0, index: 2)

            if drawnAbove > 0 {
                encoder.setVertexBuffer(uniformBuffer, offset: 0, index: 0)
                encoder.drawPrimitives(
                    type: .triangleStrip, vertexStart: 0,
                    vertexCount: 2 * drawnAbove)
            }
            if drawnBelow > 0 {
                encoder.setVertexBuffer(
                    uniformBuffer, offset: uniformStride, index: 0)
                encoder.drawPrimitives(
                    type: .triangleStrip, vertexStart: 0,
                    vertexCount: 2 * drawnBelow)
            }
        }

        // Beats and hot cues share the beat-grid pass (one pipeline,
        // one buffer, one draw). Beats are gated on the user toggle +
        // estimator confidence; cues are independent and draw whenever
        // the deck has a track. The outer gate fires if EITHER has
        // something to show.
        // A THRU deck has no grid, cues or loop; its beats are predicted
        // from what has been heard (`thruBeats`).
        let hotCueMarkers = pos.hasTrack ? hotCues.withLock { $0 } : []
        let loopBounds = pos.hasTrack ? loopRegion.withLock { $0 } : nil
        let drawBeats =
            pos.hasTrack
            && appearance.beatGridEnabled
            && beats.confidence > 0
            && !beats.beats.isEmpty
        let predicted = thruBeats(hasTrack: pos.hasTrack)
        // `pos.hasTrack` on its own too: the lead-in groove belongs to any
        // loaded track, grid or none. With nothing to draw the pass ends
        // before it touches the GPU.
        if framesSinceSourceSwap > 20,
           peakChunkDurationSecs > 0,
           drawBeats || !hotCueMarkers.isEmpty || loopBounds != nil || predicted != nil
               || pos.hasTrack
        {
            drawBeatGrid(
                encoder: encoder,
                drawableSize: drawableSize,
                appearance: appearance,
                beats: beats,
                drawBeats: drawBeats,
                hotCueMarkers: hotCueMarkers,
                loopBounds: loopBounds,
                predicted: predicted,
                ghost: predicted == nil ? nil : thruGhost,
                chunksPerColumn: agg,
                snappedChunkF: Double(playheadChunkSigned),
                drawnAbove: drawnAbove,
                // A THRU deck draws no waveform below the playhead — there
                // is nothing there yet — so `drawnBelow` is 0 and the grid
                // pass returned before drawing a line. The prediction gets
                // the region's full geometry instead (rig, 2026-11-14).
                drawnBelow: pos.hasTrack ? drawnBelow : drawnBelowFull,
                pastSubChunkOffsetNDC: pastSubChunkOffsetNDC,
                futureSubChunkOffsetNDC: pos.hasTrack ? futureSubChunkOffsetNDC : 0,
                bufferIndex: uniformIndex)
        }

        encoder.endEncoding()

        // Present at the next available vsync. We deliberately do
        // not call `present(_:atTime: targetPresentSeconds)` —
        // pinning the present time interacted badly with the
        // CVDisplayLink coalescing gate (a coalesced callback
        // advanced `inOutputTime` by two refresh periods, and
        // the pinned present then opened a doubled Δplayhead gap
        // inside a single render interval). Letting Metal choose
        // the next vsync keeps Δplayhead per displayed frame
        // equal to exactly one refresh period.
        _ = targetPresentSeconds
        commandBuffer.present(drawable)
        commandBuffer.commit()

        uniformIndex = (uniformIndex + 1) % WaveformRenderer.maxFramesInFlight
    }

    /// Lazily-allocate / re-allocate the multisample colour
    /// attachment texture used as the renderer's MSAA target. The
    /// resolved-to drawable is the layer's drawable, which is a
    /// 1-sample texture — Metal does the MSAA resolve as part of
    /// the `storeAction = .multisampleResolve` step.
    ///
    /// Returns `nil` when the device doesn't support the
    /// configured sample count for the drawable's pixel format.
    /// In that case `drawIfPossible` falls back to a 1-sample
    /// render pass; the waveform geometry stair-steps slightly
    /// but the deck remains functional.
    private func ensureMSAATexture(matching drawableTexture: MTLTexture) -> MTLTexture? {
        let sampleCount = WaveformRenderer.sampleCount
        guard sampleCount > 1 else { return nil }
        let size = CGSize(
            width: drawableTexture.width, height: drawableTexture.height)
        if let existing = msaaTexture,
           msaaTextureSize == size,
           existing.sampleCount == sampleCount,
           existing.pixelFormat == drawableTexture.pixelFormat
        {
            return existing
        }
        let desc = MTLTextureDescriptor()
        desc.textureType = .type2DMultisample
        desc.pixelFormat = drawableTexture.pixelFormat
        desc.width = drawableTexture.width
        desc.height = drawableTexture.height
        desc.sampleCount = sampleCount
        desc.usage = [.renderTarget]
        desc.storageMode = .private
        let tex = device.makeTexture(descriptor: desc)
        tex?.label = "dub.waveform.msaa"
        msaaTexture = tex
        msaaTextureSize = size
        return tex
    }

    // MARK: Ingestion

    /// Copy `[startIdx, startIdx + count)` broadband peak chunks
    /// from the engine into the GPU ring at `index % chunkCapacity`.
    /// Writes to the triple-buffered slot the caller will bind to
    /// the GPU this frame; the in-flight semaphore guarantees the
    /// slot is not concurrently read.
    @discardableResult
    private func ingestBroadbandRange(
        startIdx: UInt64, count: UInt64, bufferIndex: Int
    ) -> Int {
        guard count > 0 else { return 0 }
        // `maxChunks: count` bounds the engine to the `[startIdx,
        // startIdx + count)` window instead of `[startIdx, peaksLen)`.
        // Without it a 90-minute track re-serialises + marshals its
        // whole tail every frame near the start (the jitter bug), and
        // the single-wrap memcpy below overruns the ring once the tail
        // exceeds `chunkCapacity`.
        let data = engine.peaksExtend(
            deckIdx: deckIdx, startIdx: startIdx, maxChunks: count)
        if data.isEmpty { return 0 }

        let chunkStride = MemoryLayout<PeakChunkLayout>.stride
        guard data.count % chunkStride == 0 else { return 0 }
        let newChunkCount = min(data.count / chunkStride, Int(count))
        guard newChunkCount > 0 else { return 0 }

        let ringBytes = WaveformRenderer.chunkCapacity * chunkStride
        let dstBase = chunksBuffers[bufferIndex].contents()

        data.withUnsafeBytes { (rawSrc: UnsafeRawBufferPointer) in
            guard let srcBase = rawSrc.baseAddress else { return }
            let firstSlot = Int(startIdx % UInt64(WaveformRenderer.chunkCapacity))
            let bytesToWrite = newChunkCount * chunkStride
            let firstByteOffset = firstSlot * chunkStride

            if firstByteOffset + bytesToWrite <= ringBytes {
                memcpy(dstBase.advanced(by: firstByteOffset), srcBase, bytesToWrite)
            } else {
                let bytesBeforeWrap = ringBytes - firstByteOffset
                memcpy(dstBase.advanced(by: firstByteOffset), srcBase, bytesBeforeWrap)
                memcpy(
                    dstBase,
                    srcBase.advanced(by: bytesBeforeWrap),
                    bytesToWrite - bytesBeforeWrap)
            }
        }
        return newChunkCount
    }

    /// The chunks one frame wants in the ring: `maxChunksIngestPerFrame`
    /// of them centred on the playhead — or, for a deck with no track
    /// (`liveEdge`), the newest ones. A THRU deck's playhead stays at 0
    /// while its strip draws the latest chunk; centring on 0 left the ring
    /// holding the record's first second and the strip black from then on
    /// (rig, 2026-11-14).
    static func ingestWindow(
        playheadSecs: Double, chunkDurSecs: Double, len: UInt64, liveEdge: Bool
    ) -> Range<UInt64> {
        let budget = UInt64(maxChunksIngestPerFrame)
        if liveEdge {
            return (len > budget ? len - budget : 0)..<len
        }
        let phChunk: UInt64 = {
            guard chunkDurSecs > 0, len > 0 else { return 0 }
            let raw = (playheadSecs / chunkDurSecs).rounded(.down)
            return UInt64(max(0.0, min(Double(len - 1), raw)))
        }()
        let half = budget / 2
        let start = phChunk > half ? phChunk - half : 0
        return start..<max(start, min(len, start + budget))
    }

    /// Keep a playhead-centred window of broadband peaks in the ring.
    /// Bounded to [`maxChunksIngestPerFrame`] so load / seek / scrub
    /// stays responsive while the column scrolls. Fetches only what
    /// this buffer does not already hold — see `PeakRingCoverage`.
    private func ingestNewChunks(playheadSecs: Double, liveEdge: Bool, bufferIndex: Int) {
        let currentLen = engine.peaksLen(deckIdx: deckIdx)
        if currentLen == 0 {
            lastSeenPeaksLen = 0
            broadbandCoverage[bufferIndex] = PeakRingCoverage()
            return
        }
        if lastSeenPeaksLen == 0 {
            captureChunkCadences()
        }

        broadbandCoverage[bufferIndex] = Self.ingestDelta(
            held: broadbandCoverage[bufferIndex],
            window: Self.ingestWindow(
                playheadSecs: playheadSecs, chunkDurSecs: peakChunkDurationSecs,
                len: currentLen, liveEdge: liveEdge),
            peaksLen: currentLen,
            capacity: UInt64(WaveformRenderer.chunkCapacity)
        ) { range in
            self.ingestBroadbandRange(
                startIdx: range.lowerBound, count: UInt64(range.count),
                bufferIndex: bufferIndex)
        }
        lastSeenPeaksLen = currentLen
    }

    /// Bring one buffer's coverage up to `window`, fetching only the
    /// chunks it does not already hold. Returns the new coverage.
    ///
    /// A short fetch — the engine returned fewer chunks than asked,
    /// which a length racing a reload can do — drops the coverage to
    /// nothing rather than recording chunks that were never written;
    /// the next frame then fetches the window whole. So a wrong claim
    /// costs one full copy, never a stale picture.
    private static func ingestDelta(
        held: PeakRingCoverage,
        window: Range<UInt64>,
        peaksLen: UInt64,
        capacity: UInt64,
        fetch: (Range<UInt64>) -> Int
    ) -> PeakRingCoverage {
        // The source shrank under us without a generation bump (an
        // unload racing the poll): nothing held can be trusted.
        let start = held.hi > peaksLen ? PeakRingCoverage() : held
        let plan = start.plan(window: window, capacity: capacity)
        for range in plan.fetch where !range.isEmpty {
            if fetch(range) != range.count { return PeakRingCoverage() }
        }
        return plan.after
    }

    /// Copy `[startIdx, startIdx + count)` band peak chunks into
    /// the GPU ring at `bandChunksBuffers[bufferIndex]`. Triple-
    /// buffered, same rationale as [`ingestBroadbandRange`].
    @discardableResult
    private func ingestBandRange(
        startIdx: UInt64, count: UInt64, bufferIndex: Int
    ) -> Int {
        guard count > 0 else { return 0 }
        // Bound to the `[startIdx, startIdx + count)` window; see
        // `ingestBroadbandRange` for why the unbounded form jitters.
        let data = engine.bandPeaksExtend(
            deckIdx: deckIdx, startIdx: startIdx, maxChunks: count)
        if data.isEmpty { return 0 }

        let chunkStride = MemoryLayout<BandPeakChunkLayout>.stride
        guard data.count % chunkStride == 0 else { return 0 }
        let newChunkCount = min(data.count / chunkStride, Int(count))
        guard newChunkCount > 0 else { return 0 }

        let ringBytes = WaveformRenderer.bandChunkCapacity * chunkStride
        let dstBase = bandChunksBuffers[bufferIndex].contents()

        data.withUnsafeBytes { (rawSrc: UnsafeRawBufferPointer) in
            guard let srcBase = rawSrc.baseAddress else { return }
            let firstSlot = Int(startIdx % UInt64(WaveformRenderer.bandChunkCapacity))
            let bytesToWrite = newChunkCount * chunkStride
            let firstByteOffset = firstSlot * chunkStride

            if firstByteOffset + bytesToWrite <= ringBytes {
                memcpy(dstBase.advanced(by: firstByteOffset), srcBase, bytesToWrite)
            } else {
                let bytesBeforeWrap = ringBytes - firstByteOffset
                memcpy(dstBase.advanced(by: firstByteOffset), srcBase, bytesBeforeWrap)
                memcpy(
                    dstBase,
                    srcBase.advanced(by: bytesBeforeWrap),
                    bytesToWrite - bytesBeforeWrap)
            }
        }
        return newChunkCount
    }

    /// Playhead-centred band peak ingest; mirrors [`ingestNewChunks`].
    /// Triple-buffered against `bandChunksBuffers[bufferIndex]`.
    private func ingestNewBandChunks(playheadSecs: Double, liveEdge: Bool, bufferIndex: Int) {
        let currentLen = engine.bandPeaksLen(deckIdx: deckIdx)
        if currentLen == 0 {
            lastSeenBandPeaksLen = 0
            bandCoverage[bufferIndex] = PeakRingCoverage()
            return
        }

        let bandDur = engine.bandPeaksChunkDurationSecs(deckIdx: deckIdx)
        bandCoverage[bufferIndex] = Self.ingestDelta(
            held: bandCoverage[bufferIndex],
            window: Self.ingestWindow(
                playheadSecs: playheadSecs, chunkDurSecs: bandDur,
                len: currentLen, liveEdge: liveEdge),
            peaksLen: currentLen,
            capacity: UInt64(WaveformRenderer.bandChunkCapacity)
        ) { range in
            self.ingestBandRange(
                startIdx: range.lowerBound, count: UInt64(range.count),
                bufferIndex: bufferIndex)
        }
        lastSeenBandPeaksLen = currentLen
    }

    /// Snapshot the engine's reported broadband + band chunk cadences
    /// on the first non-empty poll. Cached so subsequent draws skip
    /// the FFI cost. Falls back to the M9 / M9.5b defaults
    /// (64 / 512) if the engine returns 0 for either accessor.
    private func captureChunkCadences() {
        let sr = engine.sampleRate()
        if sr == 0 {
            return
        }
        let srD = Double(sr)
        let peakDur = engine.peaksChunkDurationSecs(deckIdx: deckIdx)
        let bandDur = engine.bandPeaksChunkDurationSecs(deckIdx: deckIdx)
        if peakDur > 0 {
            peakChunkDurationSecs = peakDur
            let samples = Int((peakDur * srD).rounded())
            if samples > 0 {
                samplesPerPeakChunk = UInt32(samples)
            }
        }
        if bandDur > 0 {
            let samples = Int((bandDur * srD).rounded())
            if samples > 0 {
                samplesPerBandChunk = UInt32(samples)
            }
        }
    }

    // MARK: - Beat grid (B-24 Metal pass)

    /// Off-main beat-grid refresh. Called from the render thread.
    /// Reads / writes the lock-protected `beatGridState`; the
    /// detached `Task` does the FFI `beatGrid(...)` clone outside
    /// the lock and re-acquires it just to commit the result. The
    /// previous design (round 4) committed on `MainActor.run`
    /// which forced the render thread to wait on a main-thread
    /// hop and pinned every track-load commit to the SwiftUI run
    /// loop. After round 5 the commit happens on the detached
    /// task's own thread, with no main-actor hop in sight.
    private func refreshBeatGridIfNeeded(
        peaksGeneration: UInt64,
        beatGridGeneration: UInt64,
        hasTrack: Bool
    ) {
        let shouldFetch: Bool = beatGridState.withLock { state -> Bool in
            let stale =
                state.peaksGeneration != peaksGeneration
                || state.beatGridGeneration != beatGridGeneration
                || (state.confidence == 0 && hasTrack)
            guard stale, !state.fetchInFlight else { return false }
            state.fetchInFlight = true
            return true
        }
        guard shouldFetch else { return }
        let engineRef = engine
        let deckIdxLocal = deckIdx
        let observedPeaksGen = peaksGeneration
        let observedBeatGridGen = beatGridGeneration
        let stateRef = beatGridState
        let redrawRef = redrawRequest
        Task.detached(priority: .userInitiated) {
            let grid = engineRef.beatGrid(deckIdx: deckIdxLocal)
            stateRef.withLock { state in
                state.fetchInFlight = false
                state.beats = grid.beats
                state.bpm = grid.bpm
                state.beatsPerBar = max(1, Int(grid.beatsPerBar))
                state.barPhase = min(
                    max(0, Int(grid.barPhase)),
                    max(0, state.beatsPerBar - 1))
                state.confidence = grid.confidence
                state.peaksGeneration = observedPeaksGen
                state.beatGridGeneration = observedBeatGridGen
            }
            // Paused deck: the frame that kicked off this fetch drew
            // the stale grid. Schedule one more draw so the committed
            // grid shows now instead of on the next Play frame. A
            // continuously-rendering deck coalesces this into its
            // ongoing vsync loop (`requestOneShot` is a no-op while
            // a draw is in flight), so it is safe to always call.
            redrawRef.withLock { $0 }?()
        }
    }

    /// Map a beat's track-time to the same NDC the waveform vertex
    /// shader uses. Shared by the Metal tick pass; mirrors the
    /// attempt-3 formulas in `WaveformView.drawBeatGrid`.
    private static func beatTimeNDC(
        beatSecs: Double,
        peakDur: Double,
        chunksPerColumn: Double,
        snappedChunkF: Double,
        drawnAbove: Int,
        drawnBelow: Int,
        pastSubChunkOffsetNDC: Float,
        futureSubChunkOffsetNDC: Float
    ) -> Double {
        let beatChunkF = beatSecs / peakDur
        let chunksFromSnapped = beatChunkF - snappedChunkF
        // The past region's last column sits at `chunksFromSnapped =
        // 0` and the future region's first at `= chunksPerColumn`, so
        // the seam between them is at half a column. This was the
        // literal `1.0` — correct only while the aggregation was
        // pinned at 2, and half a column too early at every wider
        // zoom, which would put beats near the playhead on the wrong
        // side of the seam.
        let inFuture = chunksFromSnapped > chunksPerColumn / 2.0
        if inFuture {
            let chunkInWindow = chunksFromSnapped / chunksPerColumn
            let denom = max(Double(drawnBelow - 1), 1.0)
            let frac = chunkInWindow / denom
            return Double(0.5 - 1.5 * frac) + Double(futureSubChunkOffsetNDC)
        }
        let chunkInWindow =
            Double(drawnAbove - 1) + chunksFromSnapped / chunksPerColumn
        let denom = max(Double(drawnAbove - 1), 1.0)
        let frac = chunkInWindow / denom
        return Double(1.0 - 0.5 * frac) + Double(pastSubChunkOffsetNDC)
    }

    /// The downbeat's colour. One amber on both decks — mirror of
    /// `DubColor.controlAccent`.
    ///
    /// It used to be the deck's own tint, so the two strips drew their
    /// bar lines in different colours. A DJ lays the strips side by
    /// side precisely to compare them, and comparing is harder when the
    /// two are rendered in different palettes; deck identity is carried
    /// by the track overview beside each strip instead.
    private static func downbeatRGBA(alpha: Float) -> SIMD4<Float> {
        SIMD4(196.0 / 255.0, 145.0 / 255.0, 87.0 / 255.0, alpha)
    }

    /// Off-white used for beat ticks. Picked just below pure white
    /// (≈ `surface ramp top + 4 %`) so the ticks read as bright
    /// guides without competing with the playhead chevron's pure-
    /// white callout. Crucially, the hue is luminance-distinct
    /// from BOTH deck tints (orange and teal), so a tick remains
    /// visible against a saturated waveform in either deck.
    private static func beatTickRGBA(alpha: Float) -> SIMD4<Float> {
        SIMD4(232.0 / 255.0, 232.0 / 255.0, 232.0 / 255.0, alpha)
    }

    /// The lane's ground. Exposed because the *unloaded* pane is drawn
    /// in SwiftUI, not Metal, and has to be the same colour — a deck
    /// that changed shade when a track loaded read as two different
    /// surfaces. `DubColor.waveformLane` is the SwiftUI side of this
    /// pair and `WaveformLaneColourTests` holds them together.
    static let laneClearRGB = SIMD3<Float>(0.07, 0.07, 0.08)

    /// Hot cue marker tint — a vivid magenta-pink picked to be hue-
    /// AND luminance-distinct from both deck tints (amber, teal) and
    /// from the off-white beat ticks, so a cue line reads clearly
    /// against any waveform regardless of deck.
    static func hotCueRGBA(alpha: Float) -> SIMD4<Float> {
        SIMD4(250.0 / 255.0, 92.0 / 255.0, 158.0 / 255.0, alpha)
    }

    /// Loop region tint — the mint-green of the LOOP pads + overview
    /// band (`DubColor.loop`, 79/209/139), so the loop reads as one
    /// object across every surface, distinct from the cue magenta and
    /// both deck tints.
    private static func loopRGBA(alpha: Float) -> SIMD4<Float> {
        SIMD4(79.0 / 255.0, 209.0 / 255.0, 139.0 / 255.0, alpha)
    }

    /// First beat index with `beats[i] >= time`. Beats are sorted
    /// ascending so we can skip the prefix outside the visible
    /// window in O(log n) instead of scanning from track start
    /// every frame (which was O(n) and caused occasional pause /
    /// click lag on longer tracks).
    private static func firstBeatIndex(in beats: [Double], atOrAfter time: Double) -> Int {
        var lo = 0
        var hi = beats.count
        while lo < hi {
            let mid = (lo + hi) / 2
            if beats[mid] < time {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        return lo
    }

    /// Whether the beat at grid index `index` is a bar's 1. `index` may be
    /// negative (a beat before the grid's first, in the lead-in) or past
    /// the last: the bar phase runs on through both, so the carried-on
    /// grid keeps the track's bars. Euclidean, because Swift's `%` keeps
    /// the dividend's sign and −3 % 4 would never equal a phase.
    static func isGridDownbeat(index: Int, beatsPerBar: Int, barPhase: Int) -> Bool {
        guard beatsPerBar > 0 else { return false }
        return ((index % beatsPerBar) + beatsPerBar) % beatsPerBar == barPhase
    }

    /// The grid carried on past the music: beats before its first and
    /// after its last, at its average spacing, through the empty groove
    /// either side of the track (Daniel, 2026-12-05). Calls
    /// `body(secs, isDownbeat)` for each one inside
    /// `[visibleStart, visibleEnd]`, jumping straight to the window rather
    /// than stepping out from the grid's ends. Fewer than two beats have no
    /// spacing to carry, and a spacing under one peak chunk is not a grid;
    /// both draw nothing. Runs on the render thread every frame: the
    /// closure is non-escaping and nothing here allocates.
    static func forEachExtendedBeat(
        beats: [Double],
        beatsPerBar: Int,
        barPhase: Int,
        peakDur: Double,
        visibleStart: Double,
        visibleEnd: Double,
        _ body: (Double, Bool) -> Void
    ) {
        let count = beats.count
        guard count >= 2, peakDur > 0, let first = beats.first, let last = beats.last else {
            return
        }
        let period = (last - first) / Double(count - 1)
        guard period.isFinite, period >= peakDur, visibleEnd >= visibleStart else { return }
        // A bound on top of the window's own, so no grid can spin the
        // render thread whatever it holds.
        let cap = 4_096

        // Before the first: `first - k·period`, index `-k`.
        let beforeLo = max(1.0, ((first - visibleEnd) / period).rounded(.up))
        let beforeHi = ((first - visibleStart) / period).rounded(.down)
        if beforeHi >= beforeLo, beforeHi - beforeLo < Double(cap) {
            var k = Int(beforeLo)
            while Double(k) <= beforeHi {
                body(
                    first - Double(k) * period,
                    isGridDownbeat(index: -k, beatsPerBar: beatsPerBar, barPhase: barPhase))
                k += 1
            }
        }

        // After the last: `last + k·period`, index `count - 1 + k`.
        let afterLo = max(1.0, ((visibleStart - last) / period).rounded(.up))
        let afterHi = ((visibleEnd - last) / period).rounded(.down)
        if afterHi >= afterLo, afterHi - afterLo < Double(cap) {
            var k = Int(afterLo)
            while Double(k) <= afterHi {
                body(
                    last + Double(k) * period,
                    isGridDownbeat(
                        index: count - 1 + k, beatsPerBar: beatsPerBar, barPhase: barPhase))
                k += 1
            }
        }
    }

    /// The lead-in's run-in groove (Daniel, 2026-12-05 — option C of the
    /// three drawn up): where its hatch lines cross the strip. One line
    /// every `spacingSecs` back from the track's start, so the groove is
    /// fixed to the record and scrolls with it, as far back as the strip
    /// shows (`visibleStart`). Track time below zero is exactly the groove
    /// before the first frame, so nothing here ever lands on the music.
    /// Bounded by `maxLines`, for the render thread.
    static func forEachLeadInGrooveTime(
        visibleStart: Double,
        spacingSecs: Double,
        maxLines: Int,
        _ body: (Double) -> Void
    ) {
        guard visibleStart < 0, spacingSecs.isFinite, spacingSecs > 0, maxLines > 0 else {
            return
        }
        var k = 1
        while k <= maxLines {
            let secs = -Double(k) * spacingSecs
            if secs < visibleStart { break }
            body(secs)
            k += 1
        }
    }

    /// Time-axis / cross-axis NDC to a clip-space point. The horizontal
    /// strip mirrors time across X (`xNDC = -timeNDC`), as the waveform's
    /// vertex shader and `appendCrossAxisStrip` do.
    static func clipPoint(
        orientation: WaveformOrientation, timeNDC: Float, crossNDC: Float
    ) -> SIMD2<Float> {
        switch orientation {
        case .vertical: return SIMD2(crossNDC, timeNDC)
        case .horizontal: return SIMD2(-timeNDC, crossNDC)
        }
    }

    // Lead-in groove and carried-on grid, as drawn. By eye against the
    // mock Daniel picked; all of it is a rig call.

    /// Device pixels between groove lines along the time axis.
    private static let leadInGrooveSpacingPx: Float = 28
    /// How far each line leans along the time axis, as a fraction of the
    /// strip's width across — about 70° off the time axis, a groove's run.
    private static let leadInGrooveSlant: Float = 0.35
    private static let leadInGrooveVisibleHalfPx: Float = 0.7
    private static let leadInGrooveAlpha: Float = 0.14
    private static let leadInGrooveMaxLines = 128
    /// The carried-on grid is dimmer than the track's own: nothing plays
    /// on those beats, and the strip should not suggest otherwise.
    private static let extendedDownbeatAlpha: Float = 0.5
    private static let extendedTickAlpha: Float = 0.4

    private func drawBeatGrid(
        encoder: MTLRenderCommandEncoder,
        drawableSize: CGSize,
        appearance: RendererAppearance,
        beats: BeatGridSnapshot,
        drawBeats: Bool,
        hotCueMarkers: [HotCueMarker],
        loopBounds: (Double, Double)?,
        predicted: PredictedBeats?,
        ghost: ThruGhost?,
        chunksPerColumn: Int,
        snappedChunkF: Double,
        drawnAbove: Int,
        drawnBelow: Int,
        pastSubChunkOffsetNDC: Float,
        futureSubChunkOffsetNDC: Float,
        bufferIndex: Int
    ) {
        let peakDur = peakChunkDurationSecs
        guard peakDur > 0, drawnAbove >= 2, drawnBelow >= 2 else { return }

        // `chunksPerColumn` is the waveform's own, handed in. This used
        // to work it out again from the zoom the DJ set — but the
        // waveform works it out from that zoom *times* the platter's rate
        // and the track's sample rate (`effectiveTimeAxisZoom`), and the
        // two round to different columns as soon as the product crosses
        // a whole step: at 0.5× on a 48 kHz track, or with a steadied
        // record's rate a few percent off. The lines were then laid on a
        // scale twice the waveform's and ran across it at twice its
        // speed ("the grid goes crazy", Daniel, 2026-11-20).
        let pastFirstChunkSigned =
            Int64(snappedChunkF) + 1 - Int64(drawnAbove * chunksPerColumn)
        let futureLastChunkSigned =
            Int64(snappedChunkF) + Int64(drawnBelow * chunksPerColumn)
        let visibleStart =
            Double(pastFirstChunkSigned - Int64(chunksPerColumn)) * peakDur
        let visibleEnd =
            Double(futureLastChunkSigned + Int64(chunksPerColumn)) * peakDur

        let timeAxisPixels: Float
        switch appearance.orientation {
        case .vertical:
            timeAxisPixels = max(1, Float(drawableSize.height))
        case .horizontal:
            timeAxisPixels = max(1, Float(drawableSize.width))
        }
        // PRD-BEATS §5.1 Serato-style rendering, round 4. The
        // pre-round-3 design used deck-tinted ticks against a
        // deck-tinted waveform — same hue, so the ticks vanished
        // in busy passages. Round-3 widened them and bumped alpha;
        // still invisible because LUMINANCE matched too.
        //
        // Round-4 fixes the actual problem: contrast. Beats are
        // now bright WHITE (luminance-distinct from BOTH deck
        // tints) and mirrored across the cross axis as TWO short
        // strips — top headroom `[+beatTickInnerNDC, +1.0]` AND
        // bottom headroom `[-1.0, -beatTickInnerNDC]`. A symmetric
        // peak can no longer occlude both; the user always sees at
        // least one tick edge. Downbeats stay deck-tinted at full
        // height so deck identity remains glanceable.
        //
        // **Analytic-AA line widths.** `visibleHalfPx` is the
        // opaque-core half-width the fragment shader resolves to;
        // `quadHalfPx = visibleHalfPx + 1` gives the smoothstep
        // falloff (1 px each side, see
        // `Shaders.metal :: beatGridFragment`) rasterised
        // fragments to write into. Without the +1 px headroom the
        // fade clips on the quad's hard edge and the line reads
        // as 1 px integer-rounded jitter.
        //
        // Beat ticks: visible 1.5 px wide (= 0.75 logical on 2×
        // Retina). Bars (downbeats): visible 3.5 px wide.
        let beatVisibleHalfPx: Float = 0.75
        let barVisibleHalfPx: Float = 1.75

        // **Clip space spans 2 NDC units, not 1.** Every width here is
        // authored in device pixels, and the conversion divided by
        // `timeAxisPixels` alone — half the real ratio, since the axis
        // runs -1...+1 across that many pixels. Every grid line was
        // drawn at half its intended width: a beat tick 0.75 px
        // instead of 1.5, a bar 1.75 instead of 3.5.
        //
        // That is what made the grid flicker, and why widening or
        // recolouring the lines never fixed it — those change the
        // input to a conversion that then halves them again. At
        // 0.75 px a tick is sub-pixel, and the analytic AA in
        // `beatGridFragment` degenerates there: it computes
        // `1 - smoothstep(visibleHalf -/+ 0.5 * fwidth, dist)`, so once
        // `visibleHalf` (0.375 px) falls below `0.5 * fwidth` (0.5 px)
        // the lower edge goes negative and the line's peak alpha never
        // reaches 1. Its brightness then depends on where the centre
        // lands between fragment centres, which changes every frame as
        // the strip scrolls. The line's *position* was smooth all
        // along; its brightness was not.
        //
        // The +1 px falloff headroom was halved the same way, leaving
        // the smoothstep less than the one pixel it needs, so the fade
        // also clipped on the quad's hard edge — the exact failure the
        // shader's own comment warns about.
        let pxToNDC = 2.0 / timeAxisPixels
        let beatVisibleHalfNDC = beatVisibleHalfPx * pxToNDC
        let barVisibleHalfNDC = barVisibleHalfPx * pxToNDC
        let beatQuadHalfNDC = (beatVisibleHalfPx + 1.0) * pxToNDC
        let barQuadHalfNDC = (barVisibleHalfPx + 1.0) * pxToNDC

        beatGridScratchVertices.removeAll(keepingCapacity: true)

        // Loop region — a translucent green band over [in, out] with
        // bright edges, appended FIRST so beats + cues overlay it. Uses
        // the same time→NDC mapping as the beats; the fill is clamped to
        // the visible window so a loop longer than the window still
        // tints the whole strip without a pathologically large quad.
        if let (loopInSecs, loopOutSecs) = loopBounds {
            let inNDC = Self.beatTimeNDC(
                beatSecs: loopInSecs, peakDur: peakDur,
                chunksPerColumn: Double(chunksPerColumn), snappedChunkF: snappedChunkF,
                drawnAbove: drawnAbove, drawnBelow: drawnBelow,
                pastSubChunkOffsetNDC: pastSubChunkOffsetNDC,
                futureSubChunkOffsetNDC: futureSubChunkOffsetNDC)
            let outNDC = Self.beatTimeNDC(
                beatSecs: loopOutSecs, peakDur: peakDur,
                chunksPerColumn: Double(chunksPerColumn), snappedChunkF: snappedChunkF,
                drawnAbove: drawnAbove, drawnBelow: drawnBelow,
                pastSubChunkOffsetNDC: pastSubChunkOffsetNDC,
                futureSubChunkOffsetNDC: futureSubChunkOffsetNDC)
            let low = max(Float(min(inNDC, outNDC)), -1.05)
            let high = min(Float(max(inNDC, outNDC)), 1.05)
            if high > low {
                let onePx = pxToNDC
                Self.appendCrossAxisStrip(
                    vertices: &beatGridScratchVertices,
                    orientation: appearance.orientation,
                    timeNDC: (low + high) * 0.5,
                    quadHalfNDC: (high - low) * 0.5 + onePx,
                    visibleHalfNDC: (high - low) * 0.5,
                    color: Self.loopRGBA(alpha: 0.16),
                    crossLow: -1.0,
                    crossHigh: 1.0)
            }
            // Bright edges at the true in/out, only when on-screen. Two
            // calls, not a loop over `[in, out]`: an array literal is a
            // heap allocation on the render thread, every frame.
            let loopEdgeVisibleHalfNDC: Float = 1.25 * pxToNDC
            let loopEdgeQuadHalfNDC: Float = (1.25 + 1.0) * pxToNDC
            let inEdge = Float(inNDC)
            if inEdge >= -1.02 && inEdge <= 1.02 {
                Self.appendBeatLineQuad(
                    vertices: &beatGridScratchVertices,
                    orientation: appearance.orientation,
                    timeNDC: inEdge,
                    quadHalfNDC: loopEdgeQuadHalfNDC,
                    visibleHalfNDC: loopEdgeVisibleHalfNDC,
                    color: Self.loopRGBA(alpha: 0.95),
                    isDownbeat: true)
            }
            let outEdge = Float(outNDC)
            if outEdge >= -1.02 && outEdge <= 1.02 {
                Self.appendBeatLineQuad(
                    vertices: &beatGridScratchVertices,
                    orientation: appearance.orientation,
                    timeNDC: outEdge,
                    quadHalfNDC: loopEdgeQuadHalfNDC,
                    visibleHalfNDC: loopEdgeVisibleHalfNDC,
                    color: Self.loopRGBA(alpha: 0.95),
                    isDownbeat: true)
            }
        }

        // The lead-in's run-in groove: faint diagonal hatch over the empty
        // groove before the track's first frame, so a track loaded onto a
        // turning record reads as a record that has not reached its music
        // yet. Appended before the beats so the carried-on grid lies over
        // it. A THRU deck has no track start to lead into.
        if predicted == nil, visibleStart < 0 {
            let crossAxisPixels: Float
            switch appearance.orientation {
            case .vertical: crossAxisPixels = max(1, Float(drawableSize.width))
            case .horizontal: crossAxisPixels = max(1, Float(drawableSize.height))
            }
            let slantNDC = Self.leadInGrooveSlant * crossAxisPixels * pxToNDC
            // Seconds per time-axis NDC unit. Past and future share one
            // pixel density (25 % / 75 % of the axis for `drawnAbove` /
            // `drawnBelow` columns); the future side is read here.
            let secsPerNDC =
                Double(max(drawnBelow - 1, 1)) * Double(chunksPerColumn) * peakDur / 1.5
            let spacingSecs = Double(Self.leadInGrooveSpacingPx * pxToNDC) * secsPerNDC
            let grooveQuadHalfNDC = (Self.leadInGrooveVisibleHalfPx + 1.0) * pxToNDC
            let grooveVisibleHalfNDC = Self.leadInGrooveVisibleHalfPx * pxToNDC
            let grooveColor = Self.beatTickRGBA(alpha: Self.leadInGrooveAlpha)
            let orientation = appearance.orientation
            Self.forEachLeadInGrooveTime(
                visibleStart: visibleStart, spacingSecs: spacingSecs,
                maxLines: Self.leadInGrooveMaxLines
            ) { secs in
                let t0 = Float(
                    Self.beatTimeNDC(
                        beatSecs: secs, peakDur: peakDur,
                        chunksPerColumn: Double(chunksPerColumn), snappedChunkF: snappedChunkF,
                        drawnAbove: drawnAbove, drawnBelow: drawnBelow,
                        pastSubChunkOffsetNDC: pastSubChunkOffsetNDC,
                        futureSubChunkOffsetNDC: futureSubChunkOffsetNDC))
                // Earlier track time is larger time-axis NDC on both sides
                // of the playhead, so `+ slant` leans each line further
                // into the lead-in, away from the music.
                Self.appendDiagonalStrip(
                    vertices: &beatGridScratchVertices,
                    from: Self.clipPoint(orientation: orientation, timeNDC: t0, crossNDC: -1),
                    to: Self.clipPoint(
                        orientation: orientation, timeNDC: t0 + slantNDC, crossNDC: 1),
                    quadHalfNDC: grooveQuadHalfNDC,
                    visibleHalfNDC: grooveVisibleHalfNDC,
                    color: grooveColor)
            }
        }

        // A THRU deck's beats, from the phase its onsets settled on: dashed
        // and bright below the playhead, where the record has not played
        // yet and the line is the only thing to match the other deck to;
        // faint above it, where they sit on the kicks they were found
        // from — the check that the prediction can be trusted.
        // The ghost first, so the beat lines draw over it: the last bar,
        // repeated down the empty future region, one faint column per
        // drawn column, fading with distance.
        if let ghost {
            let columnHalfNDC = Float(0.75 / Double(max(drawnBelow - 1, 1)))
            for c in 0..<drawnBelow {
                let chunk = snappedChunkF + Double((c + 1) * chunksPerColumn)
                guard let amp = ghost.amplitude(atChunk: chunk, span: chunksPerColumn) else {
                    continue
                }
                let height = min(1, amp * appearance.displayGain)
                guard height > 0.01 else { continue }
                let timeNDC = Float(Self.beatTimeNDC(
                    beatSecs: chunk * peakDur, peakDur: peakDur,
                    chunksPerColumn: Double(chunksPerColumn), snappedChunkF: snappedChunkF,
                    drawnAbove: drawnAbove, drawnBelow: drawnBelow,
                    pastSubChunkOffsetNDC: pastSubChunkOffsetNDC,
                    futureSubChunkOffsetNDC: futureSubChunkOffsetNDC))
                let fade = 1 - Float(c) / Float(max(drawnBelow, 1))
                Self.appendCrossAxisStrip(
                    vertices: &beatGridScratchVertices,
                    orientation: appearance.orientation,
                    timeNDC: timeNDC,
                    quadHalfNDC: columnHalfNDC,
                    visibleHalfNDC: columnHalfNDC,
                    color: SIMD4(0.80, 0.82, 0.88, 0.07 + 0.23 * fade),
                    crossLow: -height,
                    crossHigh: height)
            }
        }

        if let predicted {
            let nowSecs = snappedChunkF * peakDur
            let dashes = 7
            let step = 2.0 / Float(dashes)
            for beat in predicted.beats(from: visibleStart, to: visibleEnd) {
                let timeNDC = Float(Self.beatTimeNDC(
                    beatSecs: beat, peakDur: peakDur,
                    chunksPerColumn: Double(chunksPerColumn), snappedChunkF: snappedChunkF,
                    drawnAbove: drawnAbove, drawnBelow: drawnBelow,
                    pastSubChunkOffsetNDC: pastSubChunkOffsetNDC,
                    futureSubChunkOffsetNDC: futureSubChunkOffsetNDC))
                // The tapped 1: a solid bar line, as on a track's grid.
                if predicted.isOne(beat) {
                    Self.appendBeatLineQuad(
                        vertices: &beatGridScratchVertices,
                        orientation: appearance.orientation,
                        timeNDC: timeNDC,
                        quadHalfNDC: barQuadHalfNDC,
                        visibleHalfNDC: barVisibleHalfNDC,
                        color: Self.downbeatRGBA(alpha: beat > nowSecs ? 1.0 : 0.45),
                        isDownbeat: true)
                    continue
                }
                let color = beat > nowSecs
                    ? Self.downbeatRGBA(alpha: 0.95) : Self.beatTickRGBA(alpha: 0.35)
                for d in 0..<dashes {
                    let low = -1 + Float(d) * step + step * 0.2
                    Self.appendCrossAxisStrip(
                        vertices: &beatGridScratchVertices,
                        orientation: appearance.orientation,
                        timeNDC: timeNDC,
                        quadHalfNDC: barQuadHalfNDC * 0.8,
                        visibleHalfNDC: barVisibleHalfNDC * 0.8,
                        color: color,
                        crossLow: low,
                        crossHigh: low + step * 0.6)
                }
            }
        }

        if drawBeats {
            let startIdx = Self.firstBeatIndex(in: beats.beats, atOrAfter: visibleStart)
            for idx in startIdx..<beats.beats.count {
                let beat = beats.beats[idx]
                if beat > visibleEnd { break }
                let timeNDC = Self.beatTimeNDC(
                    beatSecs: beat,
                    peakDur: peakDur,
                    chunksPerColumn: Double(chunksPerColumn),
                    snappedChunkF: snappedChunkF,
                    drawnAbove: drawnAbove,
                    drawnBelow: drawnBelow,
                    pastSubChunkOffsetNDC: pastSubChunkOffsetNDC,
                    futureSubChunkOffsetNDC: futureSubChunkOffsetNDC)
                let isDownbeat = Self.isGridDownbeat(
                    index: idx, beatsPerBar: beats.beatsPerBar, barPhase: beats.barPhase)
                if isDownbeat {
                    Self.appendBeatLineQuad(
                        vertices: &beatGridScratchVertices,
                        orientation: appearance.orientation,
                        timeNDC: Float(timeNDC),
                        quadHalfNDC: barQuadHalfNDC,
                        visibleHalfNDC: barVisibleHalfNDC,
                        color: Self.downbeatRGBA(alpha: 1.0),
                        isDownbeat: true)
                } else {
                    Self.appendMirroredBeatTick(
                        vertices: &beatGridScratchVertices,
                        orientation: appearance.orientation,
                        timeNDC: Float(timeNDC),
                        quadHalfNDC: beatQuadHalfNDC,
                        visibleHalfNDC: beatVisibleHalfNDC,
                        color: Self.beatTickRGBA(alpha: 0.88))
                }
            }

            // The grid carried on through the empty groove either side of
            // the music — the lead-in before the start, the run-out after
            // the end (Daniel, 2026-12-05). Same bars, dimmer lines.
            Self.forEachExtendedBeat(
                beats: beats.beats, beatsPerBar: beats.beatsPerBar, barPhase: beats.barPhase,
                peakDur: peakDur, visibleStart: visibleStart, visibleEnd: visibleEnd
            ) { secs, isDownbeat in
                let timeNDC = Float(
                    Self.beatTimeNDC(
                        beatSecs: secs, peakDur: peakDur,
                        chunksPerColumn: Double(chunksPerColumn), snappedChunkF: snappedChunkF,
                        drawnAbove: drawnAbove, drawnBelow: drawnBelow,
                        pastSubChunkOffsetNDC: pastSubChunkOffsetNDC,
                        futureSubChunkOffsetNDC: futureSubChunkOffsetNDC))
                if isDownbeat {
                    Self.appendBeatLineQuad(
                        vertices: &beatGridScratchVertices,
                        orientation: appearance.orientation,
                        timeNDC: timeNDC,
                        quadHalfNDC: barQuadHalfNDC,
                        visibleHalfNDC: barVisibleHalfNDC,
                        color: Self.downbeatRGBA(alpha: Self.extendedDownbeatAlpha),
                        isDownbeat: true)
                } else {
                    Self.appendMirroredBeatTick(
                        vertices: &beatGridScratchVertices,
                        orientation: appearance.orientation,
                        timeNDC: timeNDC,
                        quadHalfNDC: beatQuadHalfNDC,
                        visibleHalfNDC: beatVisibleHalfNDC,
                        color: Self.beatTickRGBA(alpha: Self.extendedTickAlpha))
                }
            }
        }

        // Hot cue markers — full-height lines, appended after the beats
        // so they sit on top within the same pass / draw call. A touch
        // wider than a downbeat (2.0 vs 1.75 px visible) so a cue reads
        // as deliberate rather than "just another bar line". Independent
        // of the beat grid: they render even when `drawBeats` is false.
        //
        // Each line carries its own colour, so a cue the DJ labelled
        // `aqua` is aqua here as well as on the pad. A mark is one
        // object; it should not change identity between the two places
        // you look at it.
        if !hotCueMarkers.isEmpty {
            // Two passes per cue, in paint order within the one draw
            // call: a dark halo, then the coloured stem over it.
            //
            // The stem alone was 4 px of colour on a waveform that is
            // itself saturated, and it washed out in a loud passage.
            // The halo gives it an edge to sit against whatever is
            // underneath, which is all it needed — a marker head at the
            // rails was tried and read as chrome bolted onto the lane.
            //
            // Each stem carries its own colour, so a cue the DJ
            // labelled `aqua` is aqua here as well as on the pad. A
            // mark is one object; it should not change identity between
            // the two places you look at it.
            let stemHalfPx: Float = 2.5
            let haloHalfPx: Float = stemHalfPx + 1.5
            for marker in hotCueMarkers
            where marker.secs.isFinite && marker.secs >= visibleStart
                && marker.secs <= visibleEnd
            {
                let timeNDC = Float(
                    Self.beatTimeNDC(
                        beatSecs: marker.secs,
                        peakDur: peakDur,
                        chunksPerColumn: Double(chunksPerColumn),
                        snappedChunkF: snappedChunkF,
                        drawnAbove: drawnAbove,
                        drawnBelow: drawnBelow,
                        pastSubChunkOffsetNDC: pastSubChunkOffsetNDC,
                        futureSubChunkOffsetNDC: futureSubChunkOffsetNDC))
                // Halo, then stem — two calls rather than a loop over a
                // literal pair, which allocated per cue per frame.
                Self.appendBeatLineQuad(
                    vertices: &beatGridScratchVertices,
                    orientation: appearance.orientation,
                    timeNDC: timeNDC,
                    quadHalfNDC: (haloHalfPx + 1.0) * pxToNDC,
                    visibleHalfNDC: haloHalfPx * pxToNDC,
                    color: SIMD4<Float>(0, 0, 0, 0.6),
                    isDownbeat: true)
                Self.appendBeatLineQuad(
                    vertices: &beatGridScratchVertices,
                    orientation: appearance.orientation,
                    timeNDC: timeNDC,
                    quadHalfNDC: (stemHalfPx + 1.0) * pxToNDC,
                    visibleHalfNDC: stemHalfPx * pxToNDC,
                    color: SIMD4(marker.rgb.x, marker.rgb.y, marker.rgb.z, 1.0),
                    isDownbeat: true)
            }
        }

        guard !beatGridScratchVertices.isEmpty else { return }

        let byteCount =
            beatGridScratchVertices.count * MemoryLayout<BeatGridVertexLayout>.stride
        if beatGridVertexBuffers[bufferIndex] == nil
            || beatGridVertexCapacities[bufferIndex] < beatGridScratchVertices.count
        {
            let newCap = max(beatGridScratchVertices.count, 256)
            let buf = device.makeBuffer(
                length: newCap * MemoryLayout<BeatGridVertexLayout>.stride,
                options: .storageModeShared)
            buf?.label = "dub.beatgrid.vertices[\(bufferIndex)]"
            beatGridVertexBuffers[bufferIndex] = buf
            beatGridVertexCapacities[bufferIndex] = newCap
        }
        guard let buffer = beatGridVertexBuffers[bufferIndex] else { return }
        beatGridScratchVertices.withUnsafeBytes { raw in
            guard let src = raw.baseAddress else { return }
            memcpy(buffer.contents(), src, byteCount)
        }

        encoder.setRenderPipelineState(beatGridPipeline)
        encoder.setVertexBuffer(buffer, offset: 0, index: 0)
        encoder.drawPrimitives(
            type: .triangle,
            vertexStart: 0,
            vertexCount: beatGridScratchVertices.count)
    }

    /// PRD-BEATS §5.1 Serato-style cross-axis ranges. A beat tick
    /// is a pair of short marks in the "headroom" at the top and
    /// bottom edges of the cross axis (mirrored — see
    /// `appendMirroredBeatTick`); a downbeat is a full-height
    /// line that cuts through the waveform. The waveform shader
    /// uses cross-axis ∈ [-1, +1] for amplitude, so each tick
    /// strip lives in the outer ~19 % of the axis (|y/x| ∈
    /// [0.62, 1.0]). Mirroring is what guarantees visibility
    /// against busy waveforms: a hot peak can occlude one side,
    /// never both. Downbeats keep the full [-1, +1] span so the
    /// bar boundary is unmistakable at a glance.
    private static let beatTickInnerNDC: Float = 0.62
    private static let beatTickOuterNDC: Float = 1.0

    /// Emit a beat tick as TWO short strips: one in the top
    /// headroom `[+beatTickInnerNDC, +beatTickOuterNDC]` and one
    /// in the bottom headroom mirrored to negative cross-axis.
    /// Even an asymmetric loud peak that fills one half of the
    /// waveform still leaves the opposite tick fully visible.
    ///
    /// `quadHalfNDC` is the geometric width of the rasterised
    /// quad on the time axis; `visibleHalfNDC` is the alpha-1
    /// core width the shader resolves to. `quadHalfNDC >
    /// visibleHalfNDC` so the shader has fade room on both
    /// edges.
    private static func appendMirroredBeatTick(
        vertices: inout [BeatGridVertexLayout],
        orientation: WaveformOrientation,
        timeNDC: Float,
        quadHalfNDC: Float,
        visibleHalfNDC: Float,
        color: SIMD4<Float>
    ) {
        appendCrossAxisStrip(
            vertices: &vertices,
            orientation: orientation,
            timeNDC: timeNDC,
            quadHalfNDC: quadHalfNDC,
            visibleHalfNDC: visibleHalfNDC,
            color: color,
            crossLow: beatTickInnerNDC,
            crossHigh: beatTickOuterNDC)
        appendCrossAxisStrip(
            vertices: &vertices,
            orientation: orientation,
            timeNDC: timeNDC,
            quadHalfNDC: quadHalfNDC,
            visibleHalfNDC: visibleHalfNDC,
            color: color,
            crossLow: -beatTickOuterNDC,
            crossHigh: -beatTickInnerNDC)
    }

    /// Append one axis-aligned tick quad (two triangles, six
    /// vertices) at `timeNDC`. Downbeats span the full amplitude
    /// axis; beat ticks span only the headroom strip
    /// (`beatTickInnerNDC ... beatTickOuterNDC`), keeping the
    /// waveform readable underneath.
    private static func appendBeatLineQuad(
        vertices: inout [BeatGridVertexLayout],
        orientation: WaveformOrientation,
        timeNDC: Float,
        quadHalfNDC: Float,
        visibleHalfNDC: Float,
        color: SIMD4<Float>,
        isDownbeat: Bool
    ) {
        let crossLow: Float = isDownbeat ? -1.0 : beatTickInnerNDC
        let crossHigh: Float = isDownbeat ? 1.0 : beatTickOuterNDC
        appendCrossAxisStrip(
            vertices: &vertices,
            orientation: orientation,
            timeNDC: timeNDC,
            quadHalfNDC: quadHalfNDC,
            visibleHalfNDC: visibleHalfNDC,
            color: color,
            crossLow: crossLow,
            crossHigh: crossHigh)
    }

    /// Emit a single axis-aligned strip quad spanning `[crossLow,
    /// crossHigh]` on the cross axis and ±`quadHalfNDC` around
    /// `timeNDC` on the time axis. Vertex windings match the
    /// existing beat-grid shader (no culling required).
    ///
    /// Each vertex carries `signedTimeAxisDistNDC` = its signed
    /// offset from the line centre on the time axis. The fragment
    /// shader (`Shaders.metal :: beatGridFragment`) reads this
    /// linearly-interpolated value and computes pixel coverage
    /// analytically, decoupling the rasterised quad's width
    /// (`quadHalfNDC`) from the visible line width
    /// (`visibleHalfNDC`).
    private static func appendCrossAxisStrip(
        vertices: inout [BeatGridVertexLayout],
        orientation: WaveformOrientation,
        timeNDC: Float,
        quadHalfNDC: Float,
        visibleHalfNDC: Float,
        color: SIMD4<Float>,
        crossLow: Float,
        crossHigh: Float
    ) {
        let neg = -quadHalfNDC
        let pos = +quadHalfNDC
        switch orientation {
        case .vertical:
            let y0 = timeNDC - quadHalfNDC
            let y1 = timeNDC + quadHalfNDC
            let x0 = crossLow
            let x1 = crossHigh
            vertices.append(.init(position: SIMD2(x0, y0), color: color,
                                  signedTimeAxisDistNDC: neg, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x1, y0), color: color,
                                  signedTimeAxisDistNDC: neg, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x0, y1), color: color,
                                  signedTimeAxisDistNDC: pos, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x1, y0), color: color,
                                  signedTimeAxisDistNDC: neg, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x1, y1), color: color,
                                  signedTimeAxisDistNDC: pos, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x0, y1), color: color,
                                  signedTimeAxisDistNDC: pos, visibleHalfNDC: visibleHalfNDC))
        case .horizontal:
            // Horizontal mode mirrors time across X via
            // `xNDC = -timeNDC` (see the waveform vertex shader),
            // so `x0` is the *positive* time-axis edge and `x1`
            // is the *negative* edge. Set `signedTimeAxisDistNDC`
            // accordingly so the AA falloff points in the right
            // direction regardless of orientation.
            let x0 = -timeNDC - quadHalfNDC
            let x1 = -timeNDC + quadHalfNDC
            let y0 = crossLow
            let y1 = crossHigh
            vertices.append(.init(position: SIMD2(x0, y0), color: color,
                                  signedTimeAxisDistNDC: pos, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x1, y0), color: color,
                                  signedTimeAxisDistNDC: neg, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x0, y1), color: color,
                                  signedTimeAxisDistNDC: pos, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x1, y0), color: color,
                                  signedTimeAxisDistNDC: neg, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x1, y1), color: color,
                                  signedTimeAxisDistNDC: neg, visibleHalfNDC: visibleHalfNDC))
            vertices.append(.init(position: SIMD2(x0, y1), color: color,
                                  signedTimeAxisDistNDC: pos, visibleHalfNDC: visibleHalfNDC))
        }
    }

    /// One straight line between two clip-space points at any angle — the
    /// lead-in groove's hatch; the strips above can only lie across the
    /// time axis. `signedTimeAxisDistNDC` carries the signed distance from
    /// the line's centre *across the line* (±`quadHalfNDC` on its two long
    /// edges). That scalar is all `beatGridFragment` reads, and it measures
    /// one pixel of it with `fwidth`, so the same analytic edge holds at
    /// any angle.
    private static func appendDiagonalStrip(
        vertices: inout [BeatGridVertexLayout],
        from a: SIMD2<Float>,
        to b: SIMD2<Float>,
        quadHalfNDC: Float,
        visibleHalfNDC: Float,
        color: SIMD4<Float>
    ) {
        let d = b - a
        let len = (d.x * d.x + d.y * d.y).squareRoot()
        guard len > 1e-6 else { return }
        let offset = SIMD2<Float>(-d.y / len, d.x / len) * quadHalfNDC
        let a0 = a - offset
        let a1 = a + offset
        let b0 = b - offset
        let b1 = b + offset
        let neg = -quadHalfNDC
        let pos = +quadHalfNDC
        vertices.append(.init(position: a0, color: color,
                              signedTimeAxisDistNDC: neg, visibleHalfNDC: visibleHalfNDC))
        vertices.append(.init(position: b0, color: color,
                              signedTimeAxisDistNDC: neg, visibleHalfNDC: visibleHalfNDC))
        vertices.append(.init(position: a1, color: color,
                              signedTimeAxisDistNDC: pos, visibleHalfNDC: visibleHalfNDC))
        vertices.append(.init(position: b0, color: color,
                              signedTimeAxisDistNDC: neg, visibleHalfNDC: visibleHalfNDC))
        vertices.append(.init(position: b1, color: color,
                              signedTimeAxisDistNDC: pos, visibleHalfNDC: visibleHalfNDC))
        vertices.append(.init(position: a1, color: color,
                              signedTimeAxisDistNDC: pos, visibleHalfNDC: visibleHalfNDC))
    }

}
