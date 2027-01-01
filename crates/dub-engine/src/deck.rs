//! A single deck: holds a track, plays it forward or backward at any rate,
//! mixes its output into a stereo buffer.
//!
//! Per PRD §4.4: forward and backward playback are byte-for-byte symmetric.
//! A negative rate is just "rate" with a sign. This is the foundation for
//! scratch (M5+), backspins, dnb-style manual rewinds, and ordinary
//! varispeed playback all using the same code path.
//!
//! M1 ships **linear interpolation** between adjacent track frames. This is
//! the standard "scratching" resampler — fast, branch-free, no aliasing
//! artefacts at extreme rates because anti-aliased resampling at e.g. 50×
//! reverse playback is not perceptually meaningful. Anti-aliased sinc
//! resampling for ordinary playback (with key-lock disabled) lands later
//! when we evaluate whether linear is audibly insufficient.

use std::sync::atomic::{fence, AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use dub_io::Track;
use dub_stretch::TimeStretcher;

use crate::declick::{DeclickEnvelope, SEARCH_DECLICK_MS};
use crate::realtime::RealtimeContext;

/// State shared between an audio-thread [`Deck`] and the main-thread
/// [`crate::handle::DeckCommand`] proxy. Lock-free reads from the UI
/// thread, lock-free writes from the audio thread.
///
/// Six values are made visible across the boundary:
///
/// - **position (in track frames)** as `f64::to_bits` packed in an
///   `AtomicU64`. The audio thread updates this once per render block
///   (post-block position); the UI reads it for waveform/playhead.
///   Relaxed ordering is sufficient: it's a one-way snapshot, no
///   synchronization required.
/// - **playing flag**: the deck's transport state. Audio thread writes
///   when commands change it; UI reads to render the play/pause button.
/// - **end-of-track flag**: set by the audio thread when the playhead
///   walks off the end of the source. Lets the UI auto-reset etc.
/// - **panic-play flag (M10.6b)**: the deck is currently in
///   Panic-Play state (PRD §6.1.2 / §5.4.2) — i.e. running at a
///   held last-known-velocity rate, ignoring any attached
///   timecode input until a clean LFSR re-lock or an explicit
///   cancel. UI reads this to render the `TC · HOLD` source-pill
///   amber-dot state and to un-gate overview click-jump in
///   Timecode mode (M10.6c).
/// - **duration in seconds** as `f64::to_bits` (M11d.6 round 5). The
///   audio thread publishes this whenever a new source is set so
///   the off-main waveform render thread can read playhead and
///   duration from atomics without taking the FFI engine mutex.
///   Zero when no track is loaded.
/// - **has-track flag (M11d.6 round 5)**: matches `source.is_some()`
///   from the audio thread's perspective. Paired with
///   `duration_secs_bits` so a lock-free reader can detect an
///   unloaded deck without consulting `file_tracks` under the
///   `EngineState` mutex.
/// - **publish-time (M11d.6 round 6)**: the audio thread tags every
///   `position_secs` publish with the wall-clock host time at which
///   it was written, plus the rate at which the playhead is
///   advancing (seconds-of-playhead per second-of-wall-clock).
///   Stored together with `position_secs_bits` under a seqlock so
///   the lock-free reader sees a coherent `(host_time, secs, rate)`
///   triple. The FFI uses these to **extrapolate** the playhead
///   forward to the moment of the read, eliminating the 30 Hz
///   strobe that otherwise emerges when a ~100 Hz audio publisher
///   is sampled by a 60 Hz renderer (PRD §2.2.6 audience-grade
///   visual reliability).
#[derive(Debug)]
pub struct DeckSharedState {
    position_bits: AtomicU64,
    is_playing: AtomicBool,
    at_end: AtomicBool,
    is_panic_play: AtomicBool,
    duration_secs_bits: AtomicU64,
    /// Seqlock for `position_secs_bits` / `publish_host_ns` /
    /// `rate_bits`. Even ⇒ stable; odd ⇒ writer is in the middle
    /// of a publish. A single audio-thread writer per deck means
    /// the writer can never deadlock against itself.
    publish_seq: AtomicU64,
    /// Published alongside [`Self::position_bits`] so a lock-free
    /// snapshot reader can surface wall-clock seconds without
    /// owning the track's sample-rate metadata.
    position_secs_bits: AtomicU64,
    /// Engine-relative host time (nanoseconds since
    /// [`engine_host_origin`]) at which the audio thread last
    /// wrote `position_secs_bits`.
    publish_host_ns: AtomicU64,
    /// Rate at which `position_secs` advances per wall-clock
    /// second (f64 bits). `1.0` for ordinary forward playback,
    /// negative for reverse, `0.0` for paused / no-source.
    rate_bits: AtomicU64,
    has_track: AtomicBool,
    /// Coherent publish clock. When non-zero,
    /// [`Self::publish_position_secs`] uses this value as the
    /// `host_time_ns` paired with the published `position_secs`,
    /// instead of capturing `host_time_ns()` at the moment publish
    /// runs.
    ///
    /// The audio thread computes `position_secs` for the playhead
    /// at the **end of the block being rendered** — a value tied
    /// to the audio hardware's output clock, not to the wall-clock
    /// moment at which the publish runs. Publishing
    /// `(position_at_end_of_block, host_time_ns_now)` would let
    /// the renderer's `(vsync − now) × rate` extrapolation pick
    /// up the audio thread's CPU-scheduling jitter as visible
    /// sub-pixel grid-line wobble.
    ///
    /// `dub-audio` converts CoreAudio's hardware-locked
    /// `inTimeStamp.mHostTime` to the engine's `host_time_ns`
    /// domain, adds the block duration to get the output time of
    /// the **last** frame (the one `position_secs` corresponds
    /// to), and stores it here before calling `Engine::render`.
    /// Result: the published `(position_secs, host_time_ns)` pair
    /// is coherent to within audio-hardware-clock precision.
    ///
    /// Zero ⇒ no override; publish falls back to `host_time_ns()`
    /// for tests and offline-render callers that don't wire the
    /// CoreAudio timestamp through.
    publish_host_ns_override: AtomicU64,
    /// Timecode signal-quality telemetry, published by the audio
    /// thread from `drive_timecode_inputs` each block (the deck's
    /// decoder `DecodeOutput` + `LiftPolicy` state). Read lock-free
    /// by the FFI to drive the deck-header tracking dot + the
    /// signal-quality panel. Plain relaxed atomics — a display value
    /// tearing across one block is invisible at 60 fps, so no seqlock.
    tc_confidence_bits: AtomicU32,
    tc_amplitude_bits: AtomicU32,
    /// 0 = no timecode input, 1 = engaged/clean, 2 = engaged/degraded
    /// (in the sticky-disengage window), 3 = disengaged (lifted /
    /// scratching / dropout). See [`TimecodeTelemetry`].
    tc_lock_state: AtomicU8,
    tc_has_input: AtomicBool,
    /// Heavily low-passed playback rate for the **pitch / live-BPM
    /// display only** (f64 bits). The raw per-block decoded rate is
    /// far too jittery to show as a tempo — a ±1 % wobble reads as the
    /// whole-number BPM jumping. The audio thread EMA-smooths it before
    /// publishing here so the readout is stable to ~0.1 BPM, the way
    /// Serato / Traktor present it. Never feeds playback (that uses the
    /// raw rate in the position seqlock).
    tc_display_rate_bits: AtomicU64,
    /// Auto source-detection + calibration state for the deck-header
    /// Internal/Timecode switch + status dot. `control_mode`: 0
    /// Internal · 1 Timecode. `source_class`: 0 Silence · 1 Timecode ·
    /// 2 Record. Plus whether a whitening calibration is installed /
    /// in-progress.
    control_mode_bits: AtomicU8,
    source_class_bits: AtomicU8,
    calibrated_flag: AtomicBool,
    calibrating_flag: AtomicBool,
    /// Whether the user has pinned the control mode (the deck-header
    /// switch), suppressing auto source-detection until released. Lets
    /// the UI distinguish a *pinned* TIMECODE/INTERNAL from one the
    /// auto-classifier merely landed on.
    control_override_flag: AtomicBool,
    /// Diagnostic: the installed channel-whitening matrix (row-major
    /// `[w00, w01, w10, w11]`, f32 bits) and a counter that bumps each
    /// time a new calibration installs. Lets the signal-quality log show
    /// what calibration actually produced — a near-identity / degenerate
    /// result means the cartridge ellipse went uncorrected.
    whitening_bits: [AtomicU32; 4],
    calibration_seq: AtomicU32,
    /// The last calibration was refused because one channel of the pair
    /// is far quieter than the other: 0 none · 1 first · 2 second.
    weak_channel: AtomicU8,
    /// M6 absolute-position diagnostics: whether the LFSR bitstream
    /// tracker is locked, and the decoded groove position in seconds
    /// of record time (input frames / input SR). Display/log only —
    /// the deck is *driven* by per-block deltas, never by this value.
    tc_abs_locked: AtomicBool,
    tc_abs_position_secs_bits: AtomicU64,
    /// What calibration named on the needle — see
    /// [`TimecodeTelemetry::vinyl`] and the fields after it.
    tc_vinyl: AtomicU8,
    tc_platter_rpm: AtomicU8,
    tc_position_code: AtomicBool,
    tc_synthetic: AtomicBool,
    tc_counting: AtomicBool,
    tc_phase_lost: AtomicBool,
    tc_detecting_vinyl: AtomicBool,
    tc_wiring: AtomicU8,
    /// Sticker-drift reading in milliseconds (see [`crate::drift`]);
    /// NaN until the first ABS-locked observation. Diagnostic only.
    tc_sticker_drift_ms_bits: AtomicU64,
    /// Whether the pitch / live-BPM readout has finished its settling
    /// measurements (wobble fit converged); UI dims the number until
    /// then. `true` for non-timecode drive.
    tc_pitch_settled: AtomicBool,
    /// Measurement progress [0, 1] for the deck-header calibration
    /// line (f32 bits). 1.0 when nothing is measuring.
    tc_measure_progress_bits: AtomicU32,
    /// Active loop region for the UI (draw the loop bracket + light
    /// the pad). `loop_active` gates the two f64-bit position fields,
    /// both in **track seconds**. Plain relaxed atomics — the loop
    /// changes only on a user press, so a one-block tear of the
    /// (active, in, out) triple is invisible and a seqlock is
    /// overkill. The audio thread *drives* playback from the
    /// frame-domain region on `Deck`; these are display mirrors.
    loop_active: AtomicBool,
    loop_in_secs_bits: AtomicU64,
    loop_out_secs_bits: AtomicU64,
    /// M14 key-lock indicator state, published each block: `0` = off (key lock
    /// disabled), `1` = standby (enabled but currently bypassed — scratch /
    /// reverse / extreme rate), `2` = engaged (pitch held). Drives the deck
    /// header's green/dim key-lock dot (PRD §6.1.1). Plain relaxed atomic — a
    /// one-block tear is invisible.
    key_lock_state: AtomicU8,
    /// The band's beats and the DJ's switch for steadying
    /// ([`crate::steady`]): written by the control thread, read here once
    /// a block.
    steady: crate::steady::SteadyMap,
    /// M15 echo-out state, published each block: `0` = off, `1` = engaged
    /// (dry muted, loop repeating), `2` = engaged & ready to auto-off (muted
    /// input + wet tail both silent). Drives the deck's echo-out pad glow
    /// (1 + 2) and the poll's auto-off (2). PRD §6.3. Plain relaxed atomic —
    /// a one-block tear is invisible.
    echo_state: AtomicU8,
    /// M16 dub-siren state, published each block: `0` = idle, `1` = sounding
    /// (gated, releasing, or the slap-back tail still ringing). Drives the
    /// deck's siren pad glow. No auto-off (the siren is additive, so unlike
    /// echo there is nothing to strand). PRD §6.3. Plain relaxed atomic —
    /// a one-block tear is invisible.
    siren_state: AtomicU8,
    /// Quick Scratch (PRD §7.2): the sampler slot on the deck in place
    /// of its track, or [`crate::quick_scratch::QUICK_SCRATCH_NONE`].
    /// Lights the deck's SCRATCH pad.
    quick_scratch_slot: AtomicU8,
    /// Where the parked track is, in track seconds — moving under slip,
    /// still under freeze. `f64` bits. The header prints it beside the
    /// parked title so the DJ can see the tune is still there.
    quick_scratch_parked_secs_bits: AtomicU64,
    /// The live input's level on a Thru / DUB FX deck, post-trim (F-38
    /// stage 3): a VU-ballistic RMS (300 ms) and a held peak, linear,
    /// `f32` bits. The channel's meter — the one measured thing on the
    /// FX pane. Zero on a deck playing a file.
    input_rms_bits: AtomicU32,
    input_peak_bits: AtomicU32,
    /// The same, per input channel: RMS left, RMS right, peak left, peak
    /// right. A THRU deck's two meters, and a timecode deck's signal
    /// panel.
    input_channel_bits: [AtomicU32; 4],
    /// What leaves the deck's output pair, after everything — the track,
    /// echo out, the rack, the siren and samples routed here: a held peak
    /// falling at 20 dB/s, linear, `f32` bits. The output meter in the
    /// performance gutter, so a DJ can see whether anything is going to
    /// the mixer channel at all.
    output_peak_bits: AtomicU32,
    /// The deck has an output pair this block. `false` is "nowhere to
    /// go": no pair routed, or the engine not running.
    output_routed: AtomicBool,
    /// The last [`SCOPE_FRAMES`] input frames, interleaved left/right,
    /// `f32` bits — what the signal panel's scope draws. A healthy
    /// carrier is a circle; a weak channel squashes it. Display only, so
    /// a read that tears across a block is harmless.
    scope_bits: [AtomicU32; SCOPE_FRAMES * 2],
    /// How many frames of `scope_bits` hold samples (≤ `SCOPE_FRAMES`).
    scope_len: AtomicU32,
}

/// Frames of raw input the signal panel's scope holds: about two and a
/// half turns of a 1 kHz carrier at 48 kHz.
pub const SCOPE_FRAMES: usize = 128;

/// Lock-free snapshot of a deck's active loop, in **track seconds**.
/// `active == false` means no loop; the positions are then unspecified.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopState {
    /// Whether a loop is currently engaged.
    pub active: bool,
    /// Loop start, track seconds.
    pub in_secs: f64,
    /// Loop end, track seconds (exclusive wrap point).
    pub out_secs: f64,
}

impl LoopState {
    /// Fold an extrapolated playhead back into `[in_secs, out_secs)` while
    /// the loop runs, the way the audio thread wraps the real one.
    ///
    /// [`PublishState::extrapolated_secs`] is `position + elapsed × rate`
    /// and knows nothing about loops, so between publishes the UI playhead
    /// read past `out_secs` — by about a block normally, more at a scratched
    /// platter rate, up to the 100 ms clamp if the audio thread stalled —
    /// and the reverse-loop press, which captures the same reading, could
    /// re-grip a loop off a position past its own end (UI-BACKLOG P-40).
    /// Modular in both directions, so a reversed platter folds past
    /// `in_secs` as well. A degenerate or inactive loop passes `secs`
    /// through.
    #[must_use]
    pub fn wrap(&self, secs: f64) -> f64 {
        let len = self.out_secs - self.in_secs;
        if !self.active || len <= 0.0 || !len.is_finite() || !secs.is_finite() {
            return secs;
        }
        if secs >= self.in_secs && secs < self.out_secs {
            return secs;
        }
        self.in_secs + (secs - self.in_secs).rem_euclid(len)
    }
}

/// Lock-free snapshot of a deck's timecode signal health. Returned by
/// [`DeckSharedState::load_timecode_telemetry`].
///
/// The four bools are independent telemetry flags published per block,
/// not a state machine — a deck can be e.g. calibrated *and* overridden
/// *and* have an input simultaneously. Collapsing them into enums would
/// obscure the wire format the FFI mirrors, so the `excessive_bools`
/// lint is suppressed here deliberately.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimecodeTelemetry {
    /// Decoder coherence confidence [0, 1]; 1.0 = pure quadrature.
    pub confidence: f32,
    /// Decoder RMS amplitude (~0.1–0.5 for a healthy SL3 carrier).
    pub amplitude: f32,
    /// 0 none · 1 clean lock · 2 degraded (sticky window) · 3 disengaged.
    pub lock_state: u8,
    /// Whether a timecode input is attached to this deck at all.
    pub has_input: bool,
    /// Heavily smoothed playback rate for the pitch / live-BPM display
    /// (1.0 = unity). Display-only; never the playback rate.
    pub display_rate: f64,
    /// 0 Internal · 1 Timecode — how the deck is currently driven.
    pub control_mode: u8,
    /// 0 Silence · 1 Timecode · 2 Record — auto source classification.
    pub source_class: u8,
    /// Whether a channel-whitening calibration is installed.
    pub calibrated: bool,
    /// Whether a calibration capture is in progress.
    pub calibrating: bool,
    /// Whether the user has pinned the control mode (switch override),
    /// vs. the mode being chosen by auto source-detection.
    pub overridden: bool,
    /// Diagnostic: installed whitening matrix `[w00, w01, w10, w11]`
    /// (identity until first calibration).
    pub whitening: [f32; 4],
    /// Diagnostic: count of calibrations installed since attach.
    pub calibration_seq: u32,
    /// The last calibration was refused because one channel of the pair
    /// is far quieter than the other — a cartridge, headshell or cable
    /// fault: 0 none · 1 first channel · 2 second channel.
    pub weak_channel: u8,
    /// M6: whether the absolute LFSR position tracker is locked on the
    /// bitstream (bit-exact velocity + drift-free playhead active).
    pub abs_locked: bool,
    /// M6: decoded absolute groove position in seconds of record time.
    /// Meaningful only while `abs_locked`; diagnostic/log only.
    pub abs_position_secs: f64,
    /// Sticker drift in milliseconds: how far the relative-mode
    /// playhead has slid against the absolute groove position since
    /// the current anchor (see [`crate::drift`]). Positive = playhead
    /// lags the record. NaN until the first ABS-locked observation.
    pub sticker_drift_ms: f64,
    /// Whether the pitch / live-BPM readout has finished settling
    /// (wobble fit converged — ~2 revolutions of locked play). The UI
    /// shows the value dimmed / "measuring" until then.
    pub pitch_settled: bool,
    /// Measurement progress [0, 1] for the deck-header calibration
    /// progress line; 1.0 when nothing is measuring.
    pub measure_progress: f32,
    /// The control record calibration named: [`VINYL_UNKNOWN`] until it
    /// has, then [`VINYL_SERATO`], [`VINYL_TRAKTOR_MK1`] or
    /// [`VINYL_TRAKTOR_MK2`].
    pub vinyl: u8,
    /// The platter speed calibration named: 33 or 45, 0 until it has.
    pub platter_rpm: u8,
    /// Whether a position code locked while the record was named. Without
    /// one the deck follows speed only and the sticker hold can't apply.
    pub position_code: bool,
    /// Whether the carrier is synthesised — MWM Phase — not a record.
    pub synthetic: bool,
    /// Whether the deck follows the counted carrier (Phase, with
    /// [`crate::TimecodeInputConfig::count_synthetic`]) rather than its speed.
    pub counting: bool,
    /// Phase's signal went away while its record was playing, and has not
    /// come back: the receiver's power, its cable or the remote's battery.
    /// `false` through every stop a hand or the motor makes.
    pub phase_lost: bool,
    /// Whether calibration is naming the record right now.
    pub detecting_vinyl: bool,
    /// What calibration found wrong with the cables, and put right: a
    /// [`crate::WiringReport`] as its number.
    pub wiring: u8,
}

/// What a timecode input reports beside the record it named, published
/// together each block (see [`TimecodeTelemetry`]).
#[allow(clippy::struct_excessive_bools)] // independent facts, mirrored to the FFI
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct VinylFlags {
    pub(crate) position_code: bool,
    pub(crate) synthetic: bool,
    pub(crate) counting: bool,
    pub(crate) phase_lost: bool,
    pub(crate) detecting: bool,
    pub(crate) wiring: crate::WiringReport,
}

/// [`TimecodeTelemetry::vinyl`]: no record named yet.
pub const VINYL_UNKNOWN: u8 = 0;
/// [`TimecodeTelemetry::vinyl`]: Serato control vinyl.
pub const VINYL_SERATO: u8 = 1;
/// [`TimecodeTelemetry::vinyl`]: Traktor Scratch MK1 vinyl.
pub const VINYL_TRAKTOR_MK1: u8 = 2;
/// [`TimecodeTelemetry::vinyl`]: Traktor Scratch MK2 vinyl — or anything
/// else on its 2.5 kHz carrier, such as MWM Phase as recorded on the rig.
pub const VINYL_TRAKTOR_MK2: u8 = 3;

/// Process-local monotonic clock origin shared by the audio
/// thread (writer) and the FFI snapshot reader. Lazily
/// initialised on first access. We deliberately keep the "host
/// time" private to dub-engine rather than exposing absolute
/// `Instant`s across the FFI: callers see only `position_secs`
/// already extrapolated to the moment of the read, so no clock
/// semantics leak past the boundary.
fn engine_host_origin() -> Instant {
    static ORIGIN: OnceLock<Instant> = OnceLock::new();
    *ORIGIN.get_or_init(Instant::now)
}

/// Read the current engine-relative host time in nanoseconds.
///
/// On macOS this delegates to `mach_absolute_time` via
/// `Instant::now`; on Linux to `clock_gettime(CLOCK_MONOTONIC)`.
/// Both are vDSO-mapped on the platforms we care about, so the
/// call is wait-free and RT-safe — no syscall, no allocation.
#[inline]
fn host_time_ns() -> u64 {
    let origin = engine_host_origin();
    let dt = origin.elapsed();
    let nanos = u128::from(dt.as_secs())
        .saturating_mul(1_000_000_000)
        .saturating_add(u128::from(dt.subsec_nanos()));
    u64::try_from(nanos.min(u128::from(u64::MAX))).unwrap_or(u64::MAX)
}

impl DeckSharedState {
    /// Construct a fresh shared-state slot. All fields default to
    /// "no track" / "stopped". Cheap; intended to be called once
    /// per deck per process.
    #[must_use]
    pub fn new() -> Self {
        Self {
            position_bits: AtomicU64::new(0.0f64.to_bits()),
            is_playing: AtomicBool::new(false),
            at_end: AtomicBool::new(false),
            is_panic_play: AtomicBool::new(false),
            duration_secs_bits: AtomicU64::new(0.0f64.to_bits()),
            publish_seq: AtomicU64::new(0),
            position_secs_bits: AtomicU64::new(0.0f64.to_bits()),
            publish_host_ns: AtomicU64::new(0),
            rate_bits: AtomicU64::new(0.0f64.to_bits()),
            has_track: AtomicBool::new(false),
            publish_host_ns_override: AtomicU64::new(0),
            tc_confidence_bits: AtomicU32::new(0.0f32.to_bits()),
            tc_amplitude_bits: AtomicU32::new(0.0f32.to_bits()),
            tc_lock_state: AtomicU8::new(0),
            tc_has_input: AtomicBool::new(false),
            tc_display_rate_bits: AtomicU64::new(1.0f64.to_bits()),
            control_mode_bits: AtomicU8::new(0),
            source_class_bits: AtomicU8::new(0),
            calibrated_flag: AtomicBool::new(false),
            calibrating_flag: AtomicBool::new(false),
            control_override_flag: AtomicBool::new(false),
            whitening_bits: [
                AtomicU32::new(1.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(1.0f32.to_bits()),
            ],
            calibration_seq: AtomicU32::new(0),
            weak_channel: AtomicU8::new(0),
            tc_abs_locked: AtomicBool::new(false),
            tc_sticker_drift_ms_bits: AtomicU64::new(f64::NAN.to_bits()),
            tc_pitch_settled: AtomicBool::new(true),
            tc_measure_progress_bits: AtomicU32::new(1.0f32.to_bits()),
            tc_abs_position_secs_bits: AtomicU64::new(0.0f64.to_bits()),
            tc_vinyl: AtomicU8::new(VINYL_UNKNOWN),
            tc_platter_rpm: AtomicU8::new(0),
            tc_position_code: AtomicBool::new(false),
            tc_synthetic: AtomicBool::new(false),
            tc_counting: AtomicBool::new(false),
            tc_phase_lost: AtomicBool::new(false),
            tc_detecting_vinyl: AtomicBool::new(false),
            tc_wiring: AtomicU8::new(0),
            loop_active: AtomicBool::new(false),
            loop_in_secs_bits: AtomicU64::new(0.0f64.to_bits()),
            loop_out_secs_bits: AtomicU64::new(0.0f64.to_bits()),
            key_lock_state: AtomicU8::new(0),
            steady: crate::steady::SteadyMap::new(),
            echo_state: AtomicU8::new(0),
            siren_state: AtomicU8::new(0),
            quick_scratch_slot: AtomicU8::new(crate::quick_scratch::QUICK_SCRATCH_NONE),
            quick_scratch_parked_secs_bits: AtomicU64::new(0.0f64.to_bits()),
            input_rms_bits: AtomicU32::new(0.0f32.to_bits()),
            input_peak_bits: AtomicU32::new(0.0f32.to_bits()),
            input_channel_bits: [
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
                AtomicU32::new(0.0f32.to_bits()),
            ],
            scope_bits: std::array::from_fn(|_| AtomicU32::new(0.0f32.to_bits())),
            scope_len: AtomicU32::new(0),
            output_peak_bits: AtomicU32::new(0.0f32.to_bits()),
            output_routed: AtomicBool::new(false),
        }
    }

    /// Reset all atomics to the "no track" / "stopped" baseline
    /// (M11d.6 round 5). The FFI calls this when a Running →
    /// Stopped transition lands so a UI that's still polling
    /// `position_snapshot` after `stop_thru` sees a clean
    /// "empty deck" state instead of the last in-flight playhead.
    pub fn reset(&self) {
        self.position_bits.store(0u64, Ordering::Relaxed);
        self.duration_secs_bits.store(0u64, Ordering::Relaxed);
        self.is_playing.store(false, Ordering::Relaxed);
        self.at_end.store(false, Ordering::Relaxed);
        self.is_panic_play.store(false, Ordering::Relaxed);
        self.has_track.store(false, Ordering::Relaxed);
        self.tc_confidence_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);
        self.tc_amplitude_bits
            .store(0.0f32.to_bits(), Ordering::Relaxed);
        self.tc_lock_state.store(0, Ordering::Relaxed);
        self.tc_has_input.store(false, Ordering::Relaxed);
        self.tc_display_rate_bits
            .store(1.0f64.to_bits(), Ordering::Relaxed);
        self.control_mode_bits.store(0, Ordering::Relaxed);
        self.source_class_bits.store(0, Ordering::Relaxed);
        self.calibrated_flag.store(false, Ordering::Relaxed);
        self.calibrating_flag.store(false, Ordering::Relaxed);
        self.control_override_flag.store(false, Ordering::Relaxed);
        self.key_lock_state.store(0, Ordering::Relaxed);
        self.echo_state.store(0, Ordering::Relaxed);
        self.siren_state.store(0, Ordering::Relaxed);
        self.quick_scratch_slot
            .store(crate::quick_scratch::QUICK_SCRATCH_NONE, Ordering::Relaxed);
        self.quick_scratch_parked_secs_bits
            .store(0.0f64.to_bits(), Ordering::Relaxed);
        self.tc_abs_locked.store(false, Ordering::Relaxed);
        self.tc_abs_position_secs_bits
            .store(0.0f64.to_bits(), Ordering::Relaxed);
        self.tc_sticker_drift_ms_bits
            .store(f64::NAN.to_bits(), Ordering::Relaxed);
        self.tc_pitch_settled.store(true, Ordering::Relaxed);
        self.publish_vinyl(None, VinylFlags::default());
        self.store_output(0.0, false);
        self.store_loop(false, 0.0, 0.0);
        self.publish_calibration([[1.0, 0.0], [0.0, 1.0]], 0, 0);
        // Bring the seqlock-protected publish triple back to a
        // clean baseline (zero playhead, zero rate, host time at
        // "now" so no extrapolation kicks in if the snapshot
        // reader arrives before the next audio block).
        self.publish_position_secs(0.0, 0.0);
    }

    /// Publish this deck's timecode signal health (audio-thread
    /// writer, called from `drive_timecode_inputs` each block).
    /// A handful of relaxed stores; RT-safe (no alloc, no lock, no
    /// syscall).
    // Flat scalar telemetry — bundling into a struct would just move
    // the field list without removing it.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn publish_timecode_telemetry(
        &self,
        confidence: f32,
        amplitude: f32,
        lock_state: u8,
        has_input: bool,
        display_rate: f64,
        abs_locked: bool,
        abs_position_secs: f64,
        sticker_drift_ms: f64,
        pitch_settled: bool,
        measure_progress: f32,
    ) {
        self.tc_confidence_bits
            .store(confidence.to_bits(), Ordering::Relaxed);
        self.tc_amplitude_bits
            .store(amplitude.to_bits(), Ordering::Relaxed);
        self.tc_lock_state.store(lock_state, Ordering::Relaxed);
        self.tc_has_input.store(has_input, Ordering::Relaxed);
        self.tc_display_rate_bits
            .store(display_rate.to_bits(), Ordering::Relaxed);
        self.tc_abs_locked.store(abs_locked, Ordering::Relaxed);
        self.tc_abs_position_secs_bits
            .store(abs_position_secs.to_bits(), Ordering::Relaxed);
        self.tc_sticker_drift_ms_bits
            .store(sticker_drift_ms.to_bits(), Ordering::Relaxed);
        self.tc_pitch_settled
            .store(pitch_settled, Ordering::Relaxed);
        self.tc_measure_progress_bits
            .store(measure_progress.to_bits(), Ordering::Relaxed);
    }

    /// Publish what calibration named on this needle (audio thread). A
    /// few relaxed stores; RT-safe.
    pub(crate) fn publish_vinyl(&self, named: Option<dub_timecode::Detection>, flags: VinylFlags) {
        let (vinyl, rpm) = named.map_or((VINYL_UNKNOWN, 0), |d| {
            let vinyl = match d.format {
                dub_timecode::Format::SeratoCv02 => VINYL_SERATO,
                dub_timecode::Format::TraktorMk1 => VINYL_TRAKTOR_MK1,
                dub_timecode::Format::TraktorMk2 => VINYL_TRAKTOR_MK2,
            };
            let rpm = match d.speed {
                dub_timecode::PlatterSpeed::Rpm33 => 33,
                dub_timecode::PlatterSpeed::Rpm45 => 45,
            };
            (vinyl, rpm)
        });
        self.tc_vinyl.store(vinyl, Ordering::Relaxed);
        self.tc_platter_rpm.store(rpm, Ordering::Relaxed);
        self.tc_position_code
            .store(flags.position_code, Ordering::Relaxed);
        self.tc_synthetic.store(flags.synthetic, Ordering::Relaxed);
        self.tc_counting.store(flags.counting, Ordering::Relaxed);
        self.tc_phase_lost
            .store(flags.phase_lost, Ordering::Relaxed);
        self.tc_detecting_vinyl
            .store(flags.detecting, Ordering::Relaxed);
        self.tc_wiring.store(flags.wiring as u8, Ordering::Relaxed);
    }

    /// Publish auto source-detection + calibration state (audio thread).
    pub(crate) fn publish_source_state(
        &self,
        control_mode: u8,
        source_class: u8,
        calibrated: bool,
        calibrating: bool,
        overridden: bool,
    ) {
        self.control_mode_bits
            .store(control_mode, Ordering::Relaxed);
        self.source_class_bits
            .store(source_class, Ordering::Relaxed);
        self.calibrated_flag.store(calibrated, Ordering::Relaxed);
        self.calibrating_flag.store(calibrating, Ordering::Relaxed);
        self.control_override_flag
            .store(overridden, Ordering::Relaxed);
    }

    /// Publish the M14 key-lock indicator state (0 off / 1 standby / 2
    /// engaged) from the audio thread. One relaxed store; RT-safe.
    pub(crate) fn store_key_lock_state(&self, state: u8) {
        self.key_lock_state.store(state, Ordering::Relaxed);
    }

    /// Lock-free read of the M14 key-lock indicator state, for the FFI
    /// telemetry that drives the deck-header key-lock dot.
    #[must_use]
    pub fn load_key_lock_state(&self) -> u8 {
        self.key_lock_state.load(Ordering::Relaxed)
    }

    /// The deck's steadying: where the control thread lays the band's
    /// beats and turns the DJ's switch, and reads what the deck is doing.
    #[must_use]
    pub fn steady(&self) -> &crate::steady::SteadyMap {
        &self.steady
    }

    /// Publish the M15 echo-out indicator state (0 off / 1 engaged) from the
    /// audio thread. One relaxed store; RT-safe.
    pub(crate) fn store_echo_state(&self, state: u8) {
        self.echo_state.store(state, Ordering::Relaxed);
    }

    /// Lock-free read of the M15 echo-out indicator state, for the FFI
    /// telemetry that drives the deck's echo-out pad glow.
    #[must_use]
    pub fn load_echo_state(&self) -> u8 {
        self.echo_state.load(Ordering::Relaxed)
    }

    /// Publish the M16 dub-siren indicator state (0 idle / 1 sounding) from the
    /// audio thread. One relaxed store; RT-safe.
    pub(crate) fn store_siren_state(&self, state: u8) {
        self.siren_state.store(state, Ordering::Relaxed);
    }

    /// Lock-free read of the M16 dub-siren indicator state, for the FFI
    /// telemetry that drives the deck's siren pad glow.
    #[must_use]
    pub fn load_siren_state(&self) -> u8 {
        self.siren_state.load(Ordering::Relaxed)
    }

    /// Publish the live input's level (audio thread): VU-ballistic RMS and
    /// held peak, linear, post-trim. Two relaxed stores; RT-safe.
    pub(crate) fn store_input_level(&self, rms: f32, peak: f32) {
        self.input_rms_bits.store(rms.to_bits(), Ordering::Relaxed);
        self.input_peak_bits
            .store(peak.to_bits(), Ordering::Relaxed);
    }

    /// Publish the live input's level per channel (audio thread). Four
    /// relaxed stores; RT-safe.
    pub(crate) fn store_input_channels(&self, rms: [f32; 2], peak: [f32; 2]) {
        for (slot, v) in self
            .input_channel_bits
            .iter()
            .zip([rms[0], rms[1], peak[0], peak[1]])
        {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
    }

    /// Publish what leaves the deck's output pair (audio thread). Two
    /// relaxed stores; RT-safe.
    pub(crate) fn store_output(&self, peak: f32, routed: bool) {
        self.output_peak_bits
            .store(peak.to_bits(), Ordering::Relaxed);
        self.output_routed.store(routed, Ordering::Relaxed);
    }

    /// Lock-free read of the output meter: `(held peak, routed)`.
    #[must_use]
    pub fn load_output(&self) -> (f32, bool) {
        (
            f32::from_bits(self.output_peak_bits.load(Ordering::Relaxed)),
            self.output_routed.load(Ordering::Relaxed),
        )
    }

    /// Publish the scope's frames (audio thread): `frames` is interleaved
    /// left/right, its tail kept. Relaxed stores only; RT-safe.
    pub(crate) fn store_scope(&self, frames: &[f32]) {
        let n = (frames.len() / 2).min(SCOPE_FRAMES);
        let tail = &frames[frames.len() / 2 * 2 - n * 2..frames.len() / 2 * 2];
        for (slot, v) in self.scope_bits.iter().zip(tail) {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
        #[allow(clippy::cast_possible_truncation)]
        self.scope_len.store(n as u32, Ordering::Relaxed);
    }

    /// Lock-free read of the scope: interleaved left/right frames, oldest
    /// first. Empty when the deck has no input.
    #[must_use]
    pub fn load_scope(&self) -> Vec<f32> {
        let n = (self.scope_len.load(Ordering::Relaxed) as usize).min(SCOPE_FRAMES);
        self.scope_bits[..n * 2]
            .iter()
            .map(|b| f32::from_bits(b.load(Ordering::Relaxed)))
            .collect()
    }

    /// Lock-free read of the live input's per-channel level:
    /// `(rms [l, r], peak [l, r])`.
    #[must_use]
    pub fn load_input_channels(&self) -> ([f32; 2], [f32; 2]) {
        let v = |i: usize| f32::from_bits(self.input_channel_bits[i].load(Ordering::Relaxed));
        ([v(0), v(1)], [v(2), v(3)])
    }

    /// Lock-free read of the live input's `(rms, peak)`, for the FFI
    /// telemetry that drives the DUB FX TRIM lamp.
    #[must_use]
    pub fn load_input_level(&self) -> (f32, f32) {
        (
            f32::from_bits(self.input_rms_bits.load(Ordering::Relaxed)),
            f32::from_bits(self.input_peak_bits.load(Ordering::Relaxed)),
        )
    }

    /// Publish the Quick Scratch state (audio thread): the slot on the
    /// deck, or `QUICK_SCRATCH_NONE`, and where the parked track is.
    /// Two relaxed stores; RT-safe.
    pub(crate) fn store_quick_scratch(&self, slot: u8, parked_secs: f64) {
        self.quick_scratch_slot.store(slot, Ordering::Relaxed);
        self.quick_scratch_parked_secs_bits
            .store(parked_secs.to_bits(), Ordering::Relaxed);
    }

    /// Lock-free read of the sampler slot Quick Scratch has on the deck,
    /// `None` when the deck is playing its own track.
    #[must_use]
    pub fn load_quick_scratch_slot(&self) -> Option<u8> {
        let slot = self.quick_scratch_slot.load(Ordering::Relaxed);
        (slot != crate::quick_scratch::QUICK_SCRATCH_NONE).then_some(slot)
    }

    /// Lock-free read of the parked track's position, track seconds.
    #[must_use]
    pub fn load_quick_scratch_parked_secs(&self) -> f64 {
        f64::from_bits(self.quick_scratch_parked_secs_bits.load(Ordering::Relaxed))
    }

    /// Publish the installed whitening matrix + calibration counter
    /// (audio thread), and which channel a refused calibration found too
    /// weak (0 none). A handful of relaxed stores; RT-safe.
    pub(crate) fn publish_calibration(&self, whitening: [[f64; 2]; 2], seq: u32, weak_channel: u8) {
        #[allow(clippy::cast_possible_truncation)]
        let flat = [
            whitening[0][0] as f32,
            whitening[0][1] as f32,
            whitening[1][0] as f32,
            whitening[1][1] as f32,
        ];
        for (slot, v) in self.whitening_bits.iter().zip(flat) {
            slot.store(v.to_bits(), Ordering::Relaxed);
        }
        self.calibration_seq.store(seq, Ordering::Relaxed);
        self.weak_channel.store(weak_channel, Ordering::Relaxed);
    }

    /// Lock-free read of the deck's timecode signal health + source state.
    #[must_use]
    pub fn load_timecode_telemetry(&self) -> TimecodeTelemetry {
        TimecodeTelemetry {
            confidence: f32::from_bits(self.tc_confidence_bits.load(Ordering::Relaxed)),
            amplitude: f32::from_bits(self.tc_amplitude_bits.load(Ordering::Relaxed)),
            lock_state: self.tc_lock_state.load(Ordering::Relaxed),
            has_input: self.tc_has_input.load(Ordering::Relaxed),
            display_rate: f64::from_bits(self.tc_display_rate_bits.load(Ordering::Relaxed)),
            control_mode: self.control_mode_bits.load(Ordering::Relaxed),
            source_class: self.source_class_bits.load(Ordering::Relaxed),
            calibrated: self.calibrated_flag.load(Ordering::Relaxed),
            calibrating: self.calibrating_flag.load(Ordering::Relaxed),
            overridden: self.control_override_flag.load(Ordering::Relaxed),
            whitening: [
                f32::from_bits(self.whitening_bits[0].load(Ordering::Relaxed)),
                f32::from_bits(self.whitening_bits[1].load(Ordering::Relaxed)),
                f32::from_bits(self.whitening_bits[2].load(Ordering::Relaxed)),
                f32::from_bits(self.whitening_bits[3].load(Ordering::Relaxed)),
            ],
            calibration_seq: self.calibration_seq.load(Ordering::Relaxed),
            weak_channel: self.weak_channel.load(Ordering::Relaxed),
            abs_locked: self.tc_abs_locked.load(Ordering::Relaxed),
            abs_position_secs: f64::from_bits(
                self.tc_abs_position_secs_bits.load(Ordering::Relaxed),
            ),
            sticker_drift_ms: f64::from_bits(self.tc_sticker_drift_ms_bits.load(Ordering::Relaxed)),
            pitch_settled: self.tc_pitch_settled.load(Ordering::Relaxed),
            measure_progress: f32::from_bits(self.tc_measure_progress_bits.load(Ordering::Relaxed)),
            vinyl: self.tc_vinyl.load(Ordering::Relaxed),
            platter_rpm: self.tc_platter_rpm.load(Ordering::Relaxed),
            position_code: self.tc_position_code.load(Ordering::Relaxed),
            synthetic: self.tc_synthetic.load(Ordering::Relaxed),
            counting: self.tc_counting.load(Ordering::Relaxed),
            phase_lost: self.tc_phase_lost.load(Ordering::Relaxed),
            detecting_vinyl: self.tc_detecting_vinyl.load(Ordering::Relaxed),
            wiring: self.tc_wiring.load(Ordering::Relaxed),
        }
    }

    pub(crate) fn store_position(&self, frames: f64) {
        self.position_bits
            .store(frames.to_bits(), Ordering::Relaxed);
    }

    /// Read the current playhead in **track frames**.
    #[must_use]
    pub fn load_position(&self) -> f64 {
        f64::from_bits(self.position_bits.load(Ordering::Relaxed))
    }

    pub(crate) fn store_playing(&self, playing: bool) {
        self.is_playing.store(playing, Ordering::Relaxed);
    }

    /// `true` while the deck is advancing its playhead.
    #[must_use]
    pub fn load_playing(&self) -> bool {
        self.is_playing.load(Ordering::Relaxed)
    }

    pub(crate) fn store_at_end(&self, at_end: bool) {
        self.at_end.store(at_end, Ordering::Relaxed);
    }

    /// `true` once the playhead has walked off the end of the
    /// source.
    #[must_use]
    pub fn load_at_end(&self) -> bool {
        self.at_end.load(Ordering::Relaxed)
    }

    /// Publish the active loop region for the UI (audio-thread or
    /// command-apply writer). Three relaxed stores; RT-safe.
    pub(crate) fn store_loop(&self, active: bool, in_secs: f64, out_secs: f64) {
        self.loop_in_secs_bits
            .store(in_secs.to_bits(), Ordering::Relaxed);
        self.loop_out_secs_bits
            .store(out_secs.to_bits(), Ordering::Relaxed);
        // Store the flag last so a reader that sees `active` also sees
        // coherent endpoints (Relaxed gives no ordering guarantee, but
        // the loop changes far slower than the poll, so this is belt-
        // and-braces rather than load-bearing).
        self.loop_active.store(active, Ordering::Relaxed);
    }

    /// Lock-free read of the deck's active loop region (track seconds).
    #[must_use]
    pub fn load_loop(&self) -> LoopState {
        LoopState {
            active: self.loop_active.load(Ordering::Relaxed),
            in_secs: f64::from_bits(self.loop_in_secs_bits.load(Ordering::Relaxed)),
            out_secs: f64::from_bits(self.loop_out_secs_bits.load(Ordering::Relaxed)),
        }
    }

    pub(crate) fn store_panic_play(&self, panic: bool) {
        self.is_panic_play.store(panic, Ordering::Relaxed);
    }

    /// M10.6b. `true` while the deck is in Panic-Play state.
    #[must_use]
    pub fn load_panic_play(&self) -> bool {
        self.is_panic_play.load(Ordering::Relaxed)
    }

    pub(crate) fn store_duration_secs(&self, secs: f64) {
        self.duration_secs_bits
            .store(secs.to_bits(), Ordering::Relaxed);
    }

    /// Read the loaded track's wall-clock duration. Zero when no
    /// track is loaded.
    #[must_use]
    pub fn load_duration_secs(&self) -> f64 {
        f64::from_bits(self.duration_secs_bits.load(Ordering::Relaxed))
    }

    pub(crate) fn store_has_track(&self, has: bool) {
        self.has_track.store(has, Ordering::Relaxed);
    }

    /// `true` while a File-mode track is loaded on the deck.
    #[must_use]
    pub fn load_has_track(&self) -> bool {
        self.has_track.load(Ordering::Relaxed)
    }

    /// Override the host time used by the next
    /// [`Self::publish_position_secs`] call. See the docstring on
    /// `publish_host_ns_override` for the motivation.
    /// `Engine::set_block_output_host_ns` calls this on every deck
    /// immediately before draining the audio block. Set `0` to
    /// disable.
    pub fn set_publish_host_ns_override(&self, ns: u64) {
        self.publish_host_ns_override.store(ns, Ordering::Release);
    }

    /// Publish the playhead (in wall-clock seconds) together with
    /// the host time at which it was written and the rate at
    /// which it is advancing.
    ///
    /// `rate` here is wall-time-rate: seconds of track time per
    /// second of CPU wall time. For 1.0× File-mode playback this
    /// is 1.0 regardless of any engine/track SR mismatch. Callers
    /// must normalise out the SR ratio that [`Deck::set_rate`]
    /// bakes into `self.rate` before passing the value in. Set to
    /// 0.0 on pause / seek / no-source so the FFI extrapolator
    /// freezes the playhead.
    ///
    /// Single audio-thread writer per deck, seqlock-protected so
    /// a lock-free reader sees a coherent triple. RT-safe: vDSO
    /// `Instant::now`, three relaxed stores, two fences, two
    /// seqlock stores. No allocation, no syscall, no spin.
    ///
    /// When [`Self::publish_host_ns_override`] is non-zero the
    /// publish uses that value as the `host_time_ns` paired with
    /// `secs` instead of capturing `host_time_ns()` at publish
    /// time, so the `(position, host_time)` pair is coherent
    /// against the audio hardware clock rather than carrying
    /// CPU-scheduling jitter from the render thread.
    pub(crate) fn publish_position_secs(&self, secs: f64, rate: f64) {
        let override_ns = self.publish_host_ns_override.load(Ordering::Acquire);
        let host_ns = if override_ns != 0 {
            override_ns
        } else {
            host_time_ns()
        };
        let seq = self.publish_seq.load(Ordering::Relaxed);
        // Move the seq into the "odd" / writing state so a reader
        // sandwiching its load between the two seq writes will
        // detect the in-flight update and retry.
        self.publish_seq
            .store(seq.wrapping_add(1), Ordering::Release);
        fence(Ordering::Release);
        self.position_secs_bits
            .store(secs.to_bits(), Ordering::Relaxed);
        self.publish_host_ns.store(host_ns, Ordering::Relaxed);
        self.rate_bits.store(rate.to_bits(), Ordering::Relaxed);
        fence(Ordering::Release);
        self.publish_seq
            .store(seq.wrapping_add(2), Ordering::Release);
    }

    /// Read the current playhead in **wall-clock seconds**.
    ///
    /// This is the raw value last published by the audio thread,
    /// **without extrapolation**. Use [`Self::load_publish_state`]
    /// when you want a smooth render-time playhead (see PRD §2.2.6).
    #[must_use]
    pub fn load_position_secs(&self) -> f64 {
        f64::from_bits(self.position_secs_bits.load(Ordering::Relaxed))
    }

    /// **M11d.6 round 6.** Lock-free read of the coherent
    /// `(host_time_ns, position_secs, rate)` triple. Returns the
    /// values that were in-flight together for one audio render
    /// block. The seqlock retries internally if a writer is
    /// mid-publish; in practice this happens once per audio
    /// block (~5–11 ms), so the reader spins at most once or
    /// twice.
    #[must_use]
    pub fn load_publish_state(&self) -> PublishState {
        loop {
            let s1 = self.publish_seq.load(Ordering::Acquire);
            // Writer is in the middle of a publish — back off and
            // retry. The audio thread's publish window is
            // <1 microsecond, so a `spin_loop` hint plus immediate
            // retry is sufficient.
            if s1 & 1 != 0 {
                std::hint::spin_loop();
                continue;
            }
            fence(Ordering::Acquire);
            let position_secs = f64::from_bits(self.position_secs_bits.load(Ordering::Relaxed));
            let host_time_ns = self.publish_host_ns.load(Ordering::Relaxed);
            let rate = f64::from_bits(self.rate_bits.load(Ordering::Relaxed));
            fence(Ordering::Acquire);
            let s2 = self.publish_seq.load(Ordering::Acquire);
            if s1 == s2 {
                return PublishState {
                    position_secs,
                    host_time_ns,
                    rate,
                };
            }
            // Torn read: writer landed a publish between s1 and
            // s2. Loop. By construction this can only happen once
            // per audio block per reader call.
        }
    }

    /// Engine-relative host time **right now**, in nanoseconds.
    ///
    /// Same clock domain as [`PublishState::host_time_ns`], so the
    /// FFI can compute `(now - publish_host_ns)` to get the
    /// elapsed time since the audio thread last published. Wait-
    /// free, RT-safe (vDSO / `mach_absolute_time` under the hood).
    #[must_use]
    pub fn host_time_now_ns() -> u64 {
        host_time_ns()
    }
}

/// Coherent publish-triple returned by
/// [`DeckSharedState::load_publish_state`]. `position_secs` is the
/// playhead as written by the audio thread at `host_time_ns`,
/// advancing at `rate` seconds-of-playhead per second-of-wall-
/// clock. A reader wanting a smooth render-time playhead computes
/// `position_secs + (now - host_time_ns) * 1e-9 * rate`, clamped
/// to a sane elapsed bound (see [`PublishState::extrapolated_secs`]).
#[derive(Debug, Clone, Copy)]
pub struct PublishState {
    /// Last-published playhead in wall-clock seconds (unclamped;
    /// may be negative or beyond track end during scratching).
    pub position_secs: f64,
    /// Engine-relative host time when the audio thread wrote
    /// `position_secs`. Use [`DeckSharedState::host_time_now_ns`]
    /// for the matching "now" value.
    pub host_time_ns: u64,
    /// Seconds-of-playhead per second-of-wall-clock. `1.0` for
    /// ordinary forward playback, negative for reverse, `0.0`
    /// for paused or unloaded.
    pub rate: f64,
}

impl PublishState {
    /// Maximum wall-clock seconds the FFI will extrapolate forward
    /// from a publish before clamping. A stalled audio thread
    /// would otherwise let the renderer extrapolate into nonsense;
    /// 100 ms is ~10 audio blocks worth of headroom, far longer
    /// than any healthy publish interval, but short enough that
    /// a real stall is visibly frozen instead of running away.
    const MAX_EXTRAPOLATION_SECS: f64 = 0.100;

    /// Extrapolate the publish forward to the moment of the call.
    ///
    /// `now_ns` should come from [`DeckSharedState::host_time_now_ns`]
    /// so the clock domains match. Elapsed time is clamped to
    /// `[0, 100 ms]` so a hung audio thread can't drive the
    /// playhead off into the future.
    #[must_use]
    pub fn extrapolated_secs(&self, now_ns: u64) -> f64 {
        let elapsed_ns = now_ns.saturating_sub(self.host_time_ns);
        // `u64` → `f64` is lossy past 2^53 ns (~104 days). The
        // clamp below makes that lossless in every realistic case.
        #[allow(clippy::cast_precision_loss)]
        let elapsed_secs = (elapsed_ns as f64 * 1e-9).clamp(0.0, Self::MAX_EXTRAPOLATION_SECS);
        self.position_secs + elapsed_secs * self.rate
    }
}

impl Default for DeckSharedState {
    fn default() -> Self {
        Self::new()
    }
}

/// Room for tracks waiting for the engine to take them away.
const PENDING_DISPOSAL_SLOTS: usize = 4;

/// In-flight de-click crossfade state.
///
/// `Idle` is the steady state. `Active` is set whenever a transport
/// mutation happens that would otherwise produce a sample-discontinuity:
/// source change, position jump, play/pause flip. The deck holds onto
/// the *previous* source/position/playing/rate values for the duration
/// of the ramp so the render can mix the old output (fading down) with
/// the new output (fading up).
///
/// `prev_source` leaves through [`Deck::retire`] once the ramp completes:
/// the audio thread must not drop the last `Arc<Track>` (it would call
/// `dealloc`), so a track nothing else on the deck holds goes to the engine
/// and from there through the trash channel.
#[derive(Debug)]
enum DeclickState {
    Idle,
    Active {
        prev_source: Option<Arc<Track>>,
        prev_position: f64,
        prev_rate: f64,
        /// The old side fades from its own level: a load or a scratch sets
        /// the new track's gain in the same breath.
        prev_gain: f32,
        prev_playing: bool,
        /// The old side was the key-lock stretcher's output, so the fade
        /// carries on from the stretcher, not from a raw read at
        /// `prev_position`: the two are not the same waveform, and
        /// starting the fade from the raw read cut from one to the other
        /// in a sample (a reverse loop engaged on a pitched, key-locked
        /// deck stepped 50–90× a normal sample, 2026-11-22).
        prev_stretched: bool,
        /// Between two jumps of a search, on the longer envelope.
        search: bool,
        /// Counts down from `envelope.len()` to 0.
        samples_remaining: u32,
    },
}

/// A single deck's transport + audio source state.
///
/// Two views of the deck exist:
///
/// - the **audio-thread Deck** (this struct) holds the playhead, source,
///   and renders audio. Owned by the [`crate::Engine`].
/// - the **main-thread proxy** ([`crate::handle::DeckCommand`]) sends
///   commands to mutate this deck and reads the latest position via the
///   shared atomic snapshot.
///
/// They communicate through `Arc<DeckSharedState>`, written by the audio
/// thread once per render block and read with `Relaxed` ordering by the UI.
#[derive(Debug)]
pub struct Deck {
    source: Option<Arc<Track>>,

    /// Current playhead, in **track frames**, as a floating-point value.
    /// Sample-accurate over very long tracks (`f64`).
    position: f64,

    /// Playback rate in **track-frames per output-frame**. Already factors
    /// in the engine vs track sample-rate ratio. Set via [`Deck::set_rate`].
    rate: f64,

    /// Linear gain applied to the deck's contribution to the mix. `1.0` is
    /// unity. Range checked at set-time but not in render (RT discipline).
    gain: f32,

    /// True when this deck contributes audio to the engine output. False
    /// means the deck is muted and renders silence (without advancing).
    playing: bool,

    /// Atomic snapshot shared with the main-thread handle. Audio-thread-only
    /// writes; `Arc::clone` happens off-RT in the constructor.
    shared: Arc<DeckSharedState>,

    /// Crossfade table used to absorb transport-induced discontinuities.
    /// Shared (read-only) across decks of the same engine.
    declick_envelope: Arc<DeclickEnvelope>,
    /// The longer one between the jumps of a search.
    search_envelope: Arc<DeclickEnvelope>,

    /// Current de-click ramp state.
    declick: DeclickState,

    /// Tracks this deck is done with and may hold the last reference to.
    /// The engine takes them after every command and every block and
    /// ferries them through the trash channel. Empty in the steady state;
    /// one command retires two at most.
    pending_disposal: [Option<Arc<Track>>; PENDING_DISPOSAL_SLOTS],

    /// Exact playhead advance (in **track frames**) to apply across
    /// the next render block, accumulated via
    /// [`Deck::advance_position_frames`] (M6 absolute timecode).
    /// While set, the block still integrates `rate` per sample for
    /// the intra-block resampling slope, but the block-boundary
    /// position is re-pinned to `block_start + pending_advance` —
    /// killing integration drift without a declick (the sub-frame
    /// correction per block is far below audibility). `None` in the
    /// steady state and whenever the deck is driven by rate alone.
    pending_advance: Option<f64>,

    /// Active loop region as `(in_frames, out_frames)` in **track
    /// frames**, or `None` when no loop is engaged. While set, the
    /// render wraps the playhead at `out_frames` back to `in_frames`
    /// with a short seam crossfade (see [`Self::render_into`]). Loops
    /// are an internal-playback feature (Prep); the timecode absolute
    /// advance (`pending_advance`) is never set at the same time, and
    /// the render guards against the two colliding.
    loop_region: Option<(f64, f64)>,

    /// The join of a loop that was let go in the middle of it, for as long
    /// as it takes to fade out of it.
    leaving: Option<LoopSeam>,

    /// M14 key lock (master tempo): when `true`, render engages the
    /// selected [`Self::stretch_backend`] to hold pitch while tempo
    /// follows `rate` — subject to the scratch-aware auto-bypass. The
    /// engaged DSP + state machine land in M14.3b; this flag is the
    /// user-set enable, plumbed via [`Command::DeckSetKeyLock`].
    key_lock_enabled: bool,

    /// How much faster than the band played it the last block played the
    /// record, to hold it to its tempo ([`crate::steady`]); `None` when
    /// the block was not steadied. Read at the top of a block it says
    /// what the DJ's switch wants of the stretcher, which is the question
    /// the engage decision asks.
    steadying: Option<f64>,

    /// M14 live A/B: which time-stretch engine engages when key lock is
    /// on. `ResamplerOnly` means "never engage" (no key lock — pitch
    /// shifts with rate). Plumbed via [`Command::DeckSetStretchBackend`].
    stretch_backend: dub_stretch::StretchBackend,

    /// Resident key-lock stretchers (both backends), preallocated off-RT.
    stretchers: DeckStretchers,

    /// Engaged-path input scratch — one [`KL_FEED_HOP`] feed, interleaved.
    stretch_in: Box<[f32]>,

    /// Engaged-path output scratch — pitch-corrected frames awaiting playout.
    stretch_out: Box<[f32]>,
    /// Valid frames in [`Self::stretch_out`].
    stretch_out_len: usize,
    /// Next frame to play out of [`Self::stretch_out`].
    stretch_out_read: usize,

    /// Read-ahead cursor (track frames) feeding the stretcher while engaged.
    /// Leads [`Self::position`] by the pipeline latency; the audible playhead
    /// (`position`) still advances by `new_increment` per output frame, so the
    /// publish path is unchanged.
    read_cursor: f64,

    /// Key-lock engage state machine.
    lock_state: KeyLockState,

    /// Previous block's `rate`, for the scratch-detect slew.
    prev_rate: f64,

    /// Consecutive frames the deck has been settle-eligible. Key lock engages
    /// only once this reaches [`KL_SETTLE_FRAMES`]; any disqualifying block
    /// resets it to 0.
    settle_frames: u32,

    /// Run-down weight in `0..=1`: how much the platter is *decelerating
    /// toward a stop* (motor off / a hand brake), as opposed to riding at
    /// a steady slower speed. It accumulates the block-to-block rate drop
    /// and is reduced by any acceleration plus a slow decay, so a steady
    /// fader ride sits near 0 (key lock keeps holding pitch) while a
    /// genuine run-down climbs toward 1 (key lock lets go early, so the
    /// record sounds like it is stopping instead of the stretcher
    /// granulating — the "robot voice" residual, Daniel 2026-12-04).
    kl_rundown: f64,

    /// Equal-power envelope ([`KL_XFADE_MS`]) for the bypass↔engaged crossfade.
    lock_xfade: Arc<DeclickEnvelope>,
}

/// The fastest a block is played to end where the record is, in track frames
/// a frame. No hand turns one this fast: further off is a jump, and the next
/// block begins there.
const MOST_RAW_INCREMENT: f64 = 24.0;

/// Equal-shape seam crossfade applied at the loop wrap so the
/// waveform discontinuity between `out` and `in` is inaudible. A few
/// milliseconds is enough — the boundaries are already whole-beat
/// phase-aligned, so the crossfade only has to hide sample-level
/// content difference, not a rhythmic jump. Capped at a quarter of the
/// loop length so very short loops keep a real body.
const LOOP_XFADE_SECS: f64 = 0.004;

// === M14 key lock (master tempo) tunables. ===

/// Frames fed to the engaged stretcher per refill. A small hop keeps the
/// stretcher's internal buffering minimal and the per-callback cost even.
const KL_FEED_HOP: usize = 256;
/// Bypass ↔ engaged equal-power crossfade duration (PRD §6.1.1: 20–30 ms).
const KL_XFADE_MS: f32 = 25.0;
/// Below this |rate| key lock bypasses (near-pause: pitch_scale would blow up).
const KL_MIN_RATE: f64 = 0.10;
/// Above this |rate| key lock bypasses (extreme varispeed a stretcher
/// can't track musically; also the resampler is fine there).
const KL_MAX_RATE: f64 = 2.0;
/// How far from the record's own speed key lock holds the pitch in full,
/// as a ratio either way: 0.75–1.33×, past the widest ride a fader makes
/// with a tune still playing.
const KL_HOLD_FULL: f64 = 4.0 / 3.0;
/// And where it has let go altogether: half speed, or double. Between
/// the two the pitch it plays glides from the record's own to the
/// platter's, so a platter running down (the motor switched off, a
/// brake) sounds like a record stopping and not like the stretcher: held
/// to a tenth of the speed it was a robot's voice (Daniel, 2026-11-29).
const KL_HOLD_NONE: f64 = 2.0;
/// `|Δrate|` per block at or below which the deck counts as "settled" this
/// block (a candidate for engaging — gated further by the settle timer).
const KL_SLEW_ENGAGE: f64 = 0.05;
/// `|Δrate|` per block that forces bypass (scratch / fast jog). Set well above a
/// deliberate pitch-fader / pitch-button step so those stay engaged (the
/// stretcher just retunes `pitch_scale`); only fast excursions bypass. The wide
/// hysteresis vs `KL_SLEW_ENGAGE` also stops engage/disengage flapping.
const KL_SLEW_DISENGAGE: f64 = 0.35;
/// Frames the deck must stay continuously settled before key lock engages
/// (~50 ms at 48 kHz). Prevents the engage from "kicking in" during the brief
/// lulls of a scratch — which was audible as repeated re-engage clicks.
const KL_SETTLE_FRAMES: u32 = 2_400;

/// Largest per-block M6 re-pin correction the engaged key-lock path absorbs
/// by nudging the stretcher's read cursor (~5 ms at 48 kHz). A platter's
/// block-to-block wobble is a small fraction of a frame; anything this big is
/// a discontinuity (needle drop, a stuck decoder recovering) and re-primes.
const KL_MAX_REPIN_FRAMES: f64 = 256.0;

/// How fast a sustained platter drop fills [`Deck::kl_rundown`]: each
/// block's rate drop is multiplied by this before it accrues. Chosen so a
/// motor-off spindown reaches full let-go across the full-hold zone
/// (roughly unity down to [`KL_HOLD_FULL`]⁻¹) rather than stretching —
/// and granulating — all the way through it.
///
/// **Needs an ear on the rig to settle** (Daniel tuned the glide edges by
/// ear, 2026-11-29 / 2026-12-04): larger lets go sooner and kills more of
/// the robot but dips pitch more during a deliberate fader ride down;
/// smaller holds a ride better but leaves more of the run-down stretched.
const KL_RUNDOWN_GAIN: f64 = 3.0;

/// Walk-back of [`Deck::kl_rundown`] toward full hold, a second of
/// playing: 1.8 s from full let-go to full hold. An active run-down drops
/// far more than this so it still climbs; a platter that has settled at a
/// steady speed — the end of a fader ride — returns to holding pitch.
/// By time, not by block: counted by block it took twice as long at the
/// 512 frames an SL 3 runs at as at the 256 the tests did.
const KL_RUNDOWN_DECAY_PER_SEC: f64 = 0.5625;

/// The pitch a key-locked deck plays at with no run-down, as a ratio of
/// the record's own: 1 within a fader's reach ([`KL_HOLD_FULL`]), the
/// platter's from [`KL_HOLD_NONE`] out, and a glide in the octave's terms
/// between. The render path calls [`key_lock_pitch_rundown`]; this is the
/// `rundown == 0` reference the tests check the glide against.
#[cfg(test)]
fn key_lock_pitch(rate: f64) -> f64 {
    key_lock_pitch_rundown(rate, 0.0)
}

/// As [`key_lock_pitch`], but a `rundown` weight in `0..=1` pulls the
/// held pitch toward the platter's own early — so a platter running down
/// (motor off / brake) sounds like a record stopping, not the stretcher
/// granulating in the full-hold zone (the "robot voice", Daniel
/// 2026-12-04). At `rundown == 0` it is exactly [`key_lock_pitch`]; at
/// `1` it plays the platter pitch regardless of how close the rate is to
/// unity, so the stretcher runs at unity tempo (no stretching, no click).
fn key_lock_pitch_rundown(rate: f64, rundown: f64) -> f64 {
    if !(rate.is_finite() && rate > 0.0) {
        return 1.0;
    }
    let away = rate.ln().abs();
    let (full, none) = (KL_HOLD_FULL.ln(), KL_HOLD_NONE.ln());
    let held = ((none - away) / (none - full)).clamp(0.0, 1.0);
    let held_eff = held * (1.0 - rundown.clamp(0.0, 1.0));
    rate.powf(1.0 - held_eff)
}

/// Per-deck resident key-lock stretcher, preallocated off-RT.
struct DeckStretchers {
    splice: dub_stretch::SpliceStretcher,
}

impl DeckStretchers {
    /// Build the stretcher sized for `engine_sr`. Off-RT (allocates).
    fn new(engine_sr: f32) -> Self {
        Self {
            splice: dub_stretch::SpliceStretcher::new(engine_sr),
        }
    }
}

// The stretchers hold large preallocated buffers (and, under the feature, an
// FFI handle) — opaque in `Deck`'s `Debug`.
impl std::fmt::Debug for DeckStretchers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeckStretchers").finish_non_exhaustive()
    }
}

/// Key-lock engage state machine (per deck, audio thread). See PRD §6.1.1.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum KeyLockState {
    /// Raw resampler — pitch shifts with rate. The default and the scratch /
    /// reverse / extreme-rate path.
    Bypassed,
    /// Crossfading bypass → engaged over the equal-power envelope (index `i`).
    Engaging { i: u32 },
    /// Stretcher fully engaged — pitch held.
    Engaged,
    /// Crossfading engaged → bypass over the same envelope (index `i`):
    /// the stretcher's stream fades out while the raw read fades in. Going
    /// straight to `Bypassed` cut from one waveform to another — the
    /// stretched audio is not the raw read at the playhead — and clicked
    /// whenever key lock was switched off, or a loop switched steadying
    /// off, on a deck whose pitch was not the record's.
    Disengaging { i: u32 },
}

impl Deck {
    /// Construct an empty deck with no track loaded. Allocates the shared
    /// atomic state — call this off the audio thread.
    ///
    /// The declick envelope is shared across the engine's decks; cloning
    /// the `Arc` is cheap.
    #[must_use]
    pub fn new(declick_envelope: Arc<DeclickEnvelope>, engine_sr: f32) -> Self {
        Self::with_shared(
            declick_envelope,
            Arc::new(DeckSharedState::new()),
            engine_sr,
        )
    }

    /// Construct an empty deck that publishes its transport into
    /// the caller-provided `shared` slot (M11d.6 round 5). Used by
    /// the FFI so the same `Arc<DeckSharedState>` survives
    /// `start_thru` / `stop_thru` cycles — a render thread that
    /// captured the Arc once never has to swap it on engine
    /// restart, and `DubEngine::position_snapshot` reads atomics
    /// that exist for the lifetime of the process.
    ///
    /// The caller should pass a freshly [`DeckSharedState::reset`]-ed
    /// slot when the engine is being (re)started; this constructor
    /// does not touch the atomics.
    #[must_use]
    pub fn with_shared(
        declick_envelope: Arc<DeclickEnvelope>,
        shared: Arc<DeckSharedState>,
        engine_sr: f32,
    ) -> Self {
        let stretchers = DeckStretchers::new(engine_sr);
        // Size the playout scratch from the stretcher's own bound.
        let out_cap = stretchers
            .splice
            .max_output_for(KL_FEED_HOP)
            .max(KL_FEED_HOP * 2);
        Self {
            source: None,
            position: 0.0,
            rate: 1.0,
            gain: 1.0,
            playing: false,
            shared,
            declick_envelope,
            search_envelope: DeclickEnvelope::new(engine_sr, SEARCH_DECLICK_MS),
            declick: DeclickState::Idle,
            pending_disposal: [const { None }; PENDING_DISPOSAL_SLOTS],
            pending_advance: None,
            loop_region: None,
            leaving: None,
            key_lock_enabled: false,
            steadying: None,
            stretch_backend: dub_stretch::StretchBackend::DubOwn,
            stretchers,
            stretch_in: vec![0.0; KL_FEED_HOP * 2].into_boxed_slice(),
            stretch_out: vec![0.0; out_cap * 2].into_boxed_slice(),
            stretch_out_len: 0,
            stretch_out_read: 0,
            read_cursor: 0.0,
            lock_state: KeyLockState::Bypassed,
            prev_rate: 1.0,
            settle_frames: 0,
            kl_rundown: 0.0,
            lock_xfade: DeclickEnvelope::new(engine_sr, KL_XFADE_MS),
        }
    }

    /// Return a clone of the shared state Arc.
    ///
    /// Production callers now pre-allocate the
    /// `Arc<DeckSharedState>` and pass it to [`Self::with_shared`]
    /// (M11d.6 round 5); this accessor stays in the API for tests
    /// that need to poke the audio-thread atomics directly.
    #[allow(dead_code)]
    pub(crate) fn shared(&self) -> Arc<DeckSharedState> {
        self.shared.clone()
    }

    /// Forward timecode signal-quality telemetry to the deck's
    /// shared state without cloning the `Arc` (RT-safe; called every
    /// block from `drive_timecode_inputs`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn publish_timecode_telemetry(
        &self,
        confidence: f32,
        amplitude: f32,
        lock_state: u8,
        has_input: bool,
        display_rate: f64,
        abs_locked: bool,
        abs_position_secs: f64,
        sticker_drift_ms: f64,
        pitch_settled: bool,
        measure_progress: f32,
    ) {
        self.shared.publish_timecode_telemetry(
            confidence,
            amplitude,
            lock_state,
            has_input,
            display_rate,
            abs_locked,
            abs_position_secs,
            sticker_drift_ms,
            pitch_settled,
            measure_progress,
        );
    }

    /// Forward what calibration named on this needle to the deck's
    /// shared state (RT-safe; called from `drive_timecode_inputs`).
    pub(crate) fn publish_vinyl(&self, named: Option<dub_timecode::Detection>, flags: VinylFlags) {
        self.shared.publish_vinyl(named, flags);
    }

    /// Forward auto source-detection + calibration state to the deck's
    /// shared state (RT-safe; called from `drive_timecode_inputs`).
    pub(crate) fn publish_source_state(
        &self,
        control_mode: u8,
        source_class: u8,
        calibrated: bool,
        calibrating: bool,
        overridden: bool,
    ) {
        self.shared.publish_source_state(
            control_mode,
            source_class,
            calibrated,
            calibrating,
            overridden,
        );
    }

    /// Forward the installed whitening matrix + calibration counter to
    /// the deck's shared state (RT-safe; diagnostic).
    pub(crate) fn publish_calibration(&self, whitening: [[f64; 2]; 2], seq: u32, weak_channel: u8) {
        self.shared
            .publish_calibration(whitening, seq, weak_channel);
    }

    /// Audio-thread hook: pin the `host_time_ns` the next
    /// [`DeckSharedState::publish_position_secs`] call will pair
    /// with `position_secs`. Forwards to
    /// [`DeckSharedState::set_publish_host_ns_override`]; lives on
    /// `Deck` so [`crate::Engine::set_block_output_host_ns`] can
    /// fan out across both decks without exposing `shared()` as
    /// public. RT-safe (one relaxed store per deck per block).
    pub fn set_publish_host_ns_override(&self, ns: u64) {
        self.shared.set_publish_host_ns_override(ns);
    }

    /// Load a track. Resets the playhead to position 0. Wraps the source
    /// change in a de-click ramp so a fresh load fades in smoothly from
    /// silence (or from whatever was previously playing).
    pub fn set_source(&mut self, track: Arc<Track>) {
        self.start_declick();
        let duration_secs = Self::track_duration_secs(&track);
        self.replace_source(Some(track));
        self.position = 0.0;
        self.kl_rundown = 0.0;
        // A new track invalidates any loop set against the old one.
        self.loop_region = None;
        self.leaving = None;
        self.shared.store_loop(false, 0.0, 0.0);
        self.shared.store_position(0.0);
        // Publish (secs=0, rate=0) so a snapshot reader landing
        // between source-set and the first render block sees a
        // pinned playhead instead of extrapolating off the prior
        // track's rate. The audio thread will overwrite both with
        // the real values on the next render block.
        self.shared.publish_position_secs(0.0, 0.0);
        self.shared.store_at_end(false);
        // Publish duration + has_track before we return so a
        // lock-free position_snapshot reader on another thread
        // observes the new track at the same moment the audio
        // thread does. Audio-thread safe: pure atomic stores.
        self.shared.store_duration_secs(duration_secs);
        self.shared.store_has_track(true);
    }

    /// Swap the deck's track for `track`. The previous source (if any)
    /// is held by the de-click state while it fades out, then taken by
    /// the engine via [`Deck::take_pending_disposal`] and bounced through
    /// the trash channel — the audio thread never frees a track.
    ///
    /// Used by [`crate::Engine`] when applying [`crate::Command::DeckLoad`].
    pub fn swap_source(&mut self, track: Arc<Track>) {
        self.start_declick();
        let duration_secs = Self::track_duration_secs(&track);
        self.replace_source(Some(track));
        self.position = 0.0;
        self.kl_rundown = 0.0;
        self.loop_region = None;
        self.leaving = None;
        self.shared.store_loop(false, 0.0, 0.0);
        self.shared.store_position(0.0);
        self.shared.publish_position_secs(0.0, 0.0);
        self.shared.store_at_end(false);
        self.shared.store_duration_secs(duration_secs);
        self.shared.store_has_track(true);
    }

    /// Go on with a tune another deck or a park has had, where it was, with
    /// its gain and in the loop it was in.
    pub(crate) fn take_over(
        &mut self,
        track: Arc<Track>,
        position_frames: f64,
        gain: f32,
        loop_region: Option<(f64, f64)>,
    ) {
        self.swap_source(track);
        self.set_position_frames(position_frames);
        self.set_gain(gain);
        if let Some((start, stop)) = loop_region {
            self.set_loop(start, stop);
        }
    }

    /// Clear the loaded track. The deck fades to silence over the
    /// declick window then renders silence afterward.
    pub fn clear_source(&mut self) {
        self.start_declick();
        self.replace_source(None);
        self.position = 0.0;
        // A loop is set against a specific track's frames and means
        // nothing without it — same reasoning as `set_source`. Missing
        // this left a region on a sourceless deck (and a loop bracket
        // drawn in the UI) when a looping deck switched to Thru / FX.
        self.loop_region = None;
        self.leaving = None;
        self.shared.store_loop(false, 0.0, 0.0);
        self.shared.store_position(0.0);
        self.shared.publish_position_secs(0.0, 0.0);
        self.shared.store_at_end(false);
        self.shared.store_duration_secs(0.0);
        self.shared.store_has_track(false);
    }

    /// Compute wall-clock duration of a track in seconds. Pulled out
    /// of [`Self::set_source`] / [`Self::swap_source`] so both paths
    /// publish the same value, and so the conversion lives in one
    /// place (frames as `u64` → `f64`, sample rate as `u32` → `f64`,
    /// guarding against a zero sample rate).
    #[allow(clippy::cast_precision_loss)]
    fn track_duration_secs(track: &Track) -> f64 {
        let sr = f64::from(track.sample_rate());
        if sr > 0.0 {
            track.frames() as f64 / sr
        } else {
            0.0
        }
    }

    /// Begin a de-click ramp.
    ///
    /// Snapshots the *current* (about-to-become-old) deck state into
    /// `DeclickState::Active`. The caller then mutates `self` to the
    /// new state. The render loop crossfades old → new over
    /// `declick_envelope.len()` samples.
    ///
    /// A command may change several things: start, track, place, level.
    /// Only the first finds the deck as it is being heard; until a ramp
    /// has rendered a sample, what it fades from stands. Taking a fresh
    /// snapshot each time faded from a state nobody had heard, which cut
    /// off the one they had.
    fn start_declick(&mut self) {
        self.start_ramp(false);
    }

    fn start_ramp(&mut self, search: bool) {
        let envelope = if search {
            &self.search_envelope
        } else {
            &self.declick_envelope
        };
        let n = envelope.len();
        if matches!(
            &self.declick,
            DeclickState::Active { samples_remaining, search, .. }
                if *samples_remaining == self.ramp(*search).len()
        ) {
            return;
        }
        let stretched = self.playing
            && matches!(
                self.lock_state,
                KeyLockState::Engaged | KeyLockState::Engaging { .. }
            );
        let cut_short = std::mem::replace(
            &mut self.declick,
            DeclickState::Active {
                prev_source: self.source.clone(),
                prev_position: self.position,
                prev_rate: self.rate,
                prev_gain: self.gain,
                prev_playing: self.playing,
                prev_stretched: stretched,
                search,
                samples_remaining: n,
            },
        );
        self.retire_ramp(cut_short);
    }

    fn ramp(&self, search: bool) -> &DeclickEnvelope {
        if search {
            &self.search_envelope
        } else {
            &self.declick_envelope
        }
    }

    /// Put `track` on the deck, letting go of the one that was there.
    fn replace_source(&mut self, track: Option<Arc<Track>>) {
        if let Some(old) = std::mem::replace(&mut self.source, track) {
            self.retire(old);
        }
    }

    /// Let go of one reference to a track without ever freeing it here.
    ///
    /// While the deck holds the same track somewhere else, this one cannot
    /// be the last and is simply dropped: a start, a stop or a cue ends
    /// with the fade's reference to the track that is still playing, and
    /// sending each to the trash filled it within a few minutes.
    fn retire(&mut self, track: Arc<Track>) {
        let fading = match &self.declick {
            DeclickState::Active { prev_source, .. } => prev_source.as_ref(),
            DeclickState::Idle => None,
        };
        let held = self
            .source
            .as_ref()
            .into_iter()
            .chain(fading)
            .chain(self.pending_disposal.iter().flatten())
            .any(|other| Arc::ptr_eq(other, &track));
        if held {
            return;
        }
        match self.pending_disposal.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => *slot = Some(track),
            // The engine empties the slots after every command, so this is
            // out of reach. Leaking a track beats freeing it here.
            None => std::mem::forget(track),
        }
    }

    fn retire_ramp(&mut self, ramp: DeclickState) {
        if let DeclickState::Active {
            prev_source: Some(track),
            ..
        } = ramp
        {
            self.retire(track);
        }
    }

    /// Engine-only: a track this deck has finished with, if there is one,
    /// to be routed through the trash channel. Call until it returns
    /// `None`. A de-click ramp that ended in the last block gives up the
    /// track it faded out here.
    pub(crate) fn take_pending_disposal(&mut self) -> Option<Arc<Track>> {
        if matches!(
            self.declick,
            DeclickState::Active {
                samples_remaining: 0,
                ..
            }
        ) {
            let done = std::mem::replace(&mut self.declick, DeclickState::Idle);
            self.retire_ramp(done);
        }
        self.pending_disposal.iter_mut().find_map(Option::take)
    }

    /// Borrow the loaded track, if any.
    #[must_use]
    pub fn source(&self) -> Option<&Arc<Track>> {
        self.source.as_ref()
    }

    /// Current playback rate in **musical** units
    /// (audio-seconds-per-real-second). `1.0` is realtime at the
    /// track's natural pitch regardless of the engine vs source
    /// sample rates; `2.0` is double speed, `-1.0` is reverse at
    /// realtime, `0.0` is paused.
    #[must_use]
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Track frames the playhead moves per output frame at `engine_sr`,
    /// as of the last block: the platter's rate, with steadying on top.
    /// `None` with no track. What another deck's echo-out needs to know
    /// when this deck's next beat line comes round.
    #[must_use]
    pub fn playhead_increment(&self, engine_sr: f32) -> Option<f64> {
        let track = self.source.as_ref()?;
        if engine_sr <= 0.0 {
            return None;
        }
        Some(
            self.rate * f64::from(track.sample_rate()) / f64::from(engine_sr)
                * self.steadying.unwrap_or(1.0),
        )
    }

    /// Set the playback rate in **musical** units (see
    /// [`Deck::rate`]). `1.0` is realtime at the track's natural
    /// pitch; the deck's render loop converts this into
    /// per-output-sample track-frame increments internally
    /// (`new_increment = rate * track_sr / engine_sr`), so callers
    /// must **not** pre-multiply by the SR ratio. See the
    /// `sample_rate_conversion_44k_to_48k` regression test for the
    /// single-conversion guarantee.
    ///
    /// `0.0` parks the playhead but does not stop the deck — the
    /// engine will still mix in whatever's currently at the
    /// playhead position. `-1.0` plays in reverse at realtime.
    pub fn set_rate(&mut self, rate: f64) {
        self.rate = rate;
    }

    /// Enable/disable key lock (M14). Just records the user intent; the render
    /// state machine reacts on the next block (engaged DSP lands in M14.3b).
    pub fn set_key_lock(&mut self, on: bool) {
        self.key_lock_enabled = on;
    }

    /// Whether this deck holds its key, and with what.
    pub(crate) fn key_lock(&self) -> (bool, dub_stretch::StretchBackend) {
        (self.key_lock_enabled, self.stretch_backend)
    }

    /// Hold the key as another deck does ([`Self::key_lock`]).
    pub(crate) fn set_key_lock_as(&mut self, (on, with): (bool, dub_stretch::StretchBackend)) {
        self.set_key_lock(on);
        self.set_stretch_backend(with);
    }

    /// Select the time-stretch engine used when key lock engages (M14 live
    /// A/B). Field write only; applies on the next engage.
    pub fn set_stretch_backend(&mut self, backend: dub_stretch::StretchBackend) {
        self.stretch_backend = backend;
    }

    /// Key-lock engage decision for the current block: `(can_engage,
    /// must_bypass)`, with slew hysteresis so engage/disengage can't flap at the
    /// threshold. Key lock engages in forward, settled, moderate-rate playback —
    /// **including a timecode deck** (PRD §6.1.1).
    ///
    /// It used to require `!has_m6_advance`, i.e. refuse whenever the M6
    /// absolute advance was driving the deck — which is every timecode deck,
    /// so on the rig the LOCK button lit and the pitch rode the fader
    /// regardless (2026-09-23). The reason was real: the engaged path reads
    /// through its own `read_cursor`, and the M6 re-pin moved the playhead
    /// without it, so the stretched audio would have drifted off the groove.
    /// The re-pin now carries its correction into the cursor (see the end of
    /// `render_into`), which is what makes engaging safe. A scratch still
    /// bypasses through the slew rule, as the PRD's decision logic asks.
    ///
    /// A loop no longer forces bypass: the wrap and its seam crossfade
    /// live in the stretcher's *feed* (`kl_refill`), so the engaged
    /// path sees a continuous stream. Without that, a looped deck at a
    /// pitched platter shifted pitch while an unlooped one did not —
    /// the one thing key lock exists to prevent (§14 #9).
    fn key_lock_engage_decision(&self, declick_active: bool) -> (bool, bool) {
        let backend_ok = match self.stretch_backend {
            dub_stretch::StretchBackend::ResamplerOnly => false,
            dub_stretch::StretchBackend::DubOwn => true,
        };
        // Steadying engages the stretcher whatever the key-lock backend
        // says: that setting is about holding pitch, and with it off the
        // pitch is simply left to the platter.
        // Key lock has something to hold only where it holds at all.
        let holds = self.key_lock_enabled
            && backend_ok
            && self.rate > 1.0 / KL_HOLD_NONE
            && self.rate < KL_HOLD_NONE;
        let base_ok = (holds || self.steadying.is_some())
            && self.playing
            && self.rate.is_finite()
            && self.rate > KL_MIN_RATE
            && self.rate < KL_MAX_RATE
            && !declick_active;
        let slew = (self.rate - self.prev_rate).abs();
        let can_engage = base_ok && slew < KL_SLEW_ENGAGE;
        let must_bypass = !base_ok || slew >= KL_SLEW_DISENGAGE;
        (can_engage, must_bypass)
    }

    /// The current platter run-down weight (`0..=1`). Test-only.
    #[cfg(test)]
    pub(crate) fn kl_rundown_for_test(&self) -> f64 {
        self.kl_rundown
    }

    /// Whether the last block held the record to its tempo: its playhead
    /// then moved by more or less than the platter did, on purpose.
    #[must_use]
    pub fn is_steadying(&self) -> bool {
        self.steadying.is_some() && self.is_stretching()
    }

    /// Whether the last block was heard through the key-lock stretcher.
    pub(crate) fn is_stretching(&self) -> bool {
        matches!(
            self.lock_state,
            KeyLockState::Engaged | KeyLockState::Engaging { .. }
        )
    }

    /// Current playback position in track frames.
    #[must_use]
    pub fn position_frames(&self) -> f64 {
        self.position
    }

    /// Current playhead in **track seconds** (0.0 with no track
    /// loaded). Same conversion as the seek path publishes.
    #[must_use]
    pub fn position_secs(&self) -> f64 {
        self.source.as_ref().map_or(0.0, |track| {
            let sr = f64::from(track.sample_rate());
            if sr > 0.0 {
                self.position / sr
            } else {
                0.0
            }
        })
    }

    /// Whether a track is currently loaded.
    #[must_use]
    pub fn has_track(&self) -> bool {
        self.source.is_some()
    }

    /// Set the playback position in track frames. Clamped to the track's
    /// length when a source is loaded; otherwise stored as-is. Wrapped
    /// in a de-click ramp so seek-induced phase jumps don't click.
    pub fn set_position_frames(&mut self, position: f64) {
        self.start_declick();
        self.go_to(position);
    }

    /// As [`Self::set_position_frames`], one of the many jumps of a search.
    pub(crate) fn search_to_frames(&mut self, position: f64) {
        self.start_ramp(true);
        self.go_to(position);
    }

    fn go_to(&mut self, position: f64) {
        self.position = position;
        self.shared.store_position(position);
        // Mirror in seconds so the lock-free
        // `position_snapshot` FFI surfaces a consistent playhead.
        // Falls back to zero when no track is loaded (sample rate
        // unknown) — same convention as
        // [`Self::track_duration_secs`].
        let secs = match self.source.as_ref() {
            Some(track) => {
                let sr = f64::from(track.sample_rate());
                if sr > 0.0 {
                    position / sr
                } else {
                    0.0
                }
            }
            None => 0.0,
        };
        // Publish (secs, rate=0) on the seek path: the audio
        // thread is between blocks here, so the playhead is
        // momentarily pinned. The next `render_into` will
        // overwrite rate with the steady-state value. Pinning
        // rate to 0 keeps the snapshot reader from extrapolating
        // the seek target forward into the next block.
        self.shared.publish_position_secs(secs, 0.0);
        self.shared.store_at_end(false);
        // A seek invalidates any in-flight absolute advance — it was
        // measured relative to the pre-seek playhead.
        self.pending_advance = None;
    }

    /// Queue an exact playhead advance of `delta_track_frames` (track
    /// frames; negative for reverse) to be applied across the next
    /// render block (M6 absolute timecode). Unlike
    /// [`Deck::set_position_frames`] this is **not** a seek: no
    /// declick ramp, no immediate position write. The render loop
    /// still integrates `rate` per sample (that's what shapes the
    /// audio), then re-pins the block-end position to
    /// `block_start + delta` — so the playhead tracks the groove
    /// exactly instead of accumulating integration drift.
    ///
    /// Multiple calls between renders accumulate. RT-safe: pure field
    /// arithmetic.
    pub fn advance_position_frames(&mut self, delta_track_frames: f64) {
        self.pending_advance = Some(self.pending_advance.unwrap_or(0.0) + delta_track_frames);
    }

    /// Play this block at `rate` and no further than that takes it, whatever
    /// the groove was heard to do.
    pub(crate) fn run_by_itself(&mut self, rate: f64) {
        self.pending_advance = None;
        self.set_rate(rate);
        self.set_playing(true);
    }

    /// Engage a loop over `[in_frames, out_frames)` (track frames).
    ///
    /// This is the audio-thread half of the reverse-loop gesture: the
    /// region is set *behind* a playing head (the bar just heard), so
    /// when the playhead is outside the region we jump it back in with
    /// a de-click — the "repeat what I just heard" starts immediately
    /// and cleanly. Every subsequent wrap is handled per-block in
    /// [`Self::render_into`] with a seam crossfade. No-op on a
    /// non-finite or empty region.
    pub fn set_loop(&mut self, in_frames: f64, out_frames: f64) {
        if !in_frames.is_finite() || !out_frames.is_finite() || out_frames <= in_frames {
            return;
        }
        self.loop_region = Some((in_frames, out_frames));
        if self.position < in_frames || self.position >= out_frames {
            let wrapped =
                crate::looping::wrap_into(self.position, in_frames, out_frames - in_frames);
            // Reuses the seek path: de-click ramp + position store +
            // `position_secs` publish + `pending_advance` clear. It
            // deliberately does *not* touch `loop_region`, so the loop
            // we just set survives the jump.
            self.set_position_frames(wrapped);
        }
        self.publish_loop_state();
    }

    /// The join of the active loop. Capped at a quarter of the loop body so
    /// a short loop keeps some un-crossfaded audio in the middle.
    fn loop_seam(&self) -> Option<LoopSeam> {
        let (start, end) = self.loop_region?;
        let rate = f64::from(self.source.as_ref()?.sample_rate());
        let len = end - start;
        Some(LoopSeam {
            start,
            end,
            len,
            fade: (rate * LOOP_XFADE_SECS).min(len * 0.25).max(0.0),
            left_at: None,
        })
    }

    /// Disengage any active loop. Playback continues forward from the
    /// current position. Idempotent.
    pub fn clear_loop(&mut self) {
        // Let go inside the join, what is heard is part the loop's start
        // already; gone from one frame to the next, that part is a click.
        self.leaving = self.loop_seam().and_then(|seam| {
            let at = if matches!(self.lock_state, KeyLockState::Bypassed) {
                self.position
            } else {
                self.read_cursor
            };
            let mix = seam.mix(at, &self.declick_envelope);
            (mix > 0.0).then_some(LoopSeam {
                left_at: Some((at, mix)),
                ..seam
            })
        });
        self.loop_region = None;
        self.publish_loop_state();
    }

    /// The active loop region `(in_frames, out_frames)`, or `None`.
    #[must_use]
    pub fn loop_region(&self) -> Option<(f64, f64)> {
        self.loop_region
    }

    /// Mirror the frame-domain loop region into the UI-readable shared
    /// atomics, in track seconds. Called whenever the region changes.
    fn publish_loop_state(&self) {
        let (active, in_secs, out_secs) = match (self.loop_region, self.source.as_ref()) {
            (Some((i, o)), Some(track)) => {
                let sr = f64::from(track.sample_rate());
                if sr > 0.0 {
                    (true, i / sr, o / sr)
                } else {
                    (false, 0.0, 0.0)
                }
            }
            _ => (false, 0.0, 0.0),
        };
        self.shared.store_loop(active, in_secs, out_secs);
    }

    /// Linear gain. Default `1.0`.
    #[must_use]
    pub fn gain(&self) -> f32 {
        self.gain
    }

    /// Set the linear gain. Negative values invert phase; out-of-range is
    /// allowed but generally not what the user wants.
    pub fn set_gain(&mut self, gain: f32) {
        self.gain = gain;
    }

    /// Publish this deck's echo-out indicator state (0 off / 1 engaged) into
    /// the shared state (M15). The engine calls this each block after running
    /// the deck's output-bus echo FX. One relaxed store; RT-safe.
    pub(crate) fn store_echo_state(&self, state: u8) {
        self.shared.store_echo_state(state);
    }

    /// Read back this deck's published echo-out indicator state. Used by the
    /// FFI telemetry snapshot and engine tests.
    #[cfg(test)]
    pub(crate) fn load_echo_state(&self) -> u8 {
        self.shared.load_echo_state()
    }

    /// Publish this deck's dub-siren indicator state (0 idle / 1 sounding) into
    /// the shared state (M16). The engine calls this each block after running
    /// the deck's output-bus siren voice. One relaxed store; RT-safe.
    pub(crate) fn store_siren_state(&self, state: u8) {
        self.shared.store_siren_state(state);
    }

    /// Publish this deck's live input level (F-38 stage 3). RT-safe.
    pub(crate) fn store_input_level(&self, rms: f32, peak: f32) {
        self.shared.store_input_level(rms, peak);
    }

    pub(crate) fn store_input_channels(&self, rms: [f32; 2], peak: [f32; 2]) {
        self.shared.store_input_channels(rms, peak);
    }

    pub(crate) fn store_output(&self, peak: f32, routed: bool) {
        self.shared.store_output(peak, routed);
    }

    pub(crate) fn store_scope(&self, frames: &[f32]) {
        self.shared.store_scope(frames);
    }

    /// Read back this deck's published dub-siren indicator state. Used by the
    /// FFI telemetry snapshot and engine tests.
    #[cfg(test)]
    pub(crate) fn load_siren_state(&self) -> u8 {
        self.shared.load_siren_state()
    }

    /// Publish this deck's Quick Scratch state (engine, on engage /
    /// release and each block while parked). RT-safe.
    pub(crate) fn store_quick_scratch(&self, slot: u8, parked_secs: f64) {
        self.shared.store_quick_scratch(slot, parked_secs);
    }

    /// The sampler slot Quick Scratch has on this deck, if any.
    #[must_use]
    pub fn quick_scratch_slot(&self) -> Option<u8> {
        self.shared.load_quick_scratch_slot()
    }

    /// `true` when the deck is currently contributing audio.
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.playing
    }

    /// Set play/pause. Starts a de-click ramp on transitions so
    /// pause/resume fades from/to silence over ~2 ms instead of
    /// snapping the playhead value to zero (or away from zero).
    pub fn set_playing(&mut self, playing: bool) {
        if self.playing != playing {
            self.start_declick();
        }
        self.playing = playing;
        self.shared.store_playing(playing);
    }

    /// M10.6b. Mirror the deck's Panic-Play state into the UI-
    /// readable shared atomic. Pure atomic store, RT-safe; the
    /// audio-thread engine calls this on engage / cancel /
    /// auto-resume so the UI's 30 Hz poll sees the transition
    /// within one frame. Doesn't itself change deck transport —
    /// the engine pairs this with `set_rate` / `set_playing` to
    /// drive the actual audio.
    pub fn set_panic_play_visible(&self, panic: bool) {
        self.shared.store_panic_play(panic);
    }

    /// Render this deck's contribution into `out`, mixing additively.
    ///
    /// `out` is interleaved stereo, length `2 * frames`. The caller is
    /// responsible for zeroing it if a fresh mix is desired.
    ///
    /// `engine_sr` is the engine's output sample rate; the deck adjusts
    /// its rate to convert between the track's SR and the engine's SR.
    ///
    /// The deck reads frames at fractional positions using linear
    /// interpolation. Out-of-range positions contribute silence. Playback
    /// outside `[0, frames)` is allowed (the caller may have set it via
    /// `set_position_frames`); the deck simply renders silence and keeps
    /// advancing in case the rate later brings it back into range.
    ///
    /// **RT-safety**: no allocation, no locks, no syscalls. The only
    /// inputs are the deck's pre-allocated state and the input buffer.
    pub fn render(&mut self, rt: &mut RealtimeContext<'_>, out: &mut [f32], engine_sr: f32) {
        self.render_into(rt, out, engine_sr, 2, 0);
    }

    /// Strided variant of [`Self::render`]. Writes the deck's stereo
    /// frames into `out` at `stride`-sample stride, with the L sample
    /// at `out[offset + n*stride]` and the R sample at
    /// `out[offset + n*stride + 1]`. The deck always *adds* into the
    /// destination cells (`+=`), so two decks with the same
    /// `(stride, offset)` sum (= M4 internal mixer); two decks with
    /// non-overlapping `(stride, offset)` are isolated (= M5.5
    /// external-mixer routing).
    ///
    /// `stride == 2, offset == 0` is the dense-stereo case, identical
    /// in behavior to [`Self::render`] (which is a thin wrapper around
    /// this method).
    ///
    /// **RT-safety**: same as `render` — the only difference is the
    /// stride argument to the inner chunk iteration, no extra
    /// allocation or branching on the hot path.
    // The function is long but it's a single linear render — splitting
    // into "fade phase" and "steady-state phase" helpers would force
    // shared state (`pos`, `frames_consumed_in_fade`) into a struct
    // and obscure the per-frame data flow. Clippy's threshold catches
    // genuinely tangled functions; this isn't one.
    #[allow(clippy::too_many_lines)]
    pub fn render_into(
        &mut self,
        rt: &mut RealtimeContext<'_>,
        out: &mut [f32],
        engine_sr: f32,
        stride: usize,
        offset: usize,
    ) {
        rt.tick();
        debug_assert!(
            stride >= 2,
            "stride must be at least 2 to hold a stereo pair"
        );
        debug_assert!(
            offset + 2 <= stride,
            "offset {offset} + 2 must fit inside stride {stride}"
        );
        debug_assert_eq!(
            out.len() % stride,
            0,
            "output buffer length must be a multiple of stride"
        );

        let engine_sr_f = f64::from(engine_sr);
        let gain = self.gain;
        let mut pos = self.position;
        // M6 absolute-timecode advance: remember where the block
        // started and drain any queued exact advance. Taken
        // unconditionally so a stale advance never outlives the block
        // it was measured for.
        let block_start = pos;
        let advance = self.pending_advance.take();
        // Loop region (track frames) captured once per block. While
        // set, the per-sample advance wraps `pos` at `out` back to
        // `in`; the steady-state read seam-crossfades the wrap.
        let loop_region = self.loop_region;

        // The increment for the *current* (new-side) source. Computed
        // once per block — the source doesn't change mid-render.
        let new_increment = self.source.as_ref().map_or(0.0, |t| {
            self.rate * (f64::from(t.sample_rate()) / engine_sr_f)
        });
        // What the raw read goes on by: the way the record is known to have
        // gone in this block, evenly, where the decoder knows it. At the
        // decoded speed the block ended somewhere else and the next one
        // began with a jump. On a steady record that was a hundredth of a
        // frame; at the turn of a scratch it was up to 240, a click at every
        // one (Daniel, 2026-12-26). The stretcher is told of the difference
        // instead and repays it at a join.
        #[allow(clippy::cast_precision_loss)]
        let raw_increment = advance
            .filter(|_| loop_region.is_none())
            .map(|delta| delta / ((out.len() / stride).max(1)) as f64)
            .filter(|step| step.abs() <= MOST_RAW_INCREMENT)
            .unwrap_or(new_increment);
        // Track frames per engine frame with the platter at the record's own
        // speed: what the stretcher is fed at, whatever the platter does.
        let feed_increment = self
            .source
            .as_ref()
            .map_or(1.0, |t| f64::from(t.sample_rate()) / engine_sr_f);
        // Steadying: how much faster than the band played it this block
        // plays the record, read once where the block starts. A beat is
        // some hundred blocks long, so the step at a beat's edge lands a
        // few milliseconds late at most.
        self.steadying = self.source.as_ref().and_then(|t| {
            let sr = f64::from(t.sample_rate());
            #[allow(clippy::cast_precision_loss)]
            let on_the_record = pos >= 0.0 && pos < t.frames() as f64;
            (sr > 0.0 && on_the_record && loop_region.is_none())
                .then(|| {
                    self.shared
                        .steady
                        .factor_at(Arc::as_ptr(t) as usize, pos / sr)
                })
                .flatten()
        });
        let steady_factor = self.steadying.unwrap_or(1.0);
        // Track a platter run-down. The block-to-block rate drop accrues;
        // acceleration and a slow decay walk it back, so a steady fader
        // ride (or platter wobble, which nets ~0) stays near 0 and keeps
        // full pitch hold, while a motor-off / brake — a sustained drop
        // toward a stop — climbs toward 1 and lets key lock go early.
        if self.rate.is_finite() && self.prev_rate.is_finite() {
            let drop = self.prev_rate - self.rate;
            // A smooth run-down drops a little each block; a big jump down
            // (a fresh start from a stale `prev_rate`, a seek, a scratch
            // reversal) is not a run-down — the slew rule bypasses those —
            // so it must not spike the weight. Acceleration (negative
            // drop) still walks the weight back toward full hold.
            let counted = if drop > KL_SLEW_ENGAGE { 0.0 } else { drop };
            #[allow(clippy::cast_precision_loss)]
            let walk_back =
                KL_RUNDOWN_DECAY_PER_SEC * (out.len() / stride) as f64 / engine_sr_f.max(1.0);
            self.kl_rundown =
                (self.kl_rundown + counted * KL_RUNDOWN_GAIN - walk_back).clamp(0.0, 1.0);
        }
        let holds_pitch = self.key_lock_enabled
            && matches!(self.stretch_backend, dub_stretch::StretchBackend::DubOwn);
        // What the stretcher is asked for when it runs this block. It is fed
        // the record at its own speed, always, and told two things: how fast
        // the record goes by — the platter, times what steadying asks — and
        // how high it plays, which is the platter's pitch unless key lock
        // holds it. Both act on the sound that comes out next. The pitch
        // used to be set by the speed of the feed instead, a sixth of a
        // second of record ahead of what is heard: after every start, sound
        // and playhead stayed apart by what the platter had gained meanwhile.
        let engaged_pitch = if holds_pitch {
            key_lock_pitch_rundown(self.rate, self.kl_rundown)
        } else {
            self.rate
        };
        let engaged_tempo = self.rate * steady_factor;
        let engaged_increment = new_increment * steady_factor;
        // Whether the stretcher ran this block: only then did steadying
        // move the playhead.
        let mut stretched = false;

        // Computed once per block and shared by the bypass and key-locked
        // paths — both read the source, so both wrap and both cross-fade
        // through the same definition.
        let loop_seam = self.loop_seam().or(self.leaving);

        // === Phase 1: crossfade (if a declick is active). ===
        let mut frames_consumed_in_fade = 0usize;
        if let DeclickState::Active {
            prev_source,
            prev_position,
            prev_rate,
            prev_gain,
            prev_playing,
            prev_stretched,
            search,
            samples_remaining,
        } = &mut self.declick
        {
            let env = &self.declick_envelope;
            let ramp = if *search { &self.search_envelope } else { env };
            let n_total = ramp.len();
            // Index into the envelope of the *next* sample to apply.
            // After this method runs, we want `i` to have advanced by
            // however many fade samples we render here.
            let total_frames = out.len() / stride;
            let prev_feed = prev_source
                .as_ref()
                .map_or(1.0, |t| f64::from(t.sample_rate()) / engine_sr_f);
            let prev_increment = *prev_rate * prev_feed;

            #[allow(clippy::cast_possible_truncation)]
            let fade_frames = (*samples_remaining as usize).min(total_frames);

            for chunk in out.chunks_exact_mut(stride).take(fade_frames) {
                let i = n_total - *samples_remaining;
                let fade_in = ramp.fade_in(i);
                let fade_out = 1.0 - fade_in;

                // Old-side sample (silence if previously paused or no source).
                // Apply the same trailing-edge fade as the steady-state
                // path so the old side smoothly tails to silence if it
                // happens to walk past its track end during the M3.5
                // crossfade.
                let (old_l, old_r) = if *prev_playing && *prev_stretched {
                    // The stretcher's own continuation, fed from where it
                    // was reading. No loop seam: the old stream had none
                    // at the jump that started this fade, and wrapping it
                    // now would cut it into the new loop.
                    if let Some(t) = prev_source.as_ref() {
                        let tlen = t.end_frame();
                        kl_next(
                            &mut self.stretchers.splice,
                            t,
                            tlen,
                            env,
                            &mut self.read_cursor,
                            prev_feed,
                            None,
                            &mut self.stretch_in,
                            &mut self.stretch_out,
                            &mut self.stretch_out_len,
                            &mut self.stretch_out_read,
                        )
                    } else {
                        (0.0, 0.0)
                    }
                } else if *prev_playing {
                    if let Some(t) = prev_source.as_ref() {
                        let [l, r] = t.read_at(*prev_position, prev_increment);
                        let tlen = t.end_frame();
                        let edge = track_tail_fade_scale(tlen, *prev_position, env);
                        (l * edge, r * edge)
                    } else {
                        (0.0, 0.0)
                    }
                } else {
                    (0.0, 0.0)
                };

                // New-side sample (silence if currently paused or no source).
                let (new_l, new_r) = if self.playing {
                    if let Some(t) = self.source.as_ref() {
                        let [l, r] = t.read_at(pos, raw_increment);
                        let tlen = t.end_frame();
                        let edge = track_tail_fade_scale(tlen, pos, env);
                        (l * edge, r * edge)
                    } else {
                        (0.0, 0.0)
                    }
                } else {
                    (0.0, 0.0)
                };

                let (old_gain, new_gain) = (fade_out * *prev_gain, fade_in * gain);
                chunk[offset] += old_l * old_gain + new_l * new_gain;
                chunk[offset + 1] += old_r * old_gain + new_r * new_gain;

                // Each side only advances when its play-state was true:
                // a paused side reads silence and stays at its position.
                // (Mirrors the steady-state semantics where `set_playing(false)`
                // freezes the playhead.)
                if *prev_playing {
                    *prev_position += prev_increment;
                }
                if self.playing {
                    pos = wrap_looped(pos + raw_increment, loop_seam);
                }
                *samples_remaining -= 1;
            }

            frames_consumed_in_fade = fade_frames;
            // If we landed exactly on samples_remaining == 0, the engine
            // takes prev_source away after this render returns.
        }

        // === Phase 2: steady-state playback (no fade) for the rest. ===
        if self.playing {
            // `clone` (an Arc refcount bump — RT-safe, no alloc) detaches the
            // track from `self` so the engaged path can borrow `self.stretchers`
            // mutably alongside the other deck fields.
            if let Some(track_arc) = self.source.clone() {
                let track: &Track = &track_arc;
                let track_len = track.end_frame();

                // --- M14 key-lock state machine (per block). ---
                let declick_active = frames_consumed_in_fade > 0;
                let (eligible, must_bypass) = self.key_lock_engage_decision(declick_active);
                // Settle timer: engage only after the deck has been continuously
                // eligible for KL_SETTLE_FRAMES, so a scratch's brief lulls don't
                // re-engage (which clicked). Any ineligible block resets it.
                #[allow(clippy::cast_possible_truncation)]
                let block_frames = (out.len() / stride) as u32;
                self.settle_frames = if eligible {
                    self.settle_frames.saturating_add(block_frames)
                } else {
                    0
                };
                let can_engage = self.settle_frames >= KL_SETTLE_FRAMES;
                let starting_engage =
                    matches!(self.lock_state, KeyLockState::Bypassed) && can_engage;
                self.lock_state = match self.lock_state {
                    KeyLockState::Bypassed if can_engage => KeyLockState::Engaging { i: 0 },
                    KeyLockState::Bypassed => KeyLockState::Bypassed,
                    // Runs to its end, then the settle timer decides.
                    KeyLockState::Disengaging { i } => KeyLockState::Disengaging { i },
                    // A transport change's declick has already faded the
                    // stretcher out (`prev_stretched`), so bypass is clean.
                    _ if must_bypass && declick_active => KeyLockState::Bypassed,
                    _ if must_bypass => KeyLockState::Disengaging { i: 0 },
                    s => s,
                };

                if let KeyLockState::Disengaging { .. } = self.lock_state {
                    render_disengaging(
                        &mut self.stretchers.splice,
                        track,
                        track_len,
                        &self.declick_envelope,
                        &self.lock_xfade,
                        out,
                        stride,
                        offset,
                        frames_consumed_in_fade,
                        gain,
                        raw_increment,
                        feed_increment,
                        loop_seam,
                        &mut pos,
                        &mut self.read_cursor,
                        &mut self.stretch_in,
                        &mut self.stretch_out,
                        &mut self.stretch_out_len,
                        &mut self.stretch_out_read,
                        &mut self.lock_state,
                    );
                } else if matches!(self.lock_state, KeyLockState::Bypassed) {
                    // --- Bypass path (raw resampler) — unchanged behaviour. ---
                    let env = &self.declick_envelope;
                    for chunk in out.chunks_exact_mut(stride).skip(frames_consumed_in_fade) {
                        let (l, r) = read_looped(track, pos, raw_increment, loop_seam, env);
                        let edge = track_tail_fade_scale(track_len, pos, env);
                        chunk[offset] += l * gain * edge;
                        chunk[offset + 1] += r * gain * edge;
                        pos = wrap_looped(pos + raw_increment, loop_seam);
                    }
                } else {
                    // --- Engaged path (key lock): pitch-correction insert. ---
                    // Prime once on engage, then render with the crossfade. The
                    // active backend is borrowed disjointly from the other
                    // deck fields the helpers touch.
                    macro_rules! engaged {
                        ($s:expr) => {{
                            if starting_engage {
                                kl_prime(
                                    $s,
                                    track,
                                    track_len,
                                    &self.declick_envelope,
                                    &mut self.read_cursor,
                                    pos,
                                    feed_increment,
                                    loop_seam,
                                    &mut self.stretch_in,
                                    &mut self.stretch_out,
                                    &mut self.stretch_out_len,
                                    &mut self.stretch_out_read,
                                );
                            }
                            render_engaged(
                                $s,
                                track,
                                track_len,
                                &self.declick_envelope,
                                &self.lock_xfade,
                                out,
                                stride,
                                offset,
                                frames_consumed_in_fade,
                                gain,
                                engaged_tempo,
                                engaged_pitch,
                                engaged_increment,
                                feed_increment,
                                loop_seam,
                                &mut pos,
                                &mut self.read_cursor,
                                &mut self.stretch_in,
                                &mut self.stretch_out,
                                &mut self.stretch_out_len,
                                &mut self.stretch_out_read,
                                &mut self.lock_state,
                            );
                        }};
                    }
                    // One stretcher. With the `ResamplerOnly` backend the
                    // deck engages only to steady, and `holds_pitch` above
                    // has already left the pitch to the platter.
                    engaged!(&mut self.stretchers.splice);
                    stretched = true;
                }

                // End-of-track flag tracks the steady-state position only;
                // during a fade the snapshot is meaningful but not load-bearing.
                // A looping deck never reaches the end, so this stays false.
                // Neither does a record that comes round again.
                let off_end = !track.repeats() && (pos < 0.0 || pos >= track_len);
                if off_end != self.shared.load_at_end() {
                    self.shared.store_at_end(off_end);
                }
            } else {
                // No source: still advance position so tests of
                // "paused-doesn't-advance" behave predictably (they
                // pin `pos = 0.0` anyway when set_playing(false)).
            }
        }

        // M6: re-pin the block-end position to the absolute anchor, so
        // the playhead can never drift from the groove. The raw read has
        // gone there by itself (`raw_increment`) and is out by rounding;
        // the stretcher went at the decoded speed and is told the rest.
        // A loop owns the playhead while engaged: the per-sample wrap
        // above already produced the block-end position, so the M6
        // absolute re-pin must not stomp it. In practice `advance` is
        // never set while looping (loops are internal-play, not
        // timecode), but the guard makes the precedence explicit.
        if self.playing && self.source.is_some() && loop_region.is_none() {
            if let Some(delta) = advance {
                // The platter moved `delta`; a steadied record moves by
                // that times what steadying asked of this block.
                let pinned = block_start + delta * if stretched { steady_factor } else { 1.0 };
                let correction = pinned - pos;
                pos = pinned;
                // Key lock engaged: the stretcher follows the tempo it was
                // told, not `pos`. Tell it the record is this much further
                // on, or the audio walks off the groove a fraction of a
                // frame per block and never comes back. It repays that at
                // its next join, so the record it is fed stays untouched.
                // A correction too big to be a platter's wobble is a
                // discontinuity — drop to bypass and let the settle timer
                // re-prime cleanly at the new position.
                if !matches!(self.lock_state, KeyLockState::Bypassed) {
                    if correction.abs() <= KL_MAX_REPIN_FRAMES {
                        self.stretchers.splice.owe(correction / feed_increment);
                    } else {
                        self.lock_state = KeyLockState::Bypassed;
                        self.settle_frames = 0;
                    }
                }
            }
        }

        self.position = pos;
        if let Some(seam) = self.leaving {
            // The stretcher's cursor is the one it was left at, if it runs.
            let at = if matches!(self.lock_state, KeyLockState::Bypassed) {
                pos
            } else {
                self.read_cursor
            };
            if loop_region.is_some() || seam.mix(at, &self.declick_envelope) <= 0.0 {
                self.leaving = None;
            }
        }
        // Track this block's rate so the next block's key-lock state machine can
        // measure the rate slew (scratch / jog detection).
        self.prev_rate = self.rate;
        // Publish the key-lock indicator state: off / standby (enabled but
        // bypassed) / engaged.
        let kl_state = if !self.key_lock_enabled {
            0
        } else if matches!(
            self.lock_state,
            KeyLockState::Bypassed | KeyLockState::Disengaging { .. }
        ) {
            1
        } else {
            2
        };
        self.shared.store_key_lock_state(kl_state);
        let steadied = stretched && self.steadying.is_some();
        self.shared.steady.store_state(
            if steadied {
                crate::steady::SteadyState::Steadying
            } else if self.shared.steady.is_on() {
                crate::steady::SteadyState::Waiting
            } else {
                crate::steady::SteadyState::Off
            },
            if steadied { steady_factor } else { 1.0 },
        );
        // Publish the playhead for the UI where the needle is — before
        // the track's start and past its end too. In TC the record keeps
        // turning through both, and the strip shows it: the lead-in
        // scrolling up to the first beat, the grid carried on through
        // the run-out. (Pinned to `[0, track_len]` on 2026-12-04, on a
        // misreading of "the waveform running even though the song was
        // past the end" — that was stale peaks drawn beyond the track,
        // fixed in the strip's shader; the pin froze the strip at 0:00
        // through the whole lead-in. Daniel, 2026-12-06.)
        //
        // **M11d.6 round 8.** `self.rate` is the **musical** rate
        // (1.0 = real-time playback at the track's natural pitch).
        // The deck's `new_increment = self.rate * (track_sr /
        // engine_sr)` math turns it into the per-output-sample
        // track-frame step, so over one engine sample:
        //   Δsecs       = self.rate / engine_sr
        //   Δwall       = 1 / engine_sr
        //   Δsecs/Δwall = self.rate
        // So the wall-time rate we want the FFI extrapolator to
        // apply is just `self.rate` — no SR ratio cancellation.
        let (secs, advance_rate) = match self.source.as_ref() {
            Some(track) => {
                let track_sr = f64::from(track.sample_rate());
                if track_sr > 0.0 {
                    let moving = if steadied { steady_factor } else { 1.0 };
                    let pub_rate = if self.playing {
                        self.rate * moving
                    } else {
                        0.0
                    };
                    (pos / track_sr, pub_rate)
                } else {
                    (0.0, 0.0)
                }
            }
            None => (0.0, 0.0),
        };
        self.shared.store_position(pos);
        self.shared.publish_position_secs(secs, advance_rate);
    }
}

/// Multiplicative envelope applied to every track read so the deck
/// fades smoothly to silence when the playhead approaches the natural
/// end of a track.
///
/// Why this is separate from the M3.5 transport-mutation declick:
/// the transport declick fires on user-initiated state changes
/// (load, seek, play/pause). It does *not* fire when the playhead
/// simply walks past the last frame of a track — that's the data
/// running out, not a transport change. Without this scale, the
/// output value drops from "last in-range sample" to 0.0 in one
/// frame, which is exactly the kind of step-function discontinuity
/// the ear hears as a click. Universal in sample players; we wrap it
/// with the same `sin²` envelope used by the transport declick so the
/// edge has equal-power energy distribution.
///
/// Only the *trailing* edge is faded here. Leading-edge attack is
/// already handled by the M3.5 transport declick, which fades from
/// the previous source (or silence) into the new source whenever a
/// load happens. Adding an unconditional leading-edge fade would
/// inappropriately attenuate the previous side of an in-flight
/// crossfade if its position happened to land near `pos = 0`.
///
/// Skipped on very short tracks (< 2 × envelope length) — applying a
/// 2 ms fade to a sub-2 ms test track would obliterate it. Real DJ
/// material is always orders of magnitude longer than the threshold.
#[inline]
fn track_tail_fade_scale(track_len: f64, pos: f64, env: &DeclickEnvelope) -> f32 {
    let n_u = env.len();
    let n = f64::from(n_u);
    if track_len < 2.0 * n {
        return 1.0;
    }
    let frames_to_end = track_len - pos;
    if frames_to_end <= 0.0 {
        return 0.0;
    }
    if frames_to_end >= n {
        return 1.0;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let i = (n - frames_to_end) as u32;
    env.fade_out(i.min(n_u.saturating_sub(1)))
}

// === M14 key-lock engaged-render helpers (free fns so the per-block borrow of
// one `DeckStretchers` backend stays disjoint from the deck's other fields). ===

/// A loop's join, in track frames: in the last `fade` frames before `end`
/// the loop's tail turns into what leads into `start`, one loop-length back.
///
/// Computed once per block and shared by the bypass and key-locked
/// paths — both read the source, so both must wrap and both must
/// cross-fade, and one definition means they cannot drift apart.
#[derive(Debug, Clone, Copy)]
struct LoopSeam {
    start: f64,
    end: f64,
    len: f64,
    fade: f64,
    /// Where the loop was let go inside the join, and how much of its start
    /// was in the sound there: that part fades out over `fade` frames, and
    /// nothing wraps any more.
    left_at: Option<(f64, f32)>,
}

impl LoopSeam {
    /// How much of what leads into `start` is in the sound at `pos`.
    fn mix(&self, pos: f64, env: &DeclickEnvelope) -> f32 {
        if self.fade <= 0.0 {
            return 0.0;
        }
        #[allow(clippy::cast_possible_truncation)]
        if let Some((at, mix)) = self.left_at {
            return mix * (1.0 - ((pos - at) / self.fade).abs()).max(0.0) as f32;
        }
        let into = pos - (self.end - self.fade);
        if into < 0.0 || pos >= self.end || pos < self.start {
            return 0.0;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        env.fade_in((into / self.fade * f64::from(env.len())) as u32)
    }
}

/// Read the source at `pos`, moving at `step`, with the loop seam applied.
///
/// When the wrap lands the waveform is already continuous. Read backwards
/// the same blend runs in reverse, which is why a platter pulled back
/// through the seam is de-clicked too.
fn read_looped(
    track: &Track,
    pos: f64,
    step: f64,
    seam: Option<LoopSeam>,
    env: &DeclickEnvelope,
) -> (f32, f32) {
    let [l, r] = track.read_at(pos, step);
    let Some(seam) = seam else { return (l, r) };
    let mix = seam.mix(pos, env);
    if mix <= 0.0 {
        return (l, r);
    }
    let [start_l, start_r] = track.read_at(pos - seam.len, step);
    let tail = 1.0 - mix;
    (l * tail + start_l * mix, r * tail + start_r * mix)
}

/// Confine `pos` to the loop, if there is one.
fn wrap_looped(pos: f64, seam: Option<LoopSeam>) -> f64 {
    match seam {
        Some(seam) if seam.left_at.is_none() && seam.len > 0.0 => {
            crate::looping::wrap_into(pos, seam.start, seam.len)
        }
        _ => pos,
    }
}

/// Read one [`KL_FEED_HOP`] of input from `*read_cursor` (advancing at
/// `feed_increment`, with the track tail-fade), push it through `stretcher`, and
/// advance `*read_cursor` by the frames the stretcher actually consumed.
/// Returns frames written into `stretch_out`. RT-safe (no alloc).
///
/// The record is fed at its own speed, so a track at the engine's sample
/// rate reaches the stretcher sample for sample: `feed_increment` is then 1
/// and every read lands on a whole frame.
#[allow(clippy::too_many_arguments)]
fn kl_refill<S: TimeStretcher>(
    stretcher: &mut S,
    track: &Track,
    track_len: f64,
    env: &DeclickEnvelope,
    read_cursor: &mut f64,
    feed_increment: f64,
    seam: Option<LoopSeam>,
    stretch_in: &mut [f32],
    stretch_out: &mut [f32],
) -> usize {
    // The wrap belongs *here*, in the feed, not around the stretcher:
    // fed a seam-crossfaded, already-wrapped stream the stretcher sees
    // ordinary continuous audio and needs no reset, no re-prime and no
    // knowledge that a loop exists.
    let whole_frames = (feed_increment - 1.0).abs() < f64::EPSILON;
    let mut rc = wrap_looped(*read_cursor, seam);
    for k in 0..KL_FEED_HOP {
        // A loop's seam can leave the cursor between frames; reading there
        // would be a filter on the whole record.
        let at = if whole_frames { rc.round() } else { rc };
        let (l, r) = read_looped(track, at, feed_increment, seam, env);
        let edge = track_tail_fade_scale(track_len, at, env);
        stretch_in[k * 2] = l * edge;
        stretch_in[k * 2 + 1] = r * edge;
        rc = wrap_looped(rc + feed_increment, seam);
    }
    let (consumed, produced) = stretcher.process(stretch_in, stretch_out);
    #[allow(clippy::cast_precision_loss)]
    {
        *read_cursor = wrap_looped(*read_cursor + consumed as f64 * feed_increment, seam);
    }
    produced
}

/// Pop the next pitch-corrected frame, refilling `stretch_out` from the track
/// as needed. The refill loop is bounded so a stalled stretcher can never spin.
#[allow(clippy::too_many_arguments)]
fn kl_next<S: TimeStretcher>(
    stretcher: &mut S,
    track: &Track,
    track_len: f64,
    env: &DeclickEnvelope,
    read_cursor: &mut f64,
    feed_increment: f64,
    seam: Option<LoopSeam>,
    stretch_in: &mut [f32],
    stretch_out: &mut [f32],
    out_len: &mut usize,
    out_read: &mut usize,
) -> (f32, f32) {
    let mut guard = 0;
    while *out_read >= *out_len {
        let produced = kl_refill(
            stretcher,
            track,
            track_len,
            env,
            read_cursor,
            feed_increment,
            seam,
            stretch_in,
            stretch_out,
        );
        *out_len = produced;
        *out_read = 0;
        guard += 1;
        if guard > 64 {
            return (0.0, 0.0);
        }
    }
    let i = *out_read;
    *out_read += 1;
    (stretch_out[i * 2], stretch_out[i * 2 + 1])
}

/// Prime the stretcher at engage: reset it and point the read cursor at the
/// audible playhead, so the first frame it plays is the one the bypass path
/// reads at `start_pos` — the crossfade then blends only pitch, no phase
/// flam. Any latency a stretcher reports is discarded first; the splice
/// stretcher reports none.
#[allow(clippy::too_many_arguments)]
fn kl_prime<S: TimeStretcher>(
    stretcher: &mut S,
    track: &Track,
    track_len: f64,
    env: &DeclickEnvelope,
    read_cursor: &mut f64,
    start_pos: f64,
    feed_increment: f64,
    seam: Option<LoopSeam>,
    stretch_in: &mut [f32],
    stretch_out: &mut [f32],
    out_len: &mut usize,
    out_read: &mut usize,
) {
    stretcher.reset();
    *read_cursor = start_pos;
    *out_len = 0;
    *out_read = 0;
    let latency = stretcher.latency_frames();
    let mut discarded = 0;
    let mut guard = 0;
    while discarded < latency {
        let produced = kl_refill(
            stretcher,
            track,
            track_len,
            env,
            read_cursor,
            feed_increment,
            seam,
            stretch_in,
            stretch_out,
        );
        guard += 1;
        if produced == 0 {
            if guard > 256 {
                break;
            }
            continue;
        }
        let skip = produced.min(latency - discarded);
        discarded += skip;
        if discarded >= latency {
            // Keep the post-latency remainder for immediate playout.
            *out_read = skip;
            *out_len = produced;
        }
        if guard > 256 {
            break;
        }
    }
}

/// Render the steady-state engaged path for one block: the record goes to
/// `stretcher` at `feed_increment` and comes back `tempo` times as fast and
/// `pitch` times as high, with the bypass↔engaged equal-power crossfade
/// while `*lock_state` is `Engaging`. The audible playhead `*pos` advances by `new_increment` per
/// output frame in every state, so the publish path is unchanged;
/// `*read_cursor` is the (leading) stretcher feed.
#[allow(clippy::too_many_arguments)]
fn render_engaged(
    stretcher: &mut dub_stretch::SpliceStretcher,
    track: &Track,
    track_len: f64,
    declick_env: &DeclickEnvelope,
    lock_xfade: &DeclickEnvelope,
    out: &mut [f32],
    stride: usize,
    offset: usize,
    start: usize,
    gain: f32,
    tempo: f64,
    pitch: f64,
    new_increment: f64,
    feed_increment: f64,
    seam: Option<LoopSeam>,
    pos: &mut f64,
    read_cursor: &mut f64,
    stretch_in: &mut [f32],
    stretch_out: &mut [f32],
    out_len: &mut usize,
    out_read: &mut usize,
    lock_state: &mut KeyLockState,
) {
    // What it has already handed over was made at the old tempo and is
    // played at the new one: put the difference on its account, or the sound
    // is off the playhead by that much after every change of speed.
    #[allow(clippy::cast_precision_loss)]
    let waiting = out_len.saturating_sub(*out_read) as f64;
    stretcher.owe(waiting * (tempo - stretcher.tempo()));
    // `tempo > 0` is guaranteed by the engage predicate and the bounds on
    // steadying.
    stretcher.set_ratios(1.0 / tempo, pitch);

    for chunk in out.chunks_exact_mut(stride).skip(start) {
        let (sl, sr) = kl_next(
            stretcher,
            track,
            track_len,
            declick_env,
            read_cursor,
            feed_increment,
            seam,
            stretch_in,
            stretch_out,
            out_len,
            out_read,
        );
        let (l, r) = match *lock_state {
            KeyLockState::Engaging { i } => {
                let (bl, br) = read_looped(track, *pos, new_increment, seam, declick_env);
                let edge = track_tail_fade_scale(track_len, *pos, declick_env);
                let fade_in = lock_xfade.fade_in(i);
                let fade_out = 1.0 - fade_in;
                let l = bl * edge * fade_out + sl * fade_in;
                let r = br * edge * fade_out + sr * fade_in;
                let next = i + 1;
                *lock_state = if next >= lock_xfade.len() {
                    KeyLockState::Engaged
                } else {
                    KeyLockState::Engaging { i: next }
                };
                (l, r)
            }
            _ => (sl, sr),
        };
        chunk[offset] += l * gain;
        chunk[offset + 1] += r * gain;
        *pos = wrap_looped(*pos + new_increment, seam);
    }
}

/// The key-locked stream handing over to the raw read: the stretcher
/// keeps playing what it was fed and fades out over `lock_xfade` while
/// the raw read at the playhead fades in — the mirror of the engage in
/// [`render_engaged`]. The stretcher's time ratio is left as the last
/// engaged block set it: a disengage can be caused by a rate the
/// stretcher cannot take (a scratch, a stop), and its tail should play on
/// as it was going. Ends in `Bypassed`; the settle timer re-primes it.
#[allow(clippy::too_many_arguments)]
fn render_disengaging<S: TimeStretcher>(
    stretcher: &mut S,
    track: &Track,
    track_len: f64,
    declick_env: &DeclickEnvelope,
    lock_xfade: &DeclickEnvelope,
    out: &mut [f32],
    stride: usize,
    offset: usize,
    start: usize,
    gain: f32,
    new_increment: f64,
    feed_increment: f64,
    seam: Option<LoopSeam>,
    pos: &mut f64,
    read_cursor: &mut f64,
    stretch_in: &mut [f32],
    stretch_out: &mut [f32],
    out_len: &mut usize,
    out_read: &mut usize,
    lock_state: &mut KeyLockState,
) {
    for chunk in out.chunks_exact_mut(stride).skip(start) {
        let (bl, br) = read_looped(track, *pos, new_increment, seam, declick_env);
        let edge = track_tail_fade_scale(track_len, *pos, declick_env);
        let (l, r) = if let KeyLockState::Disengaging { i } = *lock_state {
            let (sl, sr) = kl_next(
                stretcher,
                track,
                track_len,
                declick_env,
                read_cursor,
                feed_increment,
                seam,
                stretch_in,
                stretch_out,
                out_len,
                out_read,
            );
            let raw_in = lock_xfade.fade_in(i);
            let next = i + 1;
            *lock_state = if next >= lock_xfade.len() {
                KeyLockState::Bypassed
            } else {
                KeyLockState::Disengaging { i: next }
            };
            (
                sl * (1.0 - raw_in) + bl * edge * raw_in,
                sr * (1.0 - raw_in) + br * edge * raw_in,
            )
        } else {
            (bl * edge, br * edge)
        };
        chunk[offset] += l * gain;
        chunk[offset + 1] += r * gain;
        *pos = wrap_looped(*pos + new_increment, seam);
    }
}

// `Default` impl removed: Deck::new now requires an Arc<DeclickEnvelope>
// from the owning engine. Construct decks via `Engine::new` /
// `Engine::new_with_handle`, not directly.

#[cfg(test)]
impl Deck {
    /// Snap any in-flight de-click ramp to `Idle` and drop any
    /// associated `Arc<Track>` immediately.
    ///
    /// **Test-only.** Real audio-thread code must never call this —
    /// it can drop an `Arc<Track>`, which is forbidden on the RT
    /// thread. We exempt tests because they don't run on the audio
    /// thread; this exists so tests that pre-date M3.5 can assert
    /// on raw playback samples without 96-frame fade-in artifacts
    /// dominating the first chunk.
    pub(crate) fn quiesce_declick_for_test(&mut self) {
        self.declick = DeclickState::Idle;
        self.pending_disposal = [const { None }; PENDING_DISPOSAL_SLOTS];
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_lossless,
    clippy::float_cmp
)]
mod tests {
    use super::*;

    /// The scope keeps the tail of a long block, and only as many frames
    /// as a short one carried.
    #[test]
    fn the_scope_keeps_the_last_frames() {
        let shared = DeckSharedState::new();
        let long: Vec<f32> = (0..(SCOPE_FRAMES + 10) * 2).map(|i| i as f32).collect();
        shared.store_scope(&long);
        let scope = shared.load_scope();
        assert_eq!(scope.len(), SCOPE_FRAMES * 2);
        assert_eq!(scope[0], 20.0, "oldest kept frame");
        assert_eq!(*scope.last().unwrap(), long[long.len() - 1]);

        shared.store_scope(&[0.5, -0.5, 0.25, -0.25]);
        assert_eq!(shared.load_scope(), vec![0.5, -0.5, 0.25, -0.25]);
        shared.store_scope(&[]);
        assert!(shared.load_scope().is_empty());
    }
    use proptest::prelude::*;

    fn const_track(samples: &[f32], channels: u8, sample_rate: u32) -> Arc<Track> {
        Arc::new(Track::from_interleaved(samples.to_vec(), sample_rate, channels).unwrap())
    }

    /// Build a Deck with a fixed-size declick envelope. Tests that don't
    /// care about the exact ramp length use this helper. We default to
    /// the standard 48 kHz / 2 ms ramp so test expectations match
    /// what the engine ships.
    fn test_deck() -> Deck {
        Deck::new(DeclickEnvelope::new(48_000.0, 2.0), 48_000.0)
    }

    #[test]
    fn timecode_telemetry_roundtrips_and_resets() {
        let shared = DeckSharedState::new();
        // Fresh state: no input, all zero.
        let t0 = shared.load_timecode_telemetry();
        assert!(!t0.has_input);
        assert_eq!(t0.lock_state, 0);
        assert_eq!(t0.confidence, 0.0);

        shared.publish_timecode_telemetry(0.97, 0.31, 2, true, 0.984, true, 12.5, 3.25, true, 1.0);
        let t1 = shared.load_timecode_telemetry();
        assert!(t1.has_input);
        assert_eq!(t1.lock_state, 2);
        assert!((t1.confidence - 0.97).abs() < 1e-6);
        assert!((t1.amplitude - 0.31).abs() < 1e-6);
        assert!((t1.display_rate - 0.984).abs() < 1e-9);
        assert!(t1.abs_locked);
        assert!((t1.abs_position_secs - 12.5).abs() < 1e-9);
        assert!((t1.sticker_drift_ms - 3.25).abs() < 1e-9);

        // reset() clears telemetry back to the empty baseline.
        shared.reset();
        let t2 = shared.load_timecode_telemetry();
        assert!(!t2.has_input);
        assert_eq!(t2.lock_state, 0);
        assert_eq!(t2.amplitude, 0.0);
        assert!((t2.display_rate - 1.0).abs() < 1e-9);
    }

    #[test]
    fn empty_deck_renders_silence() {
        let mut deck = test_deck();
        let mut rt = RealtimeContext::new();
        let mut out = [0.5f32; 8];
        deck.render(&mut rt, &mut out, 48_000.0);
        // No source loaded: render is a no-op (additive mix).
        for s in out {
            #[allow(clippy::float_cmp)]
            {
                assert_eq!(s, 0.5);
            }
        }
    }

    #[test]
    fn paused_deck_does_not_advance() {
        let mut deck = test_deck();
        deck.set_source(const_track(&[0.5, -0.5, 0.5, -0.5], 2, 48_000));
        deck.set_playing(false);
        // Skip the post-set_source fade-in so we test the steady-state
        // "paused" behavior, not the (correctly silent) fade phase.
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = [0.0f32; 8];
        deck.render(&mut rt, &mut out, 48_000.0);
        #[allow(clippy::float_cmp)]
        for s in out {
            assert_eq!(s, 0.0);
        }
        #[allow(clippy::float_cmp)]
        {
            assert_eq!(deck.position_frames(), 0.0);
        }
    }

    // Loops (reverse loop + RT wrap).

    #[test]
    fn loop_wraps_playhead_within_region() {
        // 2000-frame track; engine SR == track SR ⇒ 1 frame advanced
        // per output frame. Loop [100, 200): rendering 250 frames from
        // 100 wraps back into the region (100 + 250 mod 100 = 150).
        let mut deck = test_deck();
        deck.set_source(const_track(&vec![0.1f32; 4000], 2, 48_000));
        deck.set_position_frames(100.0);
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.set_loop(100.0, 200.0);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 250 * 2];
        deck.render(&mut rt, &mut out, 48_000.0);
        let p = deck.position_frames();
        assert!(
            (100.0..200.0).contains(&p),
            "looped position {p} escaped [100, 200)"
        );
        assert!((p - 150.0).abs() < 1e-6, "expected ~150, got {p}");
    }

    #[test]
    fn reverse_loop_jumps_playhead_back_into_region() {
        // Playhead is past the region (the "pressed a hair late"
        // reverse-loop case). set_loop must jump it back in.
        let mut deck = test_deck();
        deck.set_source(const_track(&vec![0.1f32; 4000], 2, 48_000));
        deck.set_position_frames(250.0);
        deck.set_loop(100.0, 200.0);
        let p = deck.position_frames();
        assert!(
            (100.0..200.0).contains(&p),
            "reverse jump-back failed, position {p}"
        );
        assert!((p - 150.0).abs() < 1e-6, "expected 150, got {p}");
        assert_eq!(deck.loop_region(), Some((100.0, 200.0)));
    }

    #[test]
    fn clear_loop_releases_the_playhead() {
        let mut deck = test_deck();
        deck.set_source(const_track(&vec![0.1f32; 8000], 2, 48_000));
        deck.set_position_frames(100.0);
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.set_loop(100.0, 200.0);
        deck.clear_loop();
        assert_eq!(deck.loop_region(), None);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 300 * 2];
        deck.render(&mut rt, &mut out, 48_000.0);
        // No loop: 100 + 300 = 400, well past the old out = 200.
        let p = deck.position_frames();
        assert!(
            (p - 400.0).abs() < 1e-6,
            "expected 400 after clear, got {p}"
        );
    }

    #[test]
    fn set_loop_publishes_secs_and_rejects_empty_region() {
        let mut deck = test_deck();
        let shared = deck.shared();
        deck.set_source(const_track(&vec![0.1f32; 19_200], 2, 48_000));
        deck.set_loop(4_800.0, 9_600.0); // 0.1 s .. 0.2 s @ 48 kHz
        let ls = shared.load_loop();
        assert!(ls.active);
        assert!((ls.in_secs - 0.1).abs() < 1e-9);
        assert!((ls.out_secs - 0.2).abs() < 1e-9);

        deck.clear_loop();
        assert!(!shared.load_loop().active);

        // An inverted / empty region is a no-op, not a loop.
        deck.set_loop(200.0, 100.0);
        assert_eq!(deck.loop_region(), None);
        assert!(!shared.load_loop().active);
    }

    /// A track whose sample value is its frame index over `frames`, so
    /// any positional discontinuity in the render shows up directly as
    /// a sample-to-sample step.
    fn ramp_track(frames: usize) -> Arc<Track> {
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            #[allow(clippy::cast_precision_loss)]
            let v = i as f32 / frames as f32;
            samples.push(v);
            samples.push(v);
        }
        const_track(&samples, 2, 48_000)
    }

    /// Largest sample-to-sample step in one channel of an interleaved
    /// buffer — a click detector.
    fn max_step(out: &[f32]) -> f32 {
        out.chunks_exact(2)
            .map(|c| c[0])
            .collect::<Vec<_>>()
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0_f32, f32::max)
    }

    /// The loop seam has to be de-clicked in **both** directions.
    ///
    /// Under internal play the rate is always positive, so only the
    /// `out -> in` wrap ever fires. Under timecode the platter can be
    /// pulled backwards inside a loop, which wraps `in -> out`, and
    /// that direction had no test.
    ///
    /// It turns out to be de-clicked *by construction*: the crossfade
    /// window sits at `[out - x, out)`, which is exactly where a
    /// backwards wrap lands, and the blend is symmetric in time — read
    /// forwards it fades the loop tail into the pre-`in` audio, read
    /// backwards it fades the pre-`in` audio back into the loop tail.
    /// Either way the sample across the seam is continuous. This test
    /// pins that, because nothing else did and the next person to
    /// touch the window bounds would not know.
    ///
    /// The threshold is not a click threshold: crossfading a jump of a
    /// loop-length over `x` frames sweeps a ramp signal by ~4 frames
    /// per sample no matter which way it is played, so ~5.5x is the
    /// floor for *correct* behaviour here. An un-faded wrap steps ~100x
    /// (the whole loop length in one sample), which is what this
    /// catches. Acceptance §14 #8.
    #[test]
    fn loop_seam_is_declicked_pulling_backwards() {
        const FRAMES: usize = 4000;
        let mut deck = test_deck();
        deck.set_source(ramp_track(FRAMES));
        deck.set_position_frames(150.0);
        deck.set_playing(true);
        deck.set_rate(-1.0);
        deck.set_loop(100.0, 200.0);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 300 * 2];
        deck.render(&mut rt, &mut out, 48_000.0);

        // One frame of ramp. The wrap itself is a 100-frame jump, so an
        // un-faded seam steps ~100x this.
        #[allow(clippy::cast_precision_loss)]
        let slope = 1.0 / FRAMES as f32;
        let step = max_step(&out);
        assert!(
            step < slope * 8.0,
            "reverse loop wrap clicked: {step} (one frame of ramp is {slope})"
        );
    }

    /// A loop let go in the middle of its join: half of what is heard there
    /// is the loop's start, and it must not be gone from one frame to the
    /// next.
    #[test]
    fn a_loop_let_go_inside_its_join_does_not_click() {
        // One level up to the loop's middle, another after it.
        let frames = 20_000;
        let samples: Vec<f32> = (0..frames)
            .flat_map(|i| [if i < 6_000 { -0.5_f32 } else { 0.5 }; 2])
            .collect();
        for into in [40, 96, 150] {
            let mut deck = test_deck();
            deck.set_source(const_track(&samples, 2, 48_000));
            deck.set_position_frames(9_000.0);
            deck.set_playing(true);
            deck.set_rate(1.0);
            deck.set_loop(4_000.0, 10_000.0);
            deck.quiesce_declick_for_test();
            let mut rt = RealtimeContext::new();
            let fade = 192;
            let mut out = vec![0.0f32; (1_000 - fade + into) * 2];
            deck.render(&mut rt, &mut out, 48_000.0);
            deck.clear_loop();
            let mut after = vec![0.0f32; 1_024 * 2];
            for block in after.chunks_mut(64 * 2) {
                deck.render(&mut rt, block, 48_000.0);
            }
            out.extend(after);
            let step = out[out.len() - 2_600..]
                .chunks_exact(2)
                .map(|f| f[0])
                .collect::<Vec<_>>()
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max);
            assert!(step < 0.03, "{into} frames in: a step of {step}");
            assert!((out[out.len() - 2] - 0.5).abs() < 1e-3, "did not play on");
        }
    }

    /// The forward seam, measured the same way, so the two directions
    /// are held to one standard — they should read identically, and
    /// they do (both ~5.5x a ramp frame).
    #[test]
    fn loop_seam_is_declicked_playing_forwards() {
        const FRAMES: usize = 4000;
        let mut deck = test_deck();
        deck.set_source(ramp_track(FRAMES));
        deck.set_position_frames(150.0);
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.set_loop(100.0, 200.0);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 300 * 2];
        deck.render(&mut rt, &mut out, 48_000.0);

        #[allow(clippy::cast_precision_loss)]
        let slope = 1.0 / FRAMES as f32;
        let step = max_step(&out);
        assert!(
            step < slope * 8.0,
            "forward loop wrap clicked: {step} (one frame of ramp is {slope})"
        );
    }

    /// Clearing the track has to clear the loop with it.
    ///
    /// `set_source` and `swap_source` both drop the loop — a loop is
    /// set against a specific track's frames and means nothing without
    /// it. `clear_source` did not, so switching a looping deck to Thru
    /// or FX (which calls it) left a region set on a sourceless deck
    /// and `loop_active: true` published to the UI, drawing a loop
    /// bracket over a deck with no track.
    #[test]
    fn clearing_the_track_clears_the_loop() {
        let mut deck = test_deck();
        deck.set_source(const_track(&vec![0.1f32; 4000], 2, 48_000));
        deck.set_position_frames(150.0);
        deck.set_loop(100.0, 200.0);
        assert!(deck.loop_region().is_some());
        assert!(deck.shared().load_loop().active);

        deck.clear_source();

        assert!(
            deck.loop_region().is_none(),
            "loop survived the track it was set against"
        );
        assert!(
            !deck.shared().load_loop().active,
            "UI still told there is a loop on an empty deck"
        );
    }

    #[test]
    fn looped_render_is_alloc_free() {
        // The loop wrap + seam crossfade run on the audio thread, so
        // they must not allocate. The 100-frame loop wraps several
        // times across a 256-frame block and crosses the crossfade
        // window each time, exercising the full hot path.
        let mut deck = test_deck();
        deck.set_source(const_track(&vec![0.1f32; 8000], 2, 48_000));
        deck.set_position_frames(100.0);
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.set_loop(100.0, 200.0);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        assert_no_alloc::assert_no_alloc(|| {
            deck.render(&mut rt, &mut out, 48_000.0);
        });
    }

    #[test]
    fn streaming_track_renders_alloc_free_and_holds_silence_past_watermark() {
        // Progressive load (PRD §6.4): the deck plays a track whose
        // tail is still decoding on a background thread. Reads below
        // the decode watermark are real audio, reads past it are
        // silence (`Track::frame`'s out-of-range contract), and the
        // render path stays alloc-free — the watermark is an atomic
        // load, not a lock. Once the tail lands, the same position
        // self-heals to audio.
        let path = std::env::temp_dir().join("dub-engine-test-streaming.wav");
        {
            let spec = hound::WavSpec {
                channels: 2,
                sample_rate: 48_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut w = hound::WavWriter::create(&path, spec).unwrap();
            for _ in 0..48_000 {
                w.write_sample(16_000i16).unwrap();
                w.write_sample(16_000i16).unwrap();
            }
            w.finalize().unwrap();
        }
        let mut streaming = Track::begin_streaming(&path).unwrap();
        streaming.decode_until_secs(0.1).unwrap();
        let track = Arc::new(streaming.track());
        assert!(
            !track.is_fully_decoded(),
            "precondition: tail still pending"
        );
        #[allow(clippy::cast_precision_loss)]
        let past_watermark = track.decoded_frames() as f64 + 1_000.0;

        let mut deck = test_deck();
        deck.set_source(track.clone());
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        assert_no_alloc::assert_no_alloc(|| {
            deck.render(&mut rt, &mut out, 48_000.0);
        });
        assert!(
            out.iter().any(|s| s.abs() > 0.1),
            "audio below the watermark must be audible"
        );

        deck.set_position_frames(past_watermark);
        deck.quiesce_declick_for_test();
        out.fill(0.0);
        assert_no_alloc::assert_no_alloc(|| {
            deck.render(&mut rt, &mut out, 48_000.0);
        });
        assert!(
            out.iter().all(|s| s.abs() < 1e-6),
            "positions past the watermark must render silence"
        );

        streaming.finish().unwrap();
        assert!(track.is_fully_decoded());
        deck.set_position_frames(past_watermark);
        deck.quiesce_declick_for_test();
        out.fill(0.0);
        deck.render(&mut rt, &mut out, 48_000.0);
        assert!(
            out.iter().any(|s| s.abs() > 0.1),
            "the same position must self-heal to audio once the tail lands"
        );

        std::fs::remove_file(&path).ok();
    }

    // === M14 key lock ===

    fn kl_sine_track(freq: f32, frames: usize) -> Arc<Track> {
        let mut s = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let v = (std::f32::consts::TAU * freq * i as f32 / 48_000.0).sin() * 0.5;
            s[i * 2] = v;
            s[i * 2 + 1] = v;
        }
        const_track(&s, 2, 48_000)
    }

    /// A deck playing a sine at `rate` with key lock on, settled into
    /// the stretcher: what the tests below change something on.
    fn key_locked_sine_deck(freq: f32, rate: f64) -> Deck {
        let mut deck = test_deck();
        deck.set_source(kl_sine_track(freq, 48_000 * 12));
        deck.set_playing(true);
        deck.set_rate(rate);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.quiesce_declick_for_test();
        deck
    }

    /// The largest step across a change, against the largest in the
    /// steady half second before it. The tail of `before` is joined on,
    /// so a cut at the very first sample of `after` is measured too.
    fn step_ratio(before: &[f32], after: &[f32]) -> f32 {
        let steady = max_step(&before[before.len() / 2..]);
        let mut joined = before[before.len() - 128..].to_vec();
        joined.extend_from_slice(after);
        max_step(&joined) / steady
    }

    /// A reverse loop engaged on a key-locked deck pitched off the
    /// record jumps the playhead back, and the jump's fade has to start
    /// from what was playing: the stretcher's output. It started from a
    /// raw read at the old playhead, a different waveform, and the cut
    /// between them stepped 47–88× a normal sample (2026-11-22). 83.5 Hz
    /// lands half a cycle out across the one-second loop, the worst a
    /// fade can be handed; a two-millisecond fade over that is ~3×.
    /// Measured up to the first wrap, through the jump and the
    /// stretcher taking over again.
    #[test]
    fn a_reverse_loop_engages_without_a_click_on_a_key_locked_pitched_deck() {
        for freq in [83.0f32, 83.5, 440.0, 440.5] {
            let mut deck = key_locked_sine_deck(freq, 1.06);
            let before = kl_render(&mut deck, 300, 512);
            assert_eq!(
                deck.shared.load_key_lock_state(),
                2,
                "engaged before the loop"
            );
            let out_f = deck.position_frames() - 1_000.0;
            deck.set_loop(out_f - 48_000.0, out_f);
            let after = kl_render(&mut deck, 70, 512);
            let ratio = step_ratio(&before, &after);
            assert!(
                ratio < 3.5,
                "{freq} Hz: engaging the loop stepped {ratio:.1}× a normal sample"
            );
        }
    }

    /// Key lock switched off on a pitched deck hands over to the raw read
    /// over a crossfade, the mirror of switching it on. It cut over in
    /// one sample and stepped up to 88× (2026-11-22). The same path is
    /// taken when a loop switches steadying off.
    #[test]
    fn switching_key_lock_off_on_a_pitched_deck_is_not_a_click() {
        for freq in [83.5f32, 440.5] {
            let mut deck = key_locked_sine_deck(freq, 1.06);
            let before = kl_render(&mut deck, 300, 512);
            deck.set_key_lock(false);
            let after = kl_render(&mut deck, 20, 512);
            let ratio = step_ratio(&before, &after);
            assert!(
                ratio < 1.5,
                "{freq} Hz: key lock off stepped {ratio:.1}× a normal sample"
            );
            assert_eq!(deck.shared.load_key_lock_state(), 0);
        }
    }

    fn kl_render(deck: &mut Deck, blocks: usize, block_frames: usize) -> Vec<f32> {
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; block_frames * 2];
        let mut all = Vec::with_capacity(blocks * block_frames * 2);
        for _ in 0..blocks {
            out.fill(0.0);
            deck.render(&mut rt, &mut out, 48_000.0);
            all.extend_from_slice(&out);
        }
        all
    }

    /// Dominant frequency of the left channel over `N` frames starting at
    /// `skip` (skip the engage crossfade + pipeline latency).
    fn kl_fundamental(stereo: &[f32], skip: usize) -> f32 {
        use realfft::RealFftPlanner;
        const N: usize = 16_384;
        assert!(stereo.len() / 2 >= skip + N);
        let mut planner = RealFftPlanner::<f32>::new();
        let r2c = planner.plan_fft_forward(N);
        let mut indata = r2c.make_input_vec();
        for (i, x) in indata.iter_mut().enumerate() {
            let w = 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / N as f32).cos());
            *x = stereo[(skip + i) * 2] * w;
        }
        let mut spec = r2c.make_output_vec();
        r2c.process(&mut indata, &mut spec).unwrap();
        let (mut best, mut best_mag) = (1usize, 0.0f32);
        for (i, c) in spec.iter().enumerate().skip(1) {
            let m = c.norm_sqr();
            if m > best_mag {
                best_mag = m;
                best = i;
            }
        }
        best as f32 * 48_000.0 / N as f32
    }

    /// A held tone with a click every half second, and the click frames.
    fn kl_click_track(frames: usize) -> (Arc<Track>, Vec<usize>) {
        let mut s = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let v = (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin() * 0.1;
            s[i * 2] = v;
            s[i * 2 + 1] = v;
        }
        let clicks: Vec<usize> = (1..frames / 24_000).map(|n| n * 24_000 + 137).collect();
        for &at in &clicks {
            for k in 0..48 {
                let v = if k % 2 == 0 { 0.9 } else { -0.9 };
                s[(at + k) * 2] += v;
                s[(at + k) * 2 + 1] += v;
            }
        }
        (const_track(&s, 2, 48_000), clicks)
    }

    /// Output frame at which the click due at `due` starts, searching 40 ms
    /// either side.
    fn kl_click_found(stereo: &[f32], due: usize) -> usize {
        (due - 1_920..due + 1_920)
            .find(|&i| stereo[i * 2].abs() > 0.5)
            .expect("the click is in the output")
    }

    /// Key lock changes a record's pitch, not when it plays. The deck used
    /// to throw away the stretcher's first 20 ms on engaging — "latency" the
    /// stretcher never had — so a locked deck played 20 ms ahead of its own
    /// playhead, waveform and phase meter.
    #[test]
    fn key_lock_plays_a_hit_when_the_unlocked_deck_does() {
        let (track, clicks) = kl_click_track(240_000);
        for rate in [0.94, 1.0, 1.06] {
            let render = |lock: bool| {
                let mut deck = test_deck();
                deck.set_source(track.clone());
                deck.set_playing(true);
                deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
                deck.set_key_lock(lock);
                deck.set_rate(rate);
                deck.quiesce_declick_for_test();
                kl_render(&mut deck, 800, 256)
            };
            let (locked, unlocked) = (render(true), render(false));
            for &click in &clicks[2..6] {
                let due = (click as f64 / rate) as usize;
                let (on, off) = (kl_click_found(&locked, due), kl_click_found(&unlocked, due));
                assert!(
                    on.abs_diff(off) <= 144,
                    "at x{rate} the locked deck plays the hit at frame {on}, the unlocked at \
                     {off}: {:.1} ms apart",
                    (on as f64 - off as f64) / 48.0
                );
            }
        }
    }

    /// The platter coming up to speed: from `from` to record speed over
    /// `secs`, then steady. The start button, or a record let go.
    fn kl_spin_up(deck: &mut Deck, from: f64, secs: f64, then: usize) -> Vec<f32> {
        let ramp = (secs * 48_000.0 / 256.0) as usize;
        let mut all = Vec::new();
        for b in 0..ramp {
            deck.set_rate(from + (1.0 - from) * (b as f64 + 1.0) / ramp as f64);
            all.extend(kl_render(deck, 1, 256));
        }
        all.extend(kl_render(deck, then, 256));
        all
    }

    /// Key lock engages while the platter is still coming up to speed. The
    /// pitch was set in front of the stretcher, which holds a sixth of a
    /// second of record: what was already in there played on at the old
    /// speed, and after a start from the button the sound stayed 48 ms
    /// behind the waveform until the next cue or scratch (2026-12-23).
    #[test]
    fn key_lock_is_with_the_playhead_after_a_slow_start() {
        let (track, clicks) = kl_click_track(48_000 * 6);
        for (from, secs) in [(0.0, 0.7), (0.3, 0.6), (0.4, 0.25), (1.4, 0.8)] {
            let render = |lock: bool| {
                let mut deck = test_deck();
                deck.set_source(track.clone());
                deck.set_playing(true);
                deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
                deck.set_key_lock(lock);
                deck.quiesce_declick_for_test();
                kl_spin_up(&mut deck, from, secs, 700)
            };
            let (locked, unlocked) = (render(true), render(false));
            for &click in &clicks[3..7] {
                let off = (click - 24_000..click + 48_000)
                    .find(|&i| unlocked[i * 2].abs() > 0.5)
                    .expect("the click is in the unlocked output");
                let on = (off.saturating_sub(4_800)..off + 4_800)
                    .find(|&i| locked[i * 2].abs() > 0.5)
                    .expect("the click is in the locked output");
                assert!(
                    on.abs_diff(off) <= 144,
                    "x{from} to x1 in {secs} s: the hit is {:.1} ms from its place",
                    (on as f64 - off as f64) / 48.0
                );
            }
        }
    }

    /// And plays the right pitch as soon as the platter is there. For 0.15 s
    /// after such a start the record already in the stretcher came out up to
    /// 125 cents flat.
    #[test]
    fn key_lock_is_in_tune_as_soon_as_the_platter_is() {
        let mut deck = test_deck();
        deck.set_source(kl_sine_track(440.0, 48_000 * 6));
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.quiesce_declick_for_test();
        let ramp = 0.25;
        let out = kl_spin_up(&mut deck, 0.4, ramp, 200);
        // 60 ms from when the platter reached speed, by its zero crossings.
        let from = (ramp * 48_000.0) as usize + 480;
        let ups: Vec<f64> = (from..from + 2_880)
            .filter(|&i| out[i * 2] <= 0.0 && out[(i + 1) * 2] > 0.0)
            .map(|i| {
                let (a, b) = (f64::from(out[i * 2]), f64::from(out[(i + 1) * 2]));
                i as f64 - a / (b - a)
            })
            .collect();
        let hz = 48_000.0 * (ups.len() - 1) as f64 / (ups[ups.len() - 1] - ups[0]);
        let cents = 1_200.0 * (hz / 440.0).log2();
        assert!(
            cents.abs() < 10.0,
            "{cents:.0} cents off just after the start"
        );
    }

    /// Nearly every file is at 44.1 kHz and the interface at 48. Read with a
    /// straight line between samples, a track lost 2 dB of its top octave
    /// and gained false sound 16 dB under it, LOCK on or off.
    #[test]
    fn a_44_1_file_keeps_its_treble_locked_or_not() {
        let hz = 14_000.0f32;
        let mut s = Vec::with_capacity(44_100 * 6);
        for i in 0..44_100 * 3 {
            let v = (std::f32::consts::TAU * hz * i as f32 / 44_100.0).sin() * 0.5;
            s.extend([v, v]);
        }
        let track = const_track(&s, 2, 44_100);
        for lock in [false, true] {
            let mut deck = test_deck();
            deck.set_source(track.clone());
            deck.set_playing(true);
            deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
            deck.set_key_lock(lock);
            deck.quiesce_declick_for_test();
            let out = kl_render(&mut deck, 300, 256);
            let tail: Vec<f64> = out[24_000 * 2..60_000 * 2]
                .chunks_exact(2)
                .map(|f| f64::from(f[0]))
                .collect();
            let power = tail.iter().map(|v| v * v).sum::<f64>() / tail.len() as f64;
            let level = 10.0 * (power / 0.125).log10();
            assert!(level.abs() < 0.15, "lock {lock}: 14 kHz at {level:.2} dB");
        }
    }

    #[test]
    fn key_lock_holds_pitch_while_resampler_shifts_it() {
        let track = kl_sine_track(440.0, 120_000);
        let rate = 1.06;

        let mut on = test_deck();
        on.set_source(track.clone());
        on.set_playing(true);
        on.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        on.set_key_lock(true);
        on.set_rate(rate);
        on.quiesce_declick_for_test();
        let f_on = kl_fundamental(&kl_render(&mut on, 200, 256), 6_000);

        let mut off = test_deck();
        off.set_source(track);
        off.set_playing(true);
        off.set_key_lock(false);
        off.set_rate(rate);
        off.quiesce_declick_for_test();
        let f_off = kl_fundamental(&kl_render(&mut off, 200, 256), 6_000);

        assert!(
            (f_on - 440.0).abs() < 12.0,
            "key lock should hold ~440 Hz, got {f_on}"
        );
        assert!(
            f_off > 455.0,
            "resampler-only should shift to ~466 Hz, got {f_off}"
        );
    }

    /// The pitch a key-locked deck plays a 440 Hz record at.
    fn kl_pitch_at(rate: f64) -> f32 {
        let mut deck = test_deck();
        deck.set_source(kl_sine_track(440.0, 48_000 * 12));
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.set_rate(rate);
        deck.quiesce_declick_for_test();
        kl_fundamental(&kl_render(&mut deck, 300, 256), 12_000)
    }

    /// Key lock holds the pitch a fader set, not a platter that is
    /// stopping. With the motor switched off the record ran down to a
    /// tenth of its speed with the stretcher still holding 440 Hz — a
    /// robot's voice (Daniel, 2026-11-29). Past a fader's reach the hold
    /// lets go by degrees, and from half speed down (or double up) the
    /// deck plays what the platter does: a record stopping.
    #[test]
    fn a_platter_running_down_under_key_lock_sounds_like_a_record_stopping() {
        for rate in [0.78, 0.92, 1.08, 1.3] {
            let hz = kl_pitch_at(rate);
            assert!((hz - 440.0).abs() < 12.0, "x{rate}: {hz} Hz, not held");
        }
        for rate in [0.2, 0.35, 0.48] {
            let (hz, record) = (kl_pitch_at(rate), 440.0 * rate as f32);
            assert!(
                (hz - record).abs() < 8.0,
                "x{rate}: {hz} Hz where a slowing record plays {record}"
            );
        }
        // Between, it glides from the one to the other: lower with every
        // step down, and never a jump.
        let mut last = 440.0_f32;
        for rate in [0.74, 0.7, 0.65, 0.6, 0.55, 0.51] {
            let hz = kl_pitch_at(rate);
            assert!(
                hz < last + 3.0 && hz > 440.0 * rate as f32 - 8.0 && last - hz < 75.0,
                "x{rate}: {hz} Hz after {last}"
            );
            last = hz;
        }
        assert!(last < 250.0, "still held at half speed: {last} Hz");
    }

    /// The run-down itself, motor off: three seconds from playing speed
    /// to a fifth of it. The pitch falls all the way, and nothing clicks
    /// where the stretcher hands over to the platter.
    #[test]
    fn a_run_down_under_key_lock_hands_over_without_a_click() {
        let mut deck = test_deck();
        deck.set_source(kl_sine_track(440.0, 48_000 * 12));
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.set_rate(1.0);
        deck.quiesce_declick_for_test();
        let mut all = kl_render(&mut deck, 200, 256);
        let blocks = 3 * 48_000 / 256;
        for b in 0..blocks {
            deck.set_rate(1.0 - 0.8 * (b as f64 + 1.0) / blocks as f64);
            all.extend(kl_render(&mut deck, 1, 256));
        }
        all.extend(kl_render(&mut deck, 100, 256));
        // A 440 Hz sine at half scale moves 0.029 a sample at most.
        let steepest = all
            .chunks_exact(2)
            .zip(all.chunks_exact(2).skip(1))
            .map(|(a, b)| (b[0] - a[0]).abs())
            .fold(0.0_f32, f32::max);
        assert!(steepest < 0.06, "a step of {steepest} in the run-down");
        let tail = &all[all.len() - 2 * 20_000..];
        let hz = kl_fundamental(tail, 0);
        assert!((hz - 88.0).abs() < 8.0, "ran down to {hz} Hz, not 88");
    }

    #[test]
    fn run_down_weight_eases_the_hold_toward_the_platter() {
        // With no run-down, the full-hold zone plays the record's own pitch.
        assert!(
            (key_lock_pitch_rundown(0.85, 0.0) - key_lock_pitch(0.85)).abs() < 1e-9,
            "rundown 0 must equal the plain glide"
        );
        assert!(
            key_lock_pitch(0.85) > 0.98,
            "a steady 0.85 should play ~the record's pitch (held)"
        );
        // Full run-down plays the platter's own pitch — the stretcher runs
        // at unity tempo, so a record stopping sounds like one, not a robot.
        assert!((key_lock_pitch_rundown(0.85, 1.0) - 0.85).abs() < 1e-9);
        // Partial weight sits between and falls monotonically with weight.
        let (p0, p_half, p1) = (
            key_lock_pitch_rundown(0.85, 0.0),
            key_lock_pitch_rundown(0.85, 0.5),
            key_lock_pitch_rundown(0.85, 1.0),
        );
        assert!(
            p1 < p_half && p_half < p0,
            "more run-down must play lower: {p1} < {p_half} < {p0}"
        );
    }

    #[test]
    fn a_fast_run_down_fills_the_rundown_but_a_slow_fader_ride_does_not() {
        // A motor-off spindown drops fast (~0.6x/s here): the run-down
        // weight climbs, so key lock lets go across the hold zone.
        let mut deck = test_deck();
        deck.set_source(kl_sine_track(440.0, 48_000 * 8));
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.set_rate(1.0);
        deck.quiesce_declick_for_test();
        let _ = kl_render(&mut deck, 100, 256);
        assert!(
            deck.kl_rundown_for_test() < 0.05,
            "steady unity must not fill the run-down, got {}",
            deck.kl_rundown_for_test()
        );
        let blocks = 48_000 / 256 / 2; // ~0.5 s: 1.0 -> 0.70
        for b in 0..blocks {
            deck.set_rate(1.0 - 0.30 * (b as f64 + 1.0) / blocks as f64);
            let _ = kl_render(&mut deck, 1, 256);
        }
        assert!(
            deck.kl_rundown_for_test() > 0.3,
            "a fast run-down must fill the run-down weight, got {}",
            deck.kl_rundown_for_test()
        );

        // A slow, small fader ride (±8 % over a second) is not a run-down:
        // the weight stays low and key lock keeps holding pitch.
        let mut ride = test_deck();
        ride.set_source(kl_sine_track(440.0, 48_000 * 8));
        ride.set_playing(true);
        ride.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        ride.set_key_lock(true);
        ride.set_rate(1.0);
        ride.quiesce_declick_for_test();
        let _ = kl_render(&mut ride, 100, 256);
        let ride_blocks = 48_000 / 256; // ~1 s: 1.0 -> 0.92
        for b in 0..ride_blocks {
            ride.set_rate(1.0 - 0.08 * (b as f64 + 1.0) / ride_blocks as f64);
            let _ = kl_render(&mut ride, 1, 256);
        }
        assert!(
            ride.kl_rundown_for_test() < 0.1,
            "a slow fader ride must keep holding pitch, got {}",
            ride.kl_rundown_for_test()
        );
    }

    /// The interface's buffer is not the platter: one second of the same
    /// run-down and recovery leaves the same weight at any block size.
    #[test]
    fn the_run_down_weight_does_not_depend_on_the_buffer() {
        let weights: Vec<(f64, f64)> = [128_usize, 256, 512, 1024]
            .into_iter()
            .map(|frames| {
                let mut deck = test_deck();
                deck.set_source(kl_sine_track(440.0, 48_000 * 8));
                deck.set_playing(true);
                deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
                deck.set_key_lock(true);
                deck.set_rate(1.0);
                deck.quiesce_declick_for_test();
                let _ = kl_render(&mut deck, 8, frames);
                // 1.0 -> 0.70 over 16 384 frames (0.34 s), then held there
                // for the same again.
                let blocks = 16_384 / frames;
                for b in 0..blocks {
                    deck.set_rate(1.0 - 0.30 * (b as f64 + 1.0) / blocks as f64);
                    let _ = kl_render(&mut deck, 1, frames);
                }
                let ran_down = deck.kl_rundown_for_test();
                let _ = kl_render(&mut deck, blocks, frames);
                (ran_down, deck.kl_rundown_for_test())
            })
            .collect();
        for (ran_down, recovering) in &weights {
            assert!((ran_down - weights[1].0).abs() < 0.01, "{weights:?}");
            assert!((recovering - weights[1].1).abs() < 0.01, "{weights:?}");
        }
        assert!(weights[1].0 > 0.5 && weights[1].1 < weights[1].0 - 0.1);
    }

    /// Drive a deck the way the timecode path does: every block, the
    /// decoder's rate *and* the groove's exact advance, with the small
    /// block-to-block wobble a real platter has, so the M6 re-pin has a
    /// correction to make. Returns the rendered stereo.
    fn tc_render(deck: &mut Deck, blocks: usize, rate: f64) -> Vec<f32> {
        let mut rt = RealtimeContext::new();
        let block = 256usize;
        let mut out = vec![0.0f32; block * 2];
        let mut all = Vec::with_capacity(blocks * block * 2);
        for b in 0..blocks {
            // ±0.2 % wobble in the reported rate, and the groove's own
            // advance a hair off the integrated one — what the decoder
            // hands the deck on a real record.
            let wobble = 0.002 * ((b as f64) * 0.7).sin();
            deck.set_rate(rate * (1.0 + wobble));
            // The groove also runs a steady 0.3 % off the reported rate:
            // a real decoder's integrated rate and the groove never agree
            // exactly — this rig once measured −0.31 % at a true 0 — and a
            // wobble alone averages out, which is how the first version of
            // `timecode_key_lock_stays_with_the_groove` passed with the
            // cursor correction deleted.
            deck.advance_position_frames(block as f64 * rate * (1.003 + 0.5 * wobble));
            out.fill(0.0);
            deck.render(&mut rt, &mut out, 48_000.0);
            all.extend_from_slice(&out);
        }
        all
    }

    /// Key lock on a *timecode* deck (PRD §6.1.1). The engine used to
    /// refuse outright whenever the M6 absolute advance was driving
    /// the deck, so on the rig the LOCK button lit and the voices still
    /// went up and down with the fader (2026-09-23).
    #[test]
    fn key_lock_holds_pitch_on_a_timecode_deck() {
        let track = kl_sine_track(440.0, 120_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.quiesce_declick_for_test();
        let out = tc_render(&mut deck, 200, 1.06);
        let f = kl_fundamental(&out, 6_000);
        assert!(
            (f - 440.0).abs() < 12.0,
            "key lock on a timecode deck should hold ~440 Hz, got {f} (466 = bypassed)"
        );
        assert_eq!(
            deck.shared.load_key_lock_state(),
            2,
            "key lock should be engaged"
        );
    }

    /// The stretched audio has to stay with the record. The stretcher
    /// follows the tempo it is told and the timecode path re-pins the
    /// playhead to the groove every block; if the correction is not
    /// carried to the stretcher, the audio drifts away from the needle
    /// a little every block and never comes back.
    #[test]
    fn timecode_key_lock_stays_with_the_groove() {
        let (track, clicks) = kl_click_track(700_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.quiesce_declick_for_test();

        // `tc_render`, keeping the playhead after every block.
        let (rate, block) = (1.06, 256usize);
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; block * 2];
        let mut audio = Vec::new();
        let mut playhead = vec![0.0f64];
        for b in 0..2_000 {
            let wobble = 0.002 * ((b as f64) * 0.7).sin();
            deck.set_rate(rate * (1.0 + wobble));
            deck.advance_position_frames(block as f64 * rate * (1.003 + 0.5 * wobble));
            out.fill(0.0);
            deck.render(&mut rt, &mut out, 48_000.0);
            audio.extend_from_slice(&out);
            playhead.push(deck.position_frames());
        }
        assert_eq!(deck.shared.load_key_lock_state(), 2, "engaged");

        // Each click late in the run: when the playhead passed it, against
        // when it is heard. Without the correction the audio is ~0.8 frames
        // a block behind — 30 ms by the end.
        let mut checked = 0;
        for &click in &clicks {
            let click = click as f64;
            let Some(b) = playhead
                .windows(2)
                .position(|w| w[0] <= click && click < w[1])
            else {
                continue;
            };
            if b < 1_500 {
                continue;
            }
            let within = (click - playhead[b]) / (playhead[b + 1] - playhead[b]);
            let due = ((b as f64 + within) * block as f64) as usize;
            let heard = kl_click_found(&audio, due);
            assert!(
                heard.abs_diff(due) <= 144,
                "the playhead passes the click at frame {due} and it is heard at {heard}: \
                 {:.1} ms off the groove",
                (heard as f64 - due as f64) / 48.0
            );
            checked += 1;
        }
        assert!(checked >= 3, "clicks late in the run to check: {checked}");
    }

    /// A scratch still bypasses: the slew rule has to keep working now
    /// that timecode decks are allowed to engage at all.
    #[test]
    fn a_scratch_bypasses_timecode_key_lock() {
        let track = kl_sine_track(440.0, 200_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_position_frames(100_000.0);
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.quiesce_declick_for_test();
        let _ = tc_render(&mut deck, 100, 1.0);
        assert_eq!(deck.shared.load_key_lock_state(), 2);
        // Back and forth under the hand.
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        for b in 0..40 {
            let r = if b % 2 == 0 { 1.8 } else { -1.2 };
            deck.set_rate(r);
            deck.advance_position_frames(256.0 * r);
            out.fill(0.0);
            deck.render(&mut rt, &mut out, 48_000.0);
        }
        assert_eq!(
            deck.shared.load_key_lock_state(),
            1,
            "a scratch must put key lock in standby"
        );
    }

    /// The timecode-driven key-locked path runs on the audio thread:
    /// engage, prime, the per-block re-pin and its cursor correction.
    #[test]
    fn timecode_key_locked_render_is_alloc_free() {
        let track = kl_sine_track(440.0, 200_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        assert_no_alloc::assert_no_alloc(|| {
            for b in 0..150 {
                let wobble = 0.002 * ((b as f64) * 0.7).sin();
                deck.set_rate(1.06 * (1.0 + wobble));
                deck.advance_position_frames(256.0 * 1.06 * (1.003 + 0.5 * wobble));
                out.fill(0.0);
                deck.render(&mut rt, &mut out, 48_000.0);
            }
        });
        assert_eq!(
            deck.shared.load_key_lock_state(),
            2,
            "the path under test is the engaged one"
        );
    }

    #[test]
    fn reverse_keeps_key_lock_bypassed_bit_identical() {
        // rate < 0 forces bypass; the engaged insert must be a true no-op there,
        // so key-lock-on output is byte-identical to key-lock-off.
        let track = kl_sine_track(330.0, 40_000);

        let mut on = test_deck();
        on.set_source(track.clone());
        on.set_playing(true);
        on.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        on.set_key_lock(true);
        on.set_position_frames(20_000.0);
        on.set_rate(-1.0);
        on.quiesce_declick_for_test();
        let out_on = kl_render(&mut on, 40, 256);

        let mut off = test_deck();
        off.set_source(track);
        off.set_playing(true);
        off.set_key_lock(false);
        off.set_position_frames(20_000.0);
        off.set_rate(-1.0);
        off.quiesce_declick_for_test();
        let out_off = kl_render(&mut off, 40, 256);

        assert_eq!(out_on, out_off, "reverse key lock must be a bypass no-op");
    }

    /// Key lock has to survive a loop.
    ///
    /// A looped deck at a pitched platter otherwise shifts pitch while
    /// an unlooped one does not, which is the one thing key lock
    /// exists to prevent (acceptance §14 #9). The engaged path feeds a
    /// stretcher from its own read cursor, so the loop wrap has to
    /// happen *in that read* — the stretcher then sees a continuous
    /// stream and never learns there was a seam.
    ///
    /// 480 Hz into a 12 000-frame loop is exactly 120 periods, so the
    /// wrap is phase-seamless in the source and any pitch error in the
    /// result is the resampler's, not the fixture's.
    #[test]
    fn key_lock_holds_pitch_inside_a_loop() {
        let track = kl_sine_track(480.0, 120_000);
        let rate = 1.06;

        let mut on = test_deck();
        on.set_source(track.clone());
        on.set_position_frames(12_000.0);
        on.set_playing(true);
        on.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        on.set_key_lock(true);
        on.set_rate(rate);
        on.set_loop(12_000.0, 24_000.0);
        on.quiesce_declick_for_test();
        let f_on = kl_fundamental(&kl_render(&mut on, 200, 256), 6_000);

        assert!(
            (f_on - 480.0).abs() < 12.0,
            "key lock should hold ~480 Hz inside a loop, got {f_on} \
             (508.8 means it bypassed and the resampler shifted it)"
        );
        assert!(
            on.loop_region().is_some(),
            "the loop must still be engaged after the render"
        );
        let p = on.position_frames();
        assert!(
            (12_000.0..24_000.0).contains(&p),
            "key-locked playhead {p} escaped the loop"
        );
    }

    /// The key-locked *loop* path is on the audio thread too: the wrap
    /// and its seam crossfade now run inside the stretcher feed.
    #[test]
    fn key_locked_loop_render_is_alloc_free() {
        let track = kl_sine_track(480.0, 120_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_position_frames(12_000.0);
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.set_rate(1.06);
        // 12 000 frames at 1.06 wraps every ~44 blocks, so 150 blocks
        // cross the seam repeatedly — engage, prime, crossfade, wrap.
        deck.set_loop(12_000.0, 24_000.0);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        assert_no_alloc::assert_no_alloc(|| {
            for _ in 0..150 {
                out.fill(0.0);
                deck.render(&mut rt, &mut out, 48_000.0);
            }
        });
    }

    #[test]
    fn key_locked_render_is_alloc_free() {
        let track = kl_sine_track(440.0, 80_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.set_stretch_backend(dub_stretch::StretchBackend::DubOwn);
        deck.set_key_lock(true);
        deck.set_rate(1.06);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        // Covers the engage transition + priming + crossfade + steady engaged —
        // all on the audio thread.
        assert_no_alloc::assert_no_alloc(|| {
            for _ in 0..150 {
                out.fill(0.0);
                deck.render(&mut rt, &mut out, 48_000.0);
            }
        });
    }

    /// A band that wanders: a tone with a click on every beat around
    /// 120 BPM — a bar 2 % slower, a bar on it, a bar 2 % faster, and
    /// round again, so the tempo it keeps is 120. The track, and the
    /// beats in seconds.
    fn steady_band(bars: usize) -> (Arc<Track>, Vec<f64>) {
        let mut at = 24_137usize;
        let mut clicks = Vec::new();
        for bar in 0..bars {
            let gap = [24_480, 24_000, 23_520][bar % 3];
            for _ in 0..4 {
                clicks.push(at);
                at += gap;
            }
        }
        let frames = at + 24_000;
        let mut s = vec![0.0f32; frames * 2];
        for i in 0..frames {
            let v = (std::f32::consts::TAU * 220.0 * i as f32 / 48_000.0).sin() * 0.1;
            s[i * 2] = v;
            s[i * 2 + 1] = v;
        }
        for &at in &clicks {
            for k in 0..48 {
                let v = if k % 2 == 0 { 0.9 } else { -0.9 };
                s[(at + k) * 2] += v;
                s[(at + k) * 2 + 1] += v;
            }
        }
        let beats = clicks.iter().map(|&c| c as f64 / 48_000.0).collect();
        (const_track(&s, 2, 48_000), beats)
    }

    /// The frames at which the output's clicks start.
    fn steady_clicks(stereo: &[f32]) -> Vec<usize> {
        let mut found = Vec::new();
        let mut i = 0;
        while i < stereo.len() / 2 {
            if stereo[i * 2].abs() > 0.5 {
                found.push(i);
                i += 4_800;
            } else {
                i += 1;
            }
        }
        found
    }

    /// The furthest any gap between clicks, from the fourth on, is from
    /// `gap` frames.
    fn steady_unevenness(clicks: &[usize], gap: f64) -> f64 {
        assert!(clicks.len() >= 20, "clicks heard: {}", clicks.len());
        clicks[3..]
            .windows(2)
            .map(|w| ((w[1] - w[0]) as f64 - gap).abs())
            .fold(0.0, f64::max)
    }

    fn steady_deck(track: &Arc<Track>, beats: &[f64], lock: bool, rate: f64) -> Deck {
        let mut deck = test_deck();
        deck.set_source(track.clone());
        deck.set_playing(true);
        // As the app sets a deck: key lock off is the resampler backend.
        deck.set_stretch_backend(if lock {
            dub_stretch::StretchBackend::DubOwn
        } else {
            dub_stretch::StretchBackend::ResamplerOnly
        });
        deck.set_key_lock(lock);
        deck.set_rate(rate);
        deck.quiesce_declick_for_test();
        deck.shared
            .steady()
            .install(Arc::as_ptr(track) as usize, beats);
        deck
    }

    /// Steadying is the whole point of the splice stretcher's rework: a
    /// band that moves 2 % either side of its tempo, bar by bar, heard at
    /// one tempo — with key lock and without, at the record's speed and
    /// off it.
    #[test]
    fn a_steadied_record_keeps_one_tempo() {
        let (track, beats) = steady_band(9);
        for (lock, rate) in [(false, 1.0), (true, 1.0), (true, 1.04), (false, 0.97)] {
            let gap = 24_000.0 / rate;
            let blocks = (track.frames() as f64 / rate / 256.0) as usize - 8;

            let mut band = steady_deck(&track, &beats, lock, rate);
            let as_played =
                steady_unevenness(&steady_clicks(&kl_render(&mut band, blocks, 256)), gap);
            assert!(
                as_played > 400.0,
                "off, the band is heard as it played: {as_played} frames (lock {lock}, x{rate})"
            );
            assert_eq!(
                band.shared.steady().state(),
                crate::steady::SteadyState::Off
            );

            let mut deck = steady_deck(&track, &beats, lock, rate);
            deck.shared.steady().set_on(true);
            let steadied =
                steady_unevenness(&steady_clicks(&kl_render(&mut deck, blocks, 256)), gap);
            assert!(
                steadied <= 144.0,
                "steadied, a beat is {:.1} ms off its tempo (lock {lock}, x{rate})",
                steadied / 48.0
            );
        }
    }

    /// Steadying holds the tempo, not the pitch: that is still the
    /// platter's without key lock, and the record's with it.
    #[test]
    fn steadying_leaves_the_pitch_to_the_platter_and_key_lock() {
        let (track, beats) = steady_band(9);
        for (lock, rate, heard) in [
            (false, 1.04, 228.8),
            (true, 1.04, 220.0),
            (false, 1.0, 220.0),
        ] {
            let mut deck = steady_deck(&track, &beats, lock, rate);
            deck.shared.steady().set_on(true);
            let out = kl_render(&mut deck, 600, 256);
            assert_eq!(
                deck.shared.steady().state(),
                crate::steady::SteadyState::Steadying
            );
            // Between two clicks, so the tone alone is read.
            let f = kl_fundamental(&out, 100_000);
            assert!(
                (f - heard).abs() < 3.0,
                "the tone is heard at {f} Hz, wanted {heard} (lock {lock}, x{rate})"
            );
        }
    }

    /// On a timecode deck the groove says how far the record moved, and a
    /// steadied record moves by that times what steadying asks. The
    /// re-pin has to carry it, or it pulls every beat back to the band's.
    #[test]
    fn a_steadied_timecode_deck_keeps_one_tempo() {
        let (track, beats) = steady_band(9);
        let mut deck = steady_deck(&track, &beats, true, 1.0);
        deck.shared.steady().set_on(true);
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        let mut audio = Vec::new();
        let blocks = track.frames() / 256 - 8;
        let mut steadied = 0;
        for b in 0..blocks {
            let wobble = 0.002 * ((b as f64) * 0.7).sin();
            deck.set_rate(1.0 + wobble);
            deck.advance_position_frames(256.0 * (1.0 + 0.5 * wobble));
            out.fill(0.0);
            deck.render(&mut rt, &mut out, 48_000.0);
            audio.extend_from_slice(&out);
            steadied += usize::from(deck.is_steadying());
        }
        // All of it but the lead-in, the engage and the tail past the
        // last beat.
        assert!(steadied > blocks * 8 / 10, "{steadied} of {blocks} blocks");
        let uneven = steady_unevenness(&steady_clicks(&audio), 24_000.0);
        assert!(
            uneven <= 144.0,
            "steadied on timecode, a beat is {:.1} ms off its tempo",
            uneven / 48.0
        );
    }

    /// Beats laid for another track steady nothing: a track loaded since
    /// plays as it is until its own are laid.
    #[test]
    fn beats_for_another_track_steady_nothing() {
        let (track, beats) = steady_band(9);
        let (other, _) = steady_band(9);
        let mut deck = steady_deck(&track, &beats, false, 1.0);
        deck.shared.steady().set_on(true);
        deck.set_source(other.clone());
        deck.quiesce_declick_for_test();
        let blocks = other.frames() / 256 - 8;
        let uneven =
            steady_unevenness(&steady_clicks(&kl_render(&mut deck, blocks, 256)), 24_000.0);
        assert!(uneven > 400.0, "the other track plays as it is: {uneven}");
        assert_eq!(
            deck.shared.steady().state(),
            crate::steady::SteadyState::Waiting
        );
    }

    #[test]
    fn a_steadied_render_is_alloc_free() {
        let (track, beats) = steady_band(6);
        let mut deck = steady_deck(&track, &beats, false, 1.02);
        deck.shared.steady().set_on(true);
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        let mut steadied = 0;
        assert_no_alloc::assert_no_alloc(|| {
            for _ in 0..600 {
                out.fill(0.0);
                deck.render(&mut rt, &mut out, 48_000.0);
                steadied += usize::from(deck.is_steadying());
            }
        });
        assert!(steadied > 400, "{steadied} of 600 blocks steadied");
    }

    #[test]
    fn loading_a_track_clears_any_loop() {
        let mut deck = test_deck();
        let shared = deck.shared();
        deck.set_source(const_track(&vec![0.1f32; 4000], 2, 48_000));
        deck.set_loop(100.0, 200.0);
        assert!(deck.loop_region().is_some());
        // A fresh load drops the stale loop.
        deck.swap_source(const_track(&vec![0.2f32; 4000], 2, 48_000));
        assert_eq!(deck.loop_region(), None);
        assert!(!shared.load_loop().active);
    }

    // M6 — absolute-timecode exact advance.

    #[test]
    fn advance_position_frames_re_pins_block_end() {
        // A queued advance replaces the integrated block-end position
        // with `block_start + delta` — exactly, no declick. Rate is
        // deliberately ≠ delta/frames so integration alone would land
        // somewhere else and the test can tell the paths apart.
        let mut deck = test_deck();
        deck.set_source(Arc::new(
            Track::from_interleaved(vec![0.5; 9600], 48_000, 2).unwrap(),
        ));
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = [0.0f32; 256];
        // 128 frames at rate 1.0 would integrate to 128; the absolute
        // fix says the groove actually travelled 130.25 frames.
        deck.advance_position_frames(130.25);
        deck.render(&mut rt, &mut out, 48_000.0);
        assert!(
            (deck.position_frames() - 130.25).abs() < 1e-9,
            "block end must re-pin to the absolute advance, got {}",
            deck.position_frames()
        );
        // The advance is consumed — the next block integrates normally.
        deck.render(&mut rt, &mut out, 48_000.0);
        assert!(
            (deck.position_frames() - (130.25 + 128.0)).abs() < 1e-9,
            "next block integrates from the re-pinned position, got {}",
            deck.position_frames()
        );
    }

    #[test]
    fn advance_accumulates_across_calls() {
        let mut deck = test_deck();
        deck.set_source(Arc::new(
            Track::from_interleaved(vec![0.5; 9600], 48_000, 2).unwrap(),
        ));
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.quiesce_declick_for_test();
        deck.advance_position_frames(100.0);
        deck.advance_position_frames(28.5);
        let mut rt = RealtimeContext::new();
        let mut out = [0.0f32; 256];
        deck.render(&mut rt, &mut out, 48_000.0);
        assert!((deck.position_frames() - 128.5).abs() < 1e-9);
    }

    #[test]
    fn paused_deck_drops_pending_advance() {
        // A paused deck must not move — and the stale advance must not
        // survive to fire on a later block (it was measured for the
        // block it was queued on).
        let mut deck = test_deck();
        deck.set_source(Arc::new(
            Track::from_interleaved(vec![0.5; 9600], 48_000, 2).unwrap(),
        ));
        deck.set_playing(false);
        deck.quiesce_declick_for_test();
        deck.advance_position_frames(500.0);
        let mut rt = RealtimeContext::new();
        let mut out = [0.0f32; 256];
        deck.render(&mut rt, &mut out, 48_000.0);
        #[allow(clippy::float_cmp)]
        {
            assert_eq!(deck.position_frames(), 0.0, "paused deck must not move");
        }
        deck.set_playing(true);
        deck.quiesce_declick_for_test();
        deck.set_rate(1.0);
        deck.render(&mut rt, &mut out, 48_000.0);
        assert!(
            (deck.position_frames() - 128.0).abs() < 1e-9,
            "stale advance must not fire after resume, got {}",
            deck.position_frames()
        );
    }

    #[test]
    fn seek_clears_pending_advance() {
        // An explicit seek invalidates any in-flight absolute advance —
        // it was measured relative to the pre-seek playhead.
        let mut deck = test_deck();
        deck.set_source(Arc::new(
            Track::from_interleaved(vec![0.5; 9600], 48_000, 2).unwrap(),
        ));
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.quiesce_declick_for_test();
        deck.advance_position_frames(999.0);
        deck.set_position_frames(1000.0);
        deck.quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = [0.0f32; 256];
        deck.render(&mut rt, &mut out, 48_000.0);
        assert!(
            (deck.position_frames() - 1128.0).abs() < 1e-9,
            "post-seek block must integrate from the seek target, got {}",
            deck.position_frames()
        );
    }

    /// The record keeps turning before the track's start and past its
    /// end, and the strip shows the needle where it is: the lead-in
    /// scrolling up to the first beat, the grid carried on through the
    /// run-out. Pinning the published playhead to the track (tried
    /// 2026-12-04) froze the strip at 0:00 for the whole lead-in — "I
    /// can't move the playhead over it" (Daniel, 2026-12-06).
    #[test]
    fn the_published_playhead_follows_the_record_off_both_ends() {
        let track_frames = 4_800; // 0.1 s @ 48 kHz
        let mut deck = test_deck();
        deck.set_source(Arc::new(
            Track::from_interleaved(vec![0.5; track_frames * 2], 48_000, 2).unwrap(),
        ));
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.set_position_frames(track_frames as f64 - 100.0);
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = [0.0f32; 512]; // 256-frame block carries pos past the end
        deck.render(&mut rt, &mut out, 48_000.0);

        let shared = deck.shared();
        assert!(deck.position_frames() > track_frames as f64);
        assert!(
            (shared.load_position() - deck.position_frames()).abs() < 1e-6,
            "past the end the published playhead is the needle's, got {}",
            shared.load_position()
        );
        assert!(
            (shared.load_position_secs() - deck.position_frames() / 48_000.0).abs() < 1e-9,
            "published seconds run on past the end, got {}",
            shared.load_position_secs()
        );
        assert!(shared.load_at_end(), "end-of-track flag must be set");

        // The lead-in: a second before the start, a turning record.
        deck.set_position_frames(-48_000.0);
        deck.quiesce_declick_for_test();
        deck.render(&mut rt, &mut out, 48_000.0);
        assert!(
            (shared.load_position_secs() - (-1.0 + 256.0 / 48_000.0)).abs() < 1e-6,
            "in the lead-in the published playhead is before the start, got {}",
            shared.load_position_secs()
        );
        assert!(
            (shared.load_position() - deck.position_frames()).abs() < 1e-6,
            "published frames follow the needle into the lead-in"
        );
    }

    #[test]
    fn forward_playback_at_unity_rate_matches_source() {
        // Stereo track: 4 frames of (i, -i)
        let mut samples = Vec::new();
        for i in 0..4 {
            samples.push(i as f32);
            samples.push(-(i as f32));
        }
        let mut deck = test_deck();
        deck.set_source(const_track(&samples, 2, 48_000));
        deck.set_playing(true);
        // The set_source / set_playing(true) above each scheduled a
        // ~2 ms ramp; this test asserts on raw sample correctness, not
        // the fade. Quiesce so we observe steady-state behavior.
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 8];
        deck.render(&mut rt, &mut out, 48_000.0);

        for f in 0..4 {
            #[allow(clippy::float_cmp)]
            {
                assert_eq!(out[f * 2], f as f32);
                assert_eq!(out[f * 2 + 1], -(f as f32));
            }
        }
    }

    #[test]
    fn reverse_playback_reads_in_reverse() {
        // Mono track of 4 distinct samples
        let track = const_track(&[1.0, 2.0, 3.0, 4.0], 1, 48_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.set_position_frames(3.0);
        deck.set_rate(-1.0);
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 8];
        deck.render(&mut rt, &mut out, 48_000.0);

        // Should read 4.0, 3.0, 2.0, 1.0 — written to both stereo channels
        let expected = [4.0, 4.0, 3.0, 3.0, 2.0, 2.0, 1.0, 1.0];
        for (got, want) in out.iter().zip(expected.iter()) {
            assert!((got - want).abs() < 1e-6, "got {got}, want {want}");
        }
    }

    #[test]
    fn out_of_range_position_is_silent() {
        let track = const_track(&[1.0, 2.0, 3.0, 4.0], 1, 48_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.set_rate(1.0);
        deck.set_position_frames(-100.0);
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.5f32; 8];
        deck.render(&mut rt, &mut out, 48_000.0);
        // Initial buffer was all 0.5; deck added nothing because positions
        // -100..-96 are out of range, so output stays 0.5.
        for s in out {
            #[allow(clippy::float_cmp)]
            {
                assert_eq!(s, 0.5);
            }
        }
    }

    #[test]
    fn render_is_additive_not_replacing() {
        let track = const_track(&[1.0, 1.0, 1.0, 1.0], 1, 48_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.5f32; 8];
        deck.render(&mut rt, &mut out, 48_000.0);
        // Each output is 0.5 (initial) + 1.0 (deck) = 1.5
        for s in out {
            assert!((s - 1.5).abs() < 1e-6, "got {s}");
        }
    }

    #[test]
    fn gain_scales_output() {
        let track = const_track(&[1.0, 1.0, 1.0, 1.0], 1, 48_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.set_gain(0.25);
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 8];
        deck.render(&mut rt, &mut out, 48_000.0);
        for s in out {
            assert!((s - 0.25).abs() < 1e-6);
        }
    }

    #[test]
    fn sample_rate_conversion_44k_to_48k() {
        // 4 frames at 44.1k. Rendered into a 48k engine at unity rate.
        // Increment per output frame = 44100/48000 ≈ 0.91875 frames.
        // We just verify position advances correctly and no panic occurs.
        let track = const_track(&[0.1, 0.2, 0.3, 0.4], 1, 44_100);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 8]; // 4 frames at 48k
        deck.render(&mut rt, &mut out, 48_000.0);

        // Position should have advanced ~3.675 frames over 4 output frames.
        let expected = 4.0 * 44_100.0 / 48_000.0;
        assert!(
            (deck.position_frames() - expected).abs() < 1e-6,
            "got {} want {}",
            deck.position_frames(),
            expected
        );
    }

    // ============================================================
    //                       M3.5 de-click tests
    // ============================================================

    /// Track that produces a constant sample value across all frames.
    fn const_value_track(value: f32, frames: usize) -> Arc<Track> {
        let samples: Vec<f32> = std::iter::repeat_n(value, frames * 2).collect();
        Arc::new(Track::from_interleaved(samples, 48_000, 2).unwrap())
    }

    #[test]
    fn declick_fade_in_starts_at_zero_and_reaches_full() {
        // Fresh deck → set_source (with constant 1.0 track) →
        // set_playing(true) → render. The first sample should be ~0
        // (fade_in starts at sin²(0) = 0) and the post-fade samples
        // should be ~1.0.
        let mut deck = test_deck();
        deck.set_source(const_value_track(1.0, 1024));
        deck.set_playing(true);
        // Note: NOT calling quiesce — we WANT the fade.

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        deck.render(&mut rt, &mut out, 48_000.0);

        // Frame 0 of the fade: fade_in = 0 → sample = 0.
        assert!(
            out[0].abs() < 1e-6,
            "first sample was {}, expected ~0",
            out[0]
        );
        // Frames after the 96-sample ramp (at 48 kHz / 2 ms): full value.
        for (i, s) in out.chunks_exact(2).enumerate().skip(96) {
            assert!(
                (s[0] - 1.0).abs() < 1e-6,
                "post-fade frame {i}: got {}, expected 1.0",
                s[0]
            );
        }
    }

    #[test]
    fn declick_fade_is_monotonic_no_jump_discontinuity() {
        // Crucial invariant: the fade-in must produce a *smooth* curve
        // with no large step between consecutive samples. We measure
        // the maximum first-difference across the fade window — for a
        // 2 ms ramp on a constant source, this is bounded by the
        // largest fade-table delta, well below the source value.
        let mut deck = test_deck();
        deck.set_source(const_value_track(1.0, 1024));
        deck.set_playing(true);

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        deck.render(&mut rt, &mut out, 48_000.0);

        let l_channel: Vec<f32> = out.iter().step_by(2).copied().collect();
        let mut max_diff = 0.0f32;
        for w in l_channel.windows(2) {
            let d = (w[1] - w[0]).abs();
            if d > max_diff {
                max_diff = d;
            }
        }
        // For a 96-sample fade of a unit-step input, the max per-sample
        // delta is the largest gap between adjacent fade-table values,
        // which is bounded by π/(2N) ≈ 0.016 for N=96. We use a slightly
        // looser bound to leave headroom for floating-point.
        assert!(
            max_diff < 0.05,
            "max sample-to-sample delta = {max_diff} (want < 0.05); a true \
             jump-discontinuity would produce a delta of ~1.0"
        );
    }

    #[test]
    fn declick_fade_out_to_silence_on_pause() {
        // Start playing → quiesce → set_playing(false) → render. First
        // sample should be near the steady-state value (1.0); end of
        // fade should be silence.
        let mut deck = test_deck();
        deck.set_source(const_value_track(1.0, 1024));
        deck.set_playing(true);
        deck.quiesce_declick_for_test();

        // Now pause: triggers fade-out from 1.0 → 0.0.
        deck.set_playing(false);

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        deck.render(&mut rt, &mut out, 48_000.0);

        // First sample: fade_in=0 → output = old(=1.0)*1.0 + new(silent)*0 = 1.0.
        assert!(
            (out[0] - 1.0).abs() < 1e-6,
            "first sample {} should be ~1.0 (start of fade-out)",
            out[0]
        );
        // After fade window: silence.
        for (i, s) in out.chunks_exact(2).enumerate().skip(96) {
            assert!(
                s[0].abs() < 1e-6,
                "post-fade frame {i}: got {}, expected silence",
                s[0]
            );
        }
    }

    #[test]
    fn declick_crossfade_between_two_tracks() {
        // Track A constant 1.0, track B constant -1.0. After A's fade-in
        // settles, swap to B. Across the 96-sample crossfade, the output
        // smoothly transitions 1.0 → -1.0 with no jump.
        let mut deck = test_deck();
        deck.set_source(const_value_track(1.0, 1024));
        deck.set_playing(true);
        deck.quiesce_declick_for_test();

        // Swap to B: starts fade A → B.
        deck.swap_source(const_value_track(-1.0, 1024));

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        deck.render(&mut rt, &mut out, 48_000.0);

        // Fade-start: ~old (1.0).
        assert!(
            (out[0] - 1.0).abs() < 1e-6,
            "fade-start should be old value 1.0, got {}",
            out[0]
        );
        // Post-fade: new value -1.0.
        for (i, s) in out.chunks_exact(2).enumerate().skip(96) {
            assert!(
                (s[0] - (-1.0)).abs() < 1e-6,
                "post-fade frame {i}: got {}, expected -1.0",
                s[0]
            );
        }
        // Smoothness: no per-sample jump >= 0.1 (the natural envelope
        // step is ~0.033 worst-case).
        let l: Vec<f32> = out.iter().step_by(2).copied().collect();
        let mut max_diff = 0.0f32;
        for w in l.windows(2) {
            let d = (w[1] - w[0]).abs();
            if d > max_diff {
                max_diff = d;
            }
        }
        assert!(max_diff < 0.1, "max delta {max_diff} suggests a jump");
    }

    #[test]
    #[allow(clippy::similar_names)] // intentional parallel naming for track_a/b/c
    fn declick_back_to_back_swaps_strand_no_arcs() {
        // Three swaps in rapid succession (within one render block).
        // Without proper handling, the second swap would clobber the
        // first's prev_source and the audio thread would drop an Arc.
        // Our implementation routes the stranded Arc to pending_disposal
        // (one slot) or, in the truly worst case, leaks it via mem::forget
        // (4-deep within 2ms — physically impossible from human input).
        let track_a = Arc::new(Track::from_interleaved(vec![0.5; 1024], 48_000, 2).unwrap());
        let track_b = Arc::new(Track::from_interleaved(vec![0.25; 1024], 48_000, 2).unwrap());
        let track_c = Arc::new(Track::from_interleaved(vec![0.1; 1024], 48_000, 2).unwrap());

        // Each external clone is one strong reference; the deck holds
        // its own. Tracks held by user + deck = 2 each at start.
        let count_a_initial = Arc::strong_count(&track_a);
        let count_b_initial = Arc::strong_count(&track_b);
        let count_c_initial = Arc::strong_count(&track_c);

        let mut deck = test_deck();
        deck.set_source(track_a.clone());
        deck.swap_source(track_b.clone()); // displaces A's prev (None) → no strand
        deck.swap_source(track_c.clone()); // displaces B which was prev → goes to pending_disposal

        // No sample has been rendered, so the fade is still from what was
        // heard before any of this: silence. A and B were never heard and
        // are both waiting to be taken away.
        let first = deck.take_pending_disposal().expect("A waits");
        let second = deck.take_pending_disposal().expect("B waits");
        assert!(Arc::ptr_eq(&first, &track_a));
        assert!(Arc::ptr_eq(&second, &track_b));
        assert!(deck.take_pending_disposal().is_none());
        drop((first, second));
        assert_eq!(Arc::strong_count(&track_b), count_b_initial);

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2];
        deck.set_playing(true);
        deck.render(&mut rt, &mut out, 48_000.0);
        assert!(deck.take_pending_disposal().is_none(), "C is still playing");

        // The original Arcs survived without RT-thread drops.
        assert_eq!(
            Arc::strong_count(&track_a),
            count_a_initial,
            "A's count should be restored"
        );
        assert_eq!(
            Arc::strong_count(&track_c),
            count_c_initial + 1,
            "the deck's source slot, and nothing left over from the fade"
        );
    }

    #[test]
    fn track_tail_fade_smooths_natural_end_of_track() {
        // A 1024-frame constant-1.0 track. When the playhead walks off
        // the end during a render, the output must NOT step from 1.0
        // straight to 0.0. With the tail-fade scale applied, the last
        // ~96 samples ramp down through `cos²` and the per-sample
        // delta stays well below the un-faded 1.0 step.
        let track = const_value_track(1.0, 1024);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.set_position_frames(900.0); // start near the end
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256 * 2]; // 256 frames, walks past end
        deck.render(&mut rt, &mut out, 48_000.0);

        let l: Vec<f32> = out.iter().step_by(2).copied().collect();

        // Sanity: the end should be silent (track ran out + tail-fade
        // brought us to zero).
        assert!(
            l[200].abs() < 1e-6,
            "post-end frame 200: {} should be silent",
            l[200]
        );

        // The crucial invariant: no per-sample jump near the boundary.
        // Without the tail-fade, the frame at track_len would step
        // directly from ~1.0 to 0.0 (delta = 1.0). With the fade,
        // adjacent deltas are bounded by the envelope's slope.
        let mut max_diff = 0.0f32;
        for w in l.windows(2) {
            let d = (w[1] - w[0]).abs();
            if d > max_diff {
                max_diff = d;
            }
        }
        assert!(
            max_diff < 0.1,
            "max sample-to-sample delta = {max_diff}; without tail-fade \
             it would be 1.0 at the track-end boundary"
        );
    }

    #[test]
    fn track_tail_fade_skipped_for_short_tracks() {
        // A 4-frame track is too short to apply a 96-sample fade-out
        // meaningfully. The threshold (track_len < 2 × envelope) means
        // the fade is bypassed entirely; output is the raw frames.
        let track = const_track(&[1.0, 1.0, 1.0, 1.0], 1, 48_000);
        let mut deck = test_deck();
        deck.set_source(track);
        deck.set_playing(true);
        deck.quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 8];
        deck.render(&mut rt, &mut out, 48_000.0);

        // Without the fade, all 4 in-range output frames are 1.0.
        for s in &out {
            assert!(
                (s - 1.0).abs() < 1e-6,
                "tail-fade shouldn't fire on a 4-frame track; got {s}"
            );
        }
    }

    #[test]
    fn shared_state_publishes_duration_and_has_track_on_load() {
        let mut deck = test_deck();
        let shared = deck.shared();
        assert!(!shared.load_has_track(), "fresh deck must have no track");
        assert_eq!(shared.load_duration_secs(), 0.0);
        assert_eq!(shared.load_position_secs(), 0.0);

        let n = 48_000;
        let samples = vec![0.0_f32; n * 2];
        let track = const_track(&samples, 2, 48_000);
        deck.set_source(track);

        assert!(shared.load_has_track(), "set_source must publish has_track");
        let dur = shared.load_duration_secs();
        assert!(
            (dur - 1.0).abs() < 1e-9,
            "duration_secs must reflect track length; got {dur}"
        );
        assert_eq!(shared.load_position_secs(), 0.0);

        deck.clear_source();
        assert!(
            !shared.load_has_track(),
            "clear_source must publish !has_track"
        );
        assert_eq!(shared.load_duration_secs(), 0.0);
        assert_eq!(shared.load_position_secs(), 0.0);
    }

    #[test]
    fn shared_state_position_secs_tracks_seek() {
        let mut deck = test_deck();
        let shared = deck.shared();
        let samples = vec![0.0_f32; 96_000 * 2];
        let track = const_track(&samples, 2, 48_000);
        deck.set_source(track);

        deck.set_position_frames(48_000.0);
        let secs = shared.load_position_secs();
        assert!(
            (secs - 1.0).abs() < 1e-9,
            "set_position_frames must publish position_secs; got {secs}"
        );
    }

    #[test]
    fn shared_state_reset_clears_all_fields() {
        let mut deck = test_deck();
        let shared = deck.shared();
        let samples = vec![0.0_f32; 48_000 * 2];
        let track = const_track(&samples, 2, 48_000);
        deck.set_source(track);
        deck.set_position_frames(24_000.0);
        deck.set_playing(true);

        assert!(shared.load_has_track());
        assert!(shared.load_playing());

        shared.reset();
        assert!(!shared.load_has_track());
        assert!(!shared.load_playing());
        assert!(!shared.load_at_end());
        assert!(!shared.load_panic_play());
        assert_eq!(shared.load_position(), 0.0);
        assert_eq!(shared.load_position_secs(), 0.0);
        assert_eq!(shared.load_duration_secs(), 0.0);
    }

    /// Soak: every individual `load_*` accessor on
    /// [`DeckSharedState`] must return a **non-torn** value
    /// regardless of how aggressively the writer thread is
    /// mutating the deck (M11d.6 round 5). That is, an `f64`
    /// read from any of the `*_bits` atomics is always a single
    /// previously-stored `f64::to_bits` — never a half-old /
    /// half-new bit pattern that would yield `NaN`. The audio
    /// thread updates these atomics roughly once per render
    /// block; the off-main waveform renderer reads them at
    /// vsync.
    ///
    /// Cross-field tearing (e.g. observing `has_track == true`
    /// briefly paired with `duration_secs == 0.0` during the
    /// sub-microsecond store window inside `set_source` /
    /// `clear_source`) is **tolerated** and visually invisible:
    /// the renderer skips drawing that frame's playhead and
    /// recovers on the next vsync. This test therefore asserts
    /// only the within-field invariant, which is what
    /// `AtomicU64` provides.
    #[test]
    fn loop_state_wraps_an_extrapolated_playhead_both_ways() {
        // P-40: the extrapolation is loop-blind; the fold is what the UI
        // and the reverse-loop press read.
        let lp = LoopState {
            active: true,
            in_secs: 10.0,
            out_secs: 12.0,
        };
        assert_eq!(lp.wrap(11.5), 11.5, "inside: untouched");
        assert_eq!(lp.wrap(10.0), 10.0, "in is inclusive");
        assert!(
            (lp.wrap(12.0) - 10.0).abs() < 1e-12,
            "out is the wrap point"
        );
        assert!(
            (lp.wrap(12.3) - 10.3).abs() < 1e-12,
            "a block past out folds to the start"
        );
        assert!(
            (lp.wrap(9.7) - 11.7).abs() < 1e-12,
            "reverse: a block before in folds to the end"
        );
        assert!(
            (lp.wrap(14.5) - 10.5).abs() < 1e-12,
            "a stall's worth folds modulo the length"
        );

        let off = LoopState {
            active: false,
            ..lp
        };
        assert_eq!(off.wrap(12.3), 12.3, "no loop, no fold");
        let degenerate = LoopState {
            active: true,
            in_secs: 5.0,
            out_secs: 5.0,
        };
        assert_eq!(degenerate.wrap(7.0), 7.0, "zero-length loop passes through");
    }

    #[test]
    fn shared_state_concurrent_reads_are_within_field_coherent() {
        use std::sync::Arc as StdArc;
        use std::thread;

        let mut deck = test_deck();
        let shared: StdArc<DeckSharedState> = deck.shared();

        let stop = StdArc::new(std::sync::atomic::AtomicBool::new(false));
        let reader_stop = stop.clone();
        let reader_shared = shared.clone();
        let reader = thread::spawn(move || {
            let mut observed = 0u64;
            while !reader_stop.load(std::sync::atomic::Ordering::Relaxed) {
                let _has = reader_shared.load_has_track();
                let dur = reader_shared.load_duration_secs();
                let pos_secs = reader_shared.load_position_secs();
                let pos_frames = reader_shared.load_position();
                assert!(
                    dur.is_finite() && dur >= 0.0,
                    "duration_secs torn or negative: {dur}"
                );
                assert!(
                    pos_secs.is_finite(),
                    "position_secs torn (NaN/inf): {pos_secs}"
                );
                assert!(
                    pos_frames.is_finite(),
                    "position_frames torn (NaN/inf): {pos_frames}"
                );
                observed += 1;
            }
            observed
        });

        for cycle in 0..200 {
            let n = 48_000 + (cycle as usize % 16) * 4_800;
            let track = const_track(&vec![0.0_f32; n * 2], 2, 48_000);
            deck.set_source(track);
            deck.set_position_frames(((cycle as f64) * 1_000.0) % (n as f64));
            std::thread::yield_now();
            deck.clear_source();
        }
        stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let observed = reader.join().expect("reader thread");
        assert!(observed > 0, "reader must have taken at least one sample");
    }

    /// **M11d.6 round 6.** Verify that the seqlock-protected
    /// `(host_time, position_secs, rate)` triple makes it
    /// through `publish_position_secs` / `load_publish_state`
    /// intact, and that `extrapolated_secs` advances the
    /// playhead by the right amount.
    #[test]
    fn publish_state_round_trip_and_extrapolates_at_rate_one() {
        let shared = DeckSharedState::new();
        shared.publish_position_secs(10.0, 1.0);

        let st = shared.load_publish_state();
        assert!((st.position_secs - 10.0).abs() < f64::EPSILON);
        assert!((st.rate - 1.0).abs() < f64::EPSILON);

        // Extrapolate 5 ms into the future: at rate 1.0 the
        // playhead should be 10.005.
        let plus_5ms = st.host_time_ns + 5_000_000;
        let extrap = st.extrapolated_secs(plus_5ms);
        assert!(
            (extrap - 10.005).abs() < 1e-9,
            "expected 10.005 at +5ms@rate=1, got {extrap}"
        );
    }

    /// A paused deck (`rate == 0.0`) must not extrapolate forward.
    /// Without this invariant the renderer would smear the playhead
    /// across the moment of pause.
    #[test]
    fn publish_state_rate_zero_pins_playhead() {
        let shared = DeckSharedState::new();
        shared.publish_position_secs(42.0, 0.0);
        let st = shared.load_publish_state();
        let plus_100ms = st.host_time_ns + 100_000_000;
        let extrap = st.extrapolated_secs(plus_100ms);
        assert!(
            (extrap - 42.0).abs() < f64::EPSILON,
            "rate 0 must pin the playhead, got drift to {extrap}"
        );
    }

    /// Negative rate (scratch backwards) must extrapolate the
    /// playhead in the opposite direction. PRD §4.4 — forward
    /// and backward playback are byte-for-byte symmetric.
    #[test]
    fn publish_state_negative_rate_extrapolates_backwards() {
        let shared = DeckSharedState::new();
        shared.publish_position_secs(5.0, -2.0);
        let st = shared.load_publish_state();
        let plus_10ms = st.host_time_ns + 10_000_000;
        let extrap = st.extrapolated_secs(plus_10ms);
        // 5.0 + 0.010 * -2.0 = 4.98
        assert!(
            (extrap - 4.98).abs() < 1e-9,
            "expected 4.98 at +10ms@rate=-2, got {extrap}"
        );
    }

    /// **M11d.6 round 8 regression.** The audio thread's
    /// publish-time `rate` must be the **musical** rate
    /// (audio-seconds-per-real-second). Because `self.rate` is
    /// already musical (see [`Deck::set_rate`]), the publisher
    /// emits it directly — no SR-ratio multiplication on either
    /// side. Verified by reading the published rate back through
    /// the seqlock after one render block with a 44.1 kHz track
    /// on a 48 kHz engine: a `set_rate(1.0)` call still yields
    /// `pub_rate = 1.0`, not `0.9187` (the round-6 bug) and not
    /// `1.0884` (the round-7 anti-pattern).
    #[test]
    fn render_publishes_one_x_rate_when_track_sr_differs_from_engine_sr() {
        const ENGINE_SR: u32 = 48_000;
        const TRACK_SR: u32 = 44_100;

        let mut deck = test_deck();
        let samples = vec![0.0f32; (TRACK_SR as usize) * 2];
        deck.set_source(const_track(&samples, 2, TRACK_SR));
        deck.set_playing(true);
        deck.quiesce_declick_for_test();
        deck.set_rate(1.0);

        let shared = deck.shared();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256];
        deck.render(&mut rt, &mut out, ENGINE_SR as f32);

        let st = shared.load_publish_state();
        assert!(
            (st.rate - 1.0).abs() < 1e-9,
            "expected musical publish rate 1.0 on SR-mismatch, got {} (round-6 bug would land 0.9187, \
             round-7 anti-pattern would land 1.0884)",
            st.rate,
        );
    }

    /// Same SR for engine and track: publish rate is `self.rate`
    /// directly — trivially.
    #[test]
    fn render_publishes_self_rate_when_engine_sr_matches_track_sr() {
        const SR: u32 = 48_000;

        let mut deck = test_deck();
        let samples = vec![0.0f32; (SR as usize) * 2];
        deck.set_source(const_track(&samples, 2, SR));
        deck.set_playing(true);
        deck.quiesce_declick_for_test();
        deck.set_rate(1.0);

        let shared = deck.shared();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256];
        deck.render(&mut rt, &mut out, SR as f32);

        let st = shared.load_publish_state();
        assert!(
            (st.rate - 1.0).abs() < 1e-9,
            "expected publish rate 1.0, got {}",
            st.rate
        );
    }

    /// Half-speed scratch (0.5× musical) on an SR-mismatched
    /// track: publish rate must be exactly 0.5 regardless of
    /// engine vs source SR.
    #[test]
    fn render_publishes_half_rate_on_half_speed_scratch() {
        const ENGINE_SR: u32 = 48_000;
        const TRACK_SR: u32 = 44_100;

        let mut deck = test_deck();
        let samples = vec![0.0f32; (TRACK_SR as usize) * 2];
        deck.set_source(const_track(&samples, 2, TRACK_SR));
        deck.set_playing(true);
        deck.quiesce_declick_for_test();
        deck.set_rate(0.5);

        let shared = deck.shared();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0f32; 256];
        deck.render(&mut rt, &mut out, ENGINE_SR as f32);

        let st = shared.load_publish_state();
        assert!(
            (st.rate - 0.5).abs() < 1e-9,
            "expected publish rate 0.5 (musical), got {}",
            st.rate
        );
    }

    /// A stalled audio thread (no publish for seconds) must not
    /// let the renderer extrapolate the playhead off into the
    /// future. The clamp at 100 ms gives a hard visible-freeze
    /// rather than a runaway.
    #[test]
    fn publish_state_clamps_extrapolation_on_stall() {
        let shared = DeckSharedState::new();
        shared.publish_position_secs(1.0, 1.0);
        let st = shared.load_publish_state();
        let plus_60s = st.host_time_ns + 60_000_000_000;
        let extrap = st.extrapolated_secs(plus_60s);
        // 100 ms clamp at rate 1.0 → +0.1s → 1.1.
        assert!(
            (extrap - 1.1).abs() < 1e-9,
            "expected clamp to 1.1 on a 60s stall, got {extrap}"
        );
    }

    /// `now_ns < host_time_ns` would yield a negative elapsed,
    /// which the clamp pins to zero (renderer must not see the
    /// playhead move backwards in time on clock-skew jitter).
    #[test]
    fn publish_state_clamps_negative_elapsed() {
        let shared = DeckSharedState::new();
        shared.publish_position_secs(7.0, 1.0);
        let st = shared.load_publish_state();
        let earlier = st.host_time_ns.saturating_sub(1_000_000);
        let extrap = st.extrapolated_secs(earlier);
        assert!(
            (extrap - 7.0).abs() < f64::EPSILON,
            "negative elapsed must pin to publish-time playhead, got {extrap}"
        );
    }

    /// Concurrent soak: writer publishes at a coarse cadence
    /// (≈100 Hz, matching a real CoreAudio block on macOS),
    /// reader spins reading the publish state at a much higher
    /// rate (matching a 60 Hz renderer that calls
    /// `position_snapshot` every vsync). The reader's
    /// extrapolated playhead must be:
    ///
    /// 1. Always finite (no torn `f64::from_bits` reads).
    /// 2. Monotonic non-decreasing as long as the writer's
    ///    publish times are monotonic and rate ≥ 0.
    ///
    /// This is the regression guard for the 30 Hz strobe pattern
    /// the unfix surfaces in production. A torn or non-monotonic
    /// extrapolation would manifest there as the visible jitter.
    #[test]
    fn publish_state_extrapolation_is_monotonic_under_concurrent_writes() {
        use std::sync::atomic::AtomicBool;
        use std::sync::Arc as StdArc;
        use std::thread;
        use std::time::Duration;

        /// ~300 ms of reads on an idle machine, spanning ~30
        /// writer publishes.
        const READS: usize = 150;

        let shared = StdArc::new(DeckSharedState::new());
        let stop = StdArc::new(AtomicBool::new(false));

        let writer_shared = shared.clone();
        let writer_stop = stop.clone();
        let writer = thread::spawn(move || {
            // Simulate the audio thread publishing the playhead
            // every ~10 ms, advancing at rate = 1.0.
            let start = Instant::now();
            while !writer_stop.load(Ordering::Relaxed) {
                let secs = start.elapsed().as_secs_f64();
                writer_shared.publish_position_secs(secs, 1.0);
                thread::sleep(Duration::from_millis(10));
            }
        });

        let reader_shared = shared.clone();
        let reader = thread::spawn(move || {
            // Mimic the 60 Hz render thread: read at ~16 ms.
            //
            // Bounded by iteration count, never by a wall-clock
            // deadline: a starved CI runner can spend the whole
            // budget scheduling us, which says nothing about the
            // publish state. Counting reads keeps the coverage
            // guaranteed and the test honest under any load.
            let mut last_extrap = f64::NEG_INFINITY;
            for _ in 0..READS {
                let st = reader_shared.load_publish_state();
                let now = DeckSharedState::host_time_now_ns();
                let extrap = st.extrapolated_secs(now);
                assert!(extrap.is_finite(), "torn read: extrap = {extrap}");
                // Allow a tiny tolerance for the writer racing
                // ahead between two reader observations: the
                // reader observed (host_time_N, secs_N), then
                // the writer landed (host_time_{N+1}, secs_{N+1}).
                // The new extrapolated playhead is from a fresher
                // publish, so it can occasionally be slightly
                // below the previous reader's clamped-by-stall
                // extrapolation if the writer paused. A 1 ms
                // window absorbs scheduler jitter.
                assert!(
                    extrap + 0.001 >= last_extrap,
                    "non-monotonic extrap: {last_extrap} → {extrap}"
                );
                last_extrap = extrap;
                thread::sleep(Duration::from_millis(2));
            }
        });

        reader.join().expect("reader joined");
        stop.store(true, Ordering::Relaxed);
        writer.join().expect("writer joined");
    }

    proptest! {
        #[test]
        fn render_never_panics(
            samples in proptest::collection::vec(-1.0f32..=1.0, 2..256),
            channels in 1u8..=2,
            sample_rate in 8_000u32..=192_000,
            engine_sr in 8_000u32..=192_000,
            rate in -8.0f64..=8.0,
            position in -1_000.0f64..=10_000.0,
            n_frames in 1usize..=128,
        ) {
            // Trim samples to a multiple of channels.
            let n = samples.len();
            let trimmed = n - (n % usize::from(channels));
            let mut samples = samples;
            samples.truncate(trimmed);
            prop_assume!(!samples.is_empty());

            let track = Arc::new(
                Track::from_interleaved(samples, sample_rate, channels).unwrap()
            );

            let mut deck = test_deck();
            deck.set_source(track);
            deck.set_playing(true);
            deck.set_rate(rate);
            deck.set_position_frames(position);
            deck.quiesce_declick_for_test();

            let mut rt = RealtimeContext::new();
            let mut out = vec![0.0f32; n_frames * 2];
            deck.render(&mut rt, &mut out, engine_sr as f32);

            // Output must not contain NaN / inf
            for s in &out {
                prop_assert!(s.is_finite(), "non-finite sample {s}");
            }
        }
    }
}
