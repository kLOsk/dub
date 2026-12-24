//! Per-deck timecode input — wires a real-time audio input ringbuf
//! through the [`dub_timecode::Decoder`] and drives a deck's transport
//! from the decoded rate.
//!
//! M5.3 lives here. The integration is one decoder per deck, with a
//! small state machine that combines:
//!
//! 1. An **amplitude gate** — RMS of the input must be above
//!    [`DEFAULT_AMPLITUDE_THRESHOLD`] for the deck to track at all.
//!    On stylus lift the cartridge picks up handling/rumble noise
//!    that the decoder can find *some* coherent rotation in (moderate
//!    confidence), but the RMS is near-zero. Amplitude is the
//!    truthful "is the cartridge on the groove?" signal; confidence
//!    alone is not.
//! 2. A **two-edge confidence hysteresis** — engage at
//!    [`DEFAULT_CONFIDENCE_THRESHOLD`], stay engaged through the
//!    lukewarm `[disengage_threshold, engage_threshold)` band.
//! 3. A **sticky-block window** —
//!    [`DEFAULT_STICKY_BLOCKS_TO_DISENGAGE`] consecutive below-floor
//!    blocks before the deck mutes, so single-block dust ticks /
//!    dropouts never reach the user.
//!
//! The first two SL3 validations of M5.3 each surfaced a missing
//! piece: single-threshold confidence chatters around the engage
//! edge during lift; two-edge confidence-only treats lift as a
//! "lukewarm scratch transient" and keeps the deck playing burstily
//! while the needle is up. The amplitude gate closes that hole.
//! M5.4 owns the *calibration* UX and the scope; the policy here is
//! the minimum needed for clean lifts on real hardware.
//!
//! ## RT-safety
//!
//! Everything in [`TimecodeInput::drive`] is allocation-free, lock-free,
//! and finite-time:
//!
//! - `pop_slice` on the SPSC consumer is a load + memcpy.
//! - [`dub_timecode::Decoder::process`] is `assert_no_alloc`-clean
//!   (verified in M5.1).
//! - The scratch buffer is pre-allocated at attach time to
//!   `max_block_frames * 2` interleaved samples; we only ever index
//!   into it, never resize it.
//! - The decoder's confidence/rate are `Copy`, no [`Box`] / [`Vec`] in
//!   the hot path.
//!
//! ## Why a separate module instead of folding into [`crate::Engine`]
//!
//! Two tests want to drive the timecode path *without* an engine
//! (synthetic carrier → decoder → deck-rate assertion in isolation),
//! and the rt-audit binary wants to construct one without the rest of
//! the engine. Keeping the type public and standalone avoids a maze of
//! `#[cfg(test)]` shims and lets each layer be tested independently.

use ringbuf::traits::{Consumer, Observer, Producer};
use ringbuf::{HeapCons, HeapProd};

use dub_timecode::{
    whitening_from_covariance, DecodeOutput, Decoder, Detection, Format, PlatterSpeed,
    RateSmoother, WiringFault,
};

use crate::anchor::AnchorMap;

// -------------------------------------------------------------------
// Re-exports from this module's public API:
//   - LiftPolicy / LiftIntent: the state machine, decoupled from the
//     ringbuf/decoder. The scope and calibration tools use these
//     without touching `TimecodeInput`.
//   - TimecodeInput / TimecodeInputConfig / AttachError /
//     DEFAULT_*: the engine-side wrapper that owns a `LiftPolicy`
//     plus a ringbuf consumer + decoder.
//
// `TimecodeInput` is the only shape the audio thread sees;
// `LiftPolicy` is the only shape diagnostic tools see. Both ship
// the same lift logic — so M5.4.1's `dub scope` and M5.4.2's
// `dub calibrate` cannot drift from M5.3's playback policy.
// -------------------------------------------------------------------

/// Default confidence threshold to *engage* the timecode lock.
///
/// Picked from the M5.1 + M5.2 empirical data: real cartridges through
/// an SL3 sit at 0.99–1.00 confidence on a clean signal, drop into
/// 0.5–0.9 during transients (scratches, dust ticks), and sit near
/// zero on silence (stylus lift). 0.8 is comfortably above the
/// transient floor — so genuine scratching keeps the deck rate-driven
/// — while still cleanly rejecting silence.
///
/// This is the *upper* hysteresis edge: confidence must reach this
/// value to (re-)engage. See [`DEFAULT_DISENGAGE_THRESHOLD`] for the
/// lower edge.
pub const DEFAULT_CONFIDENCE_THRESHOLD: f32 = 0.8;

/// Default confidence threshold below which the deck *disengages*
/// (after [`DEFAULT_STICKY_BLOCKS_TO_DISENGAGE`] consecutive blocks).
///
/// Set well below [`DEFAULT_CONFIDENCE_THRESHOLD`] so genuine scratch
/// transients (which dip to ~0.5–0.7 mid-stroke) keep the deck driven
/// at the last good rate instead of muting. Lift events drop confidence
/// far below this almost immediately.
pub const DEFAULT_DISENGAGE_THRESHOLD: f32 = 0.5;

/// Default number of consecutive blocks below
/// [`DEFAULT_DISENGAGE_THRESHOLD`] required to actually disengage.
///
/// At 256-frame blocks @ 48 kHz that's 4 × 5.33 ms ≈ 21 ms — long
/// enough to ride out dust ticks and the brief 0-confidence dips
/// between scratch direction reversals, short enough that a real lift
/// mutes well within a typical fader-in window.
pub const DEFAULT_STICKY_BLOCKS_TO_DISENGAGE: u32 = 4;

/// Sub-block decode size (frames): the cadence the whole decode chain
/// was designed and hardware-validated at. [`TimecodeInput::drive`]
/// slices each render quantum into chunks of this size so a 512-frame
/// CoreAudio quantum behaves identically to the 64-frame design point.
const DECODE_CHUNK_FRAMES: usize = 64;

/// Speed band (|raw rate|) a chunk must be in to count toward the
/// whitening calibration. The cartridge ellipse is only measured on a
/// carrier the platter is turning — a stopped stylus decodes as a
/// confident rate of 0 on hum and DC, and one second of that once
/// installed a [5.0 / 0.71] whitening that made the deck play robotic
/// until a manual recalibrate (rig, 2026-11-11).
const CAL_RATE_BAND: std::ops::RangeInclusive<f64> = 0.5..=2.0;

/// Confidence floor for a calibration chunk. Below the lock floor on
/// purpose: an uncalibrated ellipse is exactly what lowers confidence,
/// and the calibration is what fixes it. Below 0.5 is noise.
const CAL_CONFIDENCE_FLOOR: f32 = 0.5;

/// Largest level difference between the two channels a calibration
/// accepts (amplitude ratio, ~9.5 dB). A healthy cartridge is within a
/// dB or two; beyond this one channel is failing — a loose headshell
/// pin, a cartridge clip, a cable — and whitening it back up multiplies
/// its noise by the same factor. The rig's deck A came in at 7× and then
/// 33× (2026-11-11) and played robotic with the pitch reading −44 %;
/// refused, the deck says which channel to check instead.
const CAL_MAX_IMBALANCE: f64 = 3.0;

/// How long a capture may wait for a second of turning carrier before
/// it is dropped. A capture started by a short burst on an input that
/// then carries something else — a mixer send, a stopped platter — would
/// otherwise sit at CALIBRATING forever (rig, 2026-11-11). Dropped, the
/// next timecode the deck sees starts a fresh one.
const CAL_TIMEOUT_SECS: f32 = 10.0;

/// Time constant for decaying a held rate through low-confidence
/// windows (lukewarm blend remainder + sticky window from its second
/// block). Models a platter a hand is actively stopping/turning —
/// tens of ms — so a turnaround's collapsing carrier never keeps
/// driving the deck at the stale pre-turnaround rate (the #1 forward
/// sticker-drift mechanism; see `tests/scratch_drift.rs`).
const HOLD_DECAY_TAU_SECS: f64 = 0.030;

/// Groove a carrier must travel, one way, in confident chunks running,
/// before a stopped deck starts on it: a millisecond, which is one cycle
/// of Serato's carrier and one 64-frame chunk at three quarters of
/// playing speed. Under it nothing has been seen to turn.
const ENGAGE_TRAVEL_SECS: f64 = 0.001;

/// Zero-anchor capture window: seconds of confident carrier averaged
/// (two full 33⅓ revolutions, so the rev-locked eccentricity wobble
/// cancels to first order) to measure the rate the deck produces at
/// the pitch fader's 0 detent. Armed automatically when the whitening
/// calibration installs — the session-start ritual has the fader at 0.
const ZERO_ANCHOR_CAPTURE_SECS: f64 = 3.6;

/// The zero anchor is adopted only if the measured detent rate is
/// within this of unity. Calibrating at any real pitch position simply
/// skips the anchor (truth displayed) instead of nulling a deliberate
/// setting — the calibrate-at-any-pitch contract survives.
const ZERO_ANCHOR_GUARD: f64 = 0.004;

/// The zero capture is judged a slice at a time, each this long.
const ZERO_ANCHOR_SLICE_SECS: f64 = 0.1;

/// Two consecutive slices further apart than this are not a platter
/// resting at the detent, and the capture starts over from the later
/// one. Measured on the SL 3 (2026-11-22): a resting platter moves
/// 0.03 % between slices, 0.12 % at worst with its wobble; the input
/// stream's start-up fault (phase steps at every device buffer for
/// half a second, a second after the stream opens) moves the reading
/// 0.5–0.8 %. Averaged in, that fault set one deck's zero 0.085 % off
/// for a whole session.
const ZERO_ANCHOR_STEADY: f64 = 0.002;

/// How long the zero capture may keep starting over before it is
/// dropped. No anchor shows the platter's true speed, which is the
/// honest reading for a deck that never rested.
const ZERO_ANCHOR_GIVE_UP_SECS: f64 = 15.0;

/// Seconds of steady carrier the vinyl detection averages before it
/// names the record. The candidates sit 8 % apart or more, so a second
/// is plenty for the frequency; it is also long enough for a position
/// code to lock many times over (tens of milliseconds each).
const VINYL_PROBE_SECS: f64 = 1.0;

/// Two consecutive slices (relative) further apart than this are a
/// platter still coming up to speed, and the probe starts over.
/// Looser than [`ZERO_ANCHOR_STEADY`]: this only has to tell records
/// 8 % apart, not measure a detent.
const VINYL_PROBE_STEADY: f64 = 0.01;

/// The carrier a chunk must sit on to count toward the probe, in Hz:
/// below Serato at 33⅓ with the fader at −10 % to above Traktor MK2 at
/// 45 with it at +10 %. Backward or barely turning counts for nothing.
const VINYL_PROBE_HZ: std::ops::RangeInclusive<f64> = 850.0..=3_800.0;

/// A carrier whose level varies less than this (standard deviation over
/// mean, chunk to chunk, through the probe's steady second) and that
/// carries no position code is synthesised: MWM Phase. Measured on the
/// rig (2026-11-24, `tests/phase_drift.rs`): Phase 0.013–0.032 %, Serato
/// and Traktor vinyl 7–10 % (their code is in the level). Real Traktor
/// MK2 vinyl, with no code in its level, still carries surface noise and
/// a cartridge's wobble.
const SYNTHETIC_MAX_SPREAD: f64 = 0.003;

/// How fast MWM Phase's Serato mode, its factory setting, sends its 1 kHz:
/// it read the record under the remote 0.564 % fast against the record's
/// own code (fitted 0.563–0.565 %, one receiver on firmware 9,
/// 2026-11-24, `tests/phase_drift.rs`). Taken out wherever calibration
/// names Phase on a Serato carrier. Serato mode is the one Dub asks for:
/// with this taken out, its count came back within 3 ms of the record
/// after four minutes of juggling, where Traktor mode's, which reads true,
/// gained 80 ms over two (2026-11-25).
pub(crate) const PHASE_SERATO_MODE_FAST: f64 = 1.005_64;

/// Default RMS amplitude floor below which the input is treated as
/// "carrier dead" regardless of confidence.
///
/// CV02 carriers through an SL3 typically sit at RMS 0.1–0.5; a
/// lifted needle picks up handling/rumble at < 0.005 RMS. 0.01 is
/// well below any usable carrier and well above the noise floor.
/// The decoder's own comment ([`dub_timecode::DecodeOutput::amplitude`])
/// flags 0.01 as the empirical lift threshold.
pub const DEFAULT_AMPLITUDE_THRESHOLD: f32 = 0.01;

/// What one block of passthrough carried, post-gain, for the input meter:
/// the absolute peak, the sum of per-frame mean squares, and how many
/// frames there were (fewer than the block when the input underran).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct PassthroughLevel {
    /// The block's absolute peak across both channels.
    pub peak: f32,
    /// Σ over frames of the per-frame mean square.
    pub sum_sq: f32,
    /// Frames actually carried; less than the block on an underrun.
    pub frames: usize,
    /// The same peak and square sum per channel, left then right — what a
    /// THRU deck's two meters read, so a dead side shows as a dead side.
    pub channel_peak: [f32; 2],
    /// Σ over frames of each channel's square, left then right.
    pub channel_sum_sq: [f32; 2],
}

impl PassthroughLevel {
    /// One channel's level as a level of its own, for its meter.
    #[must_use]
    pub fn channel(&self, ch: usize) -> Self {
        let ch = ch.min(1);
        Self {
            peak: self.channel_peak[ch],
            sum_sq: self.channel_sum_sq[ch],
            frames: self.frames,
            channel_peak: [self.channel_peak[ch]; 2],
            channel_sum_sq: [self.channel_sum_sq[ch]; 2],
        }
    }
}

/// Off-RT configuration for [`TimecodeInput`]. All fields are validated
/// at attach time, so the audio thread sees only checked values.
#[derive(Debug, Clone, Copy)]
pub struct TimecodeInputConfig {
    /// Timecode format on the input vinyl — or, with `detect_vinyl`, the
    /// one read until calibration names the record.
    pub format: Format,

    /// Name the control record and its speed during calibration instead
    /// of trusting `format` at 33⅓ (PRD §5.4). Builds a decoder for every
    /// format at attach, LUTs included, so the audio thread only ever
    /// swaps them. The app sets it; tools that take `--format` don't.
    pub detect_vinyl: bool,

    /// Follow a synthesised carrier — MWM Phase, named at calibration by
    /// its flat level ([`SYNTHETIC_MAX_SPREAD`]) — by counting its cycles
    /// (`Decoder::set_counting`) instead of adding up its speed. Phase's
    /// tone carries no position code; its phase is the remote's own count.
    /// Preferences ▸ Beta ▸ MWM Phase; changeable live with
    /// [`TimecodeInput::set_count_synthetic`].
    pub count_synthetic: bool,

    /// Sample rate of the input audio stream (Hz). Must match the
    /// engine's render sample rate to within 0.5 Hz; SR conversion
    /// between input and engine is not in v1 scope.
    pub input_sample_rate: f32,

    /// Maximum number of stereo frames the engine might be asked to
    /// render in a single `render()` call. Sizes the per-decoder scratch
    /// buffer; one allocation, never resized at runtime. CoreAudio
    /// typically delivers 256–1024 frame blocks; pick a comfortable
    /// upper bound (4096 is the v1 default everywhere we've measured).
    pub max_block_frames: usize,

    /// Upper hysteresis edge: the decoder confidence the audio thread
    /// requires to (re-)engage the deck after a dropout / lift /
    /// startup. Default [`DEFAULT_CONFIDENCE_THRESHOLD`].
    pub confidence_threshold: f32,

    /// Lower hysteresis edge: while engaged, confidence must stay at
    /// or above this value or the deck enters a "sticky countdown"
    /// before disengaging. Single-block dust ticks below this don't
    /// disengage; sustained drops do (see
    /// `sticky_blocks_to_disengage`). Must be ≤ `confidence_threshold`.
    /// Default [`DEFAULT_DISENGAGE_THRESHOLD`].
    pub disengage_threshold: f32,

    /// Number of consecutive blocks with confidence below
    /// `disengage_threshold` required to actually disengage (mute the
    /// deck via the 2 ms declick fade). Default
    /// [`DEFAULT_STICKY_BLOCKS_TO_DISENGAGE`]. `0` means "disengage on
    /// the first below-threshold block" (no stickiness).
    pub sticky_blocks_to_disengage: u32,

    /// RMS amplitude floor below which the carrier is considered
    /// dead regardless of decoder confidence. See
    /// [`DEFAULT_AMPLITUDE_THRESHOLD`] for the rationale and default.
    /// Set to 0.0 to disable the amplitude gate (confidence-only
    /// policy, equivalent to the M5.3 first-cut behavior — useful
    /// only for diagnostics).
    pub amplitude_threshold: f32,

    /// Traktor-style session-start calibration hold (PRD §5.4): when
    /// `true`, a Timecode deck does not auto-start playback until this
    /// needle's measurements are complete (whitening calibration
    /// installed + the display wobble fit settled — ~5 s of the record
    /// spinning, once per attach). The DJ sets up minutes before the
    /// first tune, so the hold costs nothing; playing during the
    /// measurement window would run at uncorrected pitch. The deck's
    /// Play button (Panic Play) remains the instant escape hatch.
    /// Tests that synthesize short carriers disable this.
    pub hold_until_calibrated: bool,
}

impl Default for TimecodeInputConfig {
    fn default() -> Self {
        Self {
            format: Format::SeratoCv02,
            detect_vinyl: false,
            count_synthetic: false,
            input_sample_rate: 48_000.0,
            max_block_frames: 4096,
            confidence_threshold: DEFAULT_CONFIDENCE_THRESHOLD,
            disengage_threshold: DEFAULT_DISENGAGE_THRESHOLD,
            sticky_blocks_to_disengage: DEFAULT_STICKY_BLOCKS_TO_DISENGAGE,
            amplitude_threshold: DEFAULT_AMPLITUDE_THRESHOLD,
            hold_until_calibrated: true,
        }
    }
}

/// Errors from [`crate::Engine::attach_timecode_input`].
#[allow(missing_docs)]
#[derive(Debug, thiserror::Error)]
pub enum AttachError {
    /// Deck index is out of range.
    #[error("deck index {idx} out of range (have {count})")]
    InvalidDeck { idx: usize, count: usize },

    /// A timecode input is already attached to the deck. Call
    /// `detach_timecode_input` first if you really mean to swap it.
    #[error("deck {idx} already has a timecode input attached")]
    AlreadyAttached { idx: usize },

    /// The configured input sample rate doesn't match the engine. v1
    /// rejects this rather than silently SRC-ing.
    #[error(
        "timecode input SR {input_sr} Hz != engine SR {engine_sr} Hz \
         (sample-rate conversion is not in v1 scope)"
    )]
    SampleRateMismatch { input_sr: f32, engine_sr: f32 },

    /// `max_block_frames` was zero. Indicates a programming error.
    #[error("max_block_frames must be > 0")]
    BadBlockSize,

    /// `disengage_threshold` was greater than `confidence_threshold`.
    /// That inverts the hysteresis (we'd disengage *before* engaging),
    /// always indicating a config bug.
    #[error("disengage_threshold ({disengage}) must be ≤ confidence_threshold ({engage})")]
    InvalidHysteresis { engage: f32, disengage: f32 },

    /// `amplitude_threshold` was negative or non-finite. 0 is allowed
    /// (it disables the gate); any other invalid value is a bug.
    #[error("amplitude_threshold ({value}) must be ≥ 0 and finite")]
    InvalidAmplitudeThreshold { value: f32 },

    /// SPSC command channel between [`crate::EngineHandle`] and the
    /// audio thread is full (M5.4.5: only emitted by the handle's
    /// command-channel attach path; never by the synchronous
    /// `Engine::attach_timecode_input`). Recoverable — retry on the
    /// next render block.
    #[error("audio engine command channel is full")]
    ChannelFull,
}

/// Lift / engage policy state machine, decoupled from the
/// ringbuf and decoder. Owns all state needed to decide, for any
/// given [`DecodeOutput`], whether the deck should be driven
/// (and at what rate). Pure data with one method ([`Self::step`]);
/// allocation-free; the only non-`Copy` field is the `f64` rate,
/// so the whole struct is `Copy` and there are no heap
/// allocations at all.
///
/// This is the shared truth between three callers:
///
/// 1. [`TimecodeInput`] — the audio-thread wrapper that calls
///    `step` once per render block from inside `Engine::render`.
/// 2. `dub scope` (M5.4.1) — the standalone TUI inspector. Owns
///    its own [`LiftPolicy`] + [`Decoder`] + input buffer so it
///    can run without an engine attached.
/// 3. `dub calibrate` (M5.4.2) — replays recorded carrier samples
///    through a `LiftPolicy` to evaluate candidate thresholds
///    against historical data.
///
/// All three see *exactly the same* lift behavior because they
/// share this code path. If the policy changes, every diagnostic
/// tool follows.
#[derive(Debug, Clone, Copy)]
pub struct LiftPolicy {
    /// Upper hysteresis edge — see [`TimecodeInputConfig::confidence_threshold`].
    engage_threshold: f32,

    /// Lower hysteresis edge — see
    /// [`TimecodeInputConfig::disengage_threshold`].
    disengage_threshold: f32,

    /// Sticky-disengage window — see
    /// [`TimecodeInputConfig::sticky_blocks_to_disengage`].
    sticky_blocks_to_disengage: u32,

    /// RMS floor — see [`TimecodeInputConfig::amplitude_threshold`].
    amplitude_threshold: f32,

    /// State-machine flag: are we currently driving the deck from
    /// timecode? `false` while waiting for the carrier to climb above
    /// `engage_threshold`, `true` once it has (until sticky disengage
    /// fires).
    engaged: bool,

    /// Consecutive blocks with confidence below `disengage_threshold`.
    /// Counts up while engaged; resets when confidence climbs back into
    /// the active band. When this reaches `sticky_blocks_to_disengage`
    /// we disengage.
    consecutive_below: u32,

    /// Last rate the decoder reported with sufficient confidence. Used
    /// to keep the deck moving at the previous rate when a block drops
    /// below threshold (single-block dropouts shouldn't freeze a
    /// scratch).
    last_locked_rate: f64,

    /// Absolute groove position (input frames at unity) of the previous
    /// fully-locked block, when the LFSR tracker was locked on it.
    /// `Some` only while consecutive engaged blocks carry a confident
    /// absolute fix — the *delta* between two such fixes is the exact,
    /// drift-free playhead advance (M6). Reset to `None` on every other
    /// branch so a lift/dropout/lukewarm gap forces a re-anchor: the
    /// first absolute fix after a gap establishes a new reference and
    /// never jumps the deck (relative-only behavior, PRD §5.1).
    prev_abs_position: Option<f64>,

    /// Groove travelled, signed, by the confident chunks since the deck
    /// was last without one — see [`ENGAGE_TRAVEL_SECS`].
    engage_travel_secs: f64,
    /// As much of that as was travelled before the render quantum now
    /// being decoded — see [`Self::begin_quantum`].
    engage_travel_before_secs: f64,
    /// Groove the deck owes for a start made this quantum: what the
    /// carrier travelled in earlier quanta while it was being believed.
    engage_credit_secs: f64,
}

/// Minimum [`DecodeOutput::abs_confidence`] for an absolute fix to
/// participate in delta-advance. Below this the block degrades to the
/// plain relative `Locked` path.
const ABS_CONFIDENCE_THRESHOLD: f32 = 0.8;

/// Belt-and-braces bound on a single block's absolute advance, in
/// input frames. The decoder re-anchors (never jumps) after any gap,
/// so a delta this large can only be a tracker malfunction — a real
/// block at 48 kHz is ≤ ~16k frames even at extreme scratch speeds.
/// Exceeding it re-anchors instead of slewing the playhead.
const MAX_ABS_BLOCK_ADVANCE_FRAMES: f64 = 131_072.0;

/// Ring-fill ceiling, in input frames, that [`TimecodeInput::drive`]
/// resyncs down to after a render-thread stall.
///
/// Same failure as the Thru path (see `thru::THRU_RESYNC_TARGET_BLOCKS`,
/// observed 2026-12-04): when the render thread is starved the input
/// IOProc keeps filling the ring. The decoder pops a scratch-worth per
/// block and does self-correct its *position* (it re-anchors on the
/// absolute code), but only by chewing through the stale backlog over
/// several blocks — a fast-forward smear and a click. Skipping the
/// oldest excess in one step lets the decoder re-anchor directly to the
/// record's true current position instead.
///
/// The fill is paced by the device clock, not the record speed, so it
/// sits around one output block in normal play and scratching alike;
/// 2048 frames (~43 ms at 48 kHz) is only reached after a genuine stall,
/// so the skip never fires during ordinary use. A skip past this ceiling
/// re-anchors through the existing needle-skip path, which the heal and
/// sticker monitor already handle.
const TC_RESYNC_CEILING_FRAMES: usize = 2048;

impl LiftPolicy {
    /// Build a policy from the same threshold fields as a
    /// [`TimecodeInputConfig`]. Starts disengaged with
    /// `last_locked_rate = 0`. Allocation-free.
    #[must_use]
    pub fn new(config: &TimecodeInputConfig) -> Self {
        Self {
            engage_threshold: config.confidence_threshold,
            disengage_threshold: config.disengage_threshold,
            sticky_blocks_to_disengage: config.sticky_blocks_to_disengage,
            amplitude_threshold: config.amplitude_threshold,
            engaged: false,
            consecutive_below: 0,
            last_locked_rate: 0.0,
            prev_abs_position: None,
            engage_travel_secs: 0.0,
            engage_travel_before_secs: 0.0,
            engage_credit_secs: 0.0,
        }
    }

    /// A render quantum's chunks are about to be stepped. The deck plays
    /// a quantum at one rate, so a start made part-way through one has
    /// that quantum's travel played for it; travel from before it has to
    /// be handed over — [`Self::take_engage_credit`].
    pub fn begin_quantum(&mut self) {
        self.engage_travel_before_secs = self.engage_travel_secs;
        self.engage_credit_secs = 0.0;
    }

    /// Groove (seconds at unity, signed) the deck should make up for a
    /// start made in this quantum; zero otherwise, and once taken.
    pub fn take_engage_credit(&mut self) -> f64 {
        std::mem::take(&mut self.engage_credit_secs)
    }

    /// Whether the policy is currently driving the deck (i.e. the
    /// last call to [`Self::step`] returned [`LiftIntent::Locked`]
    /// from the engaged branch). Diagnostic UIs read this to color
    /// the engaged/disengaged indicator.
    #[must_use]
    pub fn is_engaged(&self) -> bool {
        self.engaged
    }

    /// Number of consecutive blocks the policy has spent below the
    /// disengage threshold while engaged. Reaches
    /// `sticky_blocks_to_disengage` exactly when the policy
    /// disengages. Diagnostic UIs render this as a count-down bar
    /// during lift.
    #[must_use]
    pub fn consecutive_below(&self) -> u32 {
        self.consecutive_below
    }

    /// Last rate the policy locked to. Held during dropouts so the
    /// deck (or the diagnostic) doesn't snap to zero on a single
    /// dust tick.
    #[must_use]
    pub fn last_locked_rate(&self) -> f64 {
        self.last_locked_rate
    }

    /// Force the policy into its disengaged state without altering
    /// `last_locked_rate`. Used by M10.6b Panic Play (PRD §6.1.2):
    /// when the engine engages panic mode mid-track, it forces the
    /// policy to disengage so the *next* `LiftIntent::Locked` is by
    /// definition a fresh re-engagement (carrier-alive + confidence
    /// above the engage threshold). Without this hook, a panic
    /// engaged while the policy still considered itself locked would
    /// auto-cancel on the very next block — the PRD requires the
    /// held playhead position to be the new zero reference for
    /// LFSR motion, so the policy must be reset to "looking for a
    /// fresh lock" state before that re-lock is interpreted.
    ///
    /// Allocation-free, pure field assignment. Safe to call from
    /// the audio thread.
    pub fn force_disengaged(&mut self) {
        self.engaged = false;
        self.consecutive_below = 0;
        self.prev_abs_position = None;
    }

    /// Advance the state machine by one decoder block, assuming the
    /// legacy 64-frame @ 48 kHz cadence for the hold-decay clock.
    /// Diagnostic tools and most tests use this; the engine's audio
    /// thread calls [`Self::step_for`] with the block's real duration.
    pub fn step(&mut self, out: DecodeOutput) -> LiftIntent {
        self.step_for(out, 64.0 / 48_000.0)
    }

    /// Advance the state machine by one decoder block of `dt_secs`.
    ///
    /// **Amplitude gate.** If `out.amplitude < amplitude_threshold`
    /// the carrier is considered dead — *whatever* the confidence
    /// reads — and the block is treated as "below floor" (counts
    /// toward the sticky disengage window; cannot re-engage). This
    /// closes the lift hole where the cartridge picks up
    /// handling/rumble noise that the decoder finds *some* coherent
    /// rotation in (moderate confidence) but the RMS is near-zero.
    /// Ignoring amplitude here is what made M5.3's second iteration
    /// leak track-audio bursts during stylus lift on the SL3.
    ///
    /// **Confidence bands** (only checked when the carrier is alive):
    ///
    /// - `conf ≥ engage_threshold` → "fully locked" — track current
    ///   block's rate.
    /// - `disengage_threshold ≤ conf < engage_threshold` → "lukewarm"
    ///   while engaged — emit a confidence-weighted blend of the
    ///   measured rate and a **decaying** hold, stay engaged. The old
    ///   behavior (replay the last locked rate flat, forever) was the
    ///   #1 cause of forward sticker drift: at every scratch
    ///   turnaround the stale **positive push rate** kept driving the
    ///   deck forward while the record was already reversing — with
    ///   no mirror event in the other direction (measured offline:
    ///   ~+20 ms of forward drift per scratch cycle from this alone;
    ///   `tests/scratch_drift.rs`). Trusting the measured rate in
    ///   proportion to confidence, and decaying the held part like a
    ///   physically decelerating platter ([`HOLD_DECAY_TAU_SECS`]),
    ///   removes the bias while still riding out noisy blocks.
    /// - `conf < disengage_threshold` → if engaged, increment the
    ///   countdown; disengage when it hits
    ///   `sticky_blocks_to_disengage`. The first below-floor block
    ///   holds the rate untouched (single-block dust ticks ride
    ///   through perfectly); from the second on, the hold decays —
    ///   a turnaround's collapsing carrier must not keep pushing the
    ///   deck at the stale rate.
    pub fn step_for(&mut self, out: DecodeOutput, dt_secs: f64) -> LiftIntent {
        let carrier_alive = out.amplitude >= self.amplitude_threshold;

        if self.engaged {
            if carrier_alive && out.confidence >= self.engage_threshold {
                self.consecutive_below = 0;
                self.last_locked_rate = out.rate;
                self.locked_with_absolute(out)
            } else if carrier_alive && out.confidence >= self.disengage_threshold {
                // Lukewarm — blend toward the measured rate by
                // confidence; decay the held remainder. The blend is
                // stored back so the next hold continues from the
                // evolved estimate, not the ancient locked value.
                self.consecutive_below = 0;
                self.prev_abs_position = None;
                let span = f64::from(self.engage_threshold - self.disengage_threshold).max(1e-6);
                let w =
                    (f64::from(out.confidence - self.disengage_threshold) / span).clamp(0.0, 1.0);
                let held = self.last_locked_rate * (-dt_secs / HOLD_DECAY_TAU_SECS).exp();
                let rate = w * out.rate + (1.0 - w) * held;
                self.last_locked_rate = rate;
                LiftIntent::Locked { rate }
            } else {
                // Below floor: either confidence collapsed
                // (carrier-alive but coherence gone — e.g. dust tick
                // mid-scratch), or amplitude collapsed (carrier dead
                // — e.g. stylus lift or a turnaround's zero-velocity
                // moment). Count toward the sticky disengage window;
                // decay the hold from the second consecutive block.
                self.prev_abs_position = None;
                self.consecutive_below = self.consecutive_below.saturating_add(1);
                if self.consecutive_below >= 2 {
                    self.last_locked_rate *= (-dt_secs / HOLD_DECAY_TAU_SECS).exp();
                }
                if self.consecutive_below >= self.sticky_blocks_to_disengage {
                    self.engaged = false;
                    LiftIntent::DropoutHoldRate {
                        rate: self.last_locked_rate,
                    }
                } else {
                    LiftIntent::Locked {
                        rate: self.last_locked_rate,
                    }
                }
            }
        } else if carrier_alive && out.confidence >= self.engage_threshold {
            // A carrier is one once it has turned: confident chunks
            // running one way until they add up to a cycle. At playing
            // speed that is this chunk; a stopped record's rumble, read
            // as a carrier at a twentieth of the speed one chunk at a
            // time and either way, never gets there.
            let step = out.rate * dt_secs;
            if step * self.engage_travel_secs < 0.0 {
                self.engage_travel_secs = 0.0;
                self.engage_travel_before_secs = 0.0;
            }
            self.engage_travel_secs += step;
            if self.engage_travel_secs.abs() < ENGAGE_TRAVEL_SECS {
                self.prev_abs_position = None;
                return LiftIntent::DropoutHoldRate {
                    rate: self.last_locked_rate,
                };
            }
            // What the carrier travelled while it was being believed is
            // the record's motion all the same. This quantum's share
            // plays with the quantum; the share from the quanta before
            // is owed.
            self.engage_credit_secs = self.engage_travel_before_secs;
            self.engage_travel_secs = 0.0;
            self.engage_travel_before_secs = 0.0;
            self.engaged = true;
            self.consecutive_below = 0;
            self.last_locked_rate = out.rate;
            self.locked_with_absolute(out)
        } else {
            // Disengaged and not confident *and* alive enough to
            // re-engage. Amplitude check matters here too: a quiet
            // burst of structured noise must not re-engage.
            self.engage_travel_secs = 0.0;
            self.engage_travel_before_secs = 0.0;
            self.prev_abs_position = None;
            LiftIntent::DropoutHoldRate {
                rate: self.last_locked_rate,
            }
        }
    }

    /// Fully-locked block: upgrade to [`LiftIntent::LockedAbsolute`]
    /// when this block *and* the previous one both carried a confident
    /// absolute LFSR fix — the delta between the two fixes is the
    /// exact playhead advance, immune to carrier-phase rate bias (M6).
    ///
    /// Anything that breaks the consecutive-fix chain (first lock,
    /// re-lock after a lift, tracker unlocked, low `abs_confidence`,
    /// or an implausibly large delta) anchors the reference and emits
    /// the plain relative `Locked` — the deck keeps integrating its
    /// rate and never jumps to the groove position (PRD §5.1:
    /// relative-only, no needle-drop).
    fn locked_with_absolute(&mut self, out: DecodeOutput) -> LiftIntent {
        let abs = (out.abs_confidence >= ABS_CONFIDENCE_THRESHOLD)
            .then_some(out.abs_position_frames)
            .flatten();
        match (self.prev_abs_position, abs) {
            (Some(prev), Some(p)) => {
                self.prev_abs_position = Some(p);
                let advance_frames = p - prev;
                if advance_frames.abs() > MAX_ABS_BLOCK_ADVANCE_FRAMES {
                    // Tracker glitch — re-anchor, never slew the deck
                    // across a huge jump.
                    LiftIntent::Locked { rate: out.rate }
                } else {
                    LiftIntent::LockedAbsolute {
                        rate: out.rate,
                        advance_frames,
                    }
                }
            }
            (None, Some(p)) => {
                // First confident fix after a gap: anchor only. The
                // *next* block can emit a delta.
                self.prev_abs_position = Some(p);
                LiftIntent::Locked { rate: out.rate }
            }
            (_, None) => {
                self.prev_abs_position = None;
                LiftIntent::Locked { rate: out.rate }
            }
        }
    }
}

/// One deck's-worth of timecode input. Owned by the engine after
/// [`crate::Engine::attach_timecode_input`] succeeds.
pub struct TimecodeInput {
    /// Single-producer/single-consumer ring; producer is the CoreAudio
    /// input IOProc inside `dub-audio`'s `AudioInput`.
    rx: HeapCons<f32>,

    /// Per-deck phase tracker. Holds prev-sample state across blocks.
    decoder: Decoder,

    /// Decoders for the other records the deck may meet, parked until
    /// calibration names one. Empty unless the attach asked for
    /// detection. Built off-RT; the audio thread only swaps them with
    /// `decoder`, never builds or frees one. Detection runs exactly when
    /// there are spares.
    spares: Vec<Decoder>,
    /// Vinyl detection in flight — armed by [`Self::begin_calibration`]
    /// when detecting; the whitening capture waits until it names the
    /// record.
    probe: Option<VinylProbe>,
    /// The record and speed being read: the attach's format at 33⅓
    /// until detection names one.
    vinyl: Detection,
    /// `None` until `vinyl` is named (by detection, or by the attach when
    /// not detecting); then what was found with it.
    named: Option<Named>,
    /// Count a synthesised carrier's cycles when one is named — see
    /// [`TimecodeInputConfig::count_synthetic`].
    count_synthetic: bool,
    /// Bumps each time detection names a different record or speed, so
    /// the engine relearns what depends on it (the wobble fit, the
    /// sticker monitor's turn).
    vinyl_seq: u32,

    /// Pre-allocated workspace for one block of input samples. Sized
    /// `max_block_frames * 2` (interleaved stereo) at attach time.
    scratch: Vec<f32>,

    /// Number of interleaved samples actually popped into `scratch` by
    /// the most recent [`Self::drive`] call (always even — whole stereo
    /// frames). Read by [`Self::render_passthrough_mono_into`] so Thru mode
    /// can pass the live record straight to the output using the *same*
    /// samples the decoder just consumed — one input consumer, no second
    /// ring. Reset to `0` on a block with no new input so a stale block
    /// is never re-emitted (which would buzz).
    last_popped: usize,

    /// Latest decoded block result. Cached so the engine can surface
    /// `(rate, position, confidence)` to the UI without reaching into
    /// the decoder.
    last_output: Option<DecodeOutput>,

    /// Lift / engage state machine. Owns the rate hold + sticky
    /// countdown + amplitude-gated hysteresis. See [`LiftPolicy`]
    /// for the algorithm.
    policy: LiftPolicy,

    /// In-progress channel-whitening calibration (running covariance of
    /// the raw input). `None` when not calibrating. Accumulated on the
    /// audio thread; installs on the decoder when the window completes.
    cal: Option<CalCapture>,

    /// Whether a whitening calibration has been installed since attach.
    calibrated: bool,

    /// The most recently installed whitening matrix (identity until the
    /// first calibration completes) and a counter that bumps each time a
    /// new calibration installs. Diagnostic-only: published to the deck
    /// shared state so the signal-quality log can show what the
    /// calibration actually computed (catching a degenerate / identity
    /// result that would leave the cartridge ellipse uncorrected).
    installed_whitening: [[f64; 2]; 2],
    calibration_seq: u32,
    /// See [`Self::weak_channel`].
    weak_channel: u8,

    /// Outlier-rejecting + adaptive smoother for the decoded rate. Sits
    /// on the rate the moment it leaves the decoder, so both the audible
    /// playback rate (via the lift policy) and the pitch readout are
    /// de-spiked. See [`RateSmoother`].
    rate_smoother: RateSmoother,

    /// Per-deck detent (zero) anchor (see [`crate::anchor`]): pins the
    /// fader's 0 detent to exactly unity, the way the DJ's positional
    /// mental model expects. Session-scoped — reset by
    /// [`Self::begin_calibration`], dies with the attach (DJs travel;
    /// every venue's decks are relearned fresh).
    anchors: AnchorMap,
    /// In-flight zero-anchor capture over confident chunks. Armed
    /// when the whitening calibration installs; `None` otherwise.
    zero_anchor_cap: Option<ZeroCapture>,
    /// Confidence / amplitude floors for anchor learning, copied from
    /// the attach config (a chunk participates only when it would
    /// also count as a clean lock).
    anchor_conf_floor: f32,
    anchor_amp_floor: f32,
    /// The most recent chunk's displayed rate. **Identical to the
    /// audible [`DecodeOutput::rate`]** (the zero-anchor-only scale):
    /// the pitch/BPM readout shows exactly the rate that plays, so two
    /// decks matched to the same shown BPM run at the same speed (xwax
    /// `pl->pitch` / Mixxx `m_pRateRatio` parity). The ±8 stop anchors
    /// are deliberately **not** folded in here — pinning the display to
    /// canonical ±8 while playback stayed on the true scale made the
    /// matched number diverge from the groove (the beatmatch bug).
    last_display_rate: f64,

    /// Traktor-style session-start gate — see
    /// [`TimecodeInputConfig::hold_until_calibrated`].
    hold_until_calibrated: bool,

    /// Input sample rate (Hz), cached from the attach config so
    /// `drive` can convert popped frames into the real block duration
    /// for the policy's hold-decay clock.
    input_sample_rate: f32,

    /// THRU's analysis taps — see [`Self::with_live_taps`]. Fed by
    /// [`Self::push_live_taps`] only while the deck plays a record.
    live_taps: Option<LiveTaps>,
}

/// The mono feeds a THRU deck's tempo tracker and live waveform read,
/// with the scratch the audio thread downmixes into. Built off-RT and
/// kept for the input's whole life, so nothing here is ever freed on
/// the audio thread.
struct LiveTaps {
    bpm: HeapProd<f32>,
    peaks: HeapProd<f32>,
    mono: Vec<f32>,
}

/// An in-flight zero-anchor capture: `Σ rate·dt` and seconds of the
/// steady run so far, the slice being filled, the slice before it, and
/// the time since it was armed. `Copy`, RT-safe to accumulate.
#[derive(Debug, Clone, Copy, Default)]
struct ZeroCapture {
    sum: f64,
    secs: f64,
    slice_sum: f64,
    slice_secs: f64,
    last_slice: Option<f64>,
    elapsed: f64,
}

/// What calibration found wrong with a deck's cables, and put right.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum WiringReport {
    /// Nothing (or no record named yet).
    #[default]
    Fine = 0,
    /// Left and right are swapped.
    SidesSwapped = 1,
    /// One side's two wires are the wrong way round.
    OneSideReversed = 2,
    /// One of the two: the record has no code to tell them apart by.
    Either = 3,
}

/// What calibration found with the record it named.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Named {
    /// A position code locked while it was named. Without one (Traktor
    /// MK2, Phase, a worn record) the deck follows speed — or, for Phase
    /// with counting on, its count — and no code pulls the sticker back.
    position_code: bool,
    /// The carrier is synthesised (MWM Phase): flat to within
    /// [`SYNTHETIC_MAX_SPREAD`], no code.
    synthetic: bool,
}

/// An in-flight vinyl detection: the steady run's `Σ carrier·dt` and
/// seconds, how long each position code was locked through it, and the
/// slice being filled. `Copy`, RT-safe to accumulate.
#[derive(Debug, Clone, Copy, Default)]
struct VinylProbe {
    sum: f64,
    secs: f64,
    serato_secs: f64,
    traktor_secs: f64,
    /// `Σ level`, `Σ level²` and the chunk count of the run, for how flat
    /// the carrier's level is ([`SYNTHETIC_MAX_SPREAD`]).
    level_sum: f64,
    level_sq: f64,
    levels: f64,
    slice_sum: f64,
    slice_secs: f64,
    slice_serato: f64,
    slice_traktor: f64,
    slice_level_sum: f64,
    slice_level_sq: f64,
    slice_levels: f64,
    last_slice: Option<f64>,
}

impl VinylProbe {
    /// Standard deviation over mean of the run's chunk levels.
    fn level_spread(&self) -> f64 {
        if self.levels < 2.0 || self.level_sum <= 0.0 {
            return f64::INFINITY;
        }
        let mean = self.level_sum / self.levels;
        (self.level_sq / self.levels - mean * mean).max(0.0).sqrt() / mean
    }
}

/// Running covariance of the raw `(ch1, ch0)` input during a
/// calibration capture. All-arithmetic, `Copy`, RT-safe to accumulate.
#[derive(Debug, Clone, Copy)]
struct CalCapture {
    saa: f64,
    sbb: f64,
    sab: f64,
    /// Channel means (`Σre`, `Σim`) for DC removal — see
    /// [`dub_timecode::whitening_from_covariance`].
    sre: f64,
    sim: f64,
    frames: usize,
    target: usize,
    /// All input frames since the capture began, clean or not — the
    /// clock [`CAL_TIMEOUT_SECS`] runs on.
    elapsed: usize,
}

impl CalCapture {
    /// The quieter channel, when the pair's levels differ by more than
    /// [`CAL_MAX_IMBALANCE`]: 1 the first (`im`, ch0), 2 the second
    /// (`re`, ch1). `None` for a usable pair.
    fn weak_channel(&self) -> Option<u8> {
        #[allow(clippy::cast_precision_loss)]
        let n = self.frames.max(1) as f64;
        let var_re = (self.saa / n - (self.sre / n).powi(2)).max(0.0);
        let var_im = (self.sbb / n - (self.sim / n).powi(2)).max(0.0);
        let (lo, hi) = (var_re.min(var_im), var_re.max(var_im));
        if hi <= 0.0 || lo * CAL_MAX_IMBALANCE * CAL_MAX_IMBALANCE >= hi {
            return None;
        }
        Some(if var_re < var_im { 2 } else { 1 })
    }
}

impl TimecodeInput {
    /// Off-RT constructor. Allocates the scratch buffer and the decoder
    /// state; both pre-sized so the audio-thread side touches no heap.
    #[must_use]
    pub fn new(rx: HeapCons<f32>, config: TimecodeInputConfig) -> Self {
        let scratch = vec![0.0_f32; config.max_block_frames.saturating_mul(2).max(2)];
        // `with_absolute` builds the LFSR position LUT here, off-RT, at
        // attach time; formats without a known bitstream (Traktor MK2)
        // silently stay relative-only. The audio thread sees only the
        // pre-built table (M6).
        let decoder = Decoder::with_absolute(config.format, config.input_sample_rate);
        let spares = if config.detect_vinyl {
            [Format::SeratoCv02, Format::TraktorMk1, Format::TraktorMk2]
                .into_iter()
                .filter(|&f| f != config.format)
                .map(|f| Decoder::with_absolute(f, config.input_sample_rate))
                .collect()
        } else {
            Vec::new()
        };
        Self {
            rx,
            decoder,
            spares,
            probe: None,
            vinyl: Detection {
                format: config.format,
                speed: PlatterSpeed::Rpm33,
            },
            named: (!config.detect_vinyl).then_some(Named {
                position_code: false,
                synthetic: false,
            }),
            count_synthetic: config.count_synthetic,
            vinyl_seq: 0,
            scratch,
            last_popped: 0,
            last_output: None,
            policy: LiftPolicy::new(&config),
            cal: None,
            calibrated: false,
            installed_whitening: dub_timecode::IDENTITY_WHITENING,
            calibration_seq: 0,
            weak_channel: 0,
            rate_smoother: RateSmoother::new(),
            anchors: AnchorMap::new(),
            zero_anchor_cap: None,
            anchor_conf_floor: config.confidence_threshold,
            anchor_amp_floor: config.amplitude_threshold,
            last_display_rate: 1.0,
            hold_until_calibrated: config.hold_until_calibrated,
            input_sample_rate: config.input_sample_rate,
            live_taps: None,
        }
    }

    /// Give this input THRU's analysis taps: while the deck is on THRU,
    /// every block of the record is downmixed (pre-gain) into `bpm` for
    /// the tempo tracker and `peaks` for the live waveform. Off-RT —
    /// sizes the downmix scratch for `max_block_frames`.
    #[must_use]
    pub fn with_live_taps(mut self, bpm: HeapProd<f32>, peaks: HeapProd<f32>) -> Self {
        let mono = vec![0.0; self.scratch.len() / 2];
        self.live_taps = Some(LiveTaps { bpm, peaks, mono });
        self
    }

    /// Push this block's input, downmixed to mono, into the THRU taps.
    /// A full ring drops the block — analysis telemetry, never audio.
    /// RT-safe: no allocation, two lock-free pushes.
    pub(crate) fn push_live_taps(&mut self) {
        let Some(taps) = self.live_taps.as_mut() else {
            return;
        };
        let frames = (self.last_popped / 2).min(taps.mono.len());
        for (m, frame) in taps.mono[..frames]
            .iter_mut()
            .zip(self.scratch[..frames * 2].chunks_exact(2))
        {
            *m = 0.5 * (frame[0] + frame[1]);
        }
        let _ = taps.bpm.push_slice(&taps.mono[..frames]);
        let _ = taps.peaks.push_slice(&taps.mono[..frames]);
    }

    /// Whether this input holds deck auto-start until calibration and
    /// settling complete (Traktor-style session-start gate, PRD §5.4).
    #[must_use]
    pub fn hold_until_calibrated(&self) -> bool {
        self.hold_until_calibrated
    }

    /// Begin a channel-whitening calibration: clear any existing
    /// correction (so we measure the raw cartridge ellipse) and capture
    /// `target_frames` of input covariance, after which the whitening
    /// installs automatically. RT-safe — a few field writes.
    pub(crate) fn begin_calibration(&mut self, target_frames: usize) {
        self.decoder.clear_whitening();
        self.cal = Some(CalCapture {
            saa: 0.0,
            sbb: 0.0,
            sab: 0.0,
            sre: 0.0,
            sim: 0.0,
            frames: 0,
            target: target_frames.max(1),
            elapsed: 0,
        });
        self.calibrated = false;
        // A fresh calibration is a fresh session for the zero anchor
        // too: forget it and any in-flight capture so the new
        // measurement is of the raw rate. The zero capture re-arms when
        // the new whitening installs.
        self.anchors.reset();
        self.zero_anchor_cap = None;
        // Name the record first: whitening, the zero anchor and the
        // wobble fit all read a rate that is only right once the decoder
        // knows the record and its speed. The decoder in use keeps
        // driving meanwhile, so recalibrating mid-set never changes what
        // plays unless the record did.
        if !self.spares.is_empty() {
            self.start_probe();
            for spare in &mut self.spares {
                spare.reset();
            }
        }
    }

    /// Drop an in-flight calibration without installing it — the input
    /// stopped being timecode (the deck went to THRU or DUB FX). The deck
    /// stays uncalibrated, so the next timecode it sees starts a fresh
    /// capture. A calibration already installed is kept: the cartridge
    /// has not changed. RT-safe.
    pub(crate) fn cancel_calibration(&mut self) {
        self.cal = None;
        self.stop_probe();
    }

    fn stop_probe(&mut self) {
        self.probe = None;
        self.decoder.watch_code_edge(false);
    }

    /// Read from `rx` instead: the stream before it died with its
    /// interface. See [`crate::Engine::reconnect_timecode_input`]. What
    /// was measured stays, what was being measured starts over, and the
    /// signal's own history goes: the record moved on unheard. Off-RT —
    /// frees the old ring.
    pub(crate) fn reconnect(&mut self, rx: HeapCons<f32>) {
        self.rx = rx;
        self.last_popped = 0;
        self.cancel_calibration();
        self.zero_anchor_cap = None;
        self.decoder.reset();
        self.rate_smoother.reset();
        self.policy.force_disengaged();
    }

    /// Fold one decoded chunk into the vinyl detection. `out` is the
    /// decoder in use's reading of `scratch[start..end]`; the parked
    /// decoders that read a position code decode the same chunk, so a
    /// lock on either code is seen whichever record is being read.
    ///
    /// Counts only a chunk turning near a control record's carrier; a
    /// slice that moved more than [`VINYL_PROBE_STEADY`] from the last
    /// restarts the run. After [`VINYL_PROBE_SECS`] of steady carrier it
    /// names the record ([`dub_timecode::detect`]) — or, if nothing fits,
    /// starts over. A pair wired wrong is put right first
    /// ([`Self::check_wiring`]) and named in the second after. RT-safe:
    /// decoding into parked decoders and scalar arithmetic.
    fn probe_vinyl(&mut self, start: usize, end: usize, out: &DecodeOutput, dt: f64) {
        let (mut serato, mut traktor) = match self.decoder.format() {
            Format::SeratoCv02 => (self.decoder.absolute_locked(), false),
            Format::TraktorMk1 => (false, self.decoder.absolute_locked()),
            Format::TraktorMk2 => (false, false),
        };
        for spare in &mut self.spares {
            if spare.format().lfsr_taps().is_none() {
                continue;
            }
            spare.process(&self.scratch[start..end]);
            match spare.format() {
                Format::SeratoCv02 => serato |= spare.absolute_locked(),
                Format::TraktorMk1 => traktor |= spare.absolute_locked(),
                Format::TraktorMk2 => {}
            }
        }
        let carrier = out.rate * f64::from(self.decoder.carrier_hz());
        let clean = out.confidence >= CAL_CONFIDENCE_FLOOR
            && out.amplitude >= self.anchor_amp_floor
            && VINYL_PROBE_HZ.contains(&carrier.abs());
        let Some(p) = self.probe.as_mut() else {
            return;
        };
        if !clean {
            return;
        }
        p.slice_sum += carrier * dt;
        p.slice_secs += dt;
        let level = f64::from(out.amplitude);
        p.slice_level_sum += level;
        p.slice_level_sq += level * level;
        p.slice_levels += 1.0;
        if serato {
            p.slice_serato += dt;
        }
        if traktor {
            p.slice_traktor += dt;
        }
        if p.slice_secs < ZERO_ANCHOR_SLICE_SECS {
            return;
        }
        let filled = *p;
        let slice = filled.slice_sum / filled.slice_secs;
        let steady = filled
            .last_slice
            .is_none_or(|last| (slice / last - 1.0).abs() <= VINYL_PROBE_STEADY);
        let run = if steady {
            filled
        } else {
            VinylProbe::default()
        };
        if !steady {
            self.decoder.watch_code_edge(true);
        }
        *p = VinylProbe {
            sum: run.sum + filled.slice_sum,
            secs: run.secs + filled.slice_secs,
            serato_secs: run.serato_secs + filled.slice_serato,
            traktor_secs: run.traktor_secs + filled.slice_traktor,
            level_sum: run.level_sum + filled.slice_level_sum,
            level_sq: run.level_sq + filled.slice_level_sq,
            levels: run.levels + filled.slice_levels,
            last_slice: Some(slice),
            ..VinylProbe::default()
        };
        if p.secs < VINYL_PROBE_SECS {
            return;
        }
        let carrier = p.sum / p.secs;
        let locked = if p.serato_secs >= 0.5 * p.secs {
            Some(Format::SeratoCv02)
        } else if p.traktor_secs >= 0.5 * p.secs {
            Some(Format::TraktorMk1)
        } else {
            None
        };
        let named = Named {
            position_code: locked.is_some(),
            synthetic: locked.is_none() && p.level_spread() < SYNTHETIC_MAX_SPREAD,
        };
        if self.check_wiring(carrier, locked.is_some()) {
            self.start_probe();
            return;
        }
        match dub_timecode::detect(carrier, locked) {
            Some(found) => self.adopt_vinyl(found, named),
            None => self.start_probe(),
        }
    }

    /// Start naming the record from nothing. RT-safe.
    fn start_probe(&mut self) {
        self.probe = Some(VinylProbe::default());
        self.decoder.watch_code_edge(true);
    }

    /// Put the pair right if a second of steady `carrier` says it is wired
    /// wrong, and say whether it was. RT-safe.
    ///
    /// Backward means crossed or half-reversed cables, unless a Traktor
    /// code locked on the way: that happens only on a record really
    /// turning backward. A Serato lock says nothing. Side B's code is side
    /// A's mirrored, so either one through crossed cables locks as the
    /// other turning backward (`dub_timecode` *wiring*), and a motor run in
    /// reverse for the whole of a calibration is much the rarer of the two.
    /// Calibrating again puts that right.
    ///
    /// Forward, only both sides reversed is looked for: the deck plays,
    /// but its code is read half a turn off and gone under the hand. That
    /// is as far from right as the code's place can be; anything nearer is
    /// left alone, so a normal deck is never touched.
    fn check_wiring(&mut self, carrier: f64, locked: bool) -> bool {
        let Some(like) = dub_timecode::detect(carrier.abs(), None).map(|d| d.format) else {
            return false;
        };
        let backward = carrier < 0.0;
        if backward && locked && like != Format::SeratoCv02 {
            return false;
        }
        let quarters = self
            .decoder
            .code_edge()
            .and_then(|edge| edge.quarters_off(like, backward));
        let quarters = match (backward, quarters) {
            (true, q) => q.unwrap_or(0),
            (false, Some(2)) if like != Format::TraktorMk2 => 2,
            (false, _) => return false,
        };
        let wiring = self.decoder.wiring().then(backward, quarters);
        for decoder in std::iter::once(&mut self.decoder).chain(&mut self.spares) {
            decoder.set_wiring(wiring);
            decoder.reset();
        }
        self.rate_smoother.reset();
        // Whatever was named was read off the wrong pair.
        self.named = None;
        true
    }

    /// What is wrong with the deck's cables, once the record is named. The
    /// deck reads them right regardless; a real record on THRU goes
    /// through as it comes.
    #[must_use]
    pub fn wiring(&self) -> WiringReport {
        let Some(named) = self.named else {
            return WiringReport::Fine;
        };
        match self.decoder.wiring().fault() {
            None => WiringReport::Fine,
            // Only the code tells the two apart.
            Some(_) if !named.position_code => WiringReport::Either,
            Some(WiringFault::SidesSwapped) => WiringReport::SidesSwapped,
            Some(WiringFault::OneSideReversed) => WiringReport::OneSideReversed,
        }
    }

    /// Read the deck as `found` from here on: bring that record's decoder
    /// in (parking the one in use), set its speed and start it fresh.
    /// Kept as is when it is already what is being read, so a mid-set
    /// recalibration of the same record changes nothing that plays.
    /// RT-safe: a swap and scalar resets.
    fn adopt_vinyl(&mut self, found: Detection, named: Named) {
        self.stop_probe();
        let unchanged = self.vinyl == found
            && self.decoder.format() == found.format
            && self.named.is_some_and(|n| n.synthetic == named.synthetic);
        self.named = Some(named);
        if unchanged {
            return;
        }
        if self.decoder.format() != found.format {
            if let Some(spare) = self.spares.iter_mut().find(|d| d.format() == found.format) {
                std::mem::swap(&mut self.decoder, spare);
            }
        }
        self.decoder.set_platter_speed(found.speed);
        self.decoder
            .set_carrier_scale(if named.synthetic && found.format == Format::SeratoCv02 {
                PHASE_SERATO_MODE_FAST
            } else {
                1.0
            });
        self.decoder.reset();
        self.decoder.clear_whitening();
        self.rate_smoother.reset();
        self.decoder
            .set_counting(named.synthetic && self.count_synthetic);
        self.vinyl = found;
        self.vinyl_seq = self.vinyl_seq.wrapping_add(1);
    }

    /// Count a synthesised carrier's cycles (Preferences ▸ Beta ▸ MWM
    /// Phase), or stop. Takes effect at once on a deck already reading
    /// Phase; a deck that isn't counts from when it names one. RT-safe.
    pub(crate) fn set_count_synthetic(&mut self, on: bool) {
        self.count_synthetic = on;
        let synthetic = self.named.is_some_and(|n| n.synthetic);
        self.decoder.set_counting(on && synthetic);
    }

    /// Whether calibration named a synthesised carrier (MWM Phase).
    #[must_use]
    pub fn synthetic(&self) -> bool {
        self.named.is_some_and(|n| n.synthetic)
    }

    /// Whether the deck follows the counted carrier rather than its speed.
    #[must_use]
    pub fn counting(&self) -> bool {
        self.decoder.counting()
    }

    /// The record and speed this deck reads, once known: named by
    /// detection, or by the attach when not detecting.
    #[must_use]
    pub fn vinyl(&self) -> Option<Detection> {
        self.named.map(|_| self.vinyl)
    }

    /// Whether a position code locked when the record was named — the
    /// sticker hold works only then (Traktor MK2 and Phase carry none).
    #[must_use]
    pub fn position_code(&self) -> bool {
        self.named.is_some_and(|n| n.position_code)
    }

    /// Bumps each time detection names a different record or speed.
    #[must_use]
    pub(crate) fn vinyl_seq(&self) -> u32 {
        self.vinyl_seq
    }

    /// Whether detection is naming the record right now.
    #[must_use]
    pub fn is_detecting_vinyl(&self) -> bool {
        self.probe.is_some()
    }

    /// Groove speed relative to 33⅓ rpm for the record being read.
    #[must_use]
    pub fn speed_factor(&self) -> f64 {
        self.vinyl.speed.factor()
    }

    /// Fold one chunk's raw smoothed rate into the zero (detent) anchor.
    ///
    /// While a capture is armed (whitening just installed, fader at the
    /// detent per the calibration ritual), average
    /// [`ZERO_ANCHOR_CAPTURE_SECS`] of confident carrier that held still
    /// throughout ([`ZERO_ANCHOR_STEADY`]) and adopt only
    /// inside [`ZERO_ANCHOR_GUARD`] — calibrating at any other pitch
    /// position just skips the anchor (the calibrate-at-any-pitch
    /// contract). The capture window spans two full 33⅓ revolutions, so
    /// the rev-locked eccentricity wobble cancels to first order in the
    /// mean.
    ///
    /// RT-safe: scalar arithmetic only.
    fn learn_zero_anchor(&mut self, raw_rate: f64, confidence: f32, amplitude: f32, dt: f64) {
        let clean = confidence >= self.anchor_conf_floor && amplitude >= self.anchor_amp_floor;
        if !clean {
            return;
        }
        let Some(cap) = self.zero_anchor_cap.as_mut() else {
            return;
        };
        cap.elapsed += dt;
        cap.slice_sum += raw_rate * dt;
        cap.slice_secs += dt;
        if cap.slice_secs < ZERO_ANCHOR_SLICE_SECS {
            return;
        }
        let slice = cap.slice_sum / cap.slice_secs;
        let steady = cap
            .last_slice
            .is_none_or(|last| (slice - last).abs() <= ZERO_ANCHOR_STEADY);
        if !steady {
            cap.sum = 0.0;
            cap.secs = 0.0;
        }
        cap.sum += cap.slice_sum;
        cap.secs += cap.slice_secs;
        cap.last_slice = Some(slice);
        cap.slice_sum = 0.0;
        cap.slice_secs = 0.0;
        // Two turns at either speed: the capture spans two 33⅓
        // revolutions, which at 45 pass in 1/1.35 of the time.
        if cap.secs >= ZERO_ANCHOR_CAPTURE_SECS / self.vinyl.speed.factor() {
            let mean = cap.sum / cap.secs;
            self.zero_anchor_cap = None;
            if (mean - 1.0).abs() <= ZERO_ANCHOR_GUARD {
                self.anchors.learn_zero(mean);
            }
        } else if cap.elapsed >= ZERO_ANCHOR_GIVE_UP_SECS {
            self.zero_anchor_cap = None;
        }
    }

    /// The most recent chunk's displayed rate — the zero-anchored
    /// rate that the deck-header pitch/BPM chain shows. Equal to the
    /// audible playback rate, so the matched number is the played
    /// rate (xwax / Mixxx parity); the detent still reads exactly 0
    /// (zero anchor), but the ±8 stops read their true value, never a
    /// canonical pin that would diverge the display from the groove.
    #[must_use]
    pub fn last_display_rate(&self) -> f64 {
        self.last_display_rate
    }

    /// Test/diagnostic view of the anchor map.
    #[cfg(test)]
    pub(crate) fn anchors(&self) -> &AnchorMap {
        &self.anchors
    }

    /// Whether a calibration capture is currently in progress.
    #[must_use]
    pub fn is_calibrating(&self) -> bool {
        self.cal.is_some()
    }

    /// Whether a whitening calibration has been installed since attach.
    #[must_use]
    pub fn is_calibrated(&self) -> bool {
        self.calibrated
    }

    /// Whitening-capture progress in [0, 1]: fraction of the capture
    /// window accumulated, 1.0 once installed, 0.0 before the
    /// classifier has triggered a capture. Feeds the deck-header
    /// calibration progress line.
    #[must_use]
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    pub fn calibration_progress(&self) -> f32 {
        if self.calibrated {
            return 1.0;
        }
        match self.cal {
            Some(c) => ((c.frames as f64 / c.target.max(1) as f64).min(1.0)) as f32,
            None => 0.0,
        }
    }

    /// The currently installed whitening matrix (identity until the first
    /// calibration completes) and the calibration counter. Diagnostic.
    #[must_use]
    pub(crate) fn installed_whitening(&self) -> ([[f64; 2]; 2], u32) {
        (self.installed_whitening, self.calibration_seq)
    }

    /// Which channel the last calibration refused as too weak (see
    /// [`CAL_MAX_IMBALANCE`]): 0 none · 1 first · 2 second. Cleared by
    /// the next calibration that installs.
    #[must_use]
    pub fn weak_channel(&self) -> u8 {
        self.weak_channel
    }

    /// Number of input samples currently buffered between the IOProc
    /// and the engine. UI-side observability for "is the input alive?".
    #[must_use]
    pub fn available(&self) -> usize {
        self.rx.occupied_len()
    }

    /// Most recent decode result, if at least one block has been
    /// processed since attach. `None` before the first render with new
    /// input data.
    #[must_use]
    pub fn last_output(&self) -> Option<DecodeOutput> {
        self.last_output
    }

    /// Stereo frames drained by the most recent [`Self::drive`] call.
    /// The engine's display-rate window uses this as its time base.
    #[must_use]
    pub(crate) fn last_popped_frames(&self) -> usize {
        self.last_popped / 2
    }

    /// Read-only access to the per-input [`LiftPolicy`]. Engine
    /// uses this on the audio thread to read `last_locked_rate`
    /// when engaging Panic-Play (M10.6b) without going through the
    /// `drive()` path. Diagnostic tools (`dub scope`, `dub
    /// calibrate`) own their own policy instances and don't go
    /// through this accessor.
    #[must_use]
    pub fn policy(&self) -> &LiftPolicy {
        &self.policy
    }

    /// Mutable access to the per-input [`LiftPolicy`]. Engine uses
    /// this on the audio thread to call
    /// [`LiftPolicy::force_disengaged`] when engaging Panic-Play
    /// (M10.6b). RT-safe — `force_disengaged` is two field writes.
    /// Crate-internal (`pub(crate)`) because no caller outside the
    /// engine has a legitimate reason to mutate a live policy;
    /// diagnostic tools build their own policy and step it
    /// directly.
    pub(crate) fn policy_mut(&mut self) -> &mut LiftPolicy {
        &mut self.policy
    }

    /// Drain whatever input audio has arrived since the last call,
    /// process it, and return the resulting transport intent for the
    /// caller (the engine) to apply to the deck.
    ///
    /// This is the audio-thread entrypoint. Allocation-free as long as
    /// the configured `max_block_frames` is large enough that one
    /// pop_slice of the ring suffices — we don't loop, we cap to
    /// `scratch.len()`. Any input beyond that simply waits for the next
    /// render block.
    ///
    /// Returns `None` if nothing was processed this block (no input
    /// available, or fewer than 1 stereo frame). Callers should hold
    /// the deck's previous transport state in that case.
    /// See [`LiftPolicy::take_engage_credit`].
    pub(crate) fn take_engage_credit_secs(&mut self) -> f64 {
        self.policy.take_engage_credit()
    }

    pub(crate) fn drive(&mut self) -> Option<LiftIntent> {
        // Resync after a stall: if the ring has banked more than
        // `TC_RESYNC_CEILING_FRAMES` (the render thread was starved while
        // the input IOProc kept filling), skip the oldest excess so the
        // decoder re-anchors to the record's current position in one step
        // rather than fast-forwarding through stale timecode. Whole
        // stereo frames only. RT-safe: an atomic load plus a read-index
        // advance, no allocation.
        let occupied = self.rx.occupied_len();
        let ceiling = TC_RESYNC_CEILING_FRAMES * 2;
        if occupied > ceiling {
            let excess = (occupied - ceiling) & !1;
            self.rx.skip(excess);
        }
        let cap = self.scratch.len();
        let popped = self.rx.pop_slice(&mut self.scratch[..cap]);
        // Decoder requires interleaved stereo (even-length input).
        // A single odd sample at the tail just stays in the ring for
        // next block — which is the right thing because losing it
        // would walk the L/R alignment by one sample forever.
        let popped_even = popped & !1;
        if popped_even == 0 {
            // No fresh input this block. Clear the passthrough window so
            // Thru mode renders silence rather than re-emitting the prior
            // block's samples.
            self.last_popped = 0;
            return None;
        }
        self.last_popped = popped_even;
        // Push the dangling odd sample (if any) back into the ring is
        // not possible with HeapCons — but pop_slice doesn't take half
        // a frame anyway: the IOProc only ever pushes whole frames
        // (channels × N). So `popped` is even in practice; the masking
        // is defensive belt-and-braces.
        // Decode in fixed 64-frame sub-blocks regardless of the render
        // quantum. The whole chain — decoder coherence, the Hampel
        // window, the smoother poles, the policy's sticky window — was
        // designed and hardware-validated at 64 frames @ 48 kHz; fed
        // one 512-frame CoreAudio quantum at a time it ran 8× off its
        // design point, and the consequences were *directional*: the
        // Hampel rejected genuine hand decelerations as spikes
        // (replaying the stale fast-forward push rate at every scratch
        // turnaround) and the reversal landed inside one coarse block
        // as a garbage high-confidence rate. Both biased the playhead
        // forward — the measured ~30 ms-per-stroke sticker drift
        // (`dub-engine/tests/scratch_drift.rs`). Sub-block decoding
        // restores the validated regime: the same audio in N small
        // bites, ending in the same place, with the policy stepping at
        // its design cadence. Per-quantum cost: ≤8 extra atan2 calls —
        // trivial, allocation-free.
        self.policy.begin_quantum();
        let mut final_intent = None;
        let mut last_out = None;
        let mut abs_advance_sum = 0.0_f64;
        let mut all_abs = true;
        // Index-based chunking (not `chunks()`): the zero-ref
        // accumulator below needs `&mut self` mid-loop, which a live
        // iterator borrow of `self.scratch` would forbid.
        let mut start = 0;
        while start < popped_even {
            let end = (start + DECODE_CHUNK_FRAMES * 2).min(popped_even);
            let chunk_frames = (end - start) / 2;
            let mut out = self.decoder.process(&self.scratch[start..end]);
            #[allow(clippy::cast_precision_loss)]
            let dt_secs = chunk_frames as f64 / f64::from(self.input_sample_rate);
            if self.probe.is_some() {
                self.probe_vinyl(start, end, &out, dt_secs);
            } else if self.cal.is_some()
                && CAL_RATE_BAND.contains(&out.rate.abs())
                && out.confidence >= CAL_CONFIDENCE_FLOOR
                && out.amplitude >= self.anchor_amp_floor
            {
                self.fold_calibration(start, end);
            }
            start = end;
            // De-spike + adaptively smooth the rate the instant it
            // leaves the decoder, so the same clean value feeds both
            // the lift policy (audible playback rate) and
            // `last_output` (pitch / live-BPM readout). Position is
            // left as decoded — only the velocity estimate is filtered.
            out.rate = self
                .rate_smoother
                .smooth_for(out.rate, out.confidence, dt_secs);
            // Zero (detent) anchor (see `crate::anchor`): the one
            // correction, applied to BOTH the displayed rate and
            // playback, so the fader's detent reads exactly 0 *and*
            // plays at unity. Because display and playback share this
            // single scale, two decks matched to the same shown BPM run
            // at the same speed — xwax (`pl->pitch`) and Mixxx
            // (`m_pRateRatio`) likewise show the one rate that plays. (A
            // prior revision also pinned the ±8 stops to canonical on a
            // *display-only* scale; that drove the shown BPM off the
            // played rate and was removed with its stop-learning state
            // machine.)
            self.learn_zero_anchor(out.rate, out.confidence, out.amplitude, dt_secs);
            out.rate = self.anchors.apply_playback(out.rate);
            self.last_display_rate = out.rate;
            let intent = self.policy.step_for(out, dt_secs);
            if let LiftIntent::LockedAbsolute { advance_frames, .. } = intent {
                abs_advance_sum += advance_frames;
            } else {
                all_abs = false;
            }
            last_out = Some(out);
            final_intent = Some(intent);
        }
        self.last_output = last_out;
        self.install_calibration_when_complete(popped_even / 2);
        // One intent per quantum, as before. A quantum that was
        // LockedAbsolute end-to-end carries the exact summed groove
        // advance; a mixed quantum (lock transition mid-quantum)
        // degrades to the relative path for this quantum — the same
        // contract transition quanta always had.
        match final_intent {
            Some(LiftIntent::LockedAbsolute { rate, .. }) if all_abs => {
                Some(LiftIntent::LockedAbsolute {
                    rate,
                    advance_frames: abs_advance_sum,
                })
            }
            Some(LiftIntent::LockedAbsolute { rate, .. }) => Some(LiftIntent::Locked { rate }),
            other => other,
        }
    }

    /// Render the live input as a Thru passthrough into `out` (PRD
    /// §5.1.1 Thru mode). Copies the raw stereo frames that the most
    /// recent [`Self::drive`] popped — the real record's audio — into
    /// the deck's routed output pair, additively, at `gain`. `out` is
    /// interleaved `num_channels`-wide; the deck's stereo pair lands at
    /// channels `first, first + 1`.
    ///
    /// Reuses the decoder's already-drained samples instead of a second
    /// input consumer: in Performance mode the engine runs at the
    /// input's sample rate, so the passthrough is a 1:1 copy with no
    /// resampling. Frames the decoder didn't have this block render as
    /// silence (the output was pre-zeroed), matching the underrun
    /// behaviour of the dedicated [`crate::thru::ThruSource`] path.
    ///
    /// **RT-safety**: no allocation, no locks — a bounded additive copy.
    /// `mono` is the MIC option (F-38 stage 3): it sums the pair and
    /// writes the sum to both channels, so a mic on one side of the pair
    /// comes out of both speakers at its own level instead of hard left.
    /// Returns the block's level, post-gain, for the channel's meter.
    /// RT-safe: arithmetic over the scratch.
    pub(crate) fn render_passthrough_mono_into(
        &self,
        out: &mut [f32],
        gain: f32,
        num_channels: usize,
        first: usize,
        mono: bool,
    ) -> PassthroughLevel {
        let frames = out.len() / num_channels;
        let avail_frames = self.last_popped / 2;
        let n = frames.min(avail_frames);
        let mut peak = 0.0f32;
        let mut sum_sq = 0.0f32;
        let mut channel_peak = [0.0f32; 2];
        let mut channel_sum_sq = [0.0f32; 2];
        for i in 0..n {
            let base = i * num_channels + first;
            let (l, r) = if mono {
                let m = (self.scratch[2 * i] + self.scratch[2 * i + 1]) * gain;
                (m, m)
            } else {
                (self.scratch[2 * i] * gain, self.scratch[2 * i + 1] * gain)
            };
            out[base] += l;
            out[base + 1] += r;
            peak = peak.max(l.abs()).max(r.abs());
            sum_sq += 0.5 * (l * l + r * r);
            channel_peak[0] = channel_peak[0].max(l.abs());
            channel_peak[1] = channel_peak[1].max(r.abs());
            channel_sum_sq[0] += l * l;
            channel_sum_sq[1] += r * r;
        }
        PassthroughLevel {
            peak,
            sum_sq,
            frames: n,
            channel_peak,
            channel_sum_sq,
        }
    }

    /// This block's input level at unity gain, written nowhere — what a
    /// timecode deck's signal panel meters. The passthrough measures the
    /// same while it renders; a deck playing a file under timecode
    /// renders none, so it is measured here. RT-safe.
    pub(crate) fn input_level(&self) -> PassthroughLevel {
        let n = self.last_popped / 2;
        let mut level = PassthroughLevel {
            frames: n,
            ..PassthroughLevel::default()
        };
        for frame in self.scratch[..n * 2].chunks_exact(2) {
            let (l, r) = (frame[0], frame[1]);
            level.peak = level.peak.max(l.abs()).max(r.abs());
            level.sum_sq += 0.5 * (l * l + r * r);
            level.channel_peak[0] = level.channel_peak[0].max(l.abs());
            level.channel_peak[1] = level.channel_peak[1].max(r.abs());
            level.channel_sum_sq[0] += l * l;
            level.channel_sum_sq[1] += r * r;
        }
        level
    }

    /// This block's raw input, interleaved left/right, for the scope.
    pub(crate) fn last_block(&self) -> &[f32] {
        &self.scratch[..self.last_popped]
    }

    /// Fold one decoded chunk's raw `(ch1, ch0)` covariance
    /// (`scratch[start..end]`) into an in-flight calibration. The caller
    /// passes only chunks of a turning carrier — see [`CAL_RATE_BAND`].
    /// No-op when not calibrating. RT-safe.
    fn fold_calibration(&mut self, start: usize, end: usize) {
        let wiring = self.decoder.wiring();
        if let Some(cal) = self.cal.as_mut() {
            for frame in self.scratch[start..end].chunks_exact(2) {
                let (re, im) = wiring.apply(f64::from(frame[1]), f64::from(frame[0]));
                cal.saa += re * re;
                cal.sbb += im * im;
                cal.sab += re * im;
                cal.sre += re;
                cal.sim += im;
            }
            cal.frames += (end - start) / 2;
        }
    }

    /// Install the computed whitening once the capture window holds
    /// enough clean carrier — unless one channel is failing, which is
    /// reported instead — or drop a capture that waited too long for it.
    /// `block_frames` is this block's input. No-op when not calibrating.
    /// RT-safe.
    fn install_calibration_when_complete(&mut self, block_frames: usize) {
        if let Some(cal) = self.cal.as_mut() {
            cal.elapsed += block_frames;
        }
        if let Some(cal) = self.cal {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let timeout = (CAL_TIMEOUT_SECS * self.input_sample_rate) as usize;
            if cal.frames < cal.target && cal.elapsed >= timeout {
                self.cancel_calibration();
                return;
            }
            if cal.frames >= cal.target {
                if let Some(weak) = cal.weak_channel() {
                    // Named by the socket it comes in on.
                    self.weak_channel = if self.decoder.wiring().swaps_sides() {
                        3 - weak
                    } else {
                        weak
                    };
                    self.cal = None;
                    return;
                }
                self.weak_channel = 0;
                let w = whitening_from_covariance(
                    cal.saa, cal.sbb, cal.sab, cal.sre, cal.sim, cal.frames,
                );
                self.decoder.set_whitening(w);
                self.installed_whitening = w;
                self.calibration_seq = self.calibration_seq.wrapping_add(1);
                self.cal = None;
                self.calibrated = true;
                // Whitening is in — measure the zero anchor through
                // the corrected chain while the session-start ritual
                // still has the fader at the 0 detent (the wobble fit
                // settles for ~4 s after this point, so the capture
                // completes inside the gated "measuring" window).
                self.zero_anchor_cap = Some(ZeroCapture::default());
            }
        }
    }
}

/// What [`LiftPolicy::step`] tells the caller to do with the deck
/// after observing one decoder block.
///
/// Public so diagnostic tools (`dub scope`, `dub calibrate`) can
/// match on it. The engine's [`crate::Engine::render`] is the
/// primary consumer — it translates the intent into deck transport
/// state (rate + paused/playing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LiftIntent {
    /// Confidence is above threshold — engage transport at this rate.
    Locked {
        /// Playback rate for the deck this block: `1.0` for unity
        /// forward, `-1.0` for reverse, etc. While inside the
        /// "lukewarm" hysteresis band, this is the *last* good rate
        /// (the policy doesn't trust mid-scratch confidence-dipped
        /// estimates); inside the engage band it's the current
        /// block's decoded rate.
        rate: f64,
    },
    /// Fully locked *and* the absolute LFSR tracker delivered
    /// confident position fixes on both this block and the previous
    /// one (M6). `advance_frames` is the exact groove distance the
    /// record travelled between the two fixes — drift-free and immune
    /// to carrier-phase rate bias. The engine advances the deck's
    /// playhead by exactly this amount (converted to track frames)
    /// and uses `rate` only for the intra-block resampling slope.
    LockedAbsolute {
        /// Playback rate for the deck this block (same semantics as
        /// [`LiftIntent::Locked::rate`]).
        rate: f64,
        /// Exact playhead advance since the previous block, in *input*
        /// frames at unity speed. Negative for reverse motion.
        advance_frames: f64,
    },
    /// Confidence dropped — the deck is paused; rate is held in case
    /// confidence comes back this very next block (chatter immunity).
    DropoutHoldRate {
        /// Last rate the policy locked to before this dropout.
        /// Diagnostic UIs render this dimmed; the engine sets it
        /// on the deck so the rate is already correct when the
        /// carrier returns.
        rate: f64,
    },
}

impl TimecodeInputConfig {
    /// Validate against the engine's render SR. Run off-RT during
    /// `attach_timecode_input` so the audio thread never sees a bad
    /// config.
    pub(crate) fn validate(&self, engine_sr: f32) -> Result<(), AttachError> {
        if (self.input_sample_rate - engine_sr).abs() > 0.5 {
            return Err(AttachError::SampleRateMismatch {
                input_sr: self.input_sample_rate,
                engine_sr,
            });
        }
        if self.max_block_frames == 0 {
            return Err(AttachError::BadBlockSize);
        }
        if self.disengage_threshold > self.confidence_threshold {
            return Err(AttachError::InvalidHysteresis {
                engage: self.confidence_threshold,
                disengage: self.disengage_threshold,
            });
        }
        if self.amplitude_threshold < 0.0 || !self.amplitude_threshold.is_finite() {
            return Err(AttachError::InvalidAmplitudeThreshold {
                value: self.amplitude_threshold,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod policy_tests {
    //! Tests the hysteresis state machine in isolation. We bypass the
    //! decoder by feeding synthetic [`DecodeOutput`]s straight into
    //! [`LiftPolicy::step`] — that's the *whole point* of factoring
    //! the policy out of `drive`: data sourcing and policy are
    //! independent. Tests target [`LiftPolicy`] directly; the
    //! [`TimecodeInput`] wrapper is exercised separately by the
    //! crate's integration tests.
    use super::*;

    /// Build a [`LiftPolicy`] with the given thresholds and the
    /// canonical SL3 amplitude gate (0.01).
    fn make(engage: f32, disengage: f32, sticky: u32) -> LiftPolicy {
        LiftPolicy::new(&TimecodeInputConfig {
            format: Format::SeratoCv02,
            detect_vinyl: false,
            count_synthetic: false,
            input_sample_rate: 48_000.0,
            max_block_frames: 64,
            confidence_threshold: engage,
            disengage_threshold: disengage,
            sticky_blocks_to_disengage: sticky,
            amplitude_threshold: 0.01,
            hold_until_calibrated: false,
        })
    }

    /// Most policy tests want a *live* carrier (amplitude well above
    /// the gate). Use 0.5 — typical CV02-through-SL3 RMS — so the
    /// confidence-band logic is exercised in isolation.
    fn out(rate: f64, confidence: f32) -> DecodeOutput {
        out_with_amp(rate, confidence, 0.5)
    }

    fn out_with_amp(rate: f64, confidence: f32, amplitude: f32) -> DecodeOutput {
        DecodeOutput {
            rate,
            position_secs: 0.0,
            amplitude,
            confidence,
            abs_position_frames: None,
            abs_confidence: 0.0,
        }
    }

    /// A fully-locked block carrying a confident absolute LFSR fix at
    /// `abs_frames` (input frames at unity). Confidence 0.95 / amp 0.5
    /// — comfortably in the engage band.
    fn out_with_abs(rate: f64, abs_frames: f64) -> DecodeOutput {
        DecodeOutput {
            rate,
            position_secs: 0.0,
            amplitude: 0.5,
            confidence: 0.95,
            abs_position_frames: Some(abs_frames),
            abs_confidence: 1.0,
        }
    }

    #[test]
    fn engages_only_at_or_above_engage_threshold() {
        // Engage threshold 0.8 → 0.79 below it must not engage even
        // though it's well above the disengage threshold (0.5).
        let mut p = make(0.8, 0.5, 4);
        let i = p.step(out(1.0, 0.79));
        assert!(matches!(i, LiftIntent::DropoutHoldRate { .. }));
        let i = p.step(out(1.0, 0.80));
        assert!(matches!(i, LiftIntent::Locked { rate } if (rate - 1.0).abs() < 1e-9));
    }

    /// A stopped record is not silent: rumble and mains hum under the
    /// high-pass, boosted back as a slow carrier would be, read as one
    /// for a chunk at a time — any speed under a tenth, either way. On
    /// the first set (2026-11-28) a stopped deck started and stopped
    /// 1,150 times in 30 s, and PITCH blinked with it. A carrier has to
    /// turn once before the deck goes with it.
    #[test]
    fn a_stopped_records_hum_does_not_start_the_deck() {
        let mut p = make(0.8, 0.5, 4);
        // As replayed: confident chunks at ±0.04–0.13, one or two at a
        // time, between chunks of nothing.
        let hum = [0.06, -0.035, 0.042, -0.127, -0.096, 0.05, 0.05, -0.04];
        for round in 0..200 {
            let rate = hum[round % hum.len()];
            let i = p.step(out_with_amp(rate, 0.95, 0.03));
            assert!(
                matches!(i, LiftIntent::DropoutHoldRate { .. }),
                "round {round}: the deck started on hum at {rate}"
            );
            if round % 3 == 0 {
                p.step(out_with_amp(-0.2, 0.0, 0.002));
            }
        }
        assert!(!p.is_engaged());
    }

    /// A record drawn slowly by hand is a carrier turning: the deck goes
    /// with it once it has turned once (a millisecond of groove), which
    /// at a twentieth of the speed is 20 ms.
    #[test]
    fn a_slow_draw_starts_the_deck_once_the_carrier_has_turned() {
        for rate in [0.05, -0.05, 0.2, -0.3] {
            let mut p = make(0.8, 0.5, 4);
            let mut chunks = 0;
            while !p.is_engaged() {
                p.step(out(rate, 0.95));
                chunks += 1;
                assert!(chunks < 100, "never started at {rate}");
            }
            let travelled_ms = f64::from(chunks) * (64.0 / 48.0) * rate.abs();
            assert!(
                (1.0..1.0 + 1.4 * rate.abs()).contains(&travelled_ms),
                "at {rate}: started after {travelled_ms:.2} ms of groove"
            );
        }
        // At playing speed one chunk is more than a turn.
        let mut p = make(0.8, 0.5, 4);
        assert!(matches!(p.step(out(1.0, 0.95)), LiftIntent::Locked { .. }));
    }

    /// Waiting for the carrier to turn costs no travel: what it moved in
    /// the quanta before the one the deck starts in is handed over.
    #[test]
    fn a_start_hands_over_what_the_carrier_travelled_before_its_quantum() {
        let chunk = 64.0 / 48_000.0;
        let mut p = make(0.8, 0.5, 4);
        p.begin_quantum();
        for _ in 0..8 {
            p.step(out(-0.05, 0.95));
        }
        assert!(!p.is_engaged());
        assert!(p.take_engage_credit().abs() < 1e-15);
        p.begin_quantum();
        for _ in 0..8 {
            p.step(out(-0.05, 0.95));
        }
        assert!(
            p.is_engaged(),
            "a carrier that turned did not start the deck"
        );
        let credit = p.take_engage_credit();
        assert!(
            (credit + 8.0 * chunk * 0.05).abs() < 1e-12,
            "owed {credit}, travelled {} before the quantum",
            -8.0 * chunk * 0.05
        );
        assert!(p.take_engage_credit().abs() < 1e-15, "owed twice");
        // A gap in the carrier, and nothing from before it is owed.
        let mut p = make(0.8, 0.5, 4);
        p.begin_quantum();
        for _ in 0..8 {
            p.step(out(0.05, 0.95));
        }
        p.step(out(0.05, 0.1));
        p.begin_quantum();
        for _ in 0..16 {
            p.step(out(0.05, 0.95));
        }
        assert!(p.is_engaged());
        assert!(p.take_engage_credit().abs() < 1e-15);
    }

    #[test]
    fn sticky_window_holds_deck_during_brief_dropouts() {
        // Engage, then suffer 3 consecutive sub-disengage blocks with
        // sticky=4. Deck must stay engaged: the first below-floor
        // block holds the locked rate untouched (single-block dust
        // ticks ride through perfectly); subsequent ones decay it
        // toward zero like a physically stopping platter — never
        // replaying the stale rate flat (the forward-sticker-drift
        // fix; see `tests/scratch_drift.rs`).
        let decay = (-(64.0 / 48_000.0) / HOLD_DECAY_TAU_SECS).exp();
        let mut p = make(0.8, 0.5, 4);
        assert!(matches!(p.step(out(1.0, 0.95)), LiftIntent::Locked { .. }));
        let mut expected = 1.0;
        for i in 0..3 {
            if i >= 1 {
                expected *= decay;
            }
            match p.step(out(0.0, 0.0)) {
                LiftIntent::Locked { rate } => assert!(
                    (rate - expected).abs() < 1e-9,
                    "block {i}: rate {rate} vs expected {expected}"
                ),
                LiftIntent::DropoutHoldRate { .. } => panic!("disengaged inside sticky window"),
                LiftIntent::LockedAbsolute { .. } => panic!("no abs fix in this test"),
            }
        }
    }

    #[test]
    fn disengages_exactly_after_sticky_window() {
        // sticky=4 → 4th consecutive sub-disengage block flips engaged
        // off; subsequent blocks emit DropoutHoldRate.
        let mut p = make(0.8, 0.5, 4);
        p.step(out(1.0, 0.95));
        for _ in 0..3 {
            assert!(matches!(p.step(out(0.0, 0.0)), LiftIntent::Locked { .. }));
        }
        // 4th below-threshold block: disengage fires this block. The
        // held rate has decayed across blocks 2-4 of the window.
        let decay = (-(64.0 / 48_000.0) / HOLD_DECAY_TAU_SECS).exp();
        let expected = decay.powi(3);
        let i = p.step(out(0.0, 0.0));
        assert!(
            matches!(i, LiftIntent::DropoutHoldRate { rate } if (rate - expected).abs() < 1e-9),
            "got {i:?}, expected held rate ~{expected}"
        );
        // And stays disengaged.
        let i = p.step(out(0.0, 0.0));
        assert!(matches!(i, LiftIntent::DropoutHoldRate { .. }));
    }

    #[test]
    fn lukewarm_band_holds_rate_but_keeps_engaged() {
        // While engaged, a confidence in [disengage, engage) should
        // hold the last rate (don't trust noisy mid-scratch estimates)
        // but stay engaged and reset the disengage countdown.
        let mut p = make(0.8, 0.5, 4);
        p.step(out(1.0, 0.95));
        // Burn 3 sub-disengage blocks toward the sticky window edge.
        for _ in 0..3 {
            p.step(out(0.0, 0.0));
        }
        // Lukewarm block: should not disengage and should reset the
        // countdown. The emitted rate is a confidence-weighted blend
        // of the measured estimate (0.5) and the decaying hold — it
        // must land strictly between them, leaning toward the hold at
        // this low-in-band confidence (w = (0.6-0.5)/0.3 = 1/3).
        match p.step(out(0.5, 0.6)) {
            LiftIntent::Locked { rate } => {
                assert!(rate > 0.5 && rate < 1.0, "blend out of range: {rate}");
            }
            LiftIntent::DropoutHoldRate { .. } => panic!("disengaged in lukewarm band"),
            LiftIntent::LockedAbsolute { .. } => panic!("no abs fix in this test"),
        }
        // Now we have a fresh sticky window; need 4 more sub-disengage
        // blocks to actually disengage.
        for _ in 0..3 {
            assert!(matches!(p.step(out(0.0, 0.0)), LiftIntent::Locked { .. }));
        }
        assert!(matches!(
            p.step(out(0.0, 0.0)),
            LiftIntent::DropoutHoldRate { .. }
        ));
    }

    #[test]
    fn lukewarm_does_not_re_engage_from_disengaged() {
        // Once disengaged, only confidence ≥ engage_threshold (0.8)
        // re-engages. A lukewarm 0.7 must stay disengaged.
        let mut p = make(0.8, 0.5, 1);
        p.step(out(1.0, 0.95));
        p.step(out(0.0, 0.0)); // sticky=1 → disengages now
        let i = p.step(out(1.0, 0.7));
        assert!(
            matches!(i, LiftIntent::DropoutHoldRate { .. }),
            "lukewarm shouldn't re-engage; got {i:?}"
        );
        // Crossing the engage threshold finally re-engages.
        let i = p.step(out(1.0, 0.85));
        assert!(matches!(i, LiftIntent::Locked { .. }));
    }

    #[test]
    fn engaged_full_lock_resets_sticky_countdown() {
        // Three sub-disengage blocks should burn ¾ of the sticky=4
        // window; then a fully-locked block should reset it, not just
        // emit Locked once.
        let mut p = make(0.8, 0.5, 4);
        p.step(out(1.0, 0.95));
        for _ in 0..3 {
            p.step(out(0.0, 0.0));
        }
        p.step(out(1.2, 0.95)); // full re-lock — countdown reset
                                // Now a fresh full window of 4 below-threshold blocks needed.
        for _ in 0..3 {
            assert!(matches!(p.step(out(0.0, 0.0)), LiftIntent::Locked { .. }));
        }
        let decay = (-(64.0 / 48_000.0) / HOLD_DECAY_TAU_SECS).exp();
        let expected = 1.2 * decay.powi(3);
        let i = p.step(out(0.0, 0.0));
        assert!(
            matches!(i, LiftIntent::DropoutHoldRate { rate } if (rate - expected).abs() < 1e-9),
            "got {i:?}, expected held rate ~{expected}"
        );
    }

    #[test]
    fn config_validate_rejects_inverted_hysteresis() {
        let cfg = TimecodeInputConfig {
            confidence_threshold: 0.5,
            disengage_threshold: 0.8,
            ..TimecodeInputConfig::default()
        };
        let err = cfg.validate(48_000.0).unwrap_err();
        assert!(matches!(err, AttachError::InvalidHysteresis { .. }));
    }

    #[test]
    fn lift_with_lukewarm_noise_disengages_via_amplitude_gate() {
        // Reproduces the second-iteration M5.3 SL3 lift bug: while
        // engaged, the cartridge picks up handling/rumble whose
        // confidence sits in the lukewarm band but whose amplitude is
        // near zero. Without an amplitude gate the deck stays
        // engaged at last_locked_rate and burst-plays the track. With
        // the gate, lukewarm-but-quiet counts as below-floor and the
        // sticky window disengages within sticky_blocks_to_disengage.
        let mut p = make(0.8, 0.5, 4);
        p.step(out_with_amp(1.0, 0.95, 0.5));
        // Three quiet "lukewarm-by-confidence" blocks: amplitude
        // override should classify them as below-floor; deck stays
        // engaged at last rate (sticky window not yet expired).
        for _ in 0..3 {
            match p.step(out_with_amp(0.0, 0.7, 0.001)) {
                LiftIntent::Locked { rate } => assert!(
                    rate > 0.85 && rate <= 1.0,
                    "held rate should decay gently inside the window: {rate}"
                ),
                LiftIntent::DropoutHoldRate { .. } => panic!("disengaged inside sticky window"),
                LiftIntent::LockedAbsolute { .. } => panic!("no abs fix in this test"),
            }
        }
        // 4th quiet block: actually disengage.
        let i = p.step(out_with_amp(0.0, 0.7, 0.001));
        assert!(
            matches!(i, LiftIntent::DropoutHoldRate { .. }),
            "amplitude gate should disengage even with lukewarm confidence; got {i:?}"
        );
    }

    #[test]
    fn quiet_high_confidence_does_not_re_engage() {
        // Once disengaged, a block with engage-level confidence but
        // amplitude below the gate must NOT re-engage. (Decoder can
        // report high confidence on quiet structured noise — e.g.
        // 60 Hz hum from a lifted cartridge near a transformer — and
        // we don't want that to grab the deck back on.)
        let mut p = make(0.8, 0.5, 1);
        p.step(out_with_amp(1.0, 0.95, 0.5));
        // sticky=1 → first below-floor block disengages.
        p.step(out_with_amp(0.0, 0.0, 0.001));
        let i = p.step(out_with_amp(1.0, 0.95, 0.001));
        assert!(
            matches!(i, LiftIntent::DropoutHoldRate { .. }),
            "quiet block must not re-engage even with high confidence; got {i:?}"
        );
        // Carrier returns (amplitude back up): re-engage.
        let i = p.step(out_with_amp(1.0, 0.95, 0.5));
        assert!(matches!(i, LiftIntent::Locked { .. }));
    }

    #[test]
    fn amplitude_gate_disabled_at_zero_threshold() {
        // amplitude_threshold = 0 disables the gate; behavior should
        // collapse to confidence-only (the M5.3 first-cut policy).
        // Useful as a diagnostic mode and worth pinning so we don't
        // accidentally regress it.
        let mut p = LiftPolicy::new(&TimecodeInputConfig {
            format: Format::SeratoCv02,
            detect_vinyl: false,
            count_synthetic: false,
            input_sample_rate: 48_000.0,
            max_block_frames: 64,
            confidence_threshold: 0.8,
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            amplitude_threshold: 0.0,
            hold_until_calibrated: false,
        });
        // High confidence + zero amplitude must engage when the gate
        // is off.
        let i = p.step(out_with_amp(1.0, 0.95, 0.0));
        assert!(matches!(i, LiftIntent::Locked { .. }));
    }

    #[test]
    fn accessors_track_state_machine() {
        // Diagnostic UIs read these — pin the contract.
        let mut p = make(0.8, 0.5, 3);
        assert!(!p.is_engaged());
        assert_eq!(p.consecutive_below(), 0);
        assert!((p.last_locked_rate() - 0.0).abs() < 1e-12);

        p.step(out(1.5, 0.95));
        assert!(p.is_engaged());
        assert_eq!(p.consecutive_below(), 0);
        assert!((p.last_locked_rate() - 1.5).abs() < 1e-9);

        p.step(out(0.0, 0.0));
        assert!(p.is_engaged());
        assert_eq!(p.consecutive_below(), 1);

        p.step(out(0.0, 0.0));
        assert_eq!(p.consecutive_below(), 2);

        p.step(out(0.0, 0.0));
        assert!(!p.is_engaged(), "sticky=3 should disengage on 3rd block");
    }

    #[test]
    fn config_validate_rejects_negative_amplitude_threshold() {
        let cfg = TimecodeInputConfig {
            amplitude_threshold: -0.001,
            hold_until_calibrated: false,
            ..TimecodeInputConfig::default()
        };
        let err = cfg.validate(48_000.0).unwrap_err();
        assert!(matches!(err, AttachError::InvalidAmplitudeThreshold { .. }));
    }

    // M10.6b — force_disengaged() Panic-Play foundation.

    #[test]
    fn force_disengaged_clears_engaged_flag_and_below_counter() {
        // Engage the policy, then trickle it into the sticky window
        // (still engaged but `consecutive_below > 0`). force_disengaged
        // should reset both `engaged` and the sticky counter.
        let mut p = make(0.8, 0.5, 4);
        p.step(out(1.0, 0.9));
        assert!(p.is_engaged());
        p.step(out(0.0, 0.0));
        assert_eq!(p.consecutive_below(), 1);

        p.force_disengaged();

        assert!(
            !p.is_engaged(),
            "force_disengaged must clear the engaged flag"
        );
        assert_eq!(
            p.consecutive_below(),
            0,
            "force_disengaged must reset the sticky counter so the \
             next step doesn't accidentally trip the disengage threshold"
        );
    }

    #[test]
    fn force_disengaged_preserves_last_locked_rate() {
        // The Panic-Play path reads `last_locked_rate` *after* the
        // force-disengage. The value must survive the call so the
        // held playhead continues at the rate the turntable was
        // running at the moment the DJ panicked.
        let mut p = make(0.8, 0.5, 4);
        p.step(out(1.05, 0.95));
        assert!((p.last_locked_rate() - 1.05).abs() < 1e-9);

        p.force_disengaged();

        assert!(
            (p.last_locked_rate() - 1.05).abs() < 1e-9,
            "force_disengaged must leave last_locked_rate untouched"
        );
    }

    #[test]
    fn force_disengaged_requires_engage_threshold_to_re_lock() {
        // After force-disengage, a sample in the *lukewarm* band
        // (above disengage, below engage) must NOT re-engage —
        // the policy is back to the cold-start contract. This is
        // the property that lets Panic-Play auto-resume only on a
        // *clean* LFSR re-lock (PRD §6.1.2).
        let mut p = make(0.8, 0.5, 4);
        p.step(out(1.0, 0.9));
        assert!(p.is_engaged());

        p.force_disengaged();
        let i = p.step(out(1.0, 0.7));
        assert!(
            matches!(i, LiftIntent::DropoutHoldRate { .. }),
            "lukewarm confidence must not re-engage from \
             force-disengaged state"
        );
        assert!(!p.is_engaged());

        // But an engage-threshold sample re-locks immediately, which
        // is exactly the signal the engine watches for to auto-cancel
        // panic mode.
        let i = p.step(out(1.0, 0.9));
        assert!(matches!(i, LiftIntent::Locked { rate } if (rate - 1.0).abs() < 1e-9));
        assert!(p.is_engaged());
    }

    // M6 — absolute-position delta advance.

    #[test]
    fn first_absolute_fix_anchors_without_advancing() {
        // The first confident fix (here: also the engaging block) must
        // emit plain Locked — anchoring the reference, never jumping
        // the deck to the groove position (relative-only, PRD §5.1).
        let mut p = make(0.8, 0.5, 4);
        let i = p.step(out_with_abs(1.0, 100_000.0));
        assert!(
            matches!(i, LiftIntent::Locked { rate } if (rate - 1.0).abs() < 1e-9),
            "first abs fix must anchor, not advance; got {i:?}"
        );
    }

    #[test]
    fn consecutive_absolute_fixes_emit_exact_deltas() {
        let mut p = make(0.8, 0.5, 4);
        p.step(out_with_abs(1.0, 100_000.0)); // anchor
        let i = p.step(out_with_abs(1.0, 100_512.0));
        match i {
            LiftIntent::LockedAbsolute {
                rate,
                advance_frames,
            } => {
                assert!((rate - 1.0).abs() < 1e-9);
                assert!((advance_frames - 512.0).abs() < 1e-9);
            }
            other => panic!("expected LockedAbsolute, got {other:?}"),
        }
        // Reverse motion: negative delta.
        let i = p.step(out_with_abs(-1.0, 100_000.0));
        assert!(matches!(
            i,
            LiftIntent::LockedAbsolute { advance_frames, .. }
                if (advance_frames + 512.0).abs() < 1e-9
        ));
    }

    #[test]
    fn gap_in_absolute_lock_re_anchors_instead_of_jumping() {
        // Lift + re-drop at a *different* groove position: the blocks
        // between abs fixes (lift) clear the reference, so the first
        // fix after the gap must anchor (plain Locked), and only the
        // block after that resumes deltas — measured from the *new*
        // position. The 400k-frame jump must never reach the deck.
        let mut p = make(0.8, 0.5, 2);
        p.step(out_with_abs(1.0, 100_000.0));
        p.step(out_with_abs(1.0, 100_512.0)); // delta path active
                                              // Lift: two dead blocks → disengaged.
        p.step(out_with_amp(0.0, 0.0, 0.0));
        p.step(out_with_amp(0.0, 0.0, 0.0));
        // Re-drop far away.
        let i = p.step(out_with_abs(1.0, 500_000.0));
        assert!(
            matches!(i, LiftIntent::Locked { .. }),
            "re-drop must re-anchor, not jump; got {i:?}"
        );
        let i = p.step(out_with_abs(1.0, 500_512.0));
        assert!(matches!(
            i,
            LiftIntent::LockedAbsolute { advance_frames, .. }
                if (advance_frames - 512.0).abs() < 1e-9
        ));
    }

    #[test]
    fn lukewarm_block_breaks_the_absolute_chain() {
        // A lukewarm block mid-scratch loses the consecutive-fix
        // property (rate is held, not measured) — the next confident
        // fix must re-anchor rather than emit a delta spanning the
        // lukewarm gap with a stale rate attached.
        let mut p = make(0.8, 0.5, 4);
        p.step(out_with_abs(1.0, 100_000.0));
        p.step(out_with_abs(1.0, 100_512.0));
        p.step(out(0.9, 0.6)); // lukewarm
        let i = p.step(out_with_abs(1.0, 101_536.0));
        assert!(
            matches!(i, LiftIntent::Locked { .. }),
            "post-lukewarm fix must re-anchor; got {i:?}"
        );
    }

    #[test]
    fn low_abs_confidence_degrades_to_relative() {
        // abs fix present but below ABS_CONFIDENCE_THRESHOLD → plain
        // relative Locked, and the chain is broken.
        let mut p = make(0.8, 0.5, 4);
        p.step(out_with_abs(1.0, 100_000.0));
        let mut weak = out_with_abs(1.0, 100_512.0);
        weak.abs_confidence = 0.5;
        let i = p.step(weak);
        assert!(matches!(i, LiftIntent::Locked { .. }));
        // Chain broken: next strong fix anchors again.
        let i = p.step(out_with_abs(1.0, 101_024.0));
        assert!(matches!(i, LiftIntent::Locked { .. }));
        // ...and the one after that resumes deltas.
        let i = p.step(out_with_abs(1.0, 101_536.0));
        assert!(matches!(
            i,
            LiftIntent::LockedAbsolute { advance_frames, .. }
                if (advance_frames - 512.0).abs() < 1e-9
        ));
    }

    #[test]
    fn implausible_delta_re_anchors() {
        // Belt-and-braces: a single-block delta beyond the bound is a
        // tracker malfunction — re-anchor at the new fix, emit plain
        // Locked, never slew the playhead across it.
        let mut p = make(0.8, 0.5, 4);
        p.step(out_with_abs(1.0, 100_000.0));
        let i = p.step(out_with_abs(
            1.0,
            100_000.0 + MAX_ABS_BLOCK_ADVANCE_FRAMES * 2.0,
        ));
        assert!(
            matches!(i, LiftIntent::Locked { .. }),
            "implausible delta must re-anchor; got {i:?}"
        );
        // The new fix is the anchor: a sane next delta resumes.
        let i = p.step(out_with_abs(
            1.0,
            100_000.0 + MAX_ABS_BLOCK_ADVANCE_FRAMES * 2.0 + 512.0,
        ));
        assert!(matches!(
            i,
            LiftIntent::LockedAbsolute { advance_frames, .. }
                if (advance_frames - 512.0).abs() < 1e-9
        ));
    }

    #[test]
    fn force_disengaged_clears_absolute_anchor() {
        // Panic-Play must also reset the abs reference: the re-lock
        // after panic is a *fresh* engagement and its first fix must
        // anchor, not emit a delta spanning the panic hold.
        let mut p = make(0.8, 0.5, 4);
        p.step(out_with_abs(1.0, 100_000.0));
        p.step(out_with_abs(1.0, 100_512.0));
        p.force_disengaged();
        let i = p.step(out_with_abs(1.0, 200_000.0));
        assert!(
            matches!(i, LiftIntent::Locked { .. }),
            "first fix after force_disengaged must anchor; got {i:?}"
        );
    }
}

#[cfg(test)]
mod anchor_learning_tests {
    //! The zero (detent) anchor learned through the real ringbuf →
    //! decoder → smoother → drive() path: the fader's 0 detent must read
    //! exactly unity, fine moves must survive, the guard must refuse an
    //! anchor that would null a deliberate pitch setting, and the
    //! displayed rate must always equal the played rate (no display-only
    //! warp — xwax/Mixxx parity).

    use ringbuf::traits::{Producer as _, Split as _};
    use ringbuf::HeapRb;

    use super::*;

    const SR: f32 = 48_000.0;
    const BLOCK: usize = 512;

    fn input_with_producer() -> (TimecodeInput, ringbuf::HeapProd<f32>) {
        let rb = HeapRb::<f32>::new(48_000 * 2);
        let (tx, rx) = rb.split();
        let cfg = TimecodeInputConfig {
            confidence_threshold: 0.7,
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            amplitude_threshold: 0.001,
            hold_until_calibrated: false,
            ..TimecodeInputConfig::default()
        };
        (TimecodeInput::new(rx, cfg), tx)
    }

    /// Drive `secs` of carrier at `rate` through the production path;
    /// returns the mean drive()-consumed rate over the last quarter.
    fn run(
        input: &mut TimecodeInput,
        tx: &mut ringbuf::HeapProd<f32>,
        gen: &mut dub_timecode::signal::Generator,
        rate: f64,
        secs: f64,
    ) -> f64 {
        let mut sig = vec![0.0_f32; BLOCK * 2];
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let blocks = (secs * f64::from(SR) / BLOCK as f64) as usize;
        let (mut sum, mut n) = (0.0, 0usize);
        for b in 0..blocks {
            gen.render(&mut sig, rate, 0.4);
            assert_eq!(tx.push_slice(&sig), sig.len());
            let _ = input.drive();
            if b > blocks * 3 / 4 {
                if let Some(out) = input.last_output() {
                    sum += out.rate;
                    n += 1;
                }
            }
        }
        #[allow(clippy::cast_precision_loss)]
        let mean = sum / n as f64;
        mean
    }

    #[test]
    fn zero_anchor_pins_the_detent_to_exactly_unity() {
        // A deck whose 0 detent truly runs +0.2 % fast. After the
        // session-start calibration (whitening install arms the zero
        // capture; ~3.6 s of confident carrier measures it), the
        // consumed rate must read exactly 1.0.
        let (mut input, mut tx) = input_with_producer();
        let mut gen = dub_timecode::signal::Generator::new(Format::SeratoCv02, SR);
        input.begin_calibration(4_800); // short capture for the test
        let _ = run(&mut input, &mut tx, &mut gen, 1.002, 6.0);
        assert!(input.is_calibrated(), "whitening should have installed");
        assert!(
            input.anchors().zero_learned(),
            "zero anchor should be learned"
        );
        let mean = run(&mut input, &mut tx, &mut gen, 1.002, 1.0);
        assert!(
            (mean - 1.0).abs() < 5e-4,
            "detent must read unity, got {mean}"
        );
        // Fine moves survive: +0.1 % off the detent reads ~+0.1 %.
        let mean = run(&mut input, &mut tx, &mut gen, 1.003, 1.0);
        assert!((mean - 1.001).abs() < 5e-4, "fine move distorted: {mean}");
    }

    /// Rig, 2026-11-11: auto-calibration ran on a stopped stylus — hum
    /// on one channel, almost nothing on the other — and installed a
    /// [5.0 / 0.71] whitening; the deck played robotic until a manual
    /// recalibrate. Only a turning carrier may be measured: half a
    /// second of lopsided hum first, then the record, must calibrate
    /// on the record.
    #[test]
    fn calibration_measures_the_turning_record_not_a_stopped_stylus() {
        let (mut input, mut tx) = input_with_producer();
        input.begin_calibration(4_800);
        let mut hum = vec![0.0_f32; BLOCK * 2];
        // Half a second of 512-frame blocks at 48 kHz.
        #[allow(clippy::cast_precision_loss)]
        for b in 0..47 {
            for (i, frame) in hum.chunks_exact_mut(2).enumerate() {
                let t = (b * BLOCK + i) as f32 / SR;
                let s = (2.0 * std::f32::consts::PI * 50.0 * t).sin();
                frame[0] = 0.05 * s;
                frame[1] = 0.002 * s;
            }
            assert_eq!(tx.push_slice(&hum), hum.len());
            let _ = input.drive();
        }
        assert!(
            !input.is_calibrated(),
            "calibrated on a stopped stylus: {:?}",
            input.installed_whitening().0
        );
        let mut gen = dub_timecode::signal::Generator::new(Format::SeratoCv02, SR);
        let _ = run(&mut input, &mut tx, &mut gen, 1.0, 1.0);
        assert!(input.is_calibrated(), "the record never calibrated");
        let w = input.installed_whitening().0;
        let ratio = w[0][0].abs().max(w[1][1].abs()) / w[0][0].abs().min(w[1][1].abs());
        assert!(
            ratio < 1.5,
            "lopsided whitening from a balanced record: {w:?}"
        );
    }

    /// Rig, 2026-11-11: deck A's second channel came in 33× down — a
    /// cartridge / cable fault — and the calibration whitened it back up,
    /// noise and all: robotic sound, pitch reading −44 %. A pair that far
    /// apart is refused and the weak channel named; once the pair is
    /// healthy again it calibrates and the warning clears.
    #[test]
    fn a_failing_channel_is_refused_and_named_not_whitened() {
        let (mut input, mut tx) = input_with_producer();
        let mut gen = dub_timecode::signal::Generator::new(Format::SeratoCv02, SR);
        input.begin_calibration(4_800);
        let mut sig = vec![0.0_f32; BLOCK * 2];
        // 0.5 s of carrier with the second channel 30 dB down.
        for _ in 0..47 {
            gen.render(&mut sig, 1.0, 0.4);
            for frame in sig.chunks_exact_mut(2) {
                frame[1] *= 0.03;
            }
            assert_eq!(tx.push_slice(&sig), sig.len());
            let _ = input.drive();
        }
        assert!(!input.is_calibrated(), "whitened a failing channel");
        assert_eq!(
            input.weak_channel(),
            2,
            "the second channel is the weak one"
        );

        input.begin_calibration(4_800);
        let _ = run(&mut input, &mut tx, &mut gen, 1.0, 0.5);
        assert!(input.is_calibrated(), "a healthy pair did not calibrate");
        assert_eq!(input.weak_channel(), 0, "the warning outlived the fault");
    }

    /// A capture that never sees a turning carrier gives up after
    /// `CAL_TIMEOUT_SECS` instead of sitting at CALIBRATING for good.
    #[test]
    fn a_capture_with_no_turning_carrier_times_out() {
        let (mut input, mut tx) = input_with_producer();
        input.begin_calibration(4_800);
        let silence = vec![0.0_f32; BLOCK * 2];
        // 9 s: still waiting.
        for _ in 0..844 {
            assert_eq!(tx.push_slice(&silence), silence.len());
            let _ = input.drive();
        }
        assert!(input.is_calibrating(), "gave up before the timeout");
        // Past 10 s: dropped, still uncalibrated.
        for _ in 0..140 {
            assert_eq!(tx.push_slice(&silence), silence.len());
            let _ = input.drive();
        }
        assert!(!input.is_calibrating(), "a stuck capture never timed out");
        assert!(!input.is_calibrated());
    }

    /// SL 3, 2026-11-22: for half a second, a second after the stream
    /// opened, the input stepped in phase at every device buffer and
    /// the deck read up to 1 % fast. That landed inside the zero
    /// capture and the deck read 0.085 % low all session.
    #[test]
    fn a_burst_inside_the_zero_capture_does_not_move_the_zero() {
        let (mut input, mut tx) = input_with_producer();
        let mut gen = dub_timecode::signal::Generator::new(Format::SeratoCv02, SR);
        input.begin_calibration(4_800);
        let _ = run(&mut input, &mut tx, &mut gen, 1.0005, 1.0);
        let _ = run(&mut input, &mut tx, &mut gen, 1.0105, 0.6);
        let _ = run(&mut input, &mut tx, &mut gen, 1.0005, 6.0);
        assert!(input.anchors().zero_learned(), "the zero was never learned");
        let mean = run(&mut input, &mut tx, &mut gen, 1.0005, 2.0);
        assert!(
            (mean - 1.0).abs() < 1e-4,
            "the burst is in the zero: detent reads {mean}"
        );
    }

    #[test]
    fn a_platter_that_never_rests_gets_no_zero() {
        let (mut input, mut tx) = input_with_producer();
        let mut gen = dub_timecode::signal::Generator::new(Format::SeratoCv02, SR);
        input.begin_calibration(4_800);
        for i in 0..40 {
            let rate = if i % 2 == 0 { 0.997 } else { 1.003 };
            let _ = run(&mut input, &mut tx, &mut gen, rate, 0.5);
        }
        let _ = run(&mut input, &mut tx, &mut gen, 1.002, 6.0);
        assert!(
            !input.anchors().zero_learned(),
            "a zero was taken from a platter being pushed about"
        );
    }

    #[test]
    fn zero_anchor_guard_refuses_a_deliberate_pitch_setting() {
        // Calibrating with the fader at +3 %: the capture completes
        // but the guard refuses the anchor — the deliberate setting
        // keeps reading ~+3 %, never nulled. Calibrate-at-any-pitch
        // survives.
        let (mut input, mut tx) = input_with_producer();
        let mut gen = dub_timecode::signal::Generator::new(Format::SeratoCv02, SR);
        input.begin_calibration(4_800);
        let _ = run(&mut input, &mut tx, &mut gen, 1.03, 6.0);
        assert!(input.is_calibrated());
        assert!(
            !input.anchors().zero_learned(),
            "guard must refuse a +3 % 'zero'"
        );
        let mean = run(&mut input, &mut tx, &mut gen, 1.03, 1.0);
        assert!((mean - 1.03).abs() < 1e-3, "rate was warped: {mean}");
    }

    #[test]
    fn display_rate_always_equals_the_played_rate() {
        // xwax/Mixxx parity, and the regression guard for the removed
        // ±8 display warp: at a deliberate +7 % hold (no calibration,
        // so the zero anchor is identity), the rate must read ~+7 % AND
        // the displayed rate must equal the played rate. A display-only
        // pitch warp — the thing that made two decks shown the same BPM
        // run at different speeds — would split these apart.
        let (mut input, mut tx) = input_with_producer();
        let mut gen = dub_timecode::signal::Generator::new(Format::SeratoCv02, SR);
        let mean = run(&mut input, &mut tx, &mut gen, 1.07, 6.0);
        assert!(
            (mean - 1.07).abs() < 1e-3,
            "deliberate +7 % was warped: {mean}"
        );
        let disp = input.last_display_rate();
        assert!(
            (disp - mean).abs() < 5e-4,
            "display must equal playback (no display-only warp), got {disp} vs {mean}"
        );
    }
}

#[cfg(test)]
mod vinyl_detection_tests {
    //! Calibration names the control record and its speed through the
    //! real ringbuf → decoder → drive() path, then reads it at unity.

    use dub_timecode::signal::Generator;
    use ringbuf::traits::{Producer as _, Split as _};
    use ringbuf::HeapRb;

    use super::*;

    const SR: f32 = 48_000.0;
    const BLOCK: usize = 512;

    fn detecting_input() -> (TimecodeInput, ringbuf::HeapProd<f32>) {
        let (tx, rx) = HeapRb::<f32>::new(48_000 * 2).split();
        let cfg = TimecodeInputConfig {
            detect_vinyl: true,
            confidence_threshold: 0.7,
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            amplitude_threshold: 0.001,
            hold_until_calibrated: false,
            ..TimecodeInputConfig::default()
        };
        (TimecodeInput::new(rx, cfg), tx)
    }

    /// A record of `format`, its position code on when it has one. At
    /// depth 0.15 the code biases the read rate +0.02 %; at 0.4 it would
    /// be +0.2–0.5 %, far beyond any real pressing.
    fn record(format: Format) -> Generator {
        let mut gen = Generator::new(format, SR);
        gen.enable_absolute(format, 0.15);
        gen
    }

    /// Play `secs` at `pitch` (1.0 = the detent) and return the mean rate
    /// the deck was driven at over the last half second.
    fn play(
        input: &mut TimecodeInput,
        tx: &mut ringbuf::HeapProd<f32>,
        gen: &mut Generator,
        speed: PlatterSpeed,
        pitch: f64,
        secs: f64,
    ) -> f64 {
        let mut sig = vec![0.0_f32; BLOCK * 2];
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let blocks = (secs * f64::from(SR) / BLOCK as f64) as usize;
        let (mut sum, mut n) = (0.0, 0.0);
        for b in 0..blocks {
            gen.render(&mut sig, speed.factor() * pitch, 0.4);
            assert_eq!(tx.push_slice(&sig), sig.len());
            let _ = input.drive();
            if b + 47 >= blocks {
                if let Some(out) = input.last_output() {
                    sum += out.rate;
                    n += 1.0;
                }
            }
        }
        sum / n
    }

    /// `gen` through a pair wired like `fault`, for `secs`; the mean rate
    /// over the last quarter second.
    fn play_wired(
        input: &mut TimecodeInput,
        tx: &mut ringbuf::HeapProd<f32>,
        gen: &mut Generator,
        fault: fn(f32, f32) -> (f32, f32),
        rate: f64,
        secs: f64,
    ) -> f64 {
        let mut sig = vec![0.0_f32; BLOCK * 2];
        #[allow(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            clippy::cast_precision_loss
        )]
        let blocks = (secs * f64::from(SR) / BLOCK as f64) as usize;
        let (mut sum, mut n) = (0.0, 0.0);
        for b in 0..blocks {
            gen.render(&mut sig, rate, 0.4);
            for frame in sig.chunks_exact_mut(2) {
                (frame[0], frame[1]) = fault(frame[0], frame[1]);
            }
            assert_eq!(tx.push_slice(&sig), sig.len());
            let _ = input.drive();
            if b + 47 >= blocks {
                if let Some(out) = input.last_output() {
                    sum += out.rate;
                    n += 1.0;
                }
            }
        }
        sum / n
    }

    const SWAPPED: fn(f32, f32) -> (f32, f32) = |l, r| (r, l);
    const LEFT_REVERSED: fn(f32, f32) -> (f32, f32) = |l, r| (-l, r);
    const RIGHT_REVERSED: fn(f32, f32) -> (f32, f32) = |l, r| (l, -r);

    #[test]
    fn a_miswired_deck_plays_forward_and_says_what_is_wrong() {
        for format in [Format::SeratoCv02, Format::TraktorMk1, Format::TraktorMk2] {
            for (fault, named) in [
                (SWAPPED, WiringReport::SidesSwapped),
                (LEFT_REVERSED, WiringReport::OneSideReversed),
                (RIGHT_REVERSED, WiringReport::OneSideReversed),
            ] {
                let (mut input, mut tx) = detecting_input();
                let mut gen = record(format);
                input.begin_calibration(24_000);
                let rate = play_wired(&mut input, &mut tx, &mut gen, fault, 1.02, 5.0);
                assert!((rate - 1.02).abs() < 0.003, "{format:?} reads {rate}");
                assert_eq!(input.vinyl().map(|v| v.format), Some(format));
                assert!(input.is_calibrated());
                // MK2 has no code to tell the faults apart by.
                let coded = format != Format::TraktorMk2;
                assert_eq!(input.position_code(), coded, "{format:?}");
                if coded {
                    // The generator's bit sits a little off a real
                    // record's, near enough to tell the two faults apart
                    // but not a left from a right.
                    assert_ne!(input.wiring(), WiringReport::Fine, "{format:?} {named:?}");
                } else {
                    assert_eq!(input.wiring(), WiringReport::Either);
                }
            }
        }
    }

    #[test]
    fn cables_put_right_are_read_right_at_the_next_calibration() {
        let (mut input, mut tx) = detecting_input();
        let mut gen = record(Format::SeratoCv02);
        input.begin_calibration(24_000);
        play_wired(&mut input, &mut tx, &mut gen, SWAPPED, 1.0, 4.0);
        assert_ne!(input.wiring(), WiringReport::Fine);

        let right: fn(f32, f32) -> (f32, f32) = |l, r| (l, r);
        play_wired(&mut input, &mut tx, &mut gen, right, 1.0, 0.5);
        input.begin_calibration(24_000);
        let rate = play_wired(&mut input, &mut tx, &mut gen, right, 1.0, 4.0);
        assert!((rate - 1.0).abs() < 0.003, "reads {rate}");
        assert_eq!(input.wiring(), WiringReport::Fine);
    }

    /// Serato's code can't tell the two apart; Traktor's can.
    #[test]
    fn a_traktor_record_turning_backward_is_not_taken_for_crossed_cables() {
        let (mut input, mut tx) = detecting_input();
        let mut gen = record(Format::TraktorMk1);
        gen.skip_cycles(60_000);
        input.begin_calibration(24_000);
        let rate = play(
            &mut input,
            &mut tx,
            &mut gen,
            PlatterSpeed::Rpm33,
            -1.0,
            4.0,
        );
        assert!(rate < 0.0, "reads {rate}");
        assert_eq!(input.vinyl(), None, "named going backward");
        let rate = play(&mut input, &mut tx, &mut gen, PlatterSpeed::Rpm33, 1.0, 4.0);
        assert!((rate - 1.0).abs() < 0.003, "reads {rate}");
        assert_eq!(input.wiring(), WiringReport::Fine);
        assert_eq!(input.vinyl().map(|v| v.format), Some(Format::TraktorMk1));
    }

    #[test]
    fn every_record_at_either_speed_is_named_and_plays_at_unity() {
        for format in [Format::SeratoCv02, Format::TraktorMk1, Format::TraktorMk2] {
            for speed in [PlatterSpeed::Rpm33, PlatterSpeed::Rpm45] {
                let (mut input, mut tx) = detecting_input();
                let mut gen = record(format);
                input.begin_calibration(4_800);
                assert!(input.is_detecting_vinyl());
                assert_eq!(input.vinyl(), None, "named before it listened");
                let rate = play(&mut input, &mut tx, &mut gen, speed, 1.0, 6.0);
                let found = Detection { format, speed };
                assert_eq!(input.vinyl(), Some(found));
                assert_eq!(
                    input.position_code(),
                    format.lfsr_taps().is_some(),
                    "{found:?}: position code"
                );
                assert!(input.is_calibrated(), "{found:?} never calibrated");
                assert!((rate - 1.0).abs() < 1e-3, "{found:?} plays at {rate}");
            }
        }
    }

    #[test]
    fn a_fader_off_the_detent_is_named_and_plays_its_pitch() {
        // MK1 at 45 pulled 6 % down sits nearer MK2's 33⅓ carrier than
        // its own; the position code names it.
        let (mut input, mut tx) = detecting_input();
        let mut gen = record(Format::TraktorMk1);
        input.begin_calibration(4_800);
        let rate = play(
            &mut input,
            &mut tx,
            &mut gen,
            PlatterSpeed::Rpm45,
            0.94,
            6.0,
        );
        let found = Detection {
            format: Format::TraktorMk1,
            speed: PlatterSpeed::Rpm45,
        };
        assert_eq!(input.vinyl(), Some(found));
        assert!((rate - 0.94).abs() < 1e-3, "plays at {rate}");
    }

    #[test]
    fn recalibrating_the_same_record_changes_nothing_that_plays() {
        let (mut input, mut tx) = detecting_input();
        let mut gen = record(Format::SeratoCv02);
        input.begin_calibration(4_800);
        play(&mut input, &mut tx, &mut gen, PlatterSpeed::Rpm33, 1.0, 3.0);
        let seq = input.vinyl_seq();
        input.begin_calibration(4_800);
        let rate = play(&mut input, &mut tx, &mut gen, PlatterSpeed::Rpm33, 1.0, 3.0);
        assert_eq!(input.vinyl_seq(), seq, "the same record was re-adopted");
        assert!((rate - 1.0).abs() < 1e-3, "plays at {rate}");
    }

    #[test]
    fn a_new_record_is_named_on_recalibration() {
        let (mut input, mut tx) = detecting_input();
        let mut serato = record(Format::SeratoCv02);
        input.begin_calibration(4_800);
        play(
            &mut input,
            &mut tx,
            &mut serato,
            PlatterSpeed::Rpm33,
            1.0,
            3.0,
        );
        let seq = input.vinyl_seq();
        let mut traktor = record(Format::TraktorMk1);
        input.begin_calibration(4_800);
        let rate = play(
            &mut input,
            &mut tx,
            &mut traktor,
            PlatterSpeed::Rpm45,
            1.0,
            6.0,
        );
        assert_eq!(
            input.vinyl(),
            Some(Detection {
                format: Format::TraktorMk1,
                speed: PlatterSpeed::Rpm45,
            })
        );
        assert_ne!(input.vinyl_seq(), seq);
        assert!((rate - 1.0).abs() < 1e-3, "plays at {rate}");
    }

    /// A deck that detects, counting a synthesised carrier or not.
    fn phase_input(count: bool) -> (TimecodeInput, ringbuf::HeapProd<f32>) {
        let (tx, rx) = HeapRb::<f32>::new(48_000 * 2).split();
        let cfg = TimecodeInputConfig {
            detect_vinyl: true,
            count_synthetic: count,
            confidence_threshold: 0.7,
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            amplitude_threshold: 0.001,
            hold_until_calibrated: false,
            ..TimecodeInputConfig::default()
        };
        (TimecodeInput::new(rx, cfg), tx)
    }

    #[test]
    fn a_flat_codeless_carrier_is_named_phase_and_counted_only_when_asked() {
        // MWM Phase in its Traktor mode: a flat 2.5 kHz tone, no code.
        for count in [false, true] {
            let (mut input, mut tx) = phase_input(count);
            let mut gen = Generator::new(Format::TraktorMk2, SR);
            input.begin_calibration(4_800);
            play(&mut input, &mut tx, &mut gen, PlatterSpeed::Rpm33, 1.0, 3.0);
            assert!(input.synthetic(), "Phase not named");
            assert!(!input.position_code());
            assert_eq!(input.counting(), count, "counting with the switch {count}");
            let counted = input.last_output().and_then(|o| o.abs_position_frames);
            assert_eq!(counted.is_some(), count);
        }
        // Turned on while the deck already reads Phase: it counts at once.
        let (mut input, mut tx) = phase_input(false);
        let mut gen = Generator::new(Format::TraktorMk2, SR);
        input.begin_calibration(4_800);
        play(&mut input, &mut tx, &mut gen, PlatterSpeed::Rpm33, 1.0, 3.0);
        input.set_count_synthetic(true);
        assert!(input.counting());
        input.set_count_synthetic(false);
        assert!(!input.counting());
    }

    /// Phase in its Serato mode: a flat 1 kHz, 0.564 % fast. Named Phase,
    /// it plays and counts at the record's own speed. A coded Serato record
    /// turning that fast is the DJ's pitch, and plays as it turns.
    #[test]
    fn phase_in_serato_mode_plays_and_counts_at_the_records_speed() {
        let fast = PHASE_SERATO_MODE_FAST;
        for count in [false, true] {
            let (mut input, mut tx) = phase_input(count);
            let mut gen = Generator::new(Format::SeratoCv02, SR);
            input.begin_calibration(4_800);
            play(
                &mut input,
                &mut tx,
                &mut gen,
                PlatterSpeed::Rpm33,
                fast,
                3.0,
            );
            assert!(input.synthetic(), "Phase in Serato mode not named");
            let start = input.last_output().and_then(|o| o.abs_position_frames);
            let rate = play(
                &mut input,
                &mut tx,
                &mut gen,
                PlatterSpeed::Rpm33,
                fast,
                2.0,
            );
            assert!((rate - 1.0).abs() < 3e-4, "plays at {rate}");
            if count {
                let end = input.last_output().and_then(|o| o.abs_position_frames);
                let (Some(start), Some(end)) = (start, end) else {
                    panic!("not counting");
                };
                #[allow(clippy::cast_precision_loss)]
                let played = (2.0 * f64::from(SR) / BLOCK as f64).floor() * BLOCK as f64;
                let off_ms = (end - start - played) / f64::from(SR) * 1000.0;
                assert!(
                    off_ms.abs() < 1.0,
                    "the count is {off_ms:+.2} ms off after 2 s"
                );
            }
        }
        let (mut input, mut tx) = detecting_input();
        let mut gen = record(Format::SeratoCv02);
        input.begin_calibration(4_800);
        let rate = play(
            &mut input,
            &mut tx,
            &mut gen,
            PlatterSpeed::Rpm33,
            fast,
            3.0,
        );
        assert!(!input.synthetic(), "a coded record named Phase");
        assert!(
            (rate - fast).abs() < 3e-4,
            "a record at +0.56 % plays at {rate}"
        );
    }

    #[test]
    fn a_record_is_never_taken_for_phase() {
        // A coded record (Serato), and a codeless carrier with a vinyl's
        // noise and a cartridge's wobble on its level.
        let (mut input, mut tx) = phase_input(true);
        let mut gen = record(Format::SeratoCv02);
        input.begin_calibration(4_800);
        play(&mut input, &mut tx, &mut gen, PlatterSpeed::Rpm33, 1.0, 3.0);
        assert!(!input.synthetic(), "a coded record named Phase");
        assert!(!input.counting());

        let (mut input, mut tx) = phase_input(true);
        let mut gen = Generator::new(Format::TraktorMk2, SR);
        input.begin_calibration(4_800);
        let mut sig = vec![0.0_f32; BLOCK * 2];
        let mut noise = 0x2468_ace1_u32;
        #[allow(clippy::cast_precision_loss)]
        for b in 0..282 {
            // 0.55 Hz wobble of ±2 % on the level, as a turn of a warped
            // record gives, and surface noise 40 dB down.
            let t = (b * BLOCK) as f64 / f64::from(SR);
            #[allow(clippy::cast_possible_truncation)]
            let level = (0.33 * (1.0 + 0.02 * (std::f64::consts::TAU * 0.55 * t).sin())) as f32;
            gen.render(&mut sig, 1.0, level);
            for s in &mut sig {
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                #[allow(clippy::cast_possible_truncation)]
                let n = (f64::from(noise >> 8) / f64::from(1u32 << 24) - 0.5) as f32;
                *s += n * 0.0066;
            }
            assert_eq!(tx.push_slice(&sig), sig.len());
            let _ = input.drive();
        }
        assert_eq!(
            input.vinyl().map(|d| d.format),
            Some(Format::TraktorMk2),
            "the record was not named"
        );
        assert!(!input.synthetic(), "a wobbly, noisy record named Phase");
    }

    #[test]
    fn without_detection_the_attach_names_the_record() {
        let (_tx, rx) = HeapRb::<f32>::new(64).split();
        let input = TimecodeInput::new(rx, TimecodeInputConfig::default());
        assert_eq!(
            input.vinyl(),
            Some(Detection {
                format: Format::SeratoCv02,
                speed: PlatterSpeed::Rpm33,
            })
        );
        assert!(input.spares.is_empty(), "built decoders it never uses");
    }

    #[test]
    fn detection_runs_allocation_free() {
        let (mut input, mut tx) = detecting_input();
        let mut gen = record(Format::TraktorMk1);
        // Two seconds rendered up front: the probe, the swap to MK1 at
        // 45 and the start of whitening all happen inside the window.
        let mut sig = vec![0.0_f32; 188 * BLOCK * 2];
        gen.render(&mut sig, PlatterSpeed::Rpm45.factor(), 0.4);
        input.begin_calibration(4_800);
        assert_no_alloc::assert_no_alloc(|| {
            for block in sig.chunks_exact(BLOCK * 2) {
                let _ = tx.push_slice(block);
                let _ = input.drive();
            }
        });
        assert_eq!(
            input.vinyl().map(|d| d.speed),
            Some(PlatterSpeed::Rpm45),
            "the window did not cover the detection"
        );
    }
}

#[cfg(test)]
mod stall_resync_tests {
    //! A render-thread stall lets the input IOProc bank a backlog in the
    //! ring. `drive()` must resync to the record's current position in
    //! one step instead of letting the banked latency persist.

    use ringbuf::traits::{Producer as _, Split as _};
    use ringbuf::HeapRb;

    use super::*;

    fn input_with_producer() -> (TimecodeInput, ringbuf::HeapProd<f32>) {
        let rb = HeapRb::<f32>::new(48_000 * 2);
        let (tx, rx) = rb.split();
        (TimecodeInput::new(rx, TimecodeInputConfig::default()), tx)
    }

    #[test]
    fn a_stall_backlog_resyncs_in_one_block() {
        let (mut input, mut tx) = input_with_producer();

        // Bank ~0.4 s of backlog — far past the resync ceiling.
        let backlog_frames = 20_000;
        let sig = vec![0.2_f32; backlog_frames * 2];
        assert_eq!(tx.push_slice(&sig), sig.len());
        assert_eq!(input.available(), backlog_frames * 2);

        let _ = input.drive();

        // One drive() must drop the fill to at most the ceiling, not
        // leave the whole backlog banked as latency.
        let ceiling_samples = TC_RESYNC_CEILING_FRAMES * 2;
        assert!(
            input.available() <= ceiling_samples,
            "banked backlog not resynced: {} samples still queued (ceiling {ceiling_samples})",
            input.available()
        );
    }

    #[test]
    fn a_modest_fill_is_not_skipped() {
        let (mut input, mut tx) = input_with_producer();

        // A fill under the ceiling must pass through untouched.
        let frames = 512;
        let sig = vec![0.2_f32; frames * 2];
        assert_eq!(tx.push_slice(&sig), sig.len());

        let _ = input.drive();

        // The whole modest fill was consumed by the normal pop, and none
        // of it was skipped away first.
        assert_eq!(
            input.last_popped_frames(),
            frames,
            "a sub-ceiling fill must be popped in full, not skipped"
        );
    }
}
