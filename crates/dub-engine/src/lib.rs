//! Dub audio engine — core types, decks, and RT-safety primitives.
//!
//! See PRD §4 for the design principles. The audio thread is sacred:
//! no allocation, no locks, no syscalls inside the render callback.
//!
//! M1 ships:
//!
//! - [`RealtimeContext`] — a lifetime-bounded token type that gates which
//!   APIs may be called inside a render callback.
//! - [`Deck`] — a single deck that plays a [`dub_io::Track`] forward or
//!   backward at any rate, with linear interpolation. Forward and backward
//!   share one code path (PRD §4.4).
//! - [`Engine`] — a 2-deck mixing engine, routing each deck's render into
//!   a single stereo output bus.
//!
//! Everything substantive (graph wiring, transport, FX) lands in subsequent
//! milestones.

#![forbid(unsafe_code)]
#![warn(missing_docs)]
#![warn(clippy::pedantic)]
#![allow(clippy::module_name_repetitions)]
// Apple/vendor product names ("CoreAudio", "AudioUnit") are not Rust symbols;
// clippy::doc_markdown is wrong to demand backticks in prose.
#![allow(clippy::doc_markdown)]

mod command;
mod connection;
mod deck;
pub mod declick;
mod desk;
mod display_rate;
mod drift;
mod dub_rig;
mod follow;
mod handle;
mod jog;
mod looping;
mod platter;
/// PRD §7.2 Quick Scratch: a sampler slot on the deck, and the way back.
pub mod quick_scratch;
#[cfg(test)]
mod real_vinyl_tests;
pub mod realtime;
/// M17 §7.1 one-shot sampler voices.
pub mod sampler;
/// The dub siren's bank: five held tones, a snare and a laser (PRD §6.3).
pub mod siren_bank;
pub mod stand_in;
pub mod steady;
pub mod thru;
pub mod timecode;

pub use command::Command;
pub use deck::{
    Deck, DeckSharedState, LoopState, PublishState, VINYL_SERATO, VINYL_TRAKTOR_MK1,
    VINYL_TRAKTOR_MK2, VINYL_UNKNOWN,
};
pub use dub_rig::{RigBox, RigChange, RigMove, RigShared, RigSnapshot, RigSource};
pub use handle::{
    CommandError, DeckCommand, DeckSnapshot, EngineHandle, LiveTapConsumers,
    ThruAttachWithBpmError, ThruAttachWithPeaksError, ThruAttachWithTelemetryError, ThruTapHandles,
    ThruTaps, BPM_TEE_RING_CAPACITY_SECS, PEAKS_TAP_RING_CAPACITY_SECS,
    RECORD_TAP_RING_CAPACITY_SECS,
};
pub use looping::{reverse_loop_region, wrap_into};
pub use realtime::{RealtimeContext, RtError};
pub use siren_bank::{
    siren_echo_beats, siren_shot, siren_shot_name, SirenShot, SirenVoiceId, SIREN_BANK,
    SIREN_BANK_COUNT, SIREN_SNARE_DEFAULT,
};
pub use thru::{ThruAttachError, ThruInputConfig, ThruSource};
pub use timecode::{
    AttachError as TimecodeAttachError, LiftIntent, LiftPolicy, TimecodeInput, TimecodeInputConfig,
    WiringReport, DEFAULT_AMPLITUDE_THRESHOLD, DEFAULT_CONFIDENCE_THRESHOLD,
    DEFAULT_DISENGAGE_THRESHOLD, DEFAULT_STICKY_BLOCKS_TO_DISENGAGE,
};

pub use dub_timecode::{SourceClass, SourceClassifier};
// M14 — re-exported so the FFI (and other consumers) can name the key-lock
// backend selector without depending on `dub-stretch` directly.
pub use dub_stretch::StretchBackend;

/// Library version reported by the crate.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Number of decks in v1 (PRD §3 / §6).
pub const DECK_COUNT: usize = 2;

/// Frames per slice when rendering the siren through its onboard echo. The
/// siren scratch is sized to this; larger render blocks are processed in
/// consecutive slices so any block size is handled allocation-free.
const SIREN_CHUNK: usize = 1024;

/// The routing test tone (Preferences ▸ Audio, CLICK): long enough for a
/// mixer channel's meter to light and be seen, short enough to be a pip.
const TEST_TONE_SECS: f32 = 0.25;
/// 1 kHz: the line-up tone, and audible on any monitor.
const TEST_TONE_HZ: f32 = 1_000.0;
/// −12 dBFS: clear on a channel meter, nowhere near the ceiling.
const TEST_TONE_LEVEL: f32 = 0.25;
/// Fades in and out, so it is a tone and not two clicks.
const TEST_TONE_FADE_SECS: f32 = 0.005;

/// The siren bus's trim: −3 dB, so the bank sits at −17 LUFS, a little
/// under the −14 LUFS tracks rather than level with them. On the big
/// system it read too loud against the music (Daniel, 2026-11-28). Applied
/// before the volume knob and the limiter, so every shot and every
/// setting moves together.
const SIREN_BUS_TRIM: f32 = 0.708;

/// Where the siren bus starts to bend (linear, ≈ −4.4 dBFS) and the most
/// it can reach (≈ −1 dBFS). The siren is added on top of a track already
/// near full scale; pushed — Expert volume 2, feedback past
/// self-oscillation, a bubbled shot — it reached +5 dBFS on its own.
const SIREN_LIMIT_KNEE: f32 = 0.6;
const SIREN_LIMIT_CEILING: f32 = 0.891;

/// The siren bus's soft limiter: untouched below the knee, a `tanh`
/// (Padé) curve from there to the ceiling it never passes. Per sample,
/// no state, RT-safe.
#[inline]
fn siren_limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= SIREN_LIMIT_KNEE {
        return x;
    }
    let range = SIREN_LIMIT_CEILING - SIREN_LIMIT_KNEE;
    let y = ((a - SIREN_LIMIT_KNEE) / range).min(3.0);
    let bent = y * (27.0 + y * y) / (27.0 + 9.0 * y * y);
    (SIREN_LIMIT_KNEE + range * bent).copysign(x)
}

/// How long the siren's level takes to follow the DUB knob, as a time
/// constant: too short to hear as a fade, too long to hear as a tick.
const SIREN_VOLUME_GLIDE_SECS: f32 = 0.005;

fn siren_volume_glide(sample_rate: f32) -> f32 {
    1.0 - (-1.0 / (SIREN_VOLUME_GLIDE_SECS * sample_rate.max(1.0))).exp()
}

/// `frames` at `speed` × the native rate (`0.65` = slower = longer).
fn scale_frames(frames: u32, speed: f32) -> u32 {
    if frames == 0 {
        return 0;
    }
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let scaled = (frames as f32 / speed.max(0.05)).round().max(1.0) as u32;
    scaled
}

/// What a deck's output is sourced from, selected explicitly by the
/// user via the deck-header three-way switch (PRD §5.1.1). There is no
/// automatic source detection — exactly one mode is active per deck and
/// it only changes when the operator clicks the switch (or presses an
/// equivalent transport control).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlMode {
    /// The deck plays its loaded file on its own clock. A timecode
    /// input, if attached, is still decoded for telemetry + calibration
    /// but does **not** drive the deck. Switching here *from* Timecode
    /// keeps the deck's current (last platter) rate so the music neither
    /// stalls nor jumps; switching here from Thru lands at unity, paused.
    Internal,
    /// The deck is driven by the control vinyl (decoded rate applied to
    /// the loaded file, relative mode). When the carrier stops the deck
    /// holds its position — it never auto-falls-back to internal play.
    Timecode,
    /// The deck passes the live record on the platter straight through
    /// to its output (PRD §1: real records are first-class). The loaded
    /// file, if any, does not advance. Backed by the always-attached
    /// timecode input's raw samples (see
    /// [`crate::TimecodeInput::render_passthrough_mono_into`]).
    Thru,
    /// The deck is the **DUB FX rig**, not a turntable (PRD §6.3): four
    /// effect boxes on the record the other deck plays, or on this deck's
    /// own input, with their sound on this deck's channel. No track plays.
    /// See the `dub_rig` module.
    Fx,
}

impl ControlMode {
    /// Whether a deck in this mode may be lent to another deck's tune while
    /// Quick Scratch is on (PRD §7.2). On THRU and DUB FX the deck carries
    /// live sound that its transport knows nothing about.
    #[must_use]
    pub const fn hosts_a_double(self) -> bool {
        matches!(self, Self::Internal | Self::Timecode)
    }

    /// The mode as the telemetry publishes it: 0 Internal · 1 Timecode ·
    /// 2 Thru · 3 Fx — the FFI's `DeckTelemetry.control_mode`.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Internal => 0,
            Self::Timecode => 1,
            Self::Thru => 2,
            Self::Fx => 3,
        }
    }
}

/// Input frames captured for a channel-whitening calibration (~1 s at
/// 48 kHz). One clean spin is plenty to measure the cartridge ellipse.
const CALIBRATION_FRAMES: usize = 48_000;

/// Groove-continuity healing time constant (PRD §5.4.3): the heal takes
/// out this share of the drift per second of locked play, so a residual
/// decays to nothing instead of stopping at a deadband. A 1 ms residual
/// is pulled in at 0.2 %, far under any pitch a listener hears. The 4 ms
/// deadband this replaced (2026-11-24) left the sticker resting up to
/// 4 ms off the groove after every scratch.
const DRIFT_HEAL_TAU_SECS: f64 = 0.5;
/// Maximum heal slew, as a fraction of real time per block (≈ a rate
/// trim). 1 % is below the pitch JND for almost all material and heals
/// a typical post-scratch residue (10–50 ms) in 1–5 s. The heal is
/// re-measured every locked block; it is never applied as a step — a
/// step was audible as the track "jumping a little forward" at the
/// first re-lock after a scratch.
const DRIFT_HEAL_SLEW_MAX: f64 = 0.01;
/// Record speeds a pitch fader reaches. Outside them a hand is moving
/// the record — a scratch, a cue, a spin back — and what comes out is a
/// scratch, not a tune at a pitch: the 1 % that protects a playing tune
/// protects nothing there.
const DRIFT_HEAL_PLAYING_RATES: std::ops::RangeInclusive<f64> = 0.5..=1.5;
/// The heal's share of the record's own motion while a hand moves it:
/// up to this much of the stroke is the track catching the record up.
/// Scaled by the speed, so a record held still is never crept along.
const DRIFT_HEAL_HAND_SHARE: f64 = 0.2;
/// The heal's time constant under the hand. A turnaround's 6 ms is gone
/// 100 ms into the next stroke.
const DRIFT_HEAL_HAND_TAU_SECS: f64 = 0.04;

/// Record speeds the pitch readout reads: what a fader reaches, ±50 % on
/// the widest of them. Past it a hand is on the record, or there is no
/// record moving at all — a stopped platter's mains hum decodes as a
/// carrier at a twentieth of the speed, and PITCH blinked −95.5 % on
/// every stopped deck through the first set (2026-11-28). The readout
/// holds what the fader last said.
const DISPLAY_PITCH_RATES: std::ops::RangeInclusive<f64> = 0.5..=1.5;

/// How far before its start a track loads onto a record that is already
/// turning: the time a hand takes from the laptop to the platter. Silence
/// plays through it and the strip shows the start coming; a stopped record
/// loads at the start. Was 2 s (Daniel, 2026-11-29); halved to 1 s
/// (Daniel, 2026-12-05) — two seconds left too long a wait for the 1.
const LOAD_LEAD_SECS: f64 = 1.0;

/// Per-deck output routing for [`Engine::render_routed`].
///
/// Each entry is an `Option<u32>` naming the *first* (0-based) output
/// channel for that deck:
///
/// - `None`  — the deck is not routed; its audio is dropped this block.
/// - `Some(c)` — the deck's stereo pair is added into channels
///   `c, c+1` of the multi-channel output buffer.
///
/// Two decks with the same `Some(c)` *sum* into the same channel pair
/// (= M4 internal mixer). Two decks with non-overlapping `Some(c)`
/// values are isolated (= M5.5 external-mixer routing — deck A on
/// physical mixer's channel 1, deck B on channel 2, etc.). The
/// internal-mixer behaviour is therefore not a special case in the
/// engine: it's just the routing
/// `[Some(0), Some(0)]` over a 2-channel buffer, which is what
/// [`Engine::render`] produces for backward compatibility.
pub type OutputRouting = [Option<u32>; DECK_COUNT];

/// Internal-mixer routing: both decks summed into channels 0+1 of a
/// 2-channel buffer. This is what [`Engine::render`] produces.
pub const INTERNAL_MIXER_ROUTING: OutputRouting = [Some(0), Some(0)];

/// The FX channel's input meter (F-38 stage 3), one per deck.
///
/// A moving-coil VU: the RMS integrates over ~300 ms, so a needle drawn
/// from it moves the way a real one does; the peak jumps to any new
/// maximum and falls back at ~20 dB/s, so a clip shows for long enough
/// to be seen. Everything here is a multiply-add per block — RT-safe —
/// and the published values are linear, post-trim.
#[derive(Debug, Clone, Copy, Default)]
struct InputMeter {
    mean_sq: f32,
    peak: f32,
}

impl InputMeter {
    /// The VU integration time.
    const RMS_SECS: f32 = 0.3;
    /// Peak fall, in dB per second.
    const PEAK_FALL_DB_PER_SEC: f32 = 20.0;

    /// Fold one block in. `level.frames` is how much input there was —
    /// zero on an underrun, which decays the meter rather than freezing it.
    fn feed(
        &mut self,
        level: crate::timecode::PassthroughLevel,
        block_frames: usize,
        sample_rate: f32,
    ) {
        #[allow(clippy::cast_precision_loss)]
        let dt = block_frames as f32 / sample_rate;
        let block_mean_sq = if level.frames > 0 {
            #[allow(clippy::cast_precision_loss)]
            let n = level.frames as f32;
            level.sum_sq / n
        } else {
            0.0
        };
        let a = (dt / Self::RMS_SECS).min(1.0);
        self.mean_sq += (block_mean_sq - self.mean_sq) * a;
        // 10^(-dB/20) per block, as a linear-per-second fall applied once.
        let fall = 1.0 - Self::PEAK_FALL_DB_PER_SEC / 8.686 * dt;
        self.peak = level.peak.max(self.peak * fall.max(0.0));
        if self.peak < 1e-6 {
            self.peak = 0.0;
        }
    }

    fn rms(self) -> f32 {
        self.mean_sq.max(0.0).sqrt()
    }
}

/// Top-level engine. Sits between the platform audio I/O and the audio graph.
///
/// Holds [`DECK_COUNT`] decks. The render method drains the command queue
/// (M2), zeros the output buffer, renders each deck additively into it,
/// and returns. CoreAudio (M1.4) calls this once per audio block from the
/// IO proc.
///
/// When constructed via [`Engine::new_with_handle`] the engine also owns
/// the producer end of the trash channel: any `Arc<Track>` swapped off a
/// deck (M3) is bounced back to the main thread for disposal there. The
/// audio thread *never* drops `Arc<Track>` (which would call `dealloc`,
/// a syscall, on a real-time thread).
pub struct Engine {
    sample_rate: f32,
    block_size: usize,
    decks: [Deck; DECK_COUNT],
    /// A controller in the place of turntables and mixer (PRD §5.6).
    stand_in: Option<Box<stand_in::StandIn>>,
    /// Per deck, on its way out: a sample over a loud record is more than
    /// the interface has.
    overload: [dub_dsp::Overload; DECK_COUNT],
    /// Engine-wide master gain applied after the deck sum in the debug
    /// internal mixer (M4). `1.0` is unity. PRD §5.3: external-mixer mode
    /// (M5+) bypasses the master since each deck would route to its own
    /// physical output pair raw — for now the engine has only one summed
    /// output bus, so the master always applies.
    master_gain: f32,
    /// Optional consumer end of the UI → engine command channel. `None`
    /// for offline/test engines built via [`Engine::new`]; populated by
    /// [`Engine::new_with_handle`].
    cmd_rx: Option<ringbuf::HeapCons<Command>>,
    /// Producer end of the audio → main trash channel. `None` for
    /// offline/test engines.
    trash_tx: Option<ringbuf::HeapProd<std::sync::Arc<dub_io::Track>>>,
    /// Atomic counter incremented every time the trash channel was full
    /// when an old `Arc<Track>` needed to go back. Surfaced to the UI
    /// via [`EngineHandle::trash_overflow_count`].
    trash_overflow: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// Producer end of the M5.4.5 timecode-input trash channel. `None`
    /// for offline/test engines (built via [`Self::new`]). Used when
    /// `Command::AttachTimecodeInput` lands on a slot that was already
    /// filled — the displaced [`TimecodeInput`] is sent here for
    /// disposal on the main thread.
    trash_tx_timecode: Option<ringbuf::HeapProd<Box<TimecodeInput>>>,
    /// Atomic counter incremented every time the timecode-input trash
    /// channel was full when an old [`TimecodeInput`] needed to go
    /// back. Surfaced to the UI via
    /// [`EngineHandle::timecode_trash_overflow_count`].
    trash_overflow_timecode: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// Producer end of the M7 thru-source trash channel. `None` for
    /// offline/test engines. Used when `Command::AttachThruSource`
    /// lands on a slot that was already filled — the displaced
    /// [`ThruSource`] is sent here for main-thread disposal.
    trash_tx_thru: Option<ringbuf::HeapProd<Box<ThruSource>>>,
    /// Atomic counter incremented every time the thru-source trash
    /// channel was full when an old [`ThruSource`] needed to go back.
    /// Surfaced to the UI via [`EngineHandle::thru_trash_overflow_count`].
    trash_overflow_thru: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// Per-deck timecode input. `None` means the deck runs free under
    /// normal command/handle control; `Some` means the deck's transport
    /// is driven by the decoded carrier each block (M5.3). One slot per
    /// deck so M5+ external-mixer routing can mix-and-match (deck A on
    /// timecode, deck B on file playback, or vice versa).
    timecode_inputs: [Option<TimecodeInput>; DECK_COUNT],
    /// Per-deck Thru source (M7). When `Some`, the deck's own
    /// transport+source state is bypassed entirely and the Thru source
    /// owns the deck's output channels for this block — engine reads
    /// from the input ringbuf and writes additively into the routed
    /// output channels at the deck's gain. When `None`, the deck
    /// renders normally (file playback or timecode-driven; the M0-M6
    /// path).
    ///
    /// Thru and Track are mutually exclusive per deck within one
    /// engine lifetime: a real record on the platter is the source,
    /// not a loaded file underneath. FX engagement (M15+) does not
    /// flip this slot — FX modules will live inside the per-deck
    /// signal chain and own their own bypass semantics. See
    /// `crate::thru` module docs.
    thru_sources: [Option<ThruSource>; DECK_COUNT],

    /// Per-deck M10.6b Panic-Play state. See
    /// [`PanicPlayState`] for the field semantics. Defaults to
    /// disengaged at engine construction.
    panic_play_states: [PanicPlayState; DECK_COUNT],

    /// Per-deck rev-locked wobble canceller over the decoded timecode
    /// rate, for the **pitch / live-BPM display only** (see
    /// [`display_rate`]): subtracts once-per-rev eccentricity/warp
    /// wobble so the readout sits steady *and* fine pitch moves show
    /// within ~0.5 s. Reset while not cleanly locked so the next clean
    /// block snaps instead of slewing.
    tc_display_rate: [display_rate::DisplayRateFilter; DECK_COUNT],
    /// Per-deck sticker-drift monitor (see [`drift`]): measures how far
    /// the relative-mode playhead has slid against the absolute groove
    /// position. Diagnostic only — never feeds back into transport.
    tc_drift: [drift::DriftMonitor; DECK_COUNT],
    /// Per-deck easing of the playhead onto the record (see [`follow`]).
    tc_follow: [follow::Follow; DECK_COUNT],
    /// The last [`timecode::TimecodeInput::vinyl_seq`] each deck saw. A
    /// change means calibration named a different record or speed, and
    /// the wobble fit and sticker monitor start over on it.
    tc_vinyl_seq: [u32; DECK_COUNT],
    /// Whether each deck followed a counted carrier (MWM Phase) last block.
    /// When that changes the groove the sticker monitor reads changes
    /// source, so it re-anchors.
    tc_counting: [bool; DECK_COUNT],
    /// The last value [`Self::tc_display_rate`] produced under clean
    /// lock — held frozen through lifts/dropouts so a flick doesn't
    /// drag the readout toward 0 / −100 %. Display-only; playback uses
    /// the raw smoothed rate in the position seqlock.
    tc_display_value: [f64; DECK_COUNT],
    /// The speed INT plays each deck at, settled when it takes over. A
    /// scrub of the waveform leaves the deck's own rate elsewhere, and ▶
    /// goes back to this one.
    int_rate: [f64; DECK_COUNT],
    /// How each deck's transport is currently driven (Internal vs
    /// Timecode). The user sets this on the deck-header INT·TC·THRU switch
    /// (PRD §5.1.1); the current build has no auto source-detection, so the
    /// `source_classifier` below is telemetry-only and never moves it.
    control_mode: [ControlMode; DECK_COUNT],
    /// Set when the user has pinned `control_mode` via the deck-header
    /// switch. The deferred auto-detect path (PRD §5.1.1) would consult this
    /// before changing the mode; until it lands, the classifier never
    /// overrides the user's choice regardless of this flag.
    control_override: [bool; DECK_COUNT],
    /// Per-deck timecode-vs-record classifier (off the lift path).
    source_classifier: [SourceClassifier; DECK_COUNT],
    /// Per-deck echo-out FX (M15, PRD §6.3). Sits on the deck's output bus
    /// after the deck/Thru render writes its dry stereo pair; engaged via
    /// the command channel. Each holds a pre-allocated delay ring sized at
    /// engine construction — RT-safe to drive every block. Lives engine-side
    /// (not on [`Deck`]) because the FX operates on the per-deck output bus
    /// and applies uniformly to file, timecode, and Thru decks (PRD §5.3).
    echo: [dub_dsp::EchoOut; DECK_COUNT],
    /// The beat line, in its deck's track frames, that each echo's capture
    /// is waiting to pass (`NaN` once passed, or with no grid).
    echo_beat_line: [f64; DECK_COUNT],
    /// What each echo follows once its beat is in.
    echo_follow: [EchoFollow; DECK_COUNT],
    /// Per-deck dub-siren synth (M16, PRD §6.3). A *generator* summed onto the
    /// deck's output bus **after** the echo, so it sounds with or without a
    /// track and is never swallowed by echo-out's dry-mute. Each holds its
    /// pre-allocated wavetables + slap-back ring (sized at construction) —
    /// RT-safe every block. Engaged via the command channel.
    /// Per-deck generic [`dub_dsp::SirenVoice`] — the **Benidub DS01E**
    /// analog voice (fired from `benidub_patches` for the bank's Sine shot).
    siren: [dub_dsp::SirenVoice; DECK_COUNT],
    /// The held siren (the bank's first five keys), and the key that has it:
    /// one voice, so the last press wins and only that key's release stops it.
    box_siren: [dub_dsp::BoxSiren; DECK_COUNT],
    box_siren_key: [u8; DECK_COUNT],
    /// The bank's snare and laser. `siren_snare` is the drum the snare key
    /// plays, the same on every deck.
    dub_snare: [dub_dsp::DubSnare; DECK_COUNT],
    siren_snare: u8,
    laser: [dub_dsp::Laser; DECK_COUNT],
    /// Per-deck faithful SN76477 chip voice (M16). No key plays it now.
    sn76477: [dub_dsp::Sn76477; DECK_COUNT],
    /// SN76477 chip preset bank, resolved off-RT at construction;
    /// `DeckFireSirenPreset` copies the one the shot names.
    sn76477_presets: [dub_dsp::Sn76477Patch; dub_dsp::SN76477_PRESET_COUNT],
    /// Per-deck faithful HK628 chip voice (M16) — the digital toy-IC
    /// sounds. No key plays it now.
    hk628: [dub_dsp::Hk628; DECK_COUNT],
    /// Per deck, the DUB FX rig (PRD §6.3): what the deck is while it is on
    /// [`ControlMode::Fx`]. Moved by [`Command::Rig`].
    rigs: [dub_rig::DubRig; DECK_COUNT],
    /// What the screen reads of the rigs, and the sound their strips draw.
    rig_shared: [std::sync::Arc<RigShared>; DECK_COUNT],
    rig_strip: [Option<ringbuf::HeapProd<f32>>; DECK_COUNT],
    /// Per-deck input meter state for a Thru / FX deck: a VU-ballistic
    /// mean square (300 ms) and a peak that holds and falls. Pure
    /// arithmetic per block; published through the deck's atomics.
    input_meter: [InputMeter; DECK_COUNT],
    /// The same meter per input channel, left and right — the THRU deck's
    /// pair of meters.
    input_meter_lr: [[InputMeter; 2]; DECK_COUNT],
    /// Per-deck output meter: the held peak of what leaves each deck's
    /// pair, after everything (`meter_output`).
    output_meter: [InputMeter; DECK_COUNT],
    /// Frames of the routing test tone still to play on each deck's pair
    /// (`DeckTestTone`); 0 when silent.
    test_tone_left: [u32; DECK_COUNT],
    /// Per-deck dub-siren **onboard echo** (a PT2399 model). The
    /// siren is a self-contained instrument: its voices render into a scratch,
    /// pass through this echo, get the siren volume, and sum onto the bus
    /// after everything else, so no music FX touch it. `siren_echo_active`
    /// skips it (siren plays dry) when the echo is off.
    siren_echo: [dub_dsp::Pt2399; DECK_COUNT],
    siren_echo_active: [bool; DECK_COUNT],
    /// Per-deck siren output level, default unity, and where it is on its
    /// way there: the DUB knob moves it while a key is held, and set in one
    /// sample every notch of the knob ticked.
    siren_volume: [f32; DECK_COUNT],
    siren_volume_now: [f32; DECK_COUNT],
    /// Per-sample share of the way left that `siren_volume_now` covers.
    siren_volume_glide: f32,
    /// The echo time the DUB knob (or Expert TIME) last set, ms; 0 until
    /// set. What the echo goes back to when a shot is not beat-matched.
    siren_echo_knob_ms: [f32; DECK_COUNT],
    /// The beat the last press asked the echo to match, ms; 0 = none, the
    /// knob's own time. Turning the knob picks another length on that beat.
    siren_echo_beat_ms: [f32; DECK_COUNT],
    /// The DUB knob's "slower and deeper" (chip-clock speed), applied to
    /// every voice when it fires — it used to reach only the HK628 shots.
    siren_speed: [f32; DECK_COUNT],
    /// Benidub DS01E MODE patches, resolved off-RT at construction (the
    /// resolve calls `exp`/`powf`). Firing the bank's Sine shot copies one,
    /// applies the deck's PITCH/RATE/TRIGGER, and engages the generic
    /// [`dub_dsp::SirenVoice`] (`self.siren`).
    benidub_patches: [dub_dsp::SirenPatch; dub_dsp::BENIDUB_PRESET_COUNT],
    /// Per-deck DS01E PITCH (base-freq multiplier), RATE (LFO Hz) and TRIGGER
    /// (continuous = latched sustain). Applied to the MODE patch at fire time.
    ds01e_pitch: [f32; DECK_COUNT],
    ds01e_rate: [f32; DECK_COUNT],
    ds01e_continuous: [bool; DECK_COUNT],
    /// Pre-allocated mono-pair scratch the siren voices render into before the
    /// echo, processed in [`SIREN_CHUNK`]-frame slices so any block size is
    /// handled without allocation.
    siren_scratch: Box<[f32]>,
    /// M17 §7.1 one-shot sampler voices. Engine-wide rather than
    /// per-deck: a voice chooses which deck bus it sums onto, so the
    /// same rack serves both.
    samplers: [crate::sampler::SamplerVoice; crate::sampler::SAMPLER_SLOTS],
    /// The sampler's level over the running block, start and end, and where
    /// its knob is.
    sampler_level: [f32; 2],
    sampler_level_to: f32,
    /// Where the voices publish playing / progress for the UI poll,
    /// once per block after they render.
    sampler_shared: std::sync::Arc<crate::sampler::SamplerSharedState>,
    /// PRD §7.2 Quick Scratch: per deck, the track parked while a
    /// sampler slot is on the deck. `None` when the deck plays its own.
    quick_scratch: [Option<crate::quick_scratch::ParkedTrack>; DECK_COUNT],
    /// PRD §7.2: a deck hosting a doubled tune was put on its internal
    /// clock so the tune keeps the originating platter's pitch and needs
    /// no record spinning. This is the mode it had before, given back on
    /// its next load — not on release, when the crossfader is still on
    /// it. A switch the DJ flips themselves clears it: their choice wins.
    double_host_prior_mode: [Option<ControlMode>; DECK_COUNT],
    /// Whether each turntable counts as playing, for Quick Scratch.
    turning: [crate::quick_scratch::Turning; DECK_COUNT],
}

/// Per-deck Panic-Play state machine (M10.6b, PRD §6.1.2). Owned
/// engine-side, not by the deck or the policy, because the state
/// straddles both: it decides whether to *ignore* what the policy
/// reports, and it owns the held rate that drives the deck while
/// the policy is being ignored.
///
/// `Copy` POD so the engine can index it without any heap activity.
#[derive(Debug, Clone, Copy, Default)]
struct PanicPlayState {
    /// `true` while Panic-Play is engaged on this deck. While
    /// `true`, `apply_timecode_intents` ignores `DropoutHoldRate`
    /// intents (no pause-on-dropout) and uses `Locked` intents
    /// only as the auto-cancel signal.
    engaged: bool,
    /// The held rate captured at the moment Panic-Play engaged.
    /// Set once on `engage_panic_play`; persisted for diagnostic
    /// surfaces (M10.6c plans to show "TC · HOLD @ N.NN×" on the
    /// deck-header source pill) and for any future re-assertion
    /// path (if a stale `DeckSetRate` arrives mid-panic, we may
    /// want to snap back to this value). Currently read only by
    /// the engine's tests; the field exists ahead of M10.6c.
    /// Always `> 0` because the panic engage path normalises any
    /// near-zero or negative last-known rate to a positive forward
    /// rate (PRD §6.1.2: "runs the audio track forward").
    #[allow(dead_code)]
    held_rate: f64,
    /// M11d.5: `true` when the user explicitly engaged panic via
    /// the FFI / UI (`EngineHandle::panic_play` ⇢
    /// `Command::DeckPanicPlay`). The auto-engage path from
    /// `DropoutHoldRate` (PRD §5.4.2 Repeat / §6.1.2) leaves this
    /// `false` so the next clean `Locked` block still auto-cancels
    /// — that's the canonical "carrier came back, hand transport
    /// to platter" behaviour and shouldn't change.
    ///
    /// When `true`, the panic-branch's `Locked`-handler debounces its
    /// hand-back: it stays in internal play until the carrier has been
    /// solidly re-locked for [`PANIC_RELOCK_BLOCKS_TO_HANDBACK`]
    /// consecutive blocks, then yields the deck back to the timecode
    /// driver (the operator dropped the control record back on). The
    /// debounce window is the pre-alpha dogfooding guard: without it,
    /// any signal on the input (noise, mic bleed, line-in from the next
    /// room) could cancel panic the moment the user pressed Play with
    /// no record down, and the deck would follow nonsense rates — the
    /// user reported this as "deck A play still doesn't work in
    /// Performance mode". An explicit `cancel_panic_play` still exits
    /// immediately regardless of the carrier.
    user_initiated: bool,
    /// Consecutive `Locked` blocks observed while panic is engaged.
    /// Used to debounce the hand-back from internal (Panic) Play to
    /// timecode control: a user-initiated panic only yields the deck
    /// back to the platter once the carrier has been solidly locked
    /// for [`PANIC_RELOCK_BLOCKS_TO_HANDBACK`] consecutive blocks, so
    /// stray input noise / cross-deck bleed can't pull the deck out of
    /// internal play. Reset to 0 on engage and on every carrier-absent
    /// (`DropoutHoldRate`) block.
    relock_blocks: u16,
}

/// Consecutive clean-`Locked` blocks required before a *user-initiated*
/// internal (Panic) Play hands control back to the timecode driver
/// (PRD §6.1.2). Sized to a few tens of milliseconds at typical block
/// rates: long enough to reject transient noise / dust-tick locks, short
/// enough that dropping the control record back on resumes timecode
/// control with no perceptible lag.
const PANIC_RELOCK_BLOCKS_TO_HANDBACK: u16 = 6;

impl PanicPlayState {
    /// Normalise a candidate "last known velocity" into a sane held
    /// rate per PRD §6.1.2. The PRD requires forward playback even
    /// if the DJ was reversing (a panicked backspin should not keep
    /// rewinding indefinitely); below a small floor we fall back to
    /// unity forward so silent / DC inputs don't strand the deck.
    fn normalise_held_rate(candidate: f64) -> f64 {
        let abs = candidate.abs();
        if abs.is_finite() && abs >= 0.05 {
            abs
        } else {
            1.0
        }
    }
}

/// What one deck's echo-out follows: see [`Command::DeckEchoFollow`].
#[derive(Debug, Clone, Copy)]
struct EchoFollow {
    master: Option<usize>,
    beat_track_frames: f64,
    period_track_frames: f64,
    room_period_secs: f64,
}

impl EchoFollow {
    const NONE: Self = Self {
        master: None,
        beat_track_frames: f64::NAN,
        period_track_frames: f64::NAN,
        room_period_secs: f64::NAN,
    };
}

impl Engine {
    /// Where each deck's playhead starts this block and how fast it moves,
    /// for a deck playing a track: an echo following another deck reads its
    /// beat from these, before that deck's own render moves it on.
    fn playheads(&self) -> [Option<(f64, f64)>; DECK_COUNT] {
        std::array::from_fn(|i| {
            let deck = &self.decks[i];
            let plays_a_track = self.thru_sources[i].is_none()
                && !matches!(self.control_mode[i], ControlMode::Thru | ControlMode::Fx)
                && deck.is_playing();
            plays_a_track
                .then(|| {
                    deck.playhead_increment(self.sample_rate)
                        .map(|inc| (deck.position_frames(), inc))
                })
                .flatten()
        })
    }

    /// Feed deck `idx`'s echo-out for this block, after the deck has
    /// rendered and before the echo runs: during the capture, where the
    /// deck's beat line passed; once the beat is in, where the master's
    /// beats fall (or its tempo alone, or nothing). `heads` are the decks'
    /// playheads and speeds at the block's start. RT-safe: arithmetic.
    fn drive_echo(&mut self, idx: usize, heads: &[Option<(f64, f64)>; DECK_COUNT], frames: usize) {
        let line = self.echo_beat_line[idx];
        if line.is_finite() {
            if let Some((start, _)) = heads[idx] {
                let end = self.decks[idx].position_frames();
                if end > start && line > start && line <= end {
                    #[allow(
                        clippy::cast_possible_truncation,
                        clippy::cast_sign_loss,
                        clippy::cast_precision_loss
                    )]
                    let at = ((line - start) / (end - start) * frames as f64) as usize;
                    self.echo[idx].mark_beat(at.min(frames.saturating_sub(1)));
                    self.echo_beat_line[idx] = f64::NAN;
                }
            }
            if self.echo[idx].state() == dub_dsp::EchoState::Engaged {
                self.echo_beat_line[idx] = f64::NAN;
            }
        }
        let follow = self.echo_follow[idx];
        let on_the_grid = follow.master.and_then(|m| heads[m]).and_then(|(pos, inc)| {
            let (beat, period) = (follow.beat_track_frames, follow.period_track_frames);
            (inc > 1e-6 && beat.is_finite() && period.is_finite() && period > 0.0).then(|| {
                let next = beat + ((pos - beat) / period).ceil() * period;
                (period / inc, Some((next - pos) / inc))
            })
        });
        let room = (follow.room_period_secs.is_finite() && follow.room_period_secs > 0.0)
            .then(|| (follow.room_period_secs * f64::from(self.sample_rate), None));
        self.echo[idx].follow(on_the_grid.or(room));
    }

    /// Create a new engine without a control channel. Suitable for
    /// offline rendering, golden tests, or any single-threaded use where
    /// the caller drives state directly via [`Engine::deck_mut`].
    ///
    /// **Not the audio thread.** Allocations occur.
    #[must_use]
    pub fn new(sample_rate: f32, block_size: usize) -> Self {
        let envelope = declick::DeclickEnvelope::new(sample_rate, declick::DEFAULT_DECLICK_MS);
        let decks = std::array::from_fn(|_| Deck::new(envelope.clone(), sample_rate));
        drop(envelope);
        Self {
            sample_rate,
            block_size,
            decks,
            stand_in: None,
            overload: std::array::from_fn(|_| dub_dsp::Overload::new(sample_rate)),
            master_gain: 1.0,
            cmd_rx: None,
            trash_tx: None,
            trash_overflow: None,
            trash_tx_timecode: None,
            trash_overflow_timecode: None,
            trash_tx_thru: None,
            trash_overflow_thru: None,
            timecode_inputs: std::array::from_fn(|_| None),
            thru_sources: std::array::from_fn(|_| None),
            panic_play_states: [PanicPlayState::default(); DECK_COUNT],
            tc_display_rate: [display_rate::DisplayRateFilter::new(); DECK_COUNT],
            tc_drift: [drift::DriftMonitor::new(); DECK_COUNT],
            tc_follow: [follow::Follow::default(); DECK_COUNT],
            tc_vinyl_seq: [0; DECK_COUNT],
            tc_counting: [false; DECK_COUNT],
            tc_display_value: [1.0; DECK_COUNT],
            int_rate: [1.0; DECK_COUNT],
            control_mode: [ControlMode::Timecode; DECK_COUNT],
            control_override: [false; DECK_COUNT],
            source_classifier: std::array::from_fn(|_| SourceClassifier::new()),
            echo: std::array::from_fn(|_| dub_dsp::EchoOut::new(sample_rate)),
            echo_beat_line: [f64::NAN; DECK_COUNT],
            echo_follow: [EchoFollow::NONE; DECK_COUNT],
            siren: std::array::from_fn(|_| dub_dsp::SirenVoice::new(sample_rate)),
            box_siren: std::array::from_fn(|_| dub_dsp::BoxSiren::new(sample_rate)),
            box_siren_key: [0; DECK_COUNT],
            dub_snare: std::array::from_fn(|_| dub_dsp::DubSnare::new(sample_rate)),
            #[allow(clippy::cast_possible_truncation)]
            siren_snare: SIREN_SNARE_DEFAULT as u8,
            laser: std::array::from_fn(|_| dub_dsp::Laser::new(sample_rate)),
            sn76477: std::array::from_fn(|_| dub_dsp::Sn76477::new(sample_rate)),
            sn76477_presets: std::array::from_fn(|i| dub_dsp::sn76477_preset(i, sample_rate)),
            hk628: std::array::from_fn(|_| dub_dsp::Hk628::new(sample_rate)),
            rigs: std::array::from_fn(|_| dub_rig::DubRig::new(sample_rate)),
            rig_shared: std::array::from_fn(|_| std::sync::Arc::default()),
            rig_strip: [None, None],
            input_meter: [InputMeter::default(); DECK_COUNT],
            input_meter_lr: [[InputMeter::default(); 2]; DECK_COUNT],
            output_meter: [InputMeter::default(); DECK_COUNT],
            test_tone_left: [0; DECK_COUNT],
            siren_echo: std::array::from_fn(|_| dub_dsp::Pt2399::new(sample_rate)),
            siren_echo_active: [false; DECK_COUNT],
            siren_volume: [1.0; DECK_COUNT],
            siren_volume_now: [1.0; DECK_COUNT],
            siren_volume_glide: siren_volume_glide(sample_rate),
            siren_echo_knob_ms: [0.0; DECK_COUNT],
            siren_echo_beat_ms: [0.0; DECK_COUNT],
            siren_speed: [1.0; DECK_COUNT],
            siren_scratch: vec![0.0; SIREN_CHUNK * 2].into_boxed_slice(),
            samplers: Default::default(),
            sampler_level: [1.0; 2],
            sampler_level_to: 1.0,
            sampler_shared: std::sync::Arc::default(),
            quick_scratch: std::array::from_fn(|_| None),
            double_host_prior_mode: [None; DECK_COUNT],
            turning: Default::default(),
            benidub_patches: std::array::from_fn(|i| dub_dsp::benidub_preset_patch(i, sample_rate)),
            ds01e_pitch: [1.0; DECK_COUNT],
            ds01e_rate: [0.0; DECK_COUNT],
            ds01e_continuous: [false; DECK_COUNT],
        }
    }

    /// Create a new engine paired with an [`EngineHandle`]. The handle
    /// lives on the main thread; the engine moves into the audio thread
    /// (typically via `dub_audio::AudioOutput::start`). This is the
    /// production constructor.
    ///
    /// **Not the audio thread.** Allocates the ringbufs and the per-deck
    /// shared state Arcs.
    #[must_use]
    pub fn new_with_handle(sample_rate: f32, block_size: usize) -> (Self, EngineHandle) {
        let shared: [std::sync::Arc<deck::DeckSharedState>; DECK_COUNT] =
            std::array::from_fn(|_| std::sync::Arc::new(deck::DeckSharedState::new()));
        Self::new_with_handle_using_shared(sample_rate, block_size, shared)
    }

    /// Same as [`Self::new_with_handle`] but the per-deck shared
    /// atomic state is provided by the caller (M11d.6 round 5).
    ///
    /// The FFI uses this so the `Arc<DeckSharedState>` survives
    /// `start_thru` / `stop_thru` cycles. The caller is expected
    /// to call [`crate::DeckSharedState::reset`] on each slot
    /// before passing it in, so the new engine starts from a
    /// clean baseline.
    #[must_use]
    pub fn new_with_handle_using_shared(
        sample_rate: f32,
        block_size: usize,
        shared: [std::sync::Arc<deck::DeckSharedState>; DECK_COUNT],
    ) -> (Self, EngineHandle) {
        let envelope = declick::DeclickEnvelope::new(sample_rate, declick::DEFAULT_DECLICK_MS);
        let decks: [Deck; DECK_COUNT] = std::array::from_fn(|i| {
            Deck::with_shared(envelope.clone(), shared[i].clone(), sample_rate)
        });
        drop(envelope);
        let (handle, side) = EngineHandle::new(shared, sample_rate);
        let engine = Self {
            sample_rate,
            block_size,
            decks,
            stand_in: None,
            overload: std::array::from_fn(|_| dub_dsp::Overload::new(sample_rate)),
            master_gain: 1.0,
            cmd_rx: Some(side.cmd_rx),
            trash_tx: Some(side.trash_tx),
            trash_overflow: Some(side.overflow_counter),
            trash_tx_timecode: Some(side.timecode_trash_tx),
            trash_overflow_timecode: Some(side.timecode_trash_overflow),
            trash_tx_thru: Some(side.thru_trash_tx),
            trash_overflow_thru: Some(side.thru_trash_overflow),
            timecode_inputs: std::array::from_fn(|_| None),
            thru_sources: std::array::from_fn(|_| None),
            panic_play_states: [PanicPlayState::default(); DECK_COUNT],
            tc_display_rate: [display_rate::DisplayRateFilter::new(); DECK_COUNT],
            tc_drift: [drift::DriftMonitor::new(); DECK_COUNT],
            tc_follow: [follow::Follow::default(); DECK_COUNT],
            tc_vinyl_seq: [0; DECK_COUNT],
            tc_counting: [false; DECK_COUNT],
            tc_display_value: [1.0; DECK_COUNT],
            int_rate: [1.0; DECK_COUNT],
            control_mode: [ControlMode::Timecode; DECK_COUNT],
            control_override: [false; DECK_COUNT],
            source_classifier: std::array::from_fn(|_| SourceClassifier::new()),
            echo: std::array::from_fn(|_| dub_dsp::EchoOut::new(sample_rate)),
            echo_beat_line: [f64::NAN; DECK_COUNT],
            echo_follow: [EchoFollow::NONE; DECK_COUNT],
            siren: std::array::from_fn(|_| dub_dsp::SirenVoice::new(sample_rate)),
            box_siren: std::array::from_fn(|_| dub_dsp::BoxSiren::new(sample_rate)),
            box_siren_key: [0; DECK_COUNT],
            dub_snare: std::array::from_fn(|_| dub_dsp::DubSnare::new(sample_rate)),
            #[allow(clippy::cast_possible_truncation)]
            siren_snare: SIREN_SNARE_DEFAULT as u8,
            laser: std::array::from_fn(|_| dub_dsp::Laser::new(sample_rate)),
            sn76477: std::array::from_fn(|_| dub_dsp::Sn76477::new(sample_rate)),
            sn76477_presets: std::array::from_fn(|i| dub_dsp::sn76477_preset(i, sample_rate)),
            hk628: std::array::from_fn(|_| dub_dsp::Hk628::new(sample_rate)),
            rigs: std::array::from_fn(|_| dub_rig::DubRig::new(sample_rate)),
            rig_shared: side.rig_shared,
            rig_strip: side.rig_strip.map(Some),
            input_meter: [InputMeter::default(); DECK_COUNT],
            input_meter_lr: [[InputMeter::default(); 2]; DECK_COUNT],
            output_meter: [InputMeter::default(); DECK_COUNT],
            test_tone_left: [0; DECK_COUNT],
            siren_echo: std::array::from_fn(|_| dub_dsp::Pt2399::new(sample_rate)),
            siren_echo_active: [false; DECK_COUNT],
            siren_volume: [1.0; DECK_COUNT],
            siren_volume_now: [1.0; DECK_COUNT],
            siren_volume_glide: siren_volume_glide(sample_rate),
            siren_echo_knob_ms: [0.0; DECK_COUNT],
            siren_echo_beat_ms: [0.0; DECK_COUNT],
            siren_speed: [1.0; DECK_COUNT],
            siren_scratch: vec![0.0; SIREN_CHUNK * 2].into_boxed_slice(),
            samplers: Default::default(),
            sampler_level: [1.0; 2],
            sampler_level_to: 1.0,
            sampler_shared: side.sampler_shared,
            quick_scratch: std::array::from_fn(|_| None),
            double_host_prior_mode: [None; DECK_COUNT],
            turning: Default::default(),
            benidub_patches: std::array::from_fn(|i| dub_dsp::benidub_preset_patch(i, sample_rate)),
            ds01e_pitch: [1.0; DECK_COUNT],
            ds01e_rate: [0.0; DECK_COUNT],
            ds01e_continuous: [false; DECK_COUNT],
        };
        (engine, handle)
    }

    /// Attach a timecode input to a deck. After this call, the deck's
    /// transport (rate + play/pause) is driven each render block by the
    /// decoder; commands sent through the [`EngineHandle`] still apply
    /// for non-transport state (gain, source loads), but `play`,
    /// `pause`, and `set_rate` will be overwritten by the next block's
    /// decoder output.
    ///
    /// Off-RT — call once during engine setup, before moving the engine
    /// into the [`dub_audio::AudioOutput`] callback.
    ///
    /// # Errors
    /// See [`TimecodeAttachError`] for the failure modes — bad deck
    /// index, slot already occupied, SR mismatch with the engine, or a
    /// pathological config.
    pub fn attach_timecode_input(
        &mut self,
        deck_idx: usize,
        rx: ringbuf::HeapCons<f32>,
        config: TimecodeInputConfig,
    ) -> Result<(), TimecodeAttachError> {
        if deck_idx >= DECK_COUNT {
            return Err(TimecodeAttachError::InvalidDeck {
                idx: deck_idx,
                count: DECK_COUNT,
            });
        }
        config.validate(self.sample_rate)?;
        if self.timecode_inputs[deck_idx].is_some() {
            return Err(TimecodeAttachError::AlreadyAttached { idx: deck_idx });
        }
        self.timecode_inputs[deck_idx] = Some(TimecodeInput::new(rx, config));
        Ok(())
    }

    /// Detach the timecode input from a deck (off-RT). Returns the
    /// previously-attached input so the caller can drop it on the main
    /// thread; the deck is then under handle/command control again.
    #[must_use = "the returned TimecodeInput holds a ringbuf consumer; \
                  drop it on the main thread, not the audio thread"]
    pub fn detach_timecode_input(&mut self, deck_idx: usize) -> Option<TimecodeInput> {
        if let Some(monitor) = self.tc_drift.get_mut(deck_idx) {
            monitor.reset();
        }
        self.timecode_inputs
            .get_mut(deck_idx)
            .and_then(Option::take)
    }

    /// Whether `deck_idx` is driven from a turntable input.
    #[must_use]
    pub fn has_timecode_input(&self, deck_idx: usize) -> bool {
        matches!(self.timecode_inputs.get(deck_idx), Some(Some(_)))
    }

    /// Put the turntable of `deck_idx` on a new input stream: the audio
    /// interface went and came back, and the stream it fed is dead. The
    /// deck keeps everything it knew — the record named, the calibration,
    /// THRU and its taps — and what the needle reads next is a needle
    /// drop: the track carries on from where it stopped, however far the
    /// record turned while nothing was listening.
    ///
    /// Off-RT, on an engine no callback owns.
    ///
    /// # Errors
    /// Hands `rx` back when the deck has no timecode input to put it on.
    pub fn reconnect_timecode_input(
        &mut self,
        deck_idx: usize,
        rx: ringbuf::HeapCons<f32>,
    ) -> Result<(), ringbuf::HeapCons<f32>> {
        let Some(input) = self
            .timecode_inputs
            .get_mut(deck_idx)
            .and_then(Option::as_mut)
        else {
            return Err(rx);
        };
        input.reconnect(rx);
        self.tc_drift[deck_idx].note_remap();
        self.tc_display_rate[deck_idx].reset();
        Ok(())
    }

    /// Read-only view of the most recent decoder output for a deck.
    /// Off-RT only (the audio thread mutates `last_output`); call from
    /// the main thread between blocks for UI display.
    #[must_use]
    pub fn timecode_last_output(&self, deck_idx: usize) -> Option<dub_timecode::DecodeOutput> {
        self.timecode_inputs
            .get(deck_idx)
            .and_then(|s| s.as_ref())
            .and_then(TimecodeInput::last_output)
    }

    /// Attach a Thru source to a deck (M7). After this call, the deck
    /// is in Thru mode: the deck's own [`Deck`] state (loaded track,
    /// transport) is bypassed by [`Self::render_routed`], and audio
    /// for that deck's output channels comes from the
    /// [`ThruSource`] — the ringbuf'd audio interface input, passed
    /// through unchanged at the deck's gain.
    ///
    /// Off-RT — call once during engine setup (mirroring
    /// [`Self::attach_timecode_input`]). The
    /// [`EngineHandle::attach_thru_source`] command-channel path is
    /// the production wire-up since the engine moves into the audio
    /// thread before deck attach typically happens.
    ///
    /// # Errors
    /// See [`ThruAttachError`] for the failure modes.
    pub fn attach_thru_source(
        &mut self,
        deck_idx: usize,
        rx: ringbuf::HeapCons<f32>,
        config: ThruInputConfig,
    ) -> Result<(), ThruAttachError> {
        if deck_idx >= DECK_COUNT {
            return Err(ThruAttachError::InvalidDeck {
                idx: deck_idx,
                count: DECK_COUNT,
            });
        }
        config.validate(self.sample_rate)?;
        self.thru_sources[deck_idx] = Some(ThruSource::new(rx, config));
        Ok(())
    }

    /// Detach the Thru source from a deck (off-RT). Returns the
    /// previously-attached source so the caller can drop it on the
    /// main thread — the audio thread never drops a
    /// [`ThruSource`] (it owns a `HeapCons<f32>` + a `Vec<f32>`
    /// scratch, both of which `dealloc` on drop).
    #[must_use = "the returned ThruSource holds a ringbuf consumer; \
                  drop it on the main thread, not the audio thread"]
    pub fn detach_thru_source(&mut self, deck_idx: usize) -> Option<ThruSource> {
        self.thru_sources.get_mut(deck_idx).and_then(Option::take)
    }

    /// Whether a [`ThruSource`] is currently attached on deck
    /// `deck_idx`. `false` for an out-of-range index. Off-RT
    /// diagnostic / UI probe ("is this deck routing a real record?").
    #[must_use]
    pub fn thru_attached(&self, deck_idx: usize) -> bool {
        self.thru_sources.get(deck_idx).is_some_and(Option::is_some)
    }

    /// Put the live record of `deck_idx` on a new input stream: the audio
    /// interface was opened again, and the stream it fed is dead. Whatever
    /// taps the record — its waveform, a recording — goes on in place, less
    /// what the record played while nothing was listening.
    ///
    /// Off-RT, on an engine no callback owns.
    ///
    /// # Errors
    /// Hands `rx` back when the deck has no Thru source to put it on.
    pub fn reconnect_thru_source(
        &mut self,
        deck_idx: usize,
        rx: ringbuf::HeapCons<f32>,
    ) -> Result<(), ringbuf::HeapCons<f32>> {
        match self.thru_sources.get_mut(deck_idx) {
            Some(Some(source)) => {
                source.reconnect(rx);
                Ok(())
            }
            _ => Err(rx),
        }
    }

    /// Where a deck's Thru source counts what its record tap loses, if it
    /// has one. The input opened for [`Self::reconnect_thru_source`] counts
    /// on in it.
    #[must_use]
    pub fn thru_loss_count(
        &self,
        deck_idx: usize,
    ) -> Option<std::sync::Arc<std::sync::atomic::AtomicU64>> {
        self.thru_sources
            .get(deck_idx)
            .and_then(Option::as_ref)
            .and_then(ThruSource::loss_count)
    }

    /// Number of input samples buffered on a deck's Thru source.
    /// Off-RT diagnostic ("is the IOProc keeping up?"). `None` if no
    /// Thru source is attached.
    #[must_use]
    pub fn thru_available(&self, deck_idx: usize) -> Option<usize> {
        self.thru_sources
            .get(deck_idx)
            .and_then(|s| s.as_ref())
            .map(ThruSource::available)
    }

    /// Engine-wide master gain (linear, default 1.0). Used by the debug
    /// internal mixer.
    #[must_use]
    pub fn master_gain(&self) -> f32 {
        self.master_gain
    }

    /// Set the master gain. Off-RT (called from `Engine::new_with_handle`'s
    /// owning thread, or via [`Command::SetMasterGain`] on the audio
    /// thread). Negative values invert overall phase; out-of-range values
    /// are accepted (the engine doesn't clamp — that's a UI concern).
    pub fn set_master_gain(&mut self, gain: f32) {
        self.master_gain = gain;
    }

    /// Sample rate this engine was configured for.
    #[must_use]
    pub fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Block size (frames per render call).
    #[must_use]
    pub fn block_size(&self) -> usize {
        self.block_size
    }

    /// Coherent publish clock. Audio host (CoreAudio on macOS)
    /// calls this immediately before [`Self::render`] /
    /// [`Self::render_routed`] with the engine-domain host time at
    /// which the **last frame of the block about to be rendered**
    /// will leave the DAC. Every deck's
    /// [`crate::DeckSharedState::publish_position_secs`] then uses
    /// this value as the `host_time_ns` paired with the post-
    /// render playhead, instead of capturing `host_time_ns()` at
    /// publish time and dragging the audio thread's CPU-scheduling
    /// jitter into the snapshot read.
    ///
    /// On macOS, the caller is `dub-audio::macos`. It takes
    /// `args.time_stamp.mHostTime` (mach-absolute ticks of the
    /// buffer's first frame), converts ticks → ns via
    /// `mach_timebase_info`, adds `num_frames / sample_rate` in
    /// ns to land on the buffer's last frame, and passes the
    /// result here. Engine-domain host time is
    /// `mach_continuous_time` based (the same clock backing
    /// `Instant::now`), which equals `mach_absolute_time`
    /// numerically while the machine is awake.
    ///
    /// RT-safe: one relaxed atomic store per deck. Tests,
    /// `dub-cli`, and the offline render harness do not need to
    /// call this — the default `0` override makes publish fall
    /// back to `host_time_ns()`.
    pub fn set_block_output_host_ns(&self, ns: u64) {
        for deck in &self.decks {
            deck.set_publish_host_ns_override(ns);
        }
    }

    /// Borrow a deck mutably. Caller is responsible for not invoking
    /// non-RT-safe operations from the audio thread.
    #[must_use]
    pub fn deck_mut(&mut self, idx: usize) -> &mut Deck {
        &mut self.decks[idx]
    }

    /// Borrow a deck.
    #[must_use]
    pub fn deck(&self, idx: usize) -> &Deck {
        &self.decks[idx]
    }

    /// Render one block of audio in stereo internal-mixer mode.
    ///
    /// Called from the audio thread. The [`RealtimeContext`] argument is
    /// the only way to invoke RT-safe APIs.
    ///
    /// `out` is interleaved stereo, length must be even (`2 * frames`).
    /// The buffer is **zeroed** at the start; each deck's contribution is
    /// mixed in additively (`+=`).
    ///
    /// `block_size` on the engine is a hint, not a hard constraint:
    /// CoreAudio (and other host APIs) may hand us variable buffer sizes
    /// on each callback, and we honour whatever we're given.
    ///
    /// Equivalent to `render_routed(rt, out, 2, &INTERNAL_MIXER_ROUTING)`
    /// — preserved as a top-level method so all the M0-M5 callers stay
    /// untouched.
    pub fn render(&mut self, rt: &mut RealtimeContext<'_>, out: &mut [f32]) {
        self.render_routed(rt, out, 2, &INTERNAL_MIXER_ROUTING);
    }

    /// Fold one block of a Thru / FX deck's live input into its meters —
    /// the combined one and one per channel — and publish them. RT-safe:
    /// arithmetic and relaxed stores.
    fn meter_live_input(
        &mut self,
        idx: usize,
        level: crate::timecode::PassthroughLevel,
        frames: usize,
        sr: f32,
    ) {
        self.input_meter[idx].feed(level, frames, sr);
        let meter = self.input_meter[idx];
        self.decks[idx].store_input_level(meter.rms(), meter.peak);
        for ch in 0..2 {
            self.input_meter_lr[idx][ch].feed(level.channel(ch), frames, sr);
        }
        let [l, r] = self.input_meter_lr[idx];
        self.decks[idx].store_input_channels([l.rms(), r.rms()], [l.peak, r.peak]);
    }

    /// Put a controller in the rig's place: its platters are the control
    /// records, its mixer takes the decks' four channels and gives the room
    /// and the headphones. Each deck still needs its timecode input, on
    /// [`stand_in::StandInLink::signals`], and the engine has to render to
    /// four channels with deck A on the first pair and deck B on the second.
    /// Rendered to fewer, the first pair is the room and the headphones are
    /// not heard.
    pub fn attach_stand_in(&mut self, stand_in: stand_in::StandIn) {
        self.stand_in = Some(Box::new(stand_in));
    }

    /// The controller in the rig's place, if there is one.
    #[must_use]
    pub fn stand_in(&self) -> Option<&stand_in::StandIn> {
        self.stand_in.as_deref()
    }

    /// Where the mixer of a controller's session goes on its sound card, the
    /// first two pairs until this is called. Nothing in any other session.
    /// Not while the engine renders.
    pub fn set_stand_in_outs(&mut self, outs: stand_in::DeskOuts) {
        if let Some(stand_in) = self.stand_in.as_mut() {
            stand_in.outs = outs;
        }
    }

    /// What was done on the controller since the last block, and both
    /// platters on by this one. RT-safe.
    fn turn_stand_in(&mut self, frames: usize) {
        use stand_in::Ask;
        let Some(stand_in) = self.stand_in.as_mut() else {
            return;
        };
        stand_in.begin_block();
        while let Some(ask) = self.stand_in.as_mut().and_then(|s| s.next_ask()) {
            let (Ask::Play(idx) | Ask::Cue(idx, _) | Ask::ToStart(idx)) = ask;
            let at = self.decks[idx].position_frames();
            // Off the platter PLAY is the deck's own, as it is on the screen.
            let own_clock = self.control_mode[idx] == ControlMode::Internal;
            #[allow(clippy::cast_possible_truncation)]
            let deck = idx as u8;
            match ask {
                Ask::Play(_) if own_clock => {
                    let command = if self.decks[idx].is_playing() {
                        Command::DeckPause { idx: deck }
                    } else {
                        Command::DeckPlay { idx: deck }
                    };
                    self.apply_command(command);
                }
                Ask::Play(_) => {
                    if let Some(s) = self.stand_in.as_mut() {
                        s.play(idx);
                    }
                }
                Ask::Cue(..) | Ask::ToStart(_) => {
                    let to = self.stand_in.as_mut().and_then(|s| match ask {
                        Ask::Cue(_, down) => s.cue(idx, down, at),
                        _ => Some(s.go_to_start(idx)),
                    });
                    let Some(to) = to else { continue };
                    self.decks[idx].set_playing(false);
                    self.apply_command(Command::DeckSeek {
                        idx: deck,
                        position_frames: to,
                    });
                }
            }
        }
        self.search_decks();
        let own = [0, 1].map(|i| {
            (self.control_mode[i] == ControlMode::Internal).then(|| self.decks[i].is_playing())
        });
        let at = [0, 1].map(|i| {
            self.decks[i]
                .has_track()
                .then(|| self.decks[i].position_frames())
        });
        if let Some(stand_in) = self.stand_in.as_mut() {
            stand_in.publish(own, at);
            stand_in.turn(frames);
        }
    }

    /// Take a deck through its track by as much as its wheel was turned
    /// with SHIFT held.
    fn search_decks(&mut self) {
        for idx in 0..DECK_COUNT {
            let Some(by) = self.stand_in.as_mut().and_then(|s| s.searched(idx)) else {
                continue;
            };
            let deck = &self.decks[idx];
            let Some((secs, rate, repeats)) = deck
                .source()
                .map(|t| (t.duration_seconds(), t.sample_rate(), t.repeats()))
            else {
                continue;
            };
            let rate = f64::from(rate);
            let to = deck.position_frames() / rate + by;
            let to = if repeats { to } else { to.clamp(0.0, secs) };
            self.jump(idx, to * rate, Deck::search_to_frames);
        }
    }

    /// Take deck `idx` to `frames` in its track, `how` says with which fade.
    fn jump(&mut self, idx: usize, frames: f64, how: fn(&mut Deck, f64)) {
        if let Some(d) = self.decks.get_mut(idx) {
            // The loop would fold a jump out of it straight back in. Where
            // the DJ asks to be wins.
            if d.loop_region()
                .is_some_and(|(lin, lout)| !(lin..lout).contains(&frames))
            {
                d.clear_loop();
            }
            how(d, frames);
        }
        // A deliberate jump (cue pad, overview tap): re-anchor the drift
        // monitor so healing never fights the seek.
        if let Some(m) = self.tc_drift.get_mut(idx) {
            m.note_remap();
        }
    }

    /// Hold a deck that CUE has just put on its point, and run one that has
    /// just become the copy of another.
    fn seat_decks(&mut self) {
        for idx in 0..DECK_COUNT {
            if self.control_mode[idx] == ControlMode::Timecode {
                if let Some(rate) = self.stand_in.as_mut().and_then(|s| s.runs_by_itself(idx)) {
                    self.decks[idx].run_by_itself(rate);
                    self.tc_drift[idx].note_remap();
                }
            }
            let Some(to) = self.stand_in.as_mut().and_then(|s| s.seat(idx)) else {
                continue;
            };
            if let Some(input) = self.timecode_inputs[idx].as_mut() {
                input.policy_mut().force_disengaged();
            }
            self.decks[idx].set_playing(false);
            if (self.decks[idx].position_frames() - to).abs() > 0.0 {
                self.decks[idx].set_position_frames(to);
            }
            if let Some(m) = self.tc_drift.get_mut(idx) {
                m.note_remap();
            }
        }
    }

    /// Meter what leaves deck `idx`'s pair this block — the last thing
    /// before the soundcard, master gain included (it is applied to the
    /// whole bus below). A deck in echo out whose tail has died reads
    /// nothing here while its record plays on, which is the point.
    /// RT-safe: one pass of arithmetic and two relaxed stores.
    /// Add what is left of deck `idx`'s routing test tone to its pair.
    /// RT-safe: a sine per sample, no state but the countdown.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn render_test_tone(
        &mut self,
        idx: usize,
        out: &mut [f32],
        num_channels: usize,
        first_us: usize,
    ) {
        if self.test_tone_left[idx] == 0 {
            return;
        }
        let sr = self.sample_rate;
        let total = (TEST_TONE_SECS * sr) as u32;
        let fade = TEST_TONE_FADE_SECS * sr;
        for frame in out.chunks_exact_mut(num_channels) {
            let left = self.test_tone_left[idx];
            if left == 0 {
                break;
            }
            let t = (total - left) as f32;
            let env = (t / fade).min(left as f32 / fade).min(1.0);
            let s = (std::f32::consts::TAU * TEST_TONE_HZ * t / sr).sin() * TEST_TONE_LEVEL * env;
            frame[first_us] += s;
            frame[first_us + 1] += s;
            self.test_tone_left[idx] = left - 1;
        }
    }

    /// The deck whose record feeds deck `fx`'s DUB FX rig, when `fx` is on
    /// DUB FX and the other deck is one that plays and has somewhere to
    /// play to.
    fn rig_record(&self, fx: usize, routing: &OutputRouting) -> Option<usize> {
        let record = 1 - fx;
        let is_fx = |i: usize| self.control_mode[i] == ControlMode::Fx;
        (is_fx(fx) && !is_fx(record) && routing[fx].is_some() && routing[record].is_some())
            .then_some(record)
    }

    /// Deck `fx`'s DUB FX rig for this block: the siren and the samples the
    /// DJ sent to it, then the four boxes on the record at channel `record`
    /// (or on the deck's own input), onto the deck's pair at `first`. Runs
    /// once the record has rendered and before that deck's own siren, which
    /// is not the music. RT-safe.
    fn run_rig(
        &mut self,
        fx: usize,
        record: Option<usize>,
        out: &mut [f32],
        num_channels: usize,
        first: usize,
        heads: &[Option<(f64, f64)>; DECK_COUNT],
    ) {
        self.render_siren_into(fx, out, num_channels, first);
        self.render_samplers_into(fx, out, num_channels, first);
        let strip = &mut self.rig_strip[fx];
        let level = self.rigs[fx].run(
            dub_rig::Patch {
                out,
                stride: num_channels,
                record,
                fx: first,
                input: self.timecode_inputs[fx]
                    .as_ref()
                    .filter(|_| self.stand_in.is_none()),
                trim: self.decks[fx].gain(),
                head: heads[1 - fx],
            },
            |heard| {
                use ringbuf::traits::Producer;
                if let Some(tx) = strip {
                    let _ = tx.push_slice(heard);
                }
            },
        );
        self.rigs[fx].publish(&self.rig_shared[fx]);
        self.meter_live_input(fx, level, out.len() / num_channels, self.sample_rate);
        self.render_test_tone(fx, out, num_channels, first);
        self.meter_output(fx, out, num_channels, first);
    }

    fn meter_output(&mut self, idx: usize, out: &[f32], num_channels: usize, first_us: usize) {
        let mut level = crate::timecode::PassthroughLevel::default();
        for frame in out.chunks_exact(num_channels) {
            let l = frame[first_us] * self.master_gain;
            let r = frame[first_us + 1] * self.master_gain;
            level.peak = level.peak.max(l.abs()).max(r.abs());
            level.sum_sq += (l * l + r * r) * 0.5;
            level.frames += 1;
        }
        let frames = level.frames;
        self.output_meter[idx].feed(level, frames, self.sample_rate);
        self.decks[idx].store_output(self.output_meter[idx].peak, true);
    }

    /// A deck under timecode: meter and scope its control record for the
    /// signal panel, so a dead side or a squashed carrier shows without
    /// opening Preferences. Internal play is not listening to the record,
    /// so it reads nothing. RT-safe: arithmetic and relaxed stores.
    fn meter_timecode_input(&mut self, idx: usize, frames: usize, sr: f32) {
        let Some(level) = self.timecode_inputs[idx]
            .as_ref()
            .map(crate::timecode::TimecodeInput::input_level)
        else {
            return;
        };
        self.meter_live_input(idx, level, frames, sr);
        if let Some(input) = self.timecode_inputs[idx].as_ref() {
            self.decks[idx].store_scope(input.last_block());
        }
    }

    /// Render one block with per-deck routing onto an N-channel output
    /// buffer.
    ///
    /// `num_channels` is the device's output channel count (2 for the
    /// debug stereo path, 4 / 6 / … for external-mixer routing on
    /// multi-channel hardware). `out` is interleaved across all N
    /// channels, length must be a multiple of `num_channels`.
    ///
    /// `routing[deck_idx]` controls where each deck's stereo output
    /// lands. See [`OutputRouting`] for the full semantics. Decks with
    /// `routing[i] == None` are skipped entirely — their transport
    /// state does NOT advance for that block. This matches the M5.5
    /// design intent: routing is a *hardware-mapping* concern, not a
    /// muting mechanism. Use per-deck `Deck::set_gain(0.0)` to mute
    /// while keeping the transport running; reserve `routing[i] = None`
    /// for the case where the deck genuinely has no output destination
    /// (e.g. a 2-channel device with deck B physically disconnected).
    ///
    /// The buffer is zeroed at the start; deck contributions are added
    /// (`+=`); master gain applies once across the whole multi-channel
    /// buffer at the end (so unrouted channels stay zero, and routed
    /// channels are scaled identically to the M4 stereo path).
    pub fn render_routed(
        &mut self,
        rt: &mut RealtimeContext<'_>,
        out: &mut [f32],
        num_channels: usize,
        routing: &OutputRouting,
    ) {
        debug_assert!(
            num_channels >= 2,
            "num_channels must be at least 2 to hold a stereo pair"
        );
        debug_assert_eq!(
            out.len() % num_channels,
            0,
            "output buffer length must be a multiple of num_channels"
        );
        if let Some(outs) = self.stand_in.as_ref().map(|s| s.outs) {
            if !outs.are_the_desks(num_channels) {
                self.render_apart(rt, out, num_channels, outs);
                return;
            }
        }
        self.render_block(rt, out, num_channels, routing);
    }

    /// One block, with the channels as they are.
    #[allow(clippy::too_many_lines)] // One block, in the order it has to happen.
    fn render_block(
        &mut self,
        rt: &mut RealtimeContext<'_>,
        out: &mut [f32],
        num_channels: usize,
        routing: &OutputRouting,
    ) {
        rt.tick();

        // Drain the command queue first so the upcoming block reflects
        // the latest UI state. RT-safe: try_pop is a load + index, no
        // allocation; apply_command writes plain fields and atomics.
        self.drain_commands();

        self.turn_stand_in(out.len() / num_channels);

        // M5.3: drain each attached timecode input, run the decoder,
        // and translate the result into deck transport intents. This
        // happens BEFORE deck render so the new rate / play state is
        // in effect for this block's output.
        self.drive_timecode_inputs();
        self.seat_decks();

        self.advance_quick_scratch(out.len() / num_channels);
        self.watch_turntables(out.len() / num_channels);
        for voice in &mut self.samplers {
            voice.begin_block();
        }
        self.advance_sampler_level(out.len() / num_channels);

        for sample in out.iter_mut() {
            *sample = 0.0;
        }
        let sr = self.sample_rate;
        let heads = self.playheads();
        // Per-deck render dispatch (M7). We can't use
        // `decks.iter_mut().enumerate()` here because the body needs
        // *disjoint* mutable access to both `self.thru_sources[idx]`
        // and `self.decks[idx]` — a single `.iter_mut()` on `decks`
        // would also alias with `self.thru_sources` through `&mut self`.
        // The index-loop pattern is the idiomatic Rust workaround for
        // parallel-array dispatch like this, and the bounded loop is
        // trivially bounds-checked at the array level.
        #[allow(clippy::needless_range_loop)]
        for idx in 0..DECK_COUNT {
            let Some(first) = routing[idx] else {
                self.output_meter[idx] = InputMeter::default();
                self.decks[idx].store_output(0.0, false);
                continue;
            };
            let first_us = first as usize;
            debug_assert!(
                first_us + 2 <= num_channels,
                "deck {idx} routed to first channel {first_us} but only {num_channels} \
                 channels are available; needs at least 2 channels for stereo"
            );
            // DUB FX: the rig renders with the record it works on, in that
            // deck's turn; here only when there is none.
            if self.control_mode[idx] == ControlMode::Fx {
                if self.rig_record(idx, routing).is_none() {
                    self.run_rig(idx, None, out, num_channels, first_us, &heads);
                }
                continue;
            }
            // If a Thru source is attached on this deck, it owns the
            // deck's output channels for this block — Direct renders
            // silence, Processed/Hold reads from the input ring and
            // writes additively. The Deck struct's transport state is
            // not advanced (a Thru deck has no track to advance).
            // Otherwise we fall through to the M0-M6 deck render path,
            // byte-identical to pre-M7.
            if let Some(thru) = self.thru_sources[idx].as_mut() {
                let gain = self.decks[idx].gain();
                thru.render_into(out, gain, num_channels, first_us);
            } else if self.control_mode[idx] == ControlMode::Thru {
                // Thru (deck-header switch): pass the live record straight
                // through, reusing the samples the input already drained this
                // block. The deck's own transport is left untouched (no file
                // advance). With no input attached the output stays silent.
                //
                // As loud as it comes in, whatever the deck's gain: that is the
                // auto-gain of the song last loaded, and it made every record
                // quieter by however much that song was too loud. The level of
                // a record is set on the mixer. An automatic one was tried and
                // taken out the same evening (Daniel, 2027-01-01): a loud
                // record dropped in 10 dB too hot, and sides moved by 4 dB
                // within a second.
                let level = self.timecode_inputs[idx]
                    .as_ref()
                    // A controller's record is its signal and nothing else.
                    .filter(|_| self.stand_in.is_none())
                    .map_or_else(crate::timecode::PassthroughLevel::default, |input| {
                        input.render_passthrough_into(out, num_channels, first_us)
                    });
                // The channel's meter (F-38 stage 3).
                self.meter_live_input(idx, level, out.len() / num_channels, sr);
                // A record on THRU feeds its tempo tracker and live waveform.
                if let Some(input) = self.timecode_inputs[idx].as_mut() {
                    input.push_live_taps();
                }
            } else if self.control_mode[idx] == ControlMode::Timecode
                && self.timecode_inputs[idx].is_some()
            {
                self.decks[idx].render_into(rt, out, sr, num_channels, first_us);
                self.meter_timecode_input(idx, out.len() / num_channels, sr);
            } else {
                self.decks[idx].render_into(rt, out, sr, num_channels, first_us);
                if self.input_meter[idx].peak > 0.0 || self.input_meter[idx].mean_sq > 0.0 {
                    self.input_meter[idx] = InputMeter::default();
                    self.input_meter_lr[idx] = [InputMeter::default(); 2];
                    self.decks[idx].store_input_level(0.0, 0.0);
                    self.decks[idx].store_input_channels([0.0; 2], [0.0; 2]);
                }
            }

            // M15 echo-out (PRD §6.3): the FX sits on the per-deck output
            // bus, after the deck/Thru has summed its dry stereo pair into
            // `out[first_us..first_us+2]`. It captures the last beat and,
            // while engaged, mutes the dry (100 % wet, "echo out") so only the
            // echo carries while the deck slips forward underneath. This holds
            // for every deck, Thru included — a Thru deck's live record flows
            // through the engine, so muting it is just not writing the
            // passthrough out. When idle the call is a near-no-op that just
            // keeps the delay ring warm.
            if self.echo[idx].state() != dub_dsp::EchoState::Idle {
                self.drive_echo(idx, &heads, out.len() / num_channels);
            }
            self.echo[idx].process_block(out, num_channels, first_us);
            self.decks[idx].store_echo_state(self.echo[idx].state_code());

            // The DUB FX rig next door works on this record before anything
            // else is put on top of it: a siren through the filter would
            // lose its bottom.
            let fx = 1 - idx;
            if self.rig_record(fx, routing) == Some(idx) {
                if let Some(pair) = routing[fx] {
                    self.run_rig(fx, Some(first_us), out, num_channels, pair as usize, &heads);
                }
            } else {
                self.rigs[fx].bring_back(out, num_channels, first_us);
            }

            self.render_siren_into(idx, out, num_channels, first_us);
            self.render_samplers_into(idx, out, num_channels, first_us);
            self.render_test_tone(idx, out, num_channels, first_us);
            self.meter_output(idx, out, num_channels, first_us);
        }
        self.sampler_shared.publish(&self.samplers);

        // Master gain (M4 / M5.5): single multiplicative scale across the
        // entire summed N-channel bus. Applied after deck mixing so
        // per-deck gains and the master compose multiplicatively.
        // Unrouted channels stay zero (zero × master == zero) so master
        // never accidentally introduces signal on an unrouted pair.
        // Skipping the multiply when master==1.0 saves a per-block branch
        // on the common case.
        if (self.master_gain - 1.0).abs() > f32::EPSILON {
            let g = self.master_gain;
            for sample in out.iter_mut() {
                *sample *= g;
            }
        }

        if let Some(stand_in) = self.stand_in.as_mut() {
            stand_in.mix(out, num_channels);
        } else {
            for idx in 0..DECK_COUNT {
                // Two decks on one pair are one sum.
                if idx > 0 && routing[idx] == routing[0] {
                    continue;
                }
                if let Some(first) = routing[idx] {
                    self.overload[idx].process_block(out, num_channels, first as usize);
                }
            }
        }

        // After render, harvest any Arc<Track> orphaned by completed
        // de-click ramps in this block (and any pending disposals from
        // back-to-back transport changes that the per-command sweep
        // didn't catch). This is the contract that lets the audio
        // thread mutate transport state without ever calling Arc::drop.
        for idx in 0..DECK_COUNT {
            self.sweep_deck_disposal(idx);
        }
    }

    /// A controller's session on a sound card whose channels are not its
    /// mixer's: that one mixes in a buffer of its own, and its pairs go out
    /// where `outs` has them. RT-safe: the buffer is lent, never dropped.
    fn render_apart(
        &mut self,
        rt: &mut RealtimeContext<'_>,
        out: &mut [f32],
        num_channels: usize,
        outs: stand_in::DeskOuts,
    ) {
        use stand_in::{DESK_CHANNELS, DESK_ROUTING};
        let Some(mut wide) = self.stand_in.as_mut().map(|s| std::mem::take(&mut s.wide)) else {
            return;
        };
        out.fill(0.0);
        let most = (wide.len() / DESK_CHANNELS).max(1);
        for part in out.chunks_mut(most * num_channels) {
            let frames = part.len() / num_channels;
            let Some(mixed) = wide.get_mut(..frames * DESK_CHANNELS) else {
                break;
            };
            self.render_block(rt, mixed, DESK_CHANNELS, &DESK_ROUTING);
            for (to, from) in part
                .chunks_exact_mut(num_channels)
                .zip(mixed.chunks_exact(DESK_CHANNELS))
            {
                // A pair the card has not got is not heard, and no reason to stop.
                if let Some(phones) = outs.phones.and_then(|at| to.get_mut(at..at + 2)) {
                    phones.copy_from_slice(&from[2..4]);
                }
                if let Some(room) = to.get_mut(outs.room..outs.room + 2) {
                    room.copy_from_slice(&from[..2]);
                }
            }
        }
        if let Some(stand_in) = self.stand_in.as_mut() {
            stand_in.wide = wide;
        }
    }

    /// M16 dub-siren (PRD §6.3): a self-contained INSTRUMENT. The voices
    /// render into a scratch pair, pass through the siren's OWN onboard echo
    /// (a PT2399 model), get the siren volume, then sum onto
    /// the deck bus — so the siren sounds with or without a track and is
    /// independent of echo-out. On a music deck nothing touches it after this;
    /// on DUB FX the echo and the springs are fed from it. Sliced into `SIREN_CHUNK` frames
    /// so any block size stays allocation-free. RT-safe.
    fn render_siren_into(
        &mut self,
        idx: usize,
        out: &mut [f32],
        num_channels: usize,
        first_us: usize,
    ) {
        let frames = out.len() / num_channels;
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(SIREN_CHUNK);
            let scratch = &mut self.siren_scratch[..n * 2];
            scratch.fill(0.0);
            self.box_siren[idx].process_block(scratch, 2, 0);
            self.dub_snare[idx].process_block(scratch, 2, 0);
            self.laser[idx].process_block(scratch, 2, 0);
            self.siren[idx].process_block(scratch, 2, 0);
            self.sn76477[idx].process_block(scratch, 2, 0);
            self.hk628[idx].process_block(scratch, 2, 0);
            if self.siren_echo_active[idx] {
                self.siren_echo[idx].process_block(scratch, 2, 0);
                // Switched off and faded out: stop running it, and forget
                // the tail — left in the buffer, it replayed the moment the
                // DUB knob came up again (review, 2026-11-14).
                if self.siren_echo[idx].is_faded_out() {
                    self.siren_echo[idx].reset();
                    self.siren_echo_active[idx] = false;
                }
            }
            let to = self.siren_volume[idx];
            let mut volume = self.siren_volume_now[idx];
            for f in 0..n {
                volume += (to - volume) * self.siren_volume_glide;
                let s = siren_limit(scratch[f * 2] * volume * SIREN_BUS_TRIM);
                let o = (done + f) * num_channels + first_us;
                out[o] += s;
                out[o + 1] += s;
            }
            self.siren_volume_now[idx] = volume;
            done += n;
        }
        let siren_code = self.siren[idx]
            .state_code()
            .max(self.box_siren[idx].state_code())
            .max(self.dub_snare[idx].state_code())
            .max(self.laser[idx].state_code())
            .max(self.sn76477[idx].state_code())
            .max(self.hk628[idx].state_code());
        self.decks[idx].store_siren_state(siren_code);
    }

    /// Move the sampler's level towards its knob over the coming block. RT-safe.
    #[allow(clippy::cast_precision_loss)]
    fn advance_sampler_level(&mut self, frames: usize) {
        const GLIDE_SECS: f32 = 0.02;
        let now = self.sampler_level[1];
        let part = (frames as f32 / (GLIDE_SECS * self.sample_rate)).min(1.0);
        self.sampler_level = [now, now + (self.sampler_level_to - now) * part];
    }

    /// M17 §7.1 sampler one-shots, summed onto whichever deck bus each slot
    /// is assigned to. Additive by construction — the voice adds and never
    /// writes, so the deck keeps playing underneath. A voice assigned to a
    /// deck with no routing is silent for this block; the deck's channels are
    /// where its output physically goes, and there is nowhere else to put it.
    /// Last on a music deck (a horn stab is not the music), into the echo and
    /// the springs on DUB FX. RT-safe.
    fn render_samplers_into(
        &mut self,
        idx: usize,
        out: &mut [f32],
        num_channels: usize,
        first_us: usize,
    ) {
        #[allow(clippy::cast_possible_truncation)]
        let deck_id = idx as u8;
        for voice in &mut self.samplers {
            if voice.sounds_on(deck_id) {
                voice.render_add(out, num_channels, first_us, self.sampler_level);
            }
        }
    }

    /// For each deck with a timecode input attached, drain whatever
    /// audio has arrived since last block, decode it, and translate
    /// the decoder's `(rate, confidence)` into deck transport. This is
    /// the M5.3 hot path.
    ///
    /// **RT-safety**: zero allocations. `pop_slice` is a memcpy,
    /// `Decoder::process` is pure float math, and the deck transport
    /// setters are field writes plus atomic stores. Verified by the
    /// engine's `assert_no_alloc` tests + the rt-audit binary.
    ///
    /// Borrow gymnastics: `self.timecode_inputs[idx]` and
    /// `self.decks[idx]` overlap through `&mut self`, so we run the
    /// decoder inside an inner scope that drops the input borrow
    /// before reaching for the deck. The intermediate
    /// [`timecode::LiftIntent`] carries only `Copy` data across the
    /// borrow boundary.
    #[allow(clippy::too_many_lines)] // sequential per-block RT pipeline
    fn drive_timecode_inputs(&mut self) {
        for idx in 0..DECK_COUNT {
            // Snapshot the panic flag *before* borrowing the input.
            // The flag itself is a tiny `Copy` bool; we mutate it
            // below only when we transition out of panic mode.
            let panic_engaged = self.panic_play_states[idx].engaged;
            let Some(intent) = self.timecode_inputs[idx].as_mut().map(TimecodeInput::drive) else {
                // Nothing to decode, but the switch still has to see the
                // mode it selected. The mode code used to be published
                // only from the decode path below, so a deck with no
                // input — every deck in the DEV internal mixer — never
                // reported the `DUB FX` (or `THRU`) it was switched to,
                // and its pane stayed a turntable.
                self.decks[idx].publish_source_state(
                    self.control_mode[idx].code(),
                    0,
                    false,
                    false,
                    self.control_override[idx],
                );
                continue;
            };
            // Block-end groove position (+ block duration, for the
            // heal's slew bound) staged for the drift observation in
            // the `LockedAbsolute` arm below; `None` unless this block
            // is cleanly locked with an absolute fix outside panic.
            let mut groove_end: Option<(f64, f64)> = None;
            // What calibration named on this needle, for the panel — and
            // when it names a different record or speed, the wobble fit
            // and the sticker monitor were learned on the old one.
            let vinyl = self.timecode_inputs[idx].as_ref().map(|input| {
                (
                    input.vinyl(),
                    deck::VinylFlags {
                        position_code: input.position_code(),
                        synthetic: input.synthetic(),
                        counting: input.counting(),
                        phase_lost: input.phase_lost(),
                        detecting: input.is_detecting_vinyl(),
                        wiring: input.wiring(),
                    },
                    input.vinyl_seq(),
                    input.speed_factor(),
                )
            });
            let mut speed_factor = 1.0;
            if let Some((named, flags, seq, speed)) = vinyl {
                speed_factor = speed;
                if seq != self.tc_vinyl_seq[idx] {
                    self.tc_vinyl_seq[idx] = seq;
                    self.tc_display_rate[idx] = display_rate::DisplayRateFilter::new();
                    self.tc_drift[idx].reset();
                    self.tc_drift[idx].set_platter_speed(speed);
                }
                if flags.counting != self.tc_counting[idx] {
                    self.tc_counting[idx] = flags.counting;
                    self.tc_drift[idx].note_remap();
                }
                self.decks[idx].publish_vinyl(named, flags);
            }
            // Publish signal-quality telemetry for the deck-header
            // tracking dot + signal panel: the decoder's last output
            // (confidence / amplitude) plus the lift-policy lock state.
            // Read into Copy locals so the `timecode_inputs` borrow is
            // dropped before we touch `self.decks`. RT-safe.
            let tc = self.timecode_inputs[idx].as_ref().map(|input| {
                let (confidence, amplitude, position_secs) =
                    input.last_output().map_or((0.0, 0.0, 0.0), |o| {
                        (o.confidence, o.amplitude, o.position_secs)
                    });
                let policy = input.policy();
                let lock_state = if !policy.is_engaged() {
                    3 // disengaged — lifted / scratching / dropout
                } else if policy.consecutive_below() > 0 {
                    2 // engaged but degraded (in the sticky window)
                } else {
                    1 // clean lock
                };
                // M6 diagnostics: absolute LFSR lock + decoded groove
                // position (record seconds). Input SR == engine SR per
                // attach validation.
                let abs_frames = input.last_output().and_then(|o| o.abs_position_frames);
                let abs_secs = abs_frames.map_or(0.0, |f| f / f64::from(self.sample_rate));
                (
                    confidence,
                    amplitude,
                    lock_state,
                    abs_frames.is_some(),
                    abs_secs,
                    input.last_popped_frames(),
                    position_secs,
                    input.calibration_progress(),
                    input.last_display_rate(),
                )
            });
            if let Some((
                confidence,
                amplitude,
                lock_state,
                abs_locked,
                abs_secs,
                frames,
                position_secs,
                cal_progress,
                display_scale_rate,
            )) = tc
            {
                // Pitch / live-BPM readout: rev-locked wobble canceller
                // (see `display_rate`) over the already de-spiked rate.
                // An off-center pressing FM-wobbles the rate at the
                // rotation rate by ±0.1–0.3 % — ±0.5 BPM on a 175 BPM
                // track. The canceller subtracts that component (phased
                // off the decoded groove position) instead of averaging
                // it, and a one-second median outvotes the groove's
                // bumps, so the readout sits steady while a fine pitch
                // move still shows in ~0.5 s and a big one in 0.2 s.
                // Update while cleanly locked; freeze through degraded/lifted blocks (so a
                // flick doesn't drag the readout toward −100 %) and
                // snap on re-lock. Display-only — playback uses the raw
                // smoothed rate in the position seqlock.
                #[allow(clippy::cast_precision_loss)]
                let dt = frames as f64 / f64::from(self.sample_rate);
                // Held, not reset, on THRU and DUB FX: a record or a send
                // decodes as a clean lock often enough to settle the fit
                // on music (rig, 2026-11-27: back on TC with a silent
                // input, PITCH −100.76 % and Calibrating 80 %). What TC
                // learned is kept for the needle's return.
                let live_input =
                    matches!(self.control_mode[idx], ControlMode::Thru | ControlMode::Fx);
                if live_input {
                    // Hold.
                } else if let Some(stand_in) = self.stand_in.as_ref() {
                    // Known, so not worked out from the signal: the number
                    // moves with the fader, and not with a hand on the wheel.
                    self.tc_display_value[idx] = stand_in.tempo(idx);
                } else if lock_state == 1 && DISPLAY_PITCH_RATES.contains(&display_scale_rate) {
                    // The readout consumes the **played** rate: the
                    // header BPM is the rate the groove actually moves
                    // at, so two decks matched to the same shown BPM run
                    // at the same speed. At 0 and at the ±8 stops it
                    // reads the turntable's true value.
                    // Phased off groove time, where a turn is 1.8 s at
                    // either speed; the decoder counts track time.
                    self.tc_display_value[idx] = self.tc_display_rate[idx].update(
                        display_scale_rate,
                        position_secs * speed_factor,
                        dt,
                    );
                } else {
                    self.tc_display_rate[idx].reset();
                }
                // Sticker-drift measurement (see `drift`): while
                // ABS-locked under clean Timecode drive with a track
                // loaded, `groove − playhead` must stay constant; its
                // deviation is the accumulated relative-mode position
                // error, published for the signal-quality panel + log.
                // Carrier presence is fed every block so the monitor
                // can tell a needle lift (sustained silence) from a
                // scratch gap when deciding whether a big offset jump
                // is a remap or accumulated drift.
                self.tc_drift[idx].note_block(amplitude < 0.005, dt);
                // Drift is *observed* (and healed) in the
                // `LockedAbsolute` intent arm below, against the playhead
                // at the end of this block — its position plus the
                // block's queued groove advance — so the groove position
                // and the playhead are sampled at the same block
                // boundary. Sampled a block apart, the measurement was
                // skewed by up to a block of motion whenever the rate
                // was changing, and the phantom drift fired spurious
                // heals at every mid-motion re-lock (the on-rig "much
                // worse" stutter). The queued advance was left out until
                // 2026-11-24. Here we only stage the groove reference
                // for that arm.
                if lock_state == 1 && abs_locked && !panic_engaged {
                    groove_end = Some((abs_secs, dt));
                }
                let sticker_drift_ms = self.tc_drift[idx].drift_secs() * 1000.0;
                // Pitch / live-BPM readout source depends on what is
                // actually driving the deck. In Timecode mode that's the
                // smoothed platter rate; in Internal mode the file plays
                // on its own clock, so show the deck's own rate (unity, or
                // the pitch held from a prior Timecode hand-off) — not the
                // platter's. In Thru the file isn't playing, so the value
                // is gated out on the UI side by `is_playing`.
                // Internal/Thru readouts come from the deck's own
                // clock — always trustworthy. Timecode readouts are
                // "measuring" until the wobble fit has seen ~2
                // revolutions of locked play (the UI dims the pitch /
                // live-BPM until then instead of presenting the
                // uncancelled wobble as truth).
                // Measurement progress for the deck-header calibration
                // line: time-weighted combination of the whitening
                // capture (~1 s) and the wobble-fit settle (~4 s),
                // which run concurrently. Reaches 1.0 only when both
                // are done — the same condition that opens the
                // playback gate.
                let (display_rate, pitch_settled, measure_progress) = match self.control_mode[idx] {
                    ControlMode::Timecode => {
                        // ONE ready predicate feeds the gate, the
                        // header progress line, the readout dimming,
                        // and the panel badges: whitening installed
                        // AND the wobble fit settled. The progress
                        // value is the time-weighted blend of the two
                        // clocks (~1 s + ~4 s), which reaches 1.0
                        // exactly when that predicate flips — the
                        // line finishing IS the song starting.
                        let settled = self.tc_display_rate[idx].settled();
                        let ready = self.timecode_inputs[idx].as_ref().is_some_and(|input| {
                            input.is_calibrated() && (settled || input.made_here())
                        });
                        #[allow(clippy::cast_possible_truncation)]
                        let progress = if ready {
                            1.0
                        } else {
                            (((f64::from(cal_progress)
                                + 4.0 * self.tc_display_rate[idx].settle_progress())
                                / 5.0) as f32)
                                .min(0.99)
                        };
                        (self.tc_display_value[idx], ready, progress)
                    }
                    ControlMode::Internal | ControlMode::Thru | ControlMode::Fx => {
                        (self.decks[idx].rate(), true, 1.0)
                    }
                };
                self.decks[idx].publish_timecode_telemetry(
                    confidence,
                    amplitude,
                    lock_state,
                    true,
                    display_rate,
                    abs_locked,
                    abs_secs,
                    sticker_drift_ms,
                    pitch_settled,
                    measure_progress,
                );
            }

            // Auto source-detection + auto-calibration (PRD §5.1.1).
            // Classify the decoded signal; the moment it's confidently
            // timecode and this needle isn't calibrated yet, capture a
            // whitening window; engage Timecode control once calibrated
            // (unless the user pinned the mode via the switch). Reads
            // into Copy locals so the input borrow is released before we
            // touch decks / classifiers.
            let (last_out, calibrated, calibrating) = {
                let input = self.timecode_inputs[idx].as_ref();
                (
                    input.and_then(timecode::TimecodeInput::last_output),
                    input.is_some_and(timecode::TimecodeInput::is_calibrated),
                    input.is_some_and(timecode::TimecodeInput::is_calibrating),
                )
            };
            let class = match last_out {
                Some(out) => self.source_classifier[idx].update(&out),
                None => self.source_classifier[idx].current(),
            };
            // Never on THRU or DUB FX: the DJ has declared that input a
            // record or a send, and music decodes as timecode often enough
            // to start a capture. One did, on a THRU record (rig,
            // 2026-11-11): a [3.0 −2.5 / −2.5 3.4] whitening, and the deck
            // was stuck at SETTLING PITCH 47 % when it came back to TC.
            let live_input = matches!(self.control_mode[idx], ControlMode::Thru | ControlMode::Fx);
            if class == SourceClass::Timecode && !calibrated && !calibrating && !live_input {
                if let Some(input) = self.timecode_inputs[idx].as_mut() {
                    input.begin_calibration(CALIBRATION_FRAMES);
                }
            }
            // No auto source-detection: the control mode is whatever the
            // user last selected on the deck-header switch (PRD §5.1.1).
            // The classifier output above feeds calibration + the status
            // dot only — it never moves the mode. This is the deliberate
            // removal of the old "saw a record → force Internal at unity"
            // behaviour, which yanked a stopped timecode deck into
            // internal playback.

            // Publish the source/calibration state for the deck-header
            // switch + status dot.
            let class_code = match class {
                SourceClass::Silence => 0,
                SourceClass::Timecode => 1,
                SourceClass::Record => 2,
            };
            let mode_code = self.control_mode[idx].code();
            let (now_calibrated, now_calibrating) = {
                let input = self.timecode_inputs[idx].as_ref();
                (
                    input.is_some_and(timecode::TimecodeInput::is_calibrated),
                    input.is_some_and(timecode::TimecodeInput::is_calibrating),
                )
            };
            self.decks[idx].publish_source_state(
                mode_code,
                class_code,
                now_calibrated,
                now_calibrating,
                self.control_override[idx],
            );
            // Diagnostic: publish the installed whitening matrix so the
            // signal-quality log can show what calibration computed.
            if let Some(input) = self.timecode_inputs[idx].as_ref() {
                let (w, seq) = input.installed_whitening();
                self.decks[idx].publish_calibration(w, seq, input.weak_channel());
            }

            // Only Timecode mode lets the decoder drive the deck. In
            // Internal mode the input is still decoded above (telemetry +
            // calibration) but the deck plays on its own transport; in
            // Thru mode the deck doesn't advance at all — the live record
            // is passed straight through in `render_routed`.
            if self.control_mode[idx] != ControlMode::Timecode {
                continue;
            }

            // MWM Phase went dead under a playing record. No hand did that,
            // so the song plays on as if nothing had happened, and when the
            // signal stays away the deck is on INT. TC is the DJ's own press
            // (Daniel, 2026-12-31); with nothing to follow it comes back
            // here before a sample is missed.
            if !panic_engaged && self.decks[idx].is_playing() {
                if let Some(input) = self.timecode_inputs[idx].as_ref() {
                    if input.phase_gone() {
                        let lost = input.phase_lost();
                        self.decks[idx].set_rate(self.tc_display_value[idx]);
                        self.tc_drift[idx].note_remap();
                        if lost {
                            self.set_deck_control_mode(idx, ControlMode::Internal);
                        }
                        continue;
                    }
                }
            }

            let Some(intent) = intent else {
                // No new input data this block — keep the deck at its
                // current rate/play state. Single-block dropouts are
                // common (CoreAudio jitter, USB scheduling). Panic
                // mode is irrelevant here because the deck rate was
                // already set on engage and no command has touched it.
                continue;
            };
            // Traktor-style session-start gate (PRD §5.4): a Timecode
            // deck doesn't *auto-start* until ALL of this needle's
            // measurements are done — whitening installed AND the
            // pitch stabilized (wobble fit settled). Operator decision
            // after a calibration-only gate was tried: "once the track
            // plays the DJ thinks everything is done and starts
            // pitching" — so the track must not start while anything
            // is still stabilizing, even if that takes ~10 s. The
            // feedback for the wait is the deck-header progress line,
            // and the SINGLE ready condition here is the same one that
            // completes the line and un-dims the readouts
            // (`pitch_settled` = calibrated && settled): the line
            // finishing IS the song starting. Never pauses an
            // already-playing deck; Panic Play bypasses instantly.
            let playback_gated = self.timecode_inputs[idx].as_ref().is_some_and(|input| {
                input.hold_until_calibrated()
                    && !(input.is_calibrated() && self.tc_display_rate[idx].settled())
            });
            if panic_engaged {
                // Internal (Panic) Play is engaged on this deck — the
                // deck runs forward on its own clock, audible while the
                // needle is off the platter (PRD §6.1.2). The timecode
                // driver hands control *back* to the platter the moment
                // a clean carrier returns and stays present:
                //
                //   - **User-initiated panic** (operator pressed the
                //     internal Play button): hand back once the carrier
                //     has been solidly locked for
                //     `PANIC_RELOCK_BLOCKS_TO_HANDBACK` consecutive
                //     blocks. This is the "internal play running, DJ
                //     drops the control record back on, playback
                //     continues under timecode" flow. The debounce
                //     window stops stray input noise / cross-deck bleed
                //     from yanking the deck out of internal play the
                //     instant the operator presses Play with no record
                //     down (the M11d.5 dogfooding guard, now expressed
                //     as a re-lock debounce instead of a hard block).
                //   - **Engine-internal panic** (`user_initiated ==
                //     false`): hands back on the first clean lock. No
                //     engine path currently auto-engages panic (the
                //     §5.4.2 run-out auto-Repeat was removed — see the
                //     non-panic `DropoutHoldRate` arm below), so this
                //     branch is reached only by direct test engagement.
                //
                // While the carrier is absent we stay in panic and never
                // touch the deck transport — staying audible with the
                // needle off the platter is the whole point.
                let user_initiated = self.panic_play_states[idx].user_initiated;
                match intent {
                    // A LockedAbsolute during panic counts as a clean
                    // lock for the hand-back debounce (it's the
                    // *strongest* possible lock signal). Its
                    // `advance_frames` is intentionally dropped: in
                    // panic the deck runs on its own clock, so groove
                    // travel measured while internal play holds the
                    // deck is meaningless to apply. The first
                    // LockedAbsolute *after* hand-back advances the
                    // deck normally via the non-panic arm.
                    timecode::LiftIntent::Locked { rate }
                    | timecode::LiftIntent::LockedAbsolute { rate, .. } => {
                        let relock = self.panic_play_states[idx].relock_blocks.saturating_add(1);
                        self.panic_play_states[idx].relock_blocks = relock;
                        let hand_back =
                            !user_initiated || relock >= PANIC_RELOCK_BLOCKS_TO_HANDBACK;
                        if hand_back {
                            let deck = &mut self.decks[idx];
                            deck.set_rate(rate);
                            if !deck.is_playing() {
                                deck.set_playing(true);
                            }
                            deck.set_panic_play_visible(false);
                            self.panic_play_states[idx].engaged = false;
                            self.panic_play_states[idx].user_initiated = false;
                            self.panic_play_states[idx].relock_blocks = 0;
                            // The deck free-ran on its own clock during
                            // panic — the groove↔playhead mapping is
                            // deliberately new; never heal it back.
                            self.tc_drift[idx].note_remap();
                        }
                    }
                    timecode::LiftIntent::DropoutHoldRate { .. } => {
                        // Carrier absent: reset the hand-back debounce so
                        // a future hand-back needs a fresh *sustained*
                        // lock. Stay in panic; don't touch transport.
                        self.panic_play_states[idx].relock_blocks = 0;
                    }
                }
            } else {
                match intent {
                    timecode::LiftIntent::Locked { rate } => {
                        #[allow(clippy::cast_precision_loss)]
                        let (engage_credit_secs, block_secs) =
                            self.timecode_inputs[idx].as_mut().map_or((0.0, 0.0), |i| {
                                (
                                    i.take_engage_credit_secs(),
                                    i.last_popped_frames() as f64 / f64::from(self.sample_rate),
                                )
                            });
                        let deck = &mut self.decks[idx];
                        deck.set_rate(rate);
                        if !deck.is_playing() {
                            // Clean lock on a TC-mode deck: follow the
                            // platter and play. The 2 ms declick handles
                            // the smooth fade-in from silence.
                            //
                            // Only auto-start when a track is actually
                            // loaded — a sourceless deck renders silence
                            // and flipping `is_playing` would only confuse
                            // the UI. Thru-mode decks render through
                            // `thru_sources` independently of deck
                            // transport, so this never mutes live capture.
                            //
                            // No load-arm gate: in the explicit-mode world
                            // (PRD §5.1.1) "deck is in TC and the platter
                            // is turning" *is* the operator asking it to
                            // play — including right after a load or at
                            // app start with the record already spinning.
                            // That was the bug where a freshly started deck
                            // refused to spin until the user toggled
                            // INT→TC. Preamp/mic bleed can't trigger this:
                            // it never satisfies the decoder's
                            // confidence/amplitude lock. The one hold is
                            // the session-start calibration gate computed
                            // above.
                            if deck.source().is_some() && !playback_gated {
                                deck.set_playing(true);
                            }
                        }
                        // A start waits for the carrier to turn once
                        // (`ENGAGE_TRAVEL_SECS`), and what it travelled
                        // in the quanta before this one is the record's
                        // motion: the block ends that much further on
                        // than its own rate takes it. Without it a slow
                        // draw lost a millisecond at every start, all of
                        // it one way (`tests/scratch_drift.rs`, B).
                        let track_sr = deck
                            .source()
                            .map(|t| f64::from(t.sample_rate()))
                            .filter(|sr| *sr > 0.0);
                        if let (true, Some(track_sr)) = (
                            engage_credit_secs != 0.0
                                && deck.is_playing()
                                && deck.loop_region().is_none(),
                            track_sr,
                        ) {
                            deck.advance_position_frames(
                                (rate * block_secs + engage_credit_secs) * track_sr,
                            );
                        }
                    }
                    timecode::LiftIntent::LockedAbsolute {
                        rate,
                        advance_frames,
                    } => {
                        // M6: fully locked with consecutive absolute
                        // LFSR fixes — `advance_frames` is the exact
                        // groove distance the record travelled this
                        // block (input frames at unity). `rate` still
                        // shapes the intra-block resampling slope; the
                        // advance re-pins the block-end playhead so the
                        // position can never drift from the groove and
                        // the audible pitch is exactly the platter's.
                        let made_here = self.timecode_inputs[idx]
                            .as_ref()
                            .is_some_and(timecode::TimecodeInput::made_here);
                        let deck = &mut self.decks[idx];
                        deck.set_rate(rate);
                        if !deck.is_playing() && deck.source().is_some() && !playback_gated {
                            // Same auto-start contract (and calibration
                            // gate) as `Locked` — see that arm's comment.
                            deck.set_playing(true);
                            // The groove↔playhead mapping is established
                            // NOW, where the track is — not wherever the
                            // record travelled during the calibration
                            // hold. Re-anchor so the hold's groove
                            // motion is never "healed" into the track.
                            self.tc_drift[idx].note_remap();
                        }
                        // While the deck is held (calibration gate, or
                        // any not-playing state), the track is not
                        // pressed onto the record yet: do NOT advance
                        // the playhead with the groove and do NOT
                        // observe/heal drift — otherwise the track
                        // silently walks forward during the ~5 s
                        // calibration hold and "jumps to the future"
                        // the moment playback starts (on-rig report).
                        if !deck.is_playing() {
                            continue;
                        }
                        // A loop owns the playhead under timecode: the decoded
                        // `rate` (set above) drives the intra-block velocity and
                        // `render_into`'s per-sample wrap confines the position;
                        // the M6 abs re-pin is already suppressed by the deck's
                        // `loop_region.is_none()` guard. Skip the absolute
                        // advance AND the drift heal — the groove climbs
                        // monotonically while the playhead wraps, so observing
                        // drift here would slew the playhead forward against the
                        // wrap. The loop is a deliberate remap (like Panic-Play);
                        // the anchor is re-established on DeckClearLoop.
                        if deck.loop_region().is_some() {
                            continue;
                        }
                        // Convert input frames → track frames. The
                        // attach-time validation pins the input SR to
                        // the engine SR, so `self.sample_rate` *is*
                        // the input rate (single-conversion guarantee,
                        // mirroring the deck's `new_increment` math).
                        let track_sr = deck
                            .source()
                            .map(|t| f64::from(t.sample_rate()))
                            .filter(|sr| *sr > 0.0);
                        if let Some(track_sr) = track_sr {
                            let moved = advance_frames / f64::from(self.sample_rate);
                            // Key lock evens the speed out by itself, and
                            // a signal Dub made has nothing to even out.
                            // There the easing would only be a delay.
                            let follow = &mut self.tc_follow[idx];
                            let delta = track_sr
                                * match groove_end {
                                    Some((_, secs)) if !deck.is_stretching() && !made_here => {
                                        follow.step(moved, rate, secs)
                                    }
                                    _ => follow.catch_up(moved),
                                };
                            deck.advance_position_frames(delta);
                            // A steadied record moves by more or less
                            // than the groove on purpose, a beat at a
                            // time. That is not drift to heal — healing
                            // it would undo the steadying — and where it
                            // leaves the playhead is where the groove
                            // meets the track from now on.
                            if deck.is_steadying() {
                                self.tc_drift[idx].note_remap();
                                continue;
                            }
                            // Groove-continuity healing (PRD §5.4.3):
                            // `groove` is where the record is at the end
                            // of this block, so the playhead is read
                            // there too — its position plus the advance
                            // just queued, which only lands when the
                            // block renders. Read without it, the offset
                            // carried a block of motion whenever the
                            // speed differed from the anchor's. The
                            // deviation is then true accumulated drift —
                            // whatever motion the relative path lost
                            // while the needle stayed in the groove.
                            // The repair is a **bounded slew**, never a
                            // jump: an exponential pull of
                            // DRIFT_HEAL_TAU_SECS, capped at
                            // DRIFT_HEAL_SLEW_MAX of real time per block
                            // (≈ a 1 % rate trim — inaudible). A step
                            // correction here was audible as the track
                            // "jumping a little forward" at the first
                            // re-lock after a scratch (on-rig).
                            // Deliberate moves never get here: seek/
                            // load/play/mode/panic paths flag
                            // `note_remap` and a lift re-anchors via
                            // the silence rule.
                            if let Some((groove, block_secs)) = groove_end {
                                // What the playhead still owes the record
                                // is on its way and not drift.
                                let block_end =
                                    deck.position_secs() + delta / track_sr + follow.owed();
                                let drift_secs = self.tc_drift[idx].observe(groove, block_end);
                                // Under the hand the heal keeps up
                                // with the scratch: on the first set
                                // (2026-11-28) each turnaround cost
                                // ~6 ms either way, a burst walked
                                // 18–65 ms off at 1 %, and that is
                                // where the tune then dropped.
                                let (cap, tau) = if DRIFT_HEAL_PLAYING_RATES.contains(&rate) {
                                    (DRIFT_HEAL_SLEW_MAX, DRIFT_HEAL_TAU_SECS)
                                } else {
                                    (
                                        (DRIFT_HEAL_HAND_SHARE * rate.abs())
                                            .max(DRIFT_HEAL_SLEW_MAX),
                                        DRIFT_HEAL_HAND_TAU_SECS,
                                    )
                                };
                                let max_step = block_secs * cap;
                                let pull = (block_secs / tau).min(1.0);
                                let step = (drift_secs * pull).clamp(-max_step, max_step);
                                deck.advance_position_frames(step * track_sr);
                            }
                        }
                    }
                    timecode::LiftIntent::DropoutHoldRate { rate } => {
                        // Carrier is absent: **pause the deck, holding its
                        // position.** Lifting the needle (or any loss of
                        // timecode while playing) pauses — it does NOT
                        // switch to internal play.
                        //
                        // This replaces the M10.6e §5.4.2 "Repeat"
                        // auto-Panic-on-dropout, which fired identically on
                        // a normal needle lift. Telling the lead-out apart
                        // from a lift needs absolute-position decoding
                        // (M6); until then, a dropout pauses and the
                        // operator switches to INT to continue.
                        let deck = &mut self.decks[idx];
                        deck.set_rate(rate);
                        if deck.is_playing() {
                            deck.set_playing(false);
                        }
                    }
                }
            }
        }
    }

    /// M10.6b Panic-Play engage handler (PRD §6.1.2). Takes the speed
    /// from [`Self::rate_without_the_record`] if a timecode input is
    /// attached, falls back to the deck's commanded rate otherwise,
    /// normalises the value through
    /// [`PanicPlayState::normalise_held_rate`] (forces positive,
    /// non-zero), and pins the deck to it. The policy is force-
    /// disengaged so the *next* `LiftIntent::Locked` is a fresh
    /// re-engagement that auto-cancels panic. RT-safe: no
    /// allocations, no syscalls.
    ///
    /// M11d.5: `user_initiated` distinguishes the FFI / UI path
    /// (user pressed Play / engaged INT) from the engine-internal
    /// auto-engage (PRD §5.4.2 Repeat hookup from DropoutHoldRate).
    /// The flag is stored on `PanicPlayState`; see its doc comment
    /// for how the timecode-driver dispatch loop uses it to gate
    /// auto-cancel on `Locked`. The auto-engage path passes
    /// `false` so the canonical timecode flow is unchanged.
    fn engage_panic_play(&mut self, idx: usize, user_initiated: bool) {
        if idx >= DECK_COUNT {
            return;
        }
        // ▶ sends the INT switch first, which has settled the speed.
        let candidate = if self.control_mode[idx] == ControlMode::Internal {
            self.int_rate[idx]
        } else {
            self.rate_without_the_record(idx)
                .unwrap_or_else(|| self.decks[idx].rate())
        };
        let held_rate = PanicPlayState::normalise_held_rate(candidate);

        // Force the policy to disengaged so subsequent intents
        // can only re-engage on a clean above-engage-threshold
        // confidence sample (auto-cancels panic). If no timecode
        // input exists, there's nothing to disengage — the panic
        // mode then runs until cancelled explicitly.
        if let Some(input) = self.timecode_inputs[idx].as_mut() {
            input.policy_mut().force_disengaged();
        }

        let deck = &mut self.decks[idx];
        deck.set_rate(held_rate);
        if !deck.is_playing() {
            deck.set_playing(true);
        }
        deck.set_panic_play_visible(true);
        self.panic_play_states[idx] = PanicPlayState {
            engaged: true,
            held_rate,
            user_initiated,
            relock_blocks: 0,
        };
    }

    /// Panic-Play cancel handler (PRD §6.1.2, M10.6d UI redesign).
    /// Clears the engaged flag + UI-visible atomic and hands deck
    /// transport authority back to the timecode driver — does **not**
    /// touch `is_playing` / `rate`. Rationale:
    ///
    /// * If a clean timecode signal is present, the very next
    ///   [`drive_timecode_inputs`] block will see
    ///   [`timecode::LiftIntent::Locked`] and pick up the rate from
    ///   the platter — the deck stays audible across the toggle.
    ///   This is the Serato INT→ABS path.
    /// * If the timecode signal is silent / below threshold, the
    ///   same loop's [`timecode::LiftIntent::DropoutHoldRate`] arm
    ///   pauses the deck naturally (rate held, `set_playing(false)`).
    ///   This produces the pre-M10.6c "engine pauses on the held
    ///   position" outcome via the existing dropout path — but
    ///   *without* racing a manual `set_playing(false)` against
    ///   the next Locked sample, which previously made re-engaging
    ///   feel like "click did nothing".
    ///
    /// Idempotent: a cancel on a non-engaged deck is a no-op
    /// (zeros all the way through). RT-safe.
    fn cancel_panic_play(&mut self, idx: usize) {
        if idx >= DECK_COUNT {
            return;
        }
        if !self.panic_play_states[idx].engaged {
            return;
        }
        self.panic_play_states[idx].engaged = false;
        // M11d.5: also clear `user_initiated` so a subsequent
        // auto-engage from `DropoutHoldRate` doesn't inherit the
        // sticky "no auto-cancel" semantic. Each engage event
        // sets the flag explicitly from its caller's context.
        self.panic_play_states[idx].user_initiated = false;
        self.decks[idx].set_panic_play_visible(false);
        // The deck free-ran on its own clock during panic — the
        // groove↔playhead mapping is deliberately new (PRD §5.4.3).
        self.tc_drift[idx].note_remap();
    }

    /// The speed INT takes a deck over at from its record; `None` on a
    /// deck without one.
    ///
    /// While the record drives the deck that is the pitch the header shows,
    /// and so it is when Phase went dead under it: the other deck is still
    /// playing. With the needle up or the platter standing there is no
    /// pitch to keep, and the tune plays at its own tempo (Daniel,
    /// 2026-12-31). Never the speed the carrier was last read at: a needle
    /// coming off leaves that anywhere on its way down, and ▶ played on at
    /// 0.9 or 0.6 of the tempo.
    fn rate_without_the_record(&self, idx: usize) -> Option<f64> {
        let input = self.timecode_inputs.get(idx)?.as_ref()?;
        let drives = input.policy().is_engaged() || input.phase_gone();
        Some(if drives {
            self.tc_display_value[idx]
        } else {
            1.0
        })
    }

    /// Apply a user-selected control-mode switch on deck `idx` (PRD
    /// §5.1.1, the deck-header three-way switch). The transition is
    /// where the "no stall, no jump" continuity lives:
    ///
    /// - **→ Internal** starts internal playback (the INT switch position
    ///   *is* the play control — there is no separate Play button). From
    ///   Timecode at [`Self::rate_without_the_record`]; from Thru it plays
    ///   at unity. An empty deck just plays silence until a
    ///   file is loaded.
    /// - **→ Timecode** hands transport to the platter on the next block:
    ///   it drops any internal-play hold and clears the load-arm gate so
    ///   an already-spinning control record takes over immediately.
    /// - **→ Thru** stops the loaded file advancing; the live record is
    ///   passed through in [`Self::render_routed`].
    ///
    /// RT-safe: a few field writes and atomic stores.
    fn set_deck_control_mode(&mut self, idx: usize, mode: ControlMode) {
        if idx >= DECK_COUNT {
            return;
        }
        // The DJ chose; a mode a double was going to give back is moot.
        self.double_host_prior_mode[idx] = None;
        let prev = self.control_mode[idx];
        match mode {
            ControlMode::Internal => {
                // The INT position *is* the play control — there is no
                // separate Play button. Selecting it plays the loaded
                // file internally.
                self.int_rate[idx] = match prev {
                    ControlMode::Thru | ControlMode::Fx => 1.0,
                    ControlMode::Timecode => self
                        .rate_without_the_record(idx)
                        .unwrap_or_else(|| self.decks[idx].rate()),
                    ControlMode::Internal => self.int_rate[idx],
                };
                self.decks[idx].set_rate(self.int_rate[idx]);
                self.decks[idx].set_playing(true);
            }
            ControlMode::Timecode => {
                // Hand transport to the platter on the next block; drop
                // any internal-play hold so a spinning control record
                // takes over immediately.
                self.cancel_panic_play(idx);
            }
            ControlMode::Thru | ControlMode::Fx => {
                // The live input is the source now (a record for Thru; a mic /
                // mixer aux send for FX) — unload the file so switching back to
                // INT starts from an empty deck (and the header/waveform don't
                // show a ghost of the old track).
                self.cancel_panic_play(idx);
                self.abandon_quick_scratch(idx);
                self.decks[idx].clear_source();
                // The DJ has said this input is not timecode. A capture
                // that started on it would measure music.
                if let Some(input) = self.timecode_inputs[idx].as_mut() {
                    input.cancel_calibration();
                }
            }
        }
        match (prev == ControlMode::Fx, mode == ControlMode::Fx) {
            (false, true) => self.rigs[idx].switch_on(),
            (true, false) => self.rigs[idx].switch_off(),
            _ => {}
        }
        self.control_mode[idx] = mode;
        self.control_override[idx] = true;
    }

    /// Drain every pending command, applying each to the engine.
    ///
    /// Bounded by the channel capacity (256). At a 48 kHz / 64-frame block
    /// rate that is ~750 audio blocks per second; a single block draining
    /// 256 small commands is trivial (~µs). Also safe to call when there
    /// is no channel (returns immediately).
    fn drain_commands(&mut self) {
        use ringbuf::traits::Consumer;
        // `take()` lets us pop from `rx` while still mutating
        // `self.decks` / `self.trash_tx` inside the loop. The Option is
        // restored at the end; no allocation.
        let Some(mut rx) = self.cmd_rx.take() else {
            return;
        };
        while let Some(cmd) = rx.try_pop() {
            self.apply_command(cmd);
        }
        self.cmd_rx = Some(rx);
    }

    /// Apply a single command. Inlined as a method so
    /// [`Command::DeckLoad`] can route the displaced `Arc<Track>`
    /// through the trash channel without dropping it on the audio thread.
    // A flat dispatch `match` over the command enum — one short arm per
    // variant. Splitting it would scatter the command handling without
    // reducing complexity, so the line-count lint is suppressed.
    #[allow(clippy::too_many_lines)]
    fn apply_command(&mut self, cmd: Command) {
        match cmd {
            Command::DeckPlay { idx } => {
                let i = idx as usize;
                // Beside a record, as on the INT switch.
                let rate = if self.control_mode.get(i) == Some(&ControlMode::Timecode) {
                    self.rate_without_the_record(i)
                } else {
                    None
                };
                if let Some(d) = self.decks.get_mut(i) {
                    if let Some(rate) = rate {
                        d.set_rate(rate);
                    }
                    d.set_playing(true);
                    self.int_rate[i] = d.rate();
                }
                // Pressing the internal Play button is the user choosing
                // to play this file rather than a timecode record: pin the
                // deck to Internal so the platter can't hijack it. The
                // Internal/Timecode switch (or auto on a fresh deck) hands
                // back to timecode.
                if i < DECK_COUNT {
                    self.control_mode[i] = ControlMode::Internal;
                    self.control_override[i] = true;
                    // Internal play moves the playhead on its own clock —
                    // not drift; never heal it back (PRD §5.4.3).
                    self.tc_drift[i].note_remap();
                }
            }
            Command::DeckPause { idx } => {
                if let Some(d) = self.decks.get_mut(idx as usize) {
                    d.set_playing(false);
                }
            }
            Command::DeckSeek {
                idx,
                position_frames,
            } => self.jump(idx as usize, position_frames, Deck::set_position_frames),
            Command::DeckSetRate { idx, rate } => {
                if let Some(d) = self.decks.get_mut(idx as usize) {
                    d.set_rate(rate);
                }
            }
            Command::DeckSetKeyLock { idx, on } => {
                if let Some(d) = self.decks.get_mut(idx as usize) {
                    d.set_key_lock(on);
                }
            }
            Command::DeckSetStretchBackend { idx, backend } => {
                if let Some(d) = self.decks.get_mut(idx as usize) {
                    d.set_stretch_backend(backend);
                }
            }
            Command::DeckPanicPlay { idx } => {
                // FFI / UI path: `true` flags this engagement as
                // user-initiated so the timecode driver's
                // panic-branch doesn't auto-cancel on the next
                // `Locked` block. See `PanicPlayState.user_initiated`.
                self.engage_panic_play(idx as usize, true);
            }
            Command::DeckCancelPanicPlay { idx } => {
                self.cancel_panic_play(idx as usize);
            }
            Command::DeckSetGain { idx, gain } => {
                if let Some(d) = self.decks.get_mut(idx as usize) {
                    d.set_gain(gain);
                }
            }
            Command::DeckSetLoop {
                idx,
                in_frames,
                out_frames,
            } => {
                if let Some(d) = self.decks.get_mut(idx as usize) {
                    d.set_loop(in_frames, out_frames);
                }
                // The loop's jump-back is a deliberate reposition — let
                // the drift monitor re-anchor like a seek.
                if let Some(m) = self.tc_drift.get_mut(idx as usize) {
                    m.note_remap();
                }
            }
            Command::DeckClearLoop { idx } => {
                if let Some(d) = self.decks.get_mut(idx as usize) {
                    d.clear_loop();
                }
                // Exiting a loop is a deliberate reposition: the playhead has
                // been wrapping in place while the groove advanced, so
                // re-anchor the drift monitor (slip-aware) instead of healing
                // the loop's worth of "lost" groove travel forward on the next
                // locked block — symmetric with DeckSetLoop.
                if let Some(m) = self.tc_drift.get_mut(idx as usize) {
                    m.note_remap();
                }
            }
            Command::DeckEngageEcho {
                idx,
                delay_frames,
                feedback,
                lp_coeff,
                beat_track_frames,
            } => {
                let i = idx as usize;
                if let Some(echo) = self.echo.get_mut(i) {
                    echo.engage(delay_frames as usize, feedback, lp_coeff);
                    self.echo_beat_line[i] = beat_track_frames;
                }
            }
            Command::DeckEchoFollow {
                idx,
                master,
                beat_track_frames,
                period_track_frames,
                room_period_secs,
            } => {
                if let Some(follow) = self.echo_follow.get_mut(idx as usize) {
                    *follow = EchoFollow {
                        master: (usize::from(master) < DECK_COUNT).then_some(usize::from(master)),
                        beat_track_frames,
                        period_track_frames,
                        room_period_secs,
                    };
                }
            }
            Command::DeckReleaseEcho { idx } => {
                let i = idx as usize;
                if let Some(echo) = self.echo.get_mut(i) {
                    echo.release();
                    self.echo_follow[i] = EchoFollow::NONE;
                    self.echo_beat_line[i] = f64::NAN;
                }
            }
            Command::DeckSetEchoParams {
                idx,
                feedback,
                lp_coeff,
            } => {
                if let Some(echo) = self.echo.get_mut(idx as usize) {
                    echo.set_params(feedback, lp_coeff);
                }
            }
            Command::DeckFireSirenPreset {
                idx,
                preset_id,
                delay_frames_override,
            } => {
                // The shot names its chip; an id past the bank is ignored.
                let i = idx as usize;
                if let Some(shot) = siren_shot(preset_id as usize).filter(|_| i < DECK_COUNT) {
                    // Snapped when nothing rings, so the first repeat of a
                    // new echo time does not dive.
                    #[allow(clippy::cast_precision_loss)]
                    let beat_ms =
                        delay_frames_override as f32 / self.sample_rate.max(1.0) * 1_000.0;
                    self.siren_echo_beat_ms[i] = beat_ms;
                    let echo_ms = siren_bank::echo_ms(self.siren_echo_knob_ms[i], beat_ms);
                    if echo_ms > 0.0 {
                        self.siren_echo[i].set_delay_ms(echo_ms);
                        if !self.siren_echo_active[i] {
                            self.siren_echo[i].snap_delay();
                        }
                    }
                    let speed = self.siren_speed[i];
                    match shot.voice {
                        SirenVoiceId::Box(tone) => {
                            self.box_siren[i].set_beat(beat_ms);
                            self.box_siren[i].press(tone);
                            self.box_siren_key[i] = preset_id;
                        }
                        SirenVoiceId::Snare => {
                            self.dub_snare[i].hit(usize::from(self.siren_snare));
                        }
                        SirenVoiceId::Laser => {
                            self.laser[i].press(siren_bank::laser_every_ms(beat_ms));
                        }
                        SirenVoiceId::Hk628(program) => {
                            self.hk628[i].trigger(dub_dsp::hk628_program(program));
                        }
                        SirenVoiceId::Ds01e(mode) => {
                            // Copy the precomputed MODE patch, apply the deck's
                            // PITCH / RATE / TRIGGER, and engage the analog voice.
                            if let Some(mut patch) = self.benidub_patches.get(mode).copied() {
                                patch.base_freq *= self.ds01e_pitch[i];
                                if self.ds01e_rate[i] > 0.0 {
                                    patch.lfo_rate = self.ds01e_rate[i];
                                }
                                if self.ds01e_continuous[i] {
                                    patch.gate_frames = 0; // latched sustain
                                }
                                if delay_frames_override > 0 {
                                    patch.delay_frames = delay_frames_override;
                                }
                                // The DUB knob's speed: lower and slower.
                                patch.base_freq *= speed;
                                patch.lfo_rate *= speed;
                                patch.gate_frames = scale_frames(patch.gate_frames, speed);
                                patch.sweep_frames = scale_frames(patch.sweep_frames, speed);
                                patch.sweep_step = patch.sweep_step.powf(speed);
                                self.siren[i].engage(&patch);
                            }
                        }
                        SirenVoiceId::Sn76477(preset) => {
                            if let Some(mut patch) = self.sn76477_presets.get(preset).copied() {
                                // The DUB knob's speed: lower and slower, the
                                // sweep the same shape over a longer time.
                                patch.vco_min_freq *= speed;
                                patch.vco_max_freq *= speed;
                                patch.slf_freq *= speed;
                                patch.noise_clock_freq *= speed;
                                patch.pitch_frames = scale_frames(patch.pitch_frames, speed);
                                patch.pitch_step = patch.pitch_step.powf(speed);
                                patch.gate_frames = scale_frames(patch.gate_frames, speed);
                                self.sn76477[i].trigger(&patch);
                            }
                        }
                    }
                }
            }
            Command::DeckLetGoSiren { idx, preset_id } => {
                let i = idx as usize;
                if i < DECK_COUNT {
                    match siren_shot(preset_id as usize).map(|s| s.voice) {
                        Some(SirenVoiceId::Laser) => self.laser[i].let_go(),
                        _ if self.box_siren_key[i] == preset_id => self.box_siren[i].let_go(),
                        _ => {}
                    }
                }
            }
            Command::DeckReleaseSiren { idx } => {
                if let Some(held) = self.box_siren.get_mut(idx as usize) {
                    held.release();
                }
                if let Some(snare) = self.dub_snare.get_mut(idx as usize) {
                    snare.release();
                }
                if let Some(laser) = self.laser.get_mut(idx as usize) {
                    laser.let_go();
                }
                if let Some(siren) = self.siren.get_mut(idx as usize) {
                    siren.release();
                }
                if let Some(chip) = self.sn76477.get_mut(idx as usize) {
                    chip.release();
                }
                if let Some(chip) = self.hk628.get_mut(idx as usize) {
                    chip.release();
                }
            }
            Command::Rig { idx, to } => {
                if let Some(rig) = self.rigs.get_mut(idx as usize) {
                    rig.apply(to);
                }
            }
            Command::DeckSetSirenControls {
                idx,
                speed,
                delay_ms,
                feedback,
                mix,
                volume,
                filter,
                echo_cut,
            } => {
                let i = idx as usize;
                if i < DECK_COUNT {
                    // The held siren, the laser and the HK628 bend now, under the hand;
                    // the other voices take the speed when they next fire.
                    self.box_siren[i].set_speed(speed);
                    self.laser[i].set_speed(speed);
                    self.hk628[i].set_speed(speed);
                    self.siren_speed[i] = speed.clamp(0.25, 4.0);
                    // Onboard echo (all setters pure → RT-safe). Beat-matched,
                    // the knob moves it from one length on the beat to the next.
                    self.siren_echo_knob_ms[i] = delay_ms;
                    let echo_ms = siren_bank::echo_ms(delay_ms, self.siren_echo_beat_ms[i]);
                    self.siren_echo[i].set_delay_ms(echo_ms);
                    self.siren_echo[i].set_feedback(feedback);
                    self.siren_echo[i].set_mix(mix);
                    self.siren_echo[i].set_filter(filter);
                    self.siren_echo[i].set_echo_cut(echo_cut);
                    // Run the echo whenever it's audible OR mid-cut (so the loop
                    // keeps recirculating under a cut and returns on release).
                    // Switched off, it keeps running until its mix has faded
                    // (`render_siren_into`), so a ringing tail is not cut.
                    if mix > 1.0e-3 || echo_cut {
                        self.siren_echo_active[i] = true;
                    }
                    self.siren_volume[i] = volume.clamp(0.0, 2.0);
                }
            }
            Command::DeckSetSirenSnareDub { idx, dub } => {
                if let Some(snare) = self.dub_snare.get_mut(idx as usize) {
                    snare.set_dub(dub);
                }
            }
            Command::SetSirenSnare { id } => {
                if usize::from(id) < dub_dsp::SNARE_PATCH_COUNT {
                    self.siren_snare = id;
                }
            }
            Command::DeckSetSirenVoice {
                idx,
                pitch_factor,
                rate_hz,
                continuous,
            } => {
                let i = idx as usize;
                if i < DECK_COUNT {
                    self.ds01e_pitch[i] = pitch_factor.clamp(0.25, 4.0);
                    self.ds01e_rate[i] = rate_hz.max(0.0);
                    self.ds01e_continuous[i] = continuous;
                }
            }
            Command::DeckSetControlMode { idx, mode } => {
                self.set_deck_control_mode(idx as usize, mode);
                // Crossing into/out of Timecode drive invalidates the
                // groove↔playhead anchor (the playhead may have moved on
                // another clock meanwhile).
                if let Some(m) = self.tc_drift.get_mut(idx as usize) {
                    m.note_remap();
                }
            }
            Command::DeckAutoControlMode { idx } => {
                if let Some(o) = self.control_override.get_mut(idx as usize) {
                    *o = false;
                }
            }
            Command::DeckTestTone { idx } => {
                // Never on top of music: a pip into a playing deck's
                // channel is a pip into the room.
                let i = idx as usize;
                if i < DECK_COUNT && !self.decks[i].is_playing() {
                    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                    let frames = (TEST_TONE_SECS * self.sample_rate) as u32;
                    self.test_tone_left[i] = frames;
                }
            }
            Command::DeckCalibrateTimecode { idx } => {
                if let Some(Some(input)) = self.timecode_inputs.get_mut(idx as usize) {
                    input.begin_calibration(CALIBRATION_FRAMES);
                }
            }
            Command::DeckLoad { idx, source, gain } => {
                // A real load over a quick scratch is the way out that
                // can never strand a deck: the park goes, not the load.
                self.abandon_quick_scratch(idx as usize);
                // A deck that hosted a doubled tune on its internal clock
                // gets its own mode back with the next record: the double
                // is over, and the DJ expects the platter to drive again.
                if let Some(mode) = self
                    .double_host_prior_mode
                    .get_mut(idx as usize)
                    .and_then(Option::take)
                {
                    self.set_deck_control_mode(idx as usize, mode);
                }
                // A record already turning under the needle starts the new
                // track the moment it lands, with the DJ's hand still on
                // the laptop: by the time it reaches the platter the
                // first beat has gone and the record wants winding back.
                // So there the track loads a little before its start.
                let turning = self.control_mode.get(idx as usize) == Some(&ControlMode::Timecode)
                    && !self
                        .panic_play_states
                        .get(idx as usize)
                        .is_some_and(|p| p.engaged)
                    && self
                        .timecode_inputs
                        .get(idx as usize)
                        .and_then(Option::as_ref)
                        .is_some_and(|input| input.policy().is_engaged())
                    && self
                        .decks
                        .get(idx as usize)
                        .is_some_and(|d| d.is_playing() && DISPLAY_PITCH_RATES.contains(&d.rate()));
                let Some(d) = self.decks.get_mut(idx as usize) else {
                    // Bad idx: bounce the new Arc back through the trash
                    // channel rather than drop here. Symmetric with the
                    // valid path — the audio thread never drops Arcs.
                    self.send_to_trash(source);
                    return;
                };
                if let Some(stand_in) = self.stand_in.as_mut() {
                    stand_in.new_track(idx as usize);
                }
                if let Some(turning) = self.turning.get_mut(idx as usize) {
                    turning.set(false);
                }
                let lead_frames = LOAD_LEAD_SECS * f64::from(source.sample_rate());
                d.swap_source(source);
                if turning {
                    d.set_position_frames(-lead_frames);
                }
                // Fresh track, fresh groove↔playhead mapping.
                if let Some(m) = self.tc_drift.get_mut(idx as usize) {
                    m.note_remap();
                }
                // Auto-gain (M16): apply the load-time normalization
                // gain atomically with the swap. The new track fades in
                // (via swap_source's de-click ramp) to this gain. Always
                // set — `1.0` for unanalyzed tracks — so a load never
                // inherits the previous track's normalization. This is a
                // read-once-and-hold value; the deck never observes the
                // library reactively.
                d.set_gain(gain);
                // A track loaded while DUB FX next door holds the room is
                // the next record. A deck on THRU plays its vinyl still.
                if self.control_mode[idx as usize] != ControlMode::Thru {
                    self.rigs[1 - idx as usize].next_record();
                }
                // No pitch of the last one's to keep.
                if !self.decks[idx as usize].is_playing() {
                    self.int_rate[idx as usize] = 1.0;
                }
                // The old track (if any) lives inside the deck's de-click
                // state while it fades and is swept after the block that
                // ends it. One that a second change displaced before it
                // was ever heard waits already — sweep that now.
                self.sweep_deck_disposal(idx as usize);
            }
            Command::SamplerLoad { slot, source } => {
                let Some(voice) = self.samplers.get_mut(slot as usize) else {
                    // Bad slot: bounce the new Arc rather than drop it
                    // here, symmetric with `DeckLoad`.
                    self.send_to_trash(source);
                    return;
                };
                if let Some(displaced) = voice.set_source(source) {
                    self.send_to_trash(displaced);
                }
            }
            Command::SamplerClear { slot } => {
                if let Some(voice) = self.samplers.get_mut(slot as usize) {
                    if let Some(displaced) = voice.clear_source() {
                        self.send_to_trash(displaced);
                    }
                }
            }
            Command::SamplerTrigger { slot, deck } => {
                if let Some(voice) = self.samplers.get_mut(slot as usize) {
                    voice.trigger(deck);
                }
            }
            Command::SamplerStop { slot } => {
                if let Some(voice) = self.samplers.get_mut(slot as usize) {
                    voice.stop();
                }
            }
            Command::SamplerSetGain { slot, gain } => {
                if let Some(voice) = self.samplers.get_mut(slot as usize) {
                    voice.set_gain(gain);
                }
            }
            Command::SamplerLevel(level) => {
                if level.is_finite() {
                    self.sampler_level_to = level.clamp(0.0, 2.0);
                }
            }
            Command::DeckQuickScratchEngage {
                deck,
                slot,
                double_to,
                record,
            } => {
                self.quick_scratch_engage(deck as usize, slot, double_to.map(usize::from), record);
            }
            Command::DeckQuickScratchRecord { deck, record } => {
                self.quick_scratch_record(deck as usize, record);
            }
            Command::DeckQuickScratchRelease { deck } => {
                self.quick_scratch_release(deck as usize);
            }
            Command::DeckInstantDouble { from, to } => {
                if from == to {
                    return;
                }
                let (from_idx, to_idx) = (from as usize, to as usize);
                self.abandon_quick_scratch(to_idx);
                // Read everything off the source deck first: the
                // borrow checker will not let both decks be borrowed
                // mutably, and an `Arc::clone` here is a refcount bump,
                // not an allocation.
                let Some(src) = self.decks.get(from_idx) else {
                    return;
                };
                let Some(source) = src.source().map(std::sync::Arc::clone) else {
                    // Nothing loaded to double. Leaving the destination
                    // alone beats clearing it — a mis-keyed shortcut
                    // mid-set should do nothing, not empty a deck.
                    return;
                };
                let position = src.position_frames();
                let (gain, playing, rate) = (src.gain(), src.is_playing(), src.rate());
                let (loop_region, key_lock) = (src.loop_region(), src.key_lock());

                let Some(dst) = self.decks.get_mut(to_idx) else {
                    return;
                };
                // Mirror the transport *before* the swap. Juggling
                // starts from a playing deck, and a copy that landed
                // paused would have to be started by hand and would no
                // longer be in sync. (Under timecode the driver
                // overwrites both on the next block, so this only bites
                // in internal mode — where it is exactly what is
                // wanted.) Ordering matters because `set_playing`
                // de-clicks on a transition: doing it after the swap
                // would fade the just-installed track out and back in,
                // instead of the outgoing one.
                dst.set_rate(rate);
                dst.set_playing(playing);
                dst.set_key_lock_as(key_lock);
                self.int_rate[to_idx] = rate;
                // Same track, so the same load-time normalization.
                dst.take_over(source, position, gain, loop_region);

                // Where a controller stands in for the rig, the record under
                // the copy is Dub's own and has to turn as the first one's
                // does, or the next block stops what was started above.
                let on_platter = |idx: usize| self.control_mode[idx] == ControlMode::Timecode;
                let source = (!on_platter(from_idx)).then_some((playing, rate));
                let to_platter = on_platter(to_idx);
                if let Some(s) = self.stand_in.as_mut() {
                    s.double(from_idx, to_idx, source, to_platter, position);
                }

                self.turning[to_idx] = self.turning[from_idx].clone();
                if let Some(m) = self.tc_drift.get_mut(to_idx) {
                    m.note_remap();
                }
                self.sweep_deck_disposal(to_idx);
            }
            Command::SetMasterGain { gain } => {
                self.master_gain = gain;
            }
            Command::AttachTimecodeInput { idx, input } => {
                let Some(slot) = self.timecode_inputs.get_mut(idx as usize) else {
                    // Bad idx: we cannot drop the box here on the
                    // audio thread (it owns a HeapCons + Vec<f32> +
                    // Decoder, all of which dealloc on drop). Bounce
                    // it back through the timecode trash channel for
                    // main-thread disposal — symmetric with the
                    // bad-idx branch in `Command::DeckLoad`.
                    self.send_timecode_input_to_trash(input);
                    return;
                };
                // Replace-and-trash. If the slot was empty, the
                // displaced value is `None` and there's nothing to
                // dispose. If it was occupied (mid-stream re-cal),
                // the old `TimecodeInput` is moved out *boxed* and
                // shipped back through the trash channel for
                // main-thread drop.
                let displaced = slot.replace(*input);
                if let Some(old) = displaced {
                    self.send_timecode_input_to_trash(Box::new(old));
                }
                // A fresh input names its record from scratch.
                self.tc_vinyl_seq[idx as usize] = 0;
                self.tc_counting[idx as usize] = false;
            }
            Command::AttachThruSource { idx, source } => {
                let Some(slot) = self.thru_sources.get_mut(idx as usize) else {
                    // Bad idx: bounce back through the thru-source
                    // trash channel — symmetric with the M5.4.5
                    // bad-idx branch above.
                    self.send_thru_source_to_trash(source);
                    return;
                };
                let displaced = slot.replace(*source);
                if let Some(old) = displaced {
                    self.send_thru_source_to_trash(Box::new(old));
                }
            }
        }
    }

    /// Harvest any `Arc<Track>` orphaned by this deck — finished
    /// crossfades and pending disposals from back-to-back transport
    /// changes — and route them through the trash channel. Cheap
    /// (mostly two `Option::take()` checks) and called from the
    /// engine's command-application and post-render sweeps.
    /// PRD §7.2: a parked tune keeps running underneath a quick scratch
    /// (slip), so its clock ticks here, once per block, and the header
    /// sees where it has got to.
    fn advance_quick_scratch(&mut self, block_frames: usize) {
        for idx in 0..DECK_COUNT {
            let Some(parked) = self.quick_scratch[idx].as_mut() else {
                continue;
            };
            parked.advance(block_frames, f64::from(self.sample_rate));
            // A doubled tune is *playing* on the other deck; that is
            // where it is, not where the ghost thinks. The ghost keeps
            // counting underneath in case the double goes away.
            let live = parked.doubled_to.and_then(|other| {
                let other = usize::from(other);
                let held = self.decks.get(other)?.source()?;
                let tune = parked.track.as_ref()?;
                std::sync::Arc::ptr_eq(held, tune).then(|| self.decks[other].position_secs())
            });
            self.decks[idx]
                .store_quick_scratch(parked.slot, live.unwrap_or_else(|| parked.position_secs()));
        }
    }

    /// PRD §7.2: put sampler slot `slot` on deck `idx`, parking its
    /// track — or, if a scratch is already engaged there, swap the
    /// sample and keep the park. See [`quick_scratch`] for the return
    /// rule. Everything here is a refcount bump or a field write.
    ///
    /// `record` is the slot's sample pressed for scratching and goes on in
    /// its place ([`dub_io::press_sample`]).
    fn quick_scratch_engage(
        &mut self,
        idx: usize,
        slot: u8,
        double_to: Option<usize>,
        record: Option<std::sync::Arc<dub_io::Track>>,
    ) {
        let own = self.samplers.get(slot as usize).and_then(|v| v.source());
        // An empty slot is a mis-press, not a reason to empty a deck.
        let (Some(own), true) = (own, idx < DECK_COUNT) else {
            if let Some(record) = record {
                self.send_to_trash(record);
            }
            return;
        };
        let sample = record.unwrap_or_else(|| std::sync::Arc::clone(own));
        let sample_gain = self.samplers[slot as usize].gain();

        if let Some(parked) = self.quick_scratch[idx].as_mut() {
            parked.slot = slot;
        } else {
            let deck = &self.decks[idx];
            let track = deck.source().map(std::sync::Arc::clone);
            let (position, gain) = (deck.position_frames(), deck.gain());
            let (loop_region, key_lock) = (deck.loop_region(), deck.key_lock());
            // On a controller it is known whether the platter runs, and how
            // fast, whatever the hand on it does.
            let (playing, rate) = self
                .stand_in
                .as_ref()
                .filter(|_| self.control_mode[idx] == ControlMode::Timecode)
                .map_or((deck.is_playing(), deck.rate()), |s| {
                    (s.plays(idx), s.tempo(idx))
                });
            let mut parked = crate::quick_scratch::ParkedTrack {
                track,
                position_frames: position,
                // Slip only makes sense forward: a deck being pulled
                // back or held still on engage has nowhere to run to.
                ghost_rate: (playing && rate > 0.0).then_some(rate),
                was_playing: playing,
                gain,
                loop_region,
                key_lock,
                slot,
                doubled_to: None,
                host: None,
            };
            if let Some(other) = double_to {
                self.lend_tune(idx, other, &mut parked);
            }
            self.quick_scratch[idx] = Some(parked);
        }

        let deck = &mut self.decks[idx];
        deck.swap_source(sample);
        deck.set_position_frames(0.0);
        deck.set_gain(sample_gain);
        if let Some(m) = self.tc_drift.get_mut(idx) {
            m.note_remap();
        }
        let parked_secs = self.quick_scratch[idx]
            .as_ref()
            .map_or(0.0, crate::quick_scratch::ParkedTrack::position_secs);
        self.decks[idx].store_quick_scratch(slot, parked_secs);
        self.sweep_deck_disposal(idx);
    }

    /// The tune parked under a scratch on deck `idx` goes over to deck
    /// `other`, out of the other mixer channel, while the sample is cut
    /// against it here: playing if it plays, standing if it stands (Daniel,
    /// 2026-12-29).
    ///
    /// Only with a tune to double and a different deck to take it, and never
    /// one on THRU or DUB FX: that deck's transport says stopped while a real
    /// record is playing through it.
    fn lend_tune(
        &mut self,
        idx: usize,
        other: usize,
        parked: &mut crate::quick_scratch::ParkedTrack,
    ) {
        let mode = self.control_mode.get(other);
        let (Some(tune), true) = (
            parked.track.as_ref().map(std::sync::Arc::clone),
            other != idx && mode.is_some_and(|mode| mode.hosts_a_double()),
        ) else {
            return;
        };
        let plays = self.tune_plays(idx);
        // The pitch the tune crosses at: under timecode the smoothed
        // value the PITCH readout shows, not the instantaneous platter
        // rate — the press itself can be a jitter. Internal decks
        // already run at a steady rate.
        let rate = if self.control_mode[idx] == ControlMode::Timecode {
            self.tc_display_value[idx]
        } else {
            self.decks[idx].rate()
        };
        let rate = if rate.is_finite() && rate > 0.0 {
            rate
        } else {
            1.0
        };
        self.abandon_quick_scratch(other);
        // Park what the host has, to give back at release.
        parked.host = Some(crate::quick_scratch::HostPark::of(&self.decks[other]));
        let on_timecode = self.control_mode[other] == ControlMode::Timecode;
        if let Some(s) = self.stand_in.as_mut().filter(|_| on_timecode) {
            // A controller's deck has a platter of Dub's own, which can turn
            // at once.
            s.host(idx, other, (plays, rate), parked.position_frames);
        } else if plays && on_timecode {
            // Beside a turntable the tune plays on the deck's internal clock
            // at the originating platter's pitch: no record has to be
            // spinning there, and the beat does not move when the tune
            // crosses and comes back. The deck's own mode comes back at
            // release, or with its next load. A tune that stands needs no
            // clock, and waits for that deck's record.
            if self.double_host_prior_mode[other].is_none() {
                self.double_host_prior_mode[other] = Some(ControlMode::Timecode);
            }
            self.cancel_panic_play(other);
            self.control_mode[other] = ControlMode::Internal;
        }
        let dst = &mut self.decks[other];
        dst.set_rate(rate);
        dst.set_playing(plays);
        dst.set_key_lock_as(parked.key_lock);
        self.int_rate[other] = rate;
        dst.take_over(
            tune,
            parked.position_frames,
            parked.gain,
            parked.loop_region,
        );
        if let Some(m) = self.tc_drift.get_mut(other) {
            m.note_remap();
        }
        self.sweep_deck_disposal(other);
        // Should the other deck lose it, it comes back from here.
        parked.ghost_rate = plays.then_some(rate);
        parked.was_playing = plays;
        #[allow(clippy::cast_possible_truncation)]
        {
            parked.doubled_to = Some(other as u8);
        }
    }

    /// Whether the tune on deck `idx` is one that plays, under a hand or not.
    /// A controller's PLAY says so, and INT; a turntable has to be watched
    /// ([`quick_scratch::Turning`]).
    fn tune_plays(&self, idx: usize) -> bool {
        let deck = &self.decks[idx];
        if self.control_mode[idx] != ControlMode::Timecode {
            return deck.is_playing();
        }
        self.stand_in.as_ref().map_or_else(
            || {
                let now = deck.is_playing() && DISPLAY_PITCH_RATES.contains(&deck.rate());
                now || self.turning[idx].plays()
            },
            |s| s.plays(idx),
        )
    }

    /// Watch the turntables for [`Self::tune_plays`]. Under a scratch the
    /// deck has the sample, and the record says nothing about the tune.
    fn watch_turntables(&mut self, block_frames: usize) {
        #[allow(clippy::cast_precision_loss)]
        let secs = block_frames as f64 / f64::from(self.sample_rate);
        for idx in 0..DECK_COUNT {
            let deck = &self.decks[idx];
            if self.quick_scratch[idx].is_some() {
                continue;
            }
            if self.control_mode[idx] == ControlMode::Timecode {
                let rate = if deck.is_playing() { deck.rate() } else { 0.0 };
                self.turning[idx].update(rate, secs);
            } else {
                self.turning[idx].set(deck.is_playing());
            }
        }
    }

    /// The record under the scratch on deck `idx`, pressed again: it goes on
    /// at the position the last one was at, which is the same place on the
    /// platter, and the sticker keeps its hold. A record that comes round
    /// may be laps in; the one that plays once goes on in the lap.
    fn quick_scratch_record(&mut self, idx: usize, record: std::sync::Arc<dub_io::Track>) {
        if self.quick_scratch.get(idx).is_none_or(Option::is_none) {
            self.send_to_trash(record);
            return;
        }
        let deck = &mut self.decks[idx];
        let here = deck.position_frames();
        #[allow(clippy::cast_precision_loss)]
        let lap = deck
            .source()
            .filter(|on| on.repeats() && !record.repeats())
            .map(|on| on.frames() as f64)
            .filter(|lap| *lap > 0.0);
        let at = lap.map_or(here, |lap| here.rem_euclid(lap));
        deck.swap_source(record);
        deck.set_position_frames(at);
        if lap.is_some() {
            if let Some(m) = self.tc_drift.get_mut(idx) {
                m.note_remap();
            }
        }
        self.sweep_deck_disposal(idx);
    }

    /// PRD §7.2: the parked track comes back. The sample's `Arc` leaves
    /// through the deck's de-click state like any displaced source;
    /// the sampler slot still holds its own.
    fn quick_scratch_release(&mut self, idx: usize) {
        let Some(mut parked) = self.quick_scratch.get_mut(idx).and_then(Option::take) else {
            return;
        };
        if idx >= DECK_COUNT {
            return;
        }
        // Doubled, and the other deck still has the tune: come back at
        // its *live* position, in sync, and give the other deck back
        // what it had.
        let live = parked.doubled_to.map(usize::from).and_then(|other| {
            let held = self.decks.get(other)?.source()?;
            let tune = parked.track.as_ref()?;
            std::sync::Arc::ptr_eq(held, tune).then(|| {
                let d = &self.decks[other];
                (other, d.position_frames(), d.is_playing(), d.rate())
            })
        });
        if let Some((other, ..)) = live {
            let host = &self.decks[other];
            parked.loop_region = host.loop_region();
            let key_lock = host.key_lock();
            if key_lock != parked.key_lock {
                self.decks[idx].set_key_lock_as(key_lock);
            }
        }
        let host = parked.host.take();
        match (live, host) {
            (Some((other, ..)), Some(host)) => self.revert_double_host(other, host),
            // The double is gone (the host was loaded over): its park is
            // moot, and its `Arc` leaves through the trash.
            (_, Some(host)) => {
                if let Some(track) = host.track {
                    self.send_to_trash(track);
                }
            }
            _ => {}
        }
        let live = live.map(|(_, position, playing, rate)| (position, playing, rate));
        // The room has been hearing it: it does not stop for coming back.
        if live.is_some_and(|(_, playing, _)| playing)
            && self.control_mode[idx] == ControlMode::Timecode
        {
            if let Some(s) = self.stand_in.as_mut() {
                s.keep_playing(idx);
            }
        }
        let deck = &mut self.decks[idx];
        // Transport first, so the de-click fades the sample out rather
        // than the returning tune — same ordering as Instant Doubles.
        // Also the reason the empty arm sets it: `clear_source` leaves
        // the flag alone, and an empty deck the platter had running the
        // sample would come back empty *and playing*.
        let (position, playing) = match live {
            Some((position, playing, rate)) => {
                deck.set_rate(rate);
                self.int_rate[idx] = rate;
                (position, playing)
            }
            None => (parked.position_frames, parked.was_playing),
        };
        deck.set_playing(playing);
        self.turning[idx].set(playing);
        if let Some(track) = parked.track {
            deck.take_over(track, position, parked.gain, parked.loop_region);
        } else {
            deck.clear_source();
        }
        if let Some(m) = self.tc_drift.get_mut(idx) {
            m.note_remap();
        }
        self.decks[idx].store_quick_scratch(crate::quick_scratch::QUICK_SCRATCH_NONE, 0.0);
        self.sweep_deck_disposal(idx);
    }

    /// Give a host deck back what it had before a tune was doubled onto
    /// it: its track at its position, its transport, and its control
    /// mode — unless the DJ flipped the mode themselves meanwhile, which
    /// cleared the pending restore and stands.
    fn revert_double_host(&mut self, other: usize, host: crate::quick_scratch::HostPark) {
        if other >= DECK_COUNT {
            return;
        }
        if let Some(mode) = self.double_host_prior_mode[other].take() {
            self.cancel_panic_play(other);
            self.control_mode[other] = mode;
        }
        let deck = &mut self.decks[other];
        // Transport first, in both arms: `clear_source` leaves the
        // playing flag alone, and a host that was empty would otherwise
        // stay "playing" nothing — which the next press reads as busy
        // and refuses to double onto.
        deck.set_rate(host.rate);
        self.int_rate[other] = host.rate;
        deck.set_playing(host.playing);
        deck.set_key_lock_as(host.key_lock);
        match host.track {
            Some(track) => {
                deck.take_over(track, host.position_frames, host.gain, host.loop_region);
            }
            None => deck.clear_source(),
        }
        self.turning[other].set(host.playing);
        if let Some(s) = self.stand_in.as_mut() {
            s.give_back(other, host.position_frames);
        }
        if let Some(m) = self.tc_drift.get_mut(other) {
            m.note_remap();
        }
        self.sweep_deck_disposal(other);
    }

    /// Drop a park without restoring it — the deck is being loaded
    /// over. The parked `Arc` goes through the trash channel; the
    /// audio thread never drops one.
    fn abandon_quick_scratch(&mut self, idx: usize) {
        let Some(parked) = self.quick_scratch.get_mut(idx).and_then(Option::take) else {
            return;
        };
        if let Some(track) = parked.track {
            self.send_to_trash(track);
        }
        if let Some(track) = parked.host.and_then(|h| h.track) {
            self.send_to_trash(track);
        }
        if let Some(deck) = self.decks.get(idx) {
            deck.store_quick_scratch(crate::quick_scratch::QUICK_SCRATCH_NONE, 0.0);
        }
    }

    fn sweep_deck_disposal(&mut self, idx: usize) {
        while let Some(track) = self
            .decks
            .get_mut(idx)
            .and_then(Deck::take_pending_disposal)
        {
            self.send_to_trash(track);
        }
    }

    /// Push an old `Arc<Track>` back to the main thread for disposal.
    /// On overflow (channel full) `mem::forget` the Arc and bump the
    /// overflow counter — leaking is the lesser evil compared with a
    /// `dealloc` on the audio thread, and the counter surfaces the
    /// violation to the UI.
    fn send_to_trash(&mut self, arc: std::sync::Arc<dub_io::Track>) {
        use ringbuf::traits::Producer;
        let Some(trash_tx) = self.trash_tx.as_mut() else {
            // No trash channel — offline engine. `Engine::new` is by
            // definition not the audio thread, so a `dealloc` here is
            // acceptable. (DeckLoad is unreachable here in practice
            // because it can only be sent through an EngineHandle, and
            // EngineHandle is only paired with the channel-bearing
            // Engine.)
            drop(arc);
            return;
        };
        if let Err(rejected) = trash_tx.try_push(arc) {
            std::mem::forget(rejected);
            if let Some(counter) = self.trash_overflow.as_ref() {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    /// Push an old [`Box<TimecodeInput>`] back to the main thread for
    /// disposal (M5.4.5). Symmetric to [`Self::send_to_trash`] for
    /// `Arc<Track>`. On overflow (channel full) `mem::forget` the box
    /// and bump the timecode overflow counter — leaking is the lesser
    /// evil compared with a `dealloc` on the audio thread.
    fn send_timecode_input_to_trash(&mut self, boxed: Box<TimecodeInput>) {
        use ringbuf::traits::Producer;
        let Some(trash_tx) = self.trash_tx_timecode.as_mut() else {
            // No trash channel — offline engine. `Engine::new` callers
            // never go through `Command::AttachTimecodeInput` because
            // the command is only producible by an `EngineHandle`,
            // which is only paired with the channel-bearing engine.
            // Defensive fallback: drop here.
            drop(boxed);
            return;
        };
        if let Err(rejected) = trash_tx.try_push(boxed) {
            std::mem::forget(rejected);
            if let Some(counter) = self.trash_overflow_timecode.as_ref() {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }

    /// Push an old [`Box<ThruSource>`] back to the main thread for
    /// disposal (M7). Symmetric to [`Self::send_timecode_input_to_trash`].
    /// On overflow (channel full) `mem::forget` the box and bump the
    /// thru overflow counter — leaking is the lesser evil compared
    /// with a `dealloc` on the audio thread.
    fn send_thru_source_to_trash(&mut self, boxed: Box<ThruSource>) {
        use ringbuf::traits::Producer;
        let Some(trash_tx) = self.trash_tx_thru.as_mut() else {
            // Offline engine — `Engine::new` callers never go through
            // `Command::AttachThruSource`. Defensive fallback: drop
            // here. (Equivalent to the timecode variant's reasoning.)
            drop(boxed);
            return;
        };
        if let Err(rejected) = trash_tx.try_push(boxed) {
            std::mem::forget(rejected);
            if let Some(counter) = self.trash_overflow_thru.as_ref() {
                counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use assert_no_alloc::AllocDisabler;
    use dub_io::Track;

    #[global_allocator]
    static A: AllocDisabler = AllocDisabler;

    #[test]
    fn engine_constructs() {
        let engine = Engine::new(48_000.0, 64);
        assert!((engine.sample_rate() - 48_000.0).abs() < f32::EPSILON);
        assert_eq!(engine.block_size(), 64);
        for i in 0..DECK_COUNT {
            assert!(engine.deck(i).source().is_none());
        }
    }

    #[test]
    fn render_with_no_decks_loaded_is_silent() {
        let mut engine = Engine::new(48_000.0, 64);
        let mut buffer = vec![1.0f32; 128];
        let mut rt = RealtimeContext::new();

        assert_no_alloc::assert_no_alloc(|| {
            engine.render(&mut rt, &mut buffer);
        });

        #[allow(clippy::float_cmp)]
        for sample in &buffer {
            assert_eq!(*sample, 0.0);
        }
    }

    #[test]
    fn render_with_loaded_deck_is_alloc_free() {
        let track = Arc::new(
            Track::from_interleaved(vec![0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8], 48_000, 2)
                .unwrap(),
        );
        let mut engine = Engine::new(48_000.0, 4);
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).set_playing(true);
        // Skip past the M3.5 fade-in ramp so we observe raw playback.
        engine.deck_mut(0).quiesce_declick_for_test();

        let mut buffer = vec![0.0f32; 8];
        let mut rt = RealtimeContext::new();

        assert_no_alloc::assert_no_alloc(|| {
            engine.render(&mut rt, &mut buffer);
        });

        // Track is { 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8 } interleaved
        // (4 stereo frames). Engine renders 4 frames at unity rate from
        // position 0. Output should match the track exactly.
        let expected = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        for (got, want) in buffer.iter().zip(expected.iter()) {
            assert!((got - want).abs() < 1e-6, "got {got} want {want}");
        }
    }

    // --- M5.5 routing tests --------------------------------------------
    //
    // These pin the contract that:
    //  1. `render` and `render_routed(2, INTERNAL_MIXER_ROUTING)` produce
    //     bit-identical output (M4 backwards compatibility).
    //  2. With non-overlapping routing on a 4-channel buffer, each deck's
    //     audio lands ONLY in its assigned channel pair — the other half
    //     is exactly zero (no cross-talk between deck A and deck B).
    //  3. Both decks routed to the same channel pair sum (= internal
    //     mixer); same as the M4 path.
    //  4. `None` in routing fully drops a deck's contribution (transport
    //     state continues to advance, but the buffer stays zero where
    //     that deck would have written).

    /// Build an engine with two decks loaded with distinct constant-
    /// valued tracks. Deck 0 outputs 0.4 on every sample; deck 1
    /// outputs 0.7. With unity gain + master gain, the engine output
    /// reflects deck 0's L=0.4 R=0.4 + deck 1's L=0.7 R=0.7 in the
    /// internal mixer (= 1.1 per sample).
    fn engine_with_two_decks(deck0_v: f32, deck1_v: f32) -> Engine {
        let t0 = Arc::new(Track::from_interleaved(vec![deck0_v; 64], 48_000, 2).unwrap());
        let t1 = Arc::new(Track::from_interleaved(vec![deck1_v; 64], 48_000, 2).unwrap());
        let mut engine = Engine::new(48_000.0, 16);
        engine.deck_mut(0).set_source(t0);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.deck_mut(1).set_source(t1);
        engine.deck_mut(1).set_playing(true);
        engine.deck_mut(1).quiesce_declick_for_test();
        engine
    }

    /// An echo told to follow the other deck settles its laps on that
    /// deck's beat, read off its grid and its playhead as it plays: deck B
    /// at 125 BPM on a 48 kHz track, a quarter beat out, under a 120 BPM
    /// throw from deck A.
    #[test]
    fn an_echo_settles_on_the_master_decks_beat() {
        let long = |v: f32| {
            Arc::new(Track::from_interleaved(vec![v; 48_000 * 60 * 2], 48_000, 2).unwrap())
        };
        let mut engine = Engine::new(48_000.0, 16);
        for (i, v) in [(0, 0.3f32), (1, 0.5)] {
            engine.deck_mut(i).set_source(long(v));
            engine.deck_mut(i).set_playing(true);
            engine.deck_mut(i).quiesce_declick_for_test();
        }
        engine.deck_mut(1).set_position_frames(5_760.0);
        engine.deck_mut(1).quiesce_declick_for_test();
        let lp = dub_dsp::one_pole_coeff(8_000.0, 48_000.0);
        engine.apply_command(Command::DeckEngageEcho {
            idx: 0,
            delay_frames: 24_000,
            feedback: 0.6,
            lp_coeff: lp,
            beat_track_frames: 100.0,
        });
        engine.apply_command(Command::DeckEchoFollow {
            idx: 0,
            master: 1,
            beat_track_frames: 0.0,
            period_track_frames: 23_040.0,
            room_period_secs: 0.48,
        });
        let mut out = vec![0.0_f32; 256 * 4];
        let mut rt = RealtimeContext::new();
        let mut furthest = 0.0f64;
        for _ in 0..(48_000 * 20 / 256) {
            engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
            furthest = furthest.max((engine.echo[0].delay() - 23_040.0).abs());
        }
        let delay = engine.echo[0].delay();
        assert!(
            (delay - 23_040.0).abs() < 2.0,
            "settled at a delay of {delay}"
        );
        assert!(
            furthest > 1_000.0,
            "it pulled onto the beat on the way: {furthest}"
        );
    }

    #[test]
    fn render_routed_internal_mixer_matches_render() {
        // M4 backward compat: render_routed with INTERNAL_MIXER_ROUTING
        // and 2 channels must produce the same samples as render().
        let mut engine_a = engine_with_two_decks(0.3, 0.5);
        let mut engine_b = engine_with_two_decks(0.3, 0.5);
        let mut buf_a = vec![0.0_f32; 32];
        let mut buf_b = vec![0.0_f32; 32];
        let mut rt = RealtimeContext::new();
        engine_a.render(&mut rt, &mut buf_a);
        engine_b.render_routed(&mut rt, &mut buf_b, 2, &INTERNAL_MIXER_ROUTING);
        for (i, (a, b)) in buf_a.iter().zip(buf_b.iter()).enumerate() {
            assert!(
                (a - b).abs() < 1e-9,
                "frame {i}: render={a} render_routed={b}"
            );
        }
        // Both should equal 0.3 + 0.5 = 0.8 on every sample (deck 0 and
        // deck 1 sum into ch 0+1).
        for s in &buf_a {
            assert!((s - 0.8).abs() < 1e-6, "got {s}, expected 0.8");
        }
    }

    #[test]
    fn render_routed_external_4ch_isolates_decks() {
        // Deck 0 → ch 0+1, Deck 1 → ch 2+3 (the M5.5 SL3 / external-
        // mixer scenario). Each deck's audio MUST land ONLY in its
        // pair; the other pair MUST be exactly the level it would be
        // without that deck (i.e. 0 here, because the OTHER deck isn't
        // routed there).
        let mut engine = engine_with_two_decks(0.3, 0.7);
        // 16 frames × 4 channels = 64 samples
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
        for (i, frame) in out.chunks_exact(4).enumerate() {
            assert!(
                (frame[0] - 0.3).abs() < 1e-6 && (frame[1] - 0.3).abs() < 1e-6,
                "frame {i}: deck 0 should be on ch 0+1, got [{}, {}, {}, {}]",
                frame[0],
                frame[1],
                frame[2],
                frame[3],
            );
            assert!(
                (frame[2] - 0.7).abs() < 1e-6 && (frame[3] - 0.7).abs() < 1e-6,
                "frame {i}: deck 1 should be on ch 2+3, got [{}, {}, {}, {}]",
                frame[0],
                frame[1],
                frame[2],
                frame[3],
            );
        }
    }

    /// Preferences ▸ Audio's CLICK: a quarter-second 1 kHz tone on one
    /// deck's pair and nowhere else, faded at both ends — the way a DJ
    /// finds which mixer channel a deck lands on. Refused while the deck
    /// plays, and allocation-free like the rest of the render.
    #[test]
    #[allow(clippy::cast_precision_loss)]
    fn the_test_tone_lands_on_its_deck_pair_only() {
        let sr = 48_000.0_f32;
        let mut engine = Engine::new(sr, 256);
        let mut rt = RealtimeContext::new();
        engine.apply_command(Command::DeckTestTone { idx: 1 });
        let mut out = vec![0.0_f32; 256 * 4];
        let (mut peak_b, mut peak_a, mut sounding) = (0.0_f32, 0.0_f32, 0_usize);
        let mut first_frame = None;
        for _ in 0..80 {
            out.fill(0.0);
            assert_no_alloc::assert_no_alloc(|| {
                engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
            });
            for frame in out.chunks_exact(4) {
                peak_a = peak_a.max(frame[0].abs()).max(frame[1].abs());
                peak_b = peak_b.max(frame[2].abs());
                assert!(
                    (frame[2] - frame[3]).abs() < 1e-7,
                    "the tone is not on both sides"
                );
                if frame[2] != 0.0 {
                    sounding += 1;
                    first_frame.get_or_insert(frame[2]);
                }
            }
        }
        assert!(peak_a < 1e-9, "the tone leaked onto deck A's pair");
        assert!((peak_b - TEST_TONE_LEVEL).abs() < 0.01, "peak {peak_b}");
        let secs = sounding as f32 / sr;
        assert!((secs - TEST_TONE_SECS).abs() < 0.01, "sounded {secs} s");
        assert!(
            first_frame.unwrap_or(1.0).abs() < 0.01,
            "it starts with a click, not a fade"
        );

        let track =
            Arc::new(Track::from_interleaved(vec![0.0_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(1).set_source(track);
        engine.deck_mut(1).set_playing(true);
        engine.apply_command(Command::DeckTestTone { idx: 1 });
        out.fill(0.0);
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
        assert!(
            out.chunks_exact(4).all(|f| f[2] == 0.0),
            "a test tone over a playing deck"
        );
    }

    #[test]
    fn render_routed_overlapping_decks_sum_like_internal_mixer() {
        // Both decks → ch 0+1 of a 4-channel buffer. Behaves exactly
        // like the internal mixer for the first pair; ch 2+3 stay
        // zero. This is the property that lets the engine support both
        // M4 and M5.5 with one primitive.
        let mut engine = engine_with_two_decks(0.3, 0.5);
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(0)]);
        for (i, frame) in out.chunks_exact(4).enumerate() {
            assert!(
                (frame[0] - 0.8).abs() < 1e-6 && (frame[1] - 0.8).abs() < 1e-6,
                "frame {i}: ch 0+1 should sum to 0.8, got {frame:?}",
            );
            #[allow(clippy::float_cmp)]
            {
                assert_eq!(frame[2], 0.0, "frame {i}: ch 2 must stay zero");
                assert_eq!(frame[3], 0.0, "frame {i}: ch 3 must stay zero");
            }
        }
    }

    #[test]
    fn render_routed_none_drops_deck() {
        // Deck 0 routed; deck 1 = None (dropped). Deck 1's audio never
        // appears in the buffer. Deck 1's transport state does NOT
        // advance — see render_routed_none_does_not_advance_transport
        // for the rationale (routing is hardware-mapping, not muting;
        // use Deck::set_gain(0.0) for mute semantics that preserve
        // transport ticking).
        let mut engine = engine_with_two_decks(0.3, 0.7);
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), None]);
        for (i, frame) in out.chunks_exact(4).enumerate() {
            assert!(
                (frame[0] - 0.3).abs() < 1e-6 && (frame[1] - 0.3).abs() < 1e-6,
                "frame {i}: deck 0 on ch 0+1 expected 0.3, got {frame:?}",
            );
            #[allow(clippy::float_cmp)]
            {
                assert_eq!(frame[2], 0.0, "frame {i}: ch 2 must stay zero");
                assert_eq!(frame[3], 0.0, "frame {i}: ch 3 must stay zero");
            }
        }
    }

    /// The output meter reads what leaves each deck's pair — the thing a
    /// DJ asks when nothing comes out of the mixer channel.
    #[test]
    fn each_deck_meters_what_it_sends() {
        let mut engine = engine_with_two_decks(0.3, 0.7);
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
        });
        let (peak_a, routed_a) = engine.deck(0).shared().load_output();
        let (peak_b, routed_b) = engine.deck(1).shared().load_output();
        assert!(routed_a && routed_b);
        assert!((peak_a - 0.3).abs() < 1e-3, "deck A peak {peak_a}");
        assert!((peak_b - 0.7).abs() < 1e-3, "deck B peak {peak_b}");
    }

    #[test]
    fn an_unrouted_deck_reads_no_output() {
        let mut engine = engine_with_two_decks(0.3, 0.7);
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), None]);
        #[allow(clippy::float_cmp)]
        {
            assert_eq!(engine.deck(1).shared().load_output(), (0.0, false));
        }
        assert!(engine.deck(0).shared().load_output().1);
    }

    #[test]
    fn render_routed_none_does_not_advance_transport() {
        // Unrouted decks are skipped end-to-end — their transport
        // doesn't tick. This pins the M5.5 design choice: routing is a
        // hardware-mapping concern, not a mute mechanism. If the user
        // wants to silence a deck while letting it play through, the
        // M2 per-deck gain knob (`Deck::set_gain(0.0)`) is the right
        // tool. Reusing routing as a mute would couple unrelated
        // concerns and invite weird gotchas (declick envelope state
        // continues to advance on a deck the user thinks is "off",
        // making the next routing flip click).
        let mut engine = engine_with_two_decks(0.3, 0.7);
        let pos_before = engine.deck(1).position_frames();
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), None]);
        let pos_after = engine.deck(1).position_frames();
        #[allow(clippy::float_cmp)]
        {
            assert_eq!(
                pos_before, pos_after,
                "deck 1 routed=None must not advance: before={pos_before}, after={pos_after}"
            );
        }
    }

    #[test]
    fn render_routed_mute_via_gain_keeps_transport_advancing() {
        // Companion to render_routed_none_does_not_advance_transport:
        // gain==0 silences the deck's contribution to the output but
        // its transport keeps ticking, so the playhead is in the right
        // place when gain comes back up.
        let mut engine = engine_with_two_decks(0.3, 0.7);
        engine.deck_mut(1).set_gain(0.0);
        let pos_before = engine.deck(1).position_frames();
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
        let pos_after = engine.deck(1).position_frames();
        // Deck 1 is routed but muted; its samples should be zero on
        // ch 2+3, but its position must have advanced ~16 frames.
        for (i, frame) in out.chunks_exact(4).enumerate() {
            #[allow(clippy::float_cmp)]
            {
                assert_eq!(frame[2], 0.0, "frame {i}: muted deck 1 should be zero");
                assert_eq!(frame[3], 0.0, "frame {i}: muted deck 1 should be zero");
            }
        }
        assert!(
            (pos_after - pos_before - 16.0).abs() < 0.5,
            "deck 1 with gain=0 still advances: before={pos_before}, after={pos_after}"
        );
    }

    #[test]
    fn render_routed_master_gain_applies_only_to_routed_channels() {
        // Master gain scales the whole buffer (zero × g == zero) so
        // unrouted channels stay zero. Routed channels are scaled.
        let mut engine = engine_with_two_decks(0.4, 0.4);
        engine.set_master_gain(0.5);
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
        for (i, frame) in out.chunks_exact(4).enumerate() {
            // 0.4 deck output × 0.5 master = 0.2.
            for (ch, s) in frame.iter().enumerate() {
                assert!(
                    (s - 0.2).abs() < 1e-6,
                    "frame {i} ch {ch}: expected 0.2 with master 0.5, got {s}"
                );
            }
        }
    }

    #[test]
    fn render_routed_4ch_is_alloc_free() {
        let mut engine = engine_with_two_decks(0.3, 0.5);
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
        });
    }

    #[test]
    fn echo_engaged_render_is_alloc_free() {
        // M15 echo-out runs on the audio thread every block. Engaging it,
        // updating its params, releasing it, and rendering the recirculating
        // tail must all stay allocation-free.
        let mut engine = engine_with_two_decks(0.3, 0.5);
        let lp = dub_dsp::one_pole_coeff(8_000.0, 48_000.0);
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            engine.apply_command(Command::DeckEngageEcho {
                idx: 0,
                delay_frames: 480,
                feedback: 0.6,
                lp_coeff: lp,
                beat_track_frames: f64::NAN,
            });
            engine.apply_command(Command::DeckEchoFollow {
                idx: 0,
                master: 1,
                beat_track_frames: 100.0,
                period_track_frames: 24_000.0,
                room_period_secs: 0.5,
            });
            for _ in 0..200 {
                engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
            }
            engine.apply_command(Command::DeckSetEchoParams {
                idx: 0,
                feedback: 0.4,
                lp_coeff: lp,
            });
            engine.apply_command(Command::DeckReleaseEcho { idx: 0 });
            for _ in 0..400 {
                engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
            }
        });
    }

    #[test]
    fn echo_engage_and_release_drive_published_state() {
        // The command path (handle → engine → EchoOut) must drive the
        // engagement state machine *and* the telemetry atom the UI polls.
        let track = Arc::new(Track::from_interleaved(vec![0.5; 4096], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; 256 * 2];

        for _ in 0..8 {
            engine.render(&mut rt, &mut out);
        }
        assert_eq!(engine.echo[0].state(), dub_dsp::EchoState::Idle);
        assert_eq!(engine.deck(0).load_echo_state(), 0);

        let lp = dub_dsp::one_pole_coeff(8_000.0, 48_000.0);
        handle.deck(0).engage_echo(480, 0.5, lp, f64::NAN).unwrap();
        // The press lights the pad at once; the deck plays the next beat
        // dry while it is captured (256 of 480 frames rendered)…
        engine.render(&mut rt, &mut out);
        assert_eq!(engine.echo[0].state(), dub_dsp::EchoState::Capturing);
        assert_eq!(engine.deck(0).load_echo_state(), 1);
        // …then that beat echoes.
        engine.render(&mut rt, &mut out);
        assert_eq!(engine.echo[0].state(), dub_dsp::EchoState::Engaged);
        assert_eq!(engine.deck(0).load_echo_state(), 1);

        // Toggle off → straight back to idle (the dry un-mutes; the deck has
        // kept playing underneath, slip-aware).
        handle.deck(0).release_echo().unwrap();
        engine.render(&mut rt, &mut out);
        assert_eq!(engine.echo[0].state(), dub_dsp::EchoState::Idle);
        assert_eq!(engine.deck(0).load_echo_state(), 0);
    }

    #[test]
    fn siren_fire_preset_render_is_alloc_free() {
        // The siren runs on the audio thread every block: every key pressed,
        // the DUB knob ridden, let go and stopped, with nothing allocated.
        let mut engine = engine_with_two_decks(0.3, 0.5);
        let mut out = vec![0.0_f32; 64];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            for preset_id in 0..7 {
                engine.apply_command(Command::DeckFireSirenPreset {
                    idx: 0,
                    preset_id,
                    delay_frames_override: 9_600 * u32::from(preset_id % 2),
                });
                engine.apply_command(Command::SetSirenSnare { id: preset_id });
                for n in 0..100_u8 {
                    engine.apply_command(Command::DeckSetSirenSnareDub {
                        idx: 0,
                        dub: f32::from(n) * 0.01,
                    });
                    engine.apply_command(Command::DeckSetSirenControls {
                        idx: 0,
                        speed: 1.0 - f32::from(n) * 0.0035,
                        delay_ms: 200.0 + f32::from(n) * 8.0,
                        feedback: 0.7,
                        mix: 0.8,
                        volume: 1.0,
                        filter: 0.3,
                        echo_cut: false,
                    });
                    engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
                }
                engine.apply_command(Command::DeckLetGoSiren { idx: 0, preset_id });
                for _ in 0..50 {
                    engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
                }
            }
            engine.apply_command(Command::DeckReleaseSiren { idx: 0 });
            for _ in 0..400 {
                engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);
            }
        });
    }

    #[test]
    fn siren_echo_render_is_alloc_free() {
        // The siren's onboard PT2399 echo runs on the audio thread every block
        // (when engaged). Setting its controls + firing a preset + rendering the
        // echo tail must stay allocation-free.
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; 256 * 2];
        handle
            .deck(0)
            .set_siren_controls(0.8, 220.0, 0.8, 0.7, 1.0, 0.3, false)
            .unwrap();
        handle.deck(0).fire_siren_preset(0, 0).unwrap();
        assert_no_alloc::assert_no_alloc(|| {
            for _ in 0..300 {
                engine.render(&mut rt, &mut out);
            }
        });
        assert!(out.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn siren_echo_rings_the_tail() {
        // With the onboard echo engaged, a fired preset keeps ringing long after
        // the dry voice has stopped — so the late-tail energy is well above the
        // echo-off case.
        let tail = |feedback: f32, mix: f32| -> f64 {
            let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
            let mut rt = RealtimeContext::new();
            let mut out = vec![0.0_f32; 256 * 2];
            handle
                .deck(0)
                .set_siren_controls(1.0, 200.0, feedback, mix, 1.0, 0.3, false)
                .unwrap();
            handle.deck(0).fire_siren_preset(5, 0).unwrap();
            let mut e = 0.0_f64;
            for b in 0..500 {
                engine.render(&mut rt, &mut out);
                if b >= 250 {
                    e += out.iter().map(|&s| f64::from(s * s)).sum::<f64>();
                }
            }
            e
        };
        let with_echo = tail(0.8, 0.8);
        assert!(with_echo > 1e-4, "siren echo tail was silent: {with_echo}");
        assert!(
            with_echo > tail(0.0, 0.0),
            "engaging the siren echo did not extend the tail"
        );
    }

    /// Render `blocks` of 256 frames and return the left channel.
    fn render_left(engine: &mut Engine, rt: &mut RealtimeContext<'_>, blocks: usize) -> Vec<f32> {
        let mut out = vec![0.0_f32; 256 * 2];
        let mut left = Vec::with_capacity(blocks * 256);
        for _ in 0..blocks {
            engine.render(rt, &mut out);
            left.extend(out.chunks_exact(2).map(|f| f[0]));
        }
        left
    }

    /// "Beat-match the siren's echo" keeps the repeats on the beat, and the
    /// DUB knob still sets how long they are: it steps from one length on
    /// the beat to the next. A press without a beat goes back to the knob's
    /// own time.
    #[test]
    fn beat_matched_siren_echo_stays_on_the_beat() {
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
        let mut rt = RealtimeContext::new();
        let mut time = |knob_ms: f32, beat_frames: Option<u32>| {
            handle
                .deck(0)
                .set_siren_controls(1.0, knob_ms, 0.5, 0.6, 1.0, 0.3, false)
                .unwrap();
            if let Some(frames) = beat_frames {
                handle.deck(0).fire_siren_preset(6, frames).unwrap();
            }
            let _ = render_left(&mut engine, &mut rt, 2);
            engine.siren_echo[0].delay_ms()
        };
        // 70 BPM, a beat of 857 ms: three quarters of it at the knob's 640.
        let at = |got: f32, want: f32| assert!((got - want).abs() < 1.0, "{got} ms, not {want}");
        at(time(640.0, Some(41_143)), 642.9);
        // The knob alone, the beat kept.
        at(time(480.0, None), 428.6);
        at(time(1_000.0, None), 857.1);
        // 140 BPM: the same knob lands on a beat and a half.
        at(time(640.0, Some(20_571)), 642.9);
        // No beat: the knob's own time.
        at(time(640.0, Some(0)), 640.0);
    }

    /// The five tones sweep on the beat the press names, and at their own
    /// pace without one.
    #[test]
    fn the_sirens_sweep_is_on_the_beat() {
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
        let mut rt = RealtimeContext::new();
        // 75 BPM: 800 ms.
        for (id, on, own) in [(0, 200.0, 173.0), (1, 400.0, 346.0)] {
            for (frames, want) in [(38_400, on), (0, own)] {
                handle.deck(0).fire_siren_preset(id, frames).unwrap();
                let _ = render_left(&mut engine, &mut rt, 2);
                let got = engine.box_siren[0].sweep_ms();
                assert!((got - want).abs() < 0.1, "{got} ms, not {want}");
            }
        }
    }

    /// The box is held: it sounds until its key comes up. A key pressed over
    /// another takes the box, and the first one's release is not its own.
    #[test]
    fn a_siren_key_sounds_until_that_key_comes_up() {
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
        let mut rt = RealtimeContext::new();
        let level = |x: &[f32]| x.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        handle.deck(0).fire_siren_preset(0, 0).unwrap();
        let _ = render_left(&mut engine, &mut rt, 1_000);
        assert!(
            level(&render_left(&mut engine, &mut rt, 20)) > 0.05,
            "it stopped by itself"
        );
        handle.deck(0).fire_siren_preset(1, 0).unwrap();
        handle.deck(0).let_go_siren(0).unwrap();
        let _ = render_left(&mut engine, &mut rt, 200);
        assert!(
            level(&render_left(&mut engine, &mut rt, 20)) > 0.05,
            "the old key's release stopped the new one"
        );
        handle.deck(0).let_go_siren(1).unwrap();
        let _ = render_left(&mut engine, &mut rt, 100);
        assert_eq!(engine.deck(0).load_siren_state(), 0);
        assert!(level(&render_left(&mut engine, &mut rt, 20)) < 1e-4);
    }

    /// A shot plays through however short the press; the laser held fires
    /// again and again, and stops at the zap in the air.
    #[test]
    fn a_shot_plays_through_and_a_held_laser_keeps_firing() {
        let mut rt = RealtimeContext::new();
        for (id, plays) in [(5_u8, 15), (6, 40)] {
            let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
            handle.deck(0).fire_siren_preset(id, 0).unwrap();
            handle.deck(0).let_go_siren(id).unwrap();
            let _ = render_left(&mut engine, &mut rt, plays);
            assert_eq!(engine.deck(0).load_siren_state(), 1, "{id} was cut");
            let _ = render_left(&mut engine, &mut rt, 100);
            assert_eq!(engine.deck(0).load_siren_state(), 0, "{id} went on");
        }

        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
        handle.deck(0).fire_siren_preset(6, 0).unwrap();
        let _ = render_left(&mut engine, &mut rt, 400);
        let held = render_left(&mut engine, &mut rt, 50);
        assert!(held.iter().any(|s| s.abs() > 0.05), "it fired once");
        handle.deck(0).let_go_siren(6).unwrap();
        let _ = render_left(&mut engine, &mut rt, 70);
        assert_eq!(engine.deck(0).load_siren_state(), 0);
    }

    /// The snare key plays the drum the DJ chose, and the DUB knob opens its
    /// room; a drum past the end changes nothing.
    #[test]
    fn the_snare_is_the_one_chosen_and_follows_the_knob() {
        let play = |snare: Option<u8>, dub: f32| {
            let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
            let mut rt = RealtimeContext::new();
            if let Some(id) = snare {
                handle.set_siren_snare(id).unwrap();
            }
            handle.deck(0).set_siren_snare_dub(dub).unwrap();
            handle.deck(0).fire_siren_preset(5, 0).unwrap();
            render_left(&mut engine, &mut rt, 188)
        };
        let of_choice = [play(Some(0), 0.0), play(Some(1), 0.0), play(Some(2), 0.0)];
        assert_eq!(play(None, 0.0), of_choice[1], "a fresh engine plays Fat");
        assert_eq!(play(Some(3), 0.0), of_choice[1]);
        assert_ne!(of_choice[0], of_choice[1]);
        assert_ne!(of_choice[1], of_choice[2]);

        let tail = |x: &[f32]| x[24_000..].iter().map(|s| s * s).sum::<f32>();
        assert!(tail(&play(Some(1), 0.55)) > tail(&of_choice[1]) * 10.0);
    }

    /// The siren adds to a track already near full scale; on its own it
    /// must stay under −1 dBFS however hard the echo and volume are pushed
    /// (Expert volume 2, feedback past self-oscillation, bubbling).
    #[test]
    fn the_siren_bus_never_reaches_full_scale() {
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
        let mut rt = RealtimeContext::new();
        handle
            .deck(0)
            .set_siren_controls(1.0, 420.0, 1.05, 1.0, 2.0, 0.15, false)
            .unwrap();
        let mut peak = 0.0f32;
        for _ in 0..5 {
            handle.deck(0).fire_siren_preset(2, 0).unwrap();
            let out = render_left(&mut engine, &mut rt, 94);
            peak = out.iter().fold(peak, |m, s| m.max(s.abs()));
        }
        assert!(peak > 0.3, "nothing sounded: {peak}");
        assert!(
            peak <= SIREN_LIMIT_CEILING + 1e-6,
            "the siren peaked at {:.2} dBFS",
            20.0 * peak.log10()
        );
    }

    /// The siren's level moves with the DUB knob while a key is held, so it
    /// has to glide: set in one sample, every notch of the knob is a tick.
    #[test]
    fn the_siren_level_glides_under_a_held_key() {
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
        let mut rt = RealtimeContext::new();
        let level = |handle: &mut EngineHandle, volume: f32| {
            handle
                .deck(0)
                .set_siren_controls(1.0, 200.0, 0.0, 0.0, volume, 0.5, false)
                .unwrap();
        };
        let step = |x: &[f32]| {
            x.windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max)
        };
        handle.deck(0).fire_siren_preset(4, 0).unwrap();
        let own = step(&render_left(&mut engine, &mut rt, 100));
        let peak = |x: &[f32]| x.iter().fold(0.0f32, |m, s| m.max(s.abs()));

        let mut moved = render_left(&mut engine, &mut rt, 1);
        for turn in 0..60 {
            level(&mut handle, if turn % 2 == 0 { 0.25 } else { 1.0 });
            moved.extend(render_left(&mut engine, &mut rt, 7));
        }
        assert!(
            step(&moved) <= own * 1.1,
            "a step of {} under the knob, the tone's own is {own}",
            step(&moved)
        );

        level(&mut handle, 0.25);
        let before = peak(&render_left(&mut engine, &mut rt, 1).split_off(0));
        let quiet = peak(&render_left(&mut engine, &mut rt, 40).split_off(256 * 20));
        assert!(quiet < before * 0.5, "it never got there: {quiet}");
    }

    /// Turning the DUB knob to dry while a tail rings fades it rather than
    /// cutting it mid-cycle, and forgets it: turning the knob up again
    /// later, with nothing fired, is silence — not the old tail replayed.
    #[test]
    fn a_siren_echo_turned_off_fades_and_forgets() {
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
        let mut rt = RealtimeContext::new();
        handle
            .deck(0)
            .set_siren_controls(1.0, 300.0, 0.8, 0.8, 1.0, 0.3, false)
            .unwrap();
        handle.deck(0).fire_siren_preset(6, 0).unwrap();
        handle.deck(0).let_go_siren(6).unwrap();
        // Two repeats into the Laser's tail.
        let ringing = render_left(&mut engine, &mut rt, 120);
        let before = ringing[ringing.len() - 96..]
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(before > 1e-3, "no tail ringing: {before}");
        handle
            .deck(0)
            .set_siren_controls(1.0, 300.0, 0.8, 0.0, 1.0, 0.3, false)
            .unwrap();
        let after = render_left(&mut engine, &mut rt, 1);
        let first_ms = after[..48].iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(
            first_ms > before * 0.3,
            "the tail was cut, not faded: {first_ms} after {before}"
        );
        let _ = render_left(&mut engine, &mut rt, 200);
        handle
            .deck(0)
            .set_siren_controls(1.0, 300.0, 0.8, 0.3, 1.0, 0.3, false)
            .unwrap();
        let later = render_left(&mut engine, &mut rt, 100);
        let replay = later.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(replay < 1e-3, "the old tail came back at {replay}");
    }

    /// The DUB knob's "slower and deeper" reaches every pitched key: at speed
    /// 0.65 each crosses zero less often. (The snare is mostly noise, and
    /// takes the knob its own way.)
    #[test]
    fn dub_speed_deepens_every_shot() {
        let crossings = |id: u8, speed: f32| -> usize {
            let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 256);
            let mut rt = RealtimeContext::new();
            handle
                .deck(0)
                .set_siren_controls(speed, 200.0, 0.0, 0.0, 1.0, 0.5, false)
                .unwrap();
            handle.deck(0).fire_siren_preset(id, 0).unwrap();
            // The first 100 ms: a sweep (the Laser) slowed by the speed
            // covers the same cycles over a longer time, so a whole-shot
            // count would hide it; its opening is lower whatever the shot.
            let out = render_left(&mut engine, &mut rt, 19);
            out.windows(2)
                .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
                .count()
        };
        for (id, shot) in SIREN_BANK.iter().enumerate() {
            if shot.voice == SirenVoiceId::Snare {
                continue;
            }
            let id = u8::try_from(id).unwrap();
            let (native, deep) = (crossings(id, 1.0), crossings(id, 0.65));
            assert!(
                deep * 10 < native * 9,
                "{}: {native} crossings at speed 1, {deep} at 0.65",
                shot.name
            );
        }
    }

    #[test]
    fn siren_bank_routes_each_shot_to_its_chip() {
        // One flat bank, several voices: a key wakes exactly the one it
        // names and leaves the others idle. An id past the bank does nothing.
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; 256 * 2];
        for (id, shot) in SIREN_BANK.iter().enumerate() {
            let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
            let id = u8::try_from(id).unwrap();
            handle.deck(0).fire_siren_preset(id, 0).unwrap();
            engine.render(&mut rt, &mut out);
            let held = engine.box_siren[0].is_sounding();
            let snare = engine.dub_snare[0].is_sounding();
            let laser = engine.laser[0].is_sounding();
            let hk = engine.hk628[0].state() == dub_dsp::Hk628State::Sounding;
            let ds = engine.siren[0].state() == dub_dsp::SirenState::Sounding;
            let sn = engine.sn76477[0].state_code() != 0;
            let expected = match shot.voice {
                SirenVoiceId::Box(_) => [true, false, false, false, false, false],
                SirenVoiceId::Snare => [false, true, false, false, false, false],
                SirenVoiceId::Laser => [false, false, true, false, false, false],
                SirenVoiceId::Hk628(_) => [false, false, false, true, false, false],
                SirenVoiceId::Ds01e(_) => [false, false, false, false, true, false],
                SirenVoiceId::Sn76477(_) => [false, false, false, false, false, true],
            };
            assert_eq!(
                [held, snare, laser, hk, ds, sn],
                expected,
                "{} woke the wrong voice",
                shot.name
            );
        }

        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        handle
            .deck(0)
            .fire_siren_preset(u8::try_from(SIREN_BANK_COUNT).unwrap(), 0)
            .unwrap();
        engine.render(&mut rt, &mut out);
        assert_eq!(engine.deck(0).load_siren_state(), 0);
    }

    #[test]
    fn siren_preset_fire_drives_published_state() {
        // Firing a shot drives the published telemetry the UI polls, and
        // it ends by itself.
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; 256 * 2];

        engine.render(&mut rt, &mut out);
        assert_eq!(engine.deck(0).load_siren_state(), 0);

        handle.deck(0).fire_siren_preset(5, 0).unwrap();
        engine.render(&mut rt, &mut out);
        assert_eq!(engine.deck(0).load_siren_state(), 1);

        let mut idled = false;
        for _ in 0..3_000 {
            engine.render(&mut rt, &mut out);
            if engine.deck(0).load_siren_state() == 0 {
                idled = true;
                break;
            }
        }
        assert!(idled, "the snare never returned to idle");
    }

    #[test]
    fn siren_sounds_with_no_track_and_survives_echo_mute() {
        // The siren voices are generators (sound with no deck playing) and run
        // AFTER echo-out, so engaging echo (which mutes the deck dry) must not
        // silence them — the FX compose independently.
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; 64 * 2];

        // Echo first (mutes the — absent — dry), then fire the
        // snare summed on top.
        let lp = dub_dsp::one_pole_coeff(8_000.0, 48_000.0);
        handle.deck(0).engage_echo(256, 0.6, lp, f64::NAN).unwrap();
        handle.deck(0).fire_siren_preset(5, 0).unwrap();

        let mut peak = 0.0_f32;
        for _ in 0..40 {
            engine.render(&mut rt, &mut out);
            for &s in &out {
                peak = peak.max(s.abs());
            }
        }
        // 0.05 is audible, not silenced by the echo's dry-mute.
        assert!(
            peak > 0.05,
            "siren inaudible with echo engaged: peak {peak}"
        );
    }

    #[test]
    fn echo_out_mutes_dry_when_engaged_then_restores_it_on_off() {
        // End-to-end "echo out" on an internal deck: engaging mutes the dry
        // (100 % wet) and lets the captured loop decay, so the bus falls well
        // below the dry level; toggling off restores the dry.
        // Long track so the deck never reaches its end-of-track fade during
        // the test (which would pull the dry below 0.5 on its own).
        let track = Arc::new(Track::from_interleaved(vec![0.5; 200_000], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; 256 * 2];

        for _ in 0..8 {
            engine.render(&mut rt, &mut out);
        }
        assert!(
            (out[0] - 0.5).abs() < 1e-3,
            "baseline bus not 0.5: {}",
            out[0]
        );

        let lp = dub_dsp::one_pole_coeff(8_000.0, 48_000.0);
        handle.deck(0).engage_echo(256, 0.6, lp, f64::NAN).unwrap();
        let mut last = 0.0_f32;
        for _ in 0..16 {
            engine.render(&mut rt, &mut out);
            last = out[out.len() - 2];
        }
        // Dry muted (100 % wet) and the captured loop has decayed over several
        // laps ⇒ the bus sits well below the dry-only 0.5.
        assert!(last < 0.2, "dry was not muted / echo did not decay: {last}");

        // Toggle off; the dry comes back at the deck's (slipped) position.
        handle.deck(0).release_echo().unwrap();
        for _ in 0..4 {
            engine.render(&mut rt, &mut out);
        }
        let settled = out[out.len() - 2];
        assert!(
            (settled - 0.5).abs() < 0.02,
            "dry not restored after off: {settled}"
        );
        assert_eq!(engine.echo[0].state(), dub_dsp::EchoState::Idle);
    }

    /// The confusing case on stage: echo out still on, the tail long
    /// gone, the record playing underneath — and nothing leaving the
    /// deck. The output meter has to fall to nothing, not hold the dry.
    #[test]
    fn a_spent_echo_out_empties_the_output_meter() {
        let track = Arc::new(Track::from_interleaved(vec![0.5; 2_000_000], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; 256 * 2];
        for _ in 0..8 {
            engine.render(&mut rt, &mut out);
        }
        assert!(engine.deck(0).shared().load_output().0 > 0.45);

        let lp = dub_dsp::one_pole_coeff(8_000.0, 48_000.0);
        handle.deck(0).engage_echo(256, 0.6, lp, f64::NAN).unwrap();
        // 4 s: the loop decays to nothing and the held peak falls past
        // the meter's floor.
        for _ in 0..750 {
            engine.render(&mut rt, &mut out);
        }
        let (peak, routed) = engine.deck(0).shared().load_output();
        assert!(routed);
        assert!(peak < 0.004, "a spent echo still reads {peak}");
        assert!(engine.deck(0).is_playing(), "the record plays on");
    }

    #[test]
    fn echo_mutes_thru_deck_dry_too() {
        // End-to-end on a Thru deck: the live record flows through the engine,
        // so engaging echo-out mutes its passthrough (100 % wet) exactly like a
        // file deck — the bus carries only the echo, NOT dry + wet.
        let sr = 48_000.0_f32;
        let block = 64_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Thru,
        });
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; block * 2];

        // A steady DC "record" on the input pair; enough frames for every
        // render so the passthrough never underflows to silence.
        push_thru_input(&mut tx, block * 30, 0.2, 0.2);
        for _ in 0..12 {
            engine.render(&mut rt, &mut out);
        }
        assert!(
            (out[0] - 0.2).abs() < 1e-3,
            "thru baseline not 0.2: {}",
            out[0]
        );

        // Engage. The next 480 frames play dry while they are captured; the
        // rendered window then ends inside the first lap of the echo, so the
        // wet is the captured 0.2 one feedback step down: 0.12.
        let lp = dub_dsp::one_pole_coeff(8_000.0, sr);
        engine.apply_command(Command::DeckEngageEcho {
            idx: 0,
            delay_frames: 480,
            feedback: 0.6,
            lp_coeff: lp,
            beat_track_frames: f64::NAN,
        });
        let mut last = 0.0_f32;
        for _ in 0..12 {
            engine.render(&mut rt, &mut out);
            last = out[0];
        }
        // Dry muted ⇒ the bus is the wet alone (≈ 0.12), NOT dry + wet (≈ 0.32).
        assert!(
            (last - 0.12).abs() < 0.03,
            "thru dry was not muted (100% wet): {last}"
        );
        assert_eq!(engine.echo[0].state(), dub_dsp::EchoState::Engaged);
    }

    /// A record on THRU feeds its tempo tracker and live waveform: the
    /// input, downmixed to mono, lands in both taps — allocation-free —
    /// and only on THRU. On TC the input is a control record, on DUB FX
    /// a mixer send; neither is a tune to analyse.
    #[test]
    fn thru_feeds_the_live_taps_and_nothing_else_does() {
        use ringbuf::traits::{Observer, Split};
        let sr = 48_000.0_f32;
        let block = 64_usize;
        let mut engine = Engine::new(sr, block);
        let (mut tx, rx) = HeapRb::<f32>::new(48_000 * 2).split();
        let (bpm_tx, bpm_rx) = HeapRb::<f32>::new(48_000).split();
        let (peaks_tx, peaks_rx) = HeapRb::<f32>::new(48_000).split();
        let cfg = TimecodeInputConfig {
            input_sample_rate: sr,
            max_block_frames: block,
            ..TimecodeInputConfig::default()
        };
        engine.apply_command(Command::AttachTimecodeInput {
            idx: 0,
            input: Box::new(TimecodeInput::new(rx, cfg).with_live_taps(bpm_tx, peaks_tx)),
        });
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; block * 2];
        let mut run = |engine: &mut Engine, mode: ControlMode, blocks: usize| {
            engine.apply_command(Command::DeckSetControlMode { idx: 0, mode });
            for _ in 0..blocks {
                push_thru_input(&mut tx, block, 0.4, 0.2);
                assert_no_alloc::assert_no_alloc(|| engine.render(&mut rt, &mut out));
            }
        };
        run(&mut engine, ControlMode::Timecode, 8);
        run(&mut engine, ControlMode::Fx, 8);
        assert_eq!(bpm_rx.occupied_len(), 0, "TC or DUB FX fed the tempo tap");
        assert_eq!(
            peaks_rx.occupied_len(),
            0,
            "TC or DUB FX fed the waveform tap"
        );
        run(&mut engine, ControlMode::Thru, 8);
        assert_eq!(
            bpm_rx.occupied_len(),
            8 * block,
            "THRU did not feed the tempo tap"
        );
        assert_eq!(
            peaks_rx.occupied_len(),
            8 * block,
            "THRU did not feed the waveform tap"
        );
        let mut first = [0.0_f32; 1];
        let mut bpm_rx = bpm_rx;
        let _ = ringbuf::traits::Consumer::pop_slice(&mut bpm_rx, &mut first);
        assert!(
            (first[0] - 0.3).abs() < 1e-6,
            "not the mono downmix: {}",
            first[0]
        );
    }

    #[test]
    fn thru_passthrough_render_is_alloc_free() {
        // The Thru passthrough runs on the audio thread (RT-sacred). It
        // must not allocate: a bounded additive copy of the decoder's
        // already-drained samples.
        let sr = 48_000.0_f32;
        let block = 64_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Thru,
        });
        let input = vec![0.2_f32; block * 2];
        assert_eq!(tx.push_slice(&input), input.len());
        let mut out = vec![0.0_f32; block * 2];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            engine.render(&mut rt, &mut out);
        });
    }

    #[test]
    fn control_mode_is_published_for_a_deck_with_no_input() {
        // The DEV internal mixer attaches no inputs, and the mode code was
        // only ever published from the decode path — so a deck switched to
        // DUB FX there reported Internal forever and its pane never
        // changed. The mode must come back whether or not there is a
        // needle to decode.
        let (mut engine, _handle) = Engine::new_with_handle(48_000.0, 64);
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; 64 * 2];
        engine.render(&mut rt, &mut out);
        assert_ne!(
            engine
                .deck(0)
                .shared()
                .load_timecode_telemetry()
                .control_mode,
            3
        );

        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Fx,
        });
        engine.render(&mut rt, &mut out);
        let t = engine.deck(0).shared().load_timecode_telemetry();
        assert_eq!(t.control_mode, 3, "DUB FX not reported without an input");
        assert!(t.overridden, "the switch pinned the mode");

        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Thru,
        });
        engine.render(&mut rt, &mut out);
        assert_eq!(
            engine
                .deck(0)
                .shared()
                .load_timecode_telemetry()
                .control_mode,
            2
        );
    }

    #[test]
    fn fx_mic_input_sums_the_pair_to_both_channels() {
        // A mic on the left side of the pair: MIC sums the pair and puts it
        // on both channels at the mic's own level. A SEND is not played back
        // at the mixer it came from.
        let sr = 48_000.0_f32;
        let block = 64_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Fx,
        });
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; block * 2];

        let source = |to| Command::Rig {
            idx: 0,
            to: RigMove::Source(to),
        };
        engine.apply_command(source(RigSource::Send));
        push_thru_input(&mut tx, block * 30, 0.4, 0.0);
        for _ in 0..12 {
            engine.render(&mut rt, &mut out);
        }
        assert!(out[0].abs() < 1e-3, "SEND came straight back: {}", out[0]);

        engine.apply_command(source(RigSource::Mic));
        push_thru_input(&mut tx, block * 30, 0.4, 0.0);
        for _ in 0..12 {
            engine.render(&mut rt, &mut out);
        }
        assert!((out[0] - 0.4).abs() < 1e-3, "MIC left: {}", out[0]);
        assert!((out[1] - 0.4).abs() < 1e-3, "MIC right: {}", out[1]);
    }

    #[test]
    fn fx_deck_publishes_its_input_level() {
        // The channel's VU reads a measured RMS and a held peak, post-trim.
        // A steady 0.3 on both sides settles the RMS at 0.3 and pins the
        // peak there; silence afterwards lets the RMS fall while the peak
        // holds longer; a file deck publishes nothing.
        let sr = 48_000.0_f32;
        let block = 64_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Fx,
        });
        engine.apply_command(Command::Rig {
            idx: 0,
            to: RigMove::Source(RigSource::Send),
        });
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; block * 2];
        let blk_in = vec![0.3_f32; block * 2];

        // ~1.3 s of signal: well past the 300 ms integration.
        for _ in 0..1_000 {
            tx.push_slice(&blk_in);
            engine.render(&mut rt, &mut out);
        }
        let (rms, peak) = engine.deck(0).shared().load_input_level();
        assert!(
            (rms - 0.3).abs() < 0.01,
            "rms settled at {rms}, expected 0.3"
        );
        assert!((peak - 0.3).abs() < 1e-3, "peak {peak}, expected 0.3");

        // Silence for 200 ms: the RMS falls by about half a time constant
        // while the peak, falling 20 dB/s, is still most of the way up.
        for _ in 0..150 {
            engine.render(&mut rt, &mut out);
        }
        let (rms_after, peak_after) = engine.deck(0).shared().load_input_level();
        assert!(
            rms_after < rms * 0.8,
            "rms did not fall: {rms} → {rms_after}"
        );
        assert!(
            peak_after > 0.15 && peak_after < peak,
            "peak should be falling: {peak} → {peak_after}"
        );

        // Back on a file: the meter reads nothing.
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Internal,
        });
        engine.render(&mut rt, &mut out);
        assert_eq!(engine.deck(0).shared().load_input_level(), (0.0, 0.0));
        assert_eq!(
            engine.deck(0).shared().load_input_channels(),
            ([0.0; 2], [0.0; 2])
        );
    }

    /// A THRU deck meters each side of the pair, so a dead channel — a
    /// cartridge wire, a cable — reads as one empty meter.
    #[test]
    fn thru_deck_meters_each_channel() {
        let sr = 48_000.0_f32;
        let block = 64_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Thru,
        });
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; block * 2];
        let blk_in: Vec<f32> = (0..block * 2)
            .map(|i| if i % 2 == 0 { 0.4 } else { 0.0 })
            .collect();
        for _ in 0..1_000 {
            tx.push_slice(&blk_in);
            assert_no_alloc::assert_no_alloc(|| engine.render(&mut rt, &mut out));
        }
        let ([rms_l, rms_r], [peak_l, peak_r]) = engine.deck(0).shared().load_input_channels();
        assert!((rms_l - 0.4).abs() < 0.01, "left rms {rms_l}");
        assert!((peak_l - 0.4).abs() < 1e-3, "left peak {peak_l}");
        assert!(rms_r < 1e-6 && peak_r < 1e-6, "right {rms_r} / {peak_r}");
    }

    /// A deck on timecode meters its control record too, and keeps the
    /// last block for the signal panel's scope — a dead channel shows as
    /// one empty meter and a flat line where the circle should be.
    #[test]
    fn timecode_deck_meters_and_scopes_its_input() {
        let sr = 48_000.0_f32;
        let block = 64_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Timecode,
        });
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; block * 2];
        let blk_in: Vec<f32> = (0..block * 2)
            .map(|i| if i % 2 == 0 { 0.4 } else { 0.0 })
            .collect();
        for _ in 0..1_000 {
            tx.push_slice(&blk_in);
            assert_no_alloc::assert_no_alloc(|| engine.render(&mut rt, &mut out));
        }
        let ([rms_l, rms_r], _) = engine.deck(0).shared().load_input_channels();
        assert!((rms_l - 0.4).abs() < 0.01, "left rms {rms_l}");
        assert!(rms_r < 1e-6, "right rms {rms_r}");

        let scope = engine.deck(0).shared().load_scope();
        assert_eq!(scope.len(), block * 2, "one block of frames");
        assert!(scope
            .chunks_exact(2)
            .all(|f| (f[0] - 0.4).abs() < 1e-6 && f[1] == 0.0));
    }

    #[test]
    fn handle_play_and_pause_apply_on_render() {
        // Track value is constant 0.5 across all samples. The deck
        // applies a 2 ms fade on play and pause (M3.5 de-click). We
        // render enough frames to span the fade and assert on the
        // post-fade region.
        let track = Arc::new(Track::from_interleaved(vec![0.5; 1024], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 4);
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();

        // Default state: not playing → first render is silent.
        let mut buffer = vec![0.0f32; 8];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buffer);
        #[allow(clippy::float_cmp)]
        for s in &buffer {
            assert_eq!(*s, 0.0);
        }

        // Send Play → fade-in starts. Render 256 frames (well past the
        // 96-sample / 2 ms fade at 48k) and check post-fade samples.
        handle.deck(0).play().unwrap();
        let mut buffer = vec![0.0f32; 256 * 2];
        engine.render(&mut rt, &mut buffer);
        // Before fade: small values (fade-in starts at 0). After fade
        // (samples ≥ 96): exactly track value 0.5.
        for (i, s) in buffer.chunks_exact(2).enumerate().skip(100) {
            assert!(
                (s[0] - 0.5).abs() < 1e-6,
                "post-fade frame {i} L={}, expected 0.5",
                s[0]
            );
        }

        // Snapshot reflects audio thread state.
        let snap = handle.deck_state(0).unwrap();
        assert!(snap.is_playing);
        assert!((snap.position_frames - 256.0).abs() < 1e-9);

        // Send Pause → fade-out starts. Render 256 frames again; the
        // post-fade region should be silence (deck paused).
        handle.deck(0).pause().unwrap();
        let mut buffer = vec![0.0f32; 256 * 2];
        engine.render(&mut rt, &mut buffer);
        for (i, s) in buffer.chunks_exact(2).enumerate().skip(100) {
            assert!(
                s[0].abs() < 1e-6,
                "post-fade frame {i} after pause: L={} (want silence)",
                s[0]
            );
        }
        let snap = handle.deck_state(0).unwrap();
        assert!(!snap.is_playing);
    }

    #[test]
    fn handle_seek_repositions_playhead() {
        // 1024-frame track of distinct ramp samples. Long enough to
        // span the fade window so we can read past it.
        let mut samples = Vec::with_capacity(2048);
        for i in 0..1024 {
            #[allow(clippy::cast_precision_loss)]
            let v = i as f32 * 0.001;
            samples.push(v);
            samples.push(v);
        }
        let track = Arc::new(Track::from_interleaved(samples, 48_000, 2).unwrap());

        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 4);
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();

        // Seek to frame 100 via the handle. The seek triggers a 96-frame
        // declick fade. Render 256 frames and check the post-fade region.
        handle.deck(0).seek(100.0).unwrap();
        let mut buffer = vec![0.0f32; 256 * 2];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buffer);

        // After the fade (frame ≥ 100 in the BUFFER, frame ≥ 200 in the
        // TRACK), output should be the linear ramp 100+i offset.
        for (i, s) in buffer.chunks_exact(2).enumerate().skip(100) {
            #[allow(clippy::cast_precision_loss)]
            let expected = (100 + i) as f32 * 0.001;
            assert!(
                (s[0] - expected).abs() < 1e-6,
                "frame {i}: got {} want {expected}",
                s[0]
            );
        }
        assert!((handle.deck_state(0).unwrap().position_frames - (100.0 + 256.0)).abs() < 1e-9);
    }

    #[test]
    fn drain_is_alloc_free() {
        let track = Arc::new(Track::from_interleaved(vec![0.1; 16], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 4);
        engine.deck_mut(0).set_source(track);

        // Pre-stage commands so the next render must drain them.
        handle.deck(0).play().unwrap();
        handle.deck(0).set_gain(0.5).unwrap();
        handle.deck(0).seek(2.0).unwrap();

        let mut buffer = vec![0.0f32; 8];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            engine.render(&mut rt, &mut buffer);
        });
    }

    #[test]
    fn hot_load_swaps_source_and_returns_old_via_trash() {
        // Long tracks so the post-declick samples are still in range.
        let track_a = Arc::new(Track::from_interleaved(vec![0.5; 1024], 48_000, 2).unwrap());
        let track_b = Arc::new(Track::from_interleaved(vec![0.25; 1024], 48_000, 2).unwrap());

        // Track-A: us + the Arc::clone we'll hand to the engine = 2.
        let track_a_for_engine = track_a.clone();
        assert_eq!(Arc::strong_count(&track_a), 2);

        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 4);
        engine.deck_mut(0).set_source(track_a_for_engine);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();

        // Steady-state render: 4 frames of track A → 0.5.
        let mut buffer = vec![0.0f32; 8];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buffer);
        for s in &buffer {
            assert!((s - 0.5).abs() < 1e-6);
        }

        // Hot-load track B. The DeckLoad applies during the next render
        // and triggers a declick fade A → B. Render 256 frames so we
        // span the fade and observe steady-state B in the tail.
        handle.deck(0).load(track_b.clone(), 1.0).unwrap();
        let mut buffer = vec![0.0f32; 256 * 2];
        engine.render(&mut rt, &mut buffer);
        for (i, s) in buffer.chunks_exact(2).enumerate().skip(100) {
            assert!(
                (s[0] - 0.25).abs() < 1e-6,
                "post-fade frame {i}: got {} want 0.25",
                s[0]
            );
        }
        // The trash channel is fed by the post-render sweep when the
        // declick ramp finishes. With a 96-sample fade and a 256-frame
        // block, the ramp completed in this block, so the old Arc is
        // already in the trash channel.
        //
        // Strong count: us + trash channel slot = 2.
        assert_eq!(
            Arc::strong_count(&track_a),
            2,
            "old Arc should be in the trash channel after fade completes"
        );

        // Reclaim drops the old Arc on the main thread → strong_count
        // drops back to 1.
        let n = handle.reclaim();
        assert_eq!(n, 1, "reclaim should have dropped exactly one Arc");
        assert_eq!(Arc::strong_count(&track_a), 1);
        assert_eq!(handle.trash_overflow_count(), 0);
    }

    #[test]
    fn hot_load_drain_is_alloc_free() {
        let track_a = Arc::new(Track::from_interleaved(vec![0.1; 16], 48_000, 2).unwrap());
        let track_b = Arc::new(Track::from_interleaved(vec![0.2; 16], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 4);
        engine.deck_mut(0).set_source(track_a);

        // Pre-stage a load. The audio thread's drain must:
        //  1. pop the DeckLoad command (no alloc),
        //  2. swap the deck's Arc<Track> (no alloc — Arc::clone on
        //     handoff was already done by the sender),
        //  3. push the old Arc into the trash channel (no alloc — the
        //     channel storage is pre-allocated).
        handle.deck(0).load(track_b, 1.0).unwrap();

        let mut buffer = vec![0.0f32; 8];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            engine.render(&mut rt, &mut buffer);
        });
    }

    #[test]
    fn auto_reclaim_on_load_keeps_trash_drained() {
        // A user-style usage: load 100 tracks back to back without ever
        // calling reclaim explicitly. The auto-drain in `load()` should
        // keep the trash channel from filling up (capacity is 32).
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 4);
        let mut buffer = vec![0.0f32; 8];
        let mut rt = RealtimeContext::new();
        for _ in 0..100 {
            let t = Arc::new(Track::from_interleaved(vec![0.1; 8], 48_000, 2).unwrap());
            handle.deck(0).load(t, 1.0).unwrap();
            engine.render(&mut rt, &mut buffer);
        }
        assert_eq!(handle.trash_overflow_count(), 0);
    }

    #[test]
    fn two_decks_mix_additively() {
        let track_a = Arc::new(Track::from_interleaved(vec![0.5; 8], 48_000, 2).unwrap());
        let track_b = Arc::new(Track::from_interleaved(vec![0.25; 8], 48_000, 2).unwrap());
        let mut engine = Engine::new(48_000.0, 4);
        engine.deck_mut(0).set_source(track_a);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.deck_mut(1).set_source(track_b);
        engine.deck_mut(1).set_playing(true);
        engine.deck_mut(1).quiesce_declick_for_test();

        let mut buffer = vec![0.0f32; 8];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            engine.render(&mut rt, &mut buffer);
        });

        // 0.5 + 0.25 = 0.75 on every sample.
        for s in buffer {
            assert!((s - 0.75).abs() < 1e-6);
        }
    }

    // ============================================================
    //                       M4 mixer tests
    // ============================================================

    #[test]
    fn master_gain_scales_summed_output() {
        // Each deck contributes its raw value; master multiplies the sum.
        // Deck 0 = 0.5, deck 1 = 0.25, master = 0.5 → output = 0.5 * 0.75 = 0.375.
        let track_a = Arc::new(Track::from_interleaved(vec![0.5; 8], 48_000, 2).unwrap());
        let track_b = Arc::new(Track::from_interleaved(vec![0.25; 8], 48_000, 2).unwrap());
        let mut engine = Engine::new(48_000.0, 4);
        engine.deck_mut(0).set_source(track_a);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.deck_mut(1).set_source(track_b);
        engine.deck_mut(1).set_playing(true);
        engine.deck_mut(1).quiesce_declick_for_test();
        engine.set_master_gain(0.5);

        let mut buffer = vec![0.0f32; 8];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buffer);
        for s in buffer {
            assert!((s - 0.375).abs() < 1e-6, "got {s} want 0.375");
        }
    }

    #[test]
    fn master_gain_unity_is_pass_through() {
        // Default master_gain = 1.0; output equals raw deck sum.
        let track_a = Arc::new(Track::from_interleaved(vec![0.5; 8], 48_000, 2).unwrap());
        let mut engine = Engine::new(48_000.0, 4);
        engine.deck_mut(0).set_source(track_a);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();

        let mut buffer = vec![0.0f32; 8];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buffer);
        for s in buffer {
            assert!((s - 0.5).abs() < 1e-6);
        }
    }

    #[test]
    fn master_gain_command_applies_via_handle() {
        let track = Arc::new(Track::from_interleaved(vec![0.5; 1024], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();

        // Send master gain = 0.25 via the lock-free channel.
        handle.set_master_gain(0.25).unwrap();

        let mut buffer = vec![0.0f32; 64 * 2];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buffer);

        for s in buffer {
            assert!(
                (s - 0.125).abs() < 1e-6,
                "got {s} want 0.125 (= 0.5 * 0.25)"
            );
        }
    }

    #[test]
    fn two_decks_independent_transport_via_handle() {
        // Deck 0 plays, deck 1 paused → output should be deck 0 only.
        let track_a = Arc::new(Track::from_interleaved(vec![0.5; 1024], 48_000, 2).unwrap());
        let track_b = Arc::new(Track::from_interleaved(vec![0.25; 1024], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        engine.deck_mut(0).set_source(track_a);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.deck_mut(1).set_source(track_b);
        // Deck 1 source is loaded but not playing.
        engine.deck_mut(1).quiesce_declick_for_test();

        let mut buffer = vec![0.0f32; 64 * 2];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buffer);
        // Only deck 0 contributes.
        for s in &buffer {
            assert!((s - 0.5).abs() < 1e-6, "deck 1 should be silent: got {s}");
        }

        // Now play deck 1 too via handle.
        handle.deck(1).play().unwrap();
        let mut buffer = vec![0.0f32; 256 * 2];
        engine.render(&mut rt, &mut buffer);
        // Past the per-deck declick fade-in, output is 0.5 + 0.25 = 0.75.
        for (i, s) in buffer.chunks_exact(2).enumerate().skip(100) {
            assert!(
                (s[0] - 0.75).abs() < 1e-6,
                "post-fade frame {i}: got {} want 0.75",
                s[0]
            );
        }
    }

    #[test]
    fn master_gain_path_is_alloc_free() {
        let track = Arc::new(Track::from_interleaved(vec![0.5; 1024], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).set_playing(true);
        handle.set_master_gain(0.5).unwrap();

        let mut buffer = vec![0.0f32; 64 * 2];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            engine.render(&mut rt, &mut buffer);
        });
    }

    // ============================================================
    //                    M5.3 timecode integration
    // ============================================================

    use ringbuf::traits::{Producer as _, Split as _};
    use ringbuf::HeapRb;

    /// Build (engine, deck-0 producer): a configured engine with a
    /// 1-second input ringbuf wired into deck 0 via the timecode path.
    /// Returns the *producer* end so the test can synthesize timecode
    /// audio in lockstep with renders.
    fn engine_with_tc_deck0(sr: f32, block: usize) -> (Engine, ringbuf::HeapProd<f32>) {
        let mut engine = Engine::new(sr, block);
        // 1 s of stereo headroom — comfortable for tests that render
        // a few hundred ms.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rb = HeapRb::<f32>::new((sr as usize) * 2);
        let (tx, rx) = rb.split();
        let cfg = TimecodeInputConfig {
            format: dub_timecode::Format::SeratoCv02,
            detect_vinyl: false,
            count_synthetic: false,
            input_sample_rate: sr,
            max_block_frames: block.max(64),
            confidence_threshold: 0.7,
            // Tight hysteresis + minimal stickiness so existing
            // tests, which feed steady-state synthetic carriers,
            // engage on the very first block (no warm-up frames).
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            // Synthetic carrier in tests is full-amplitude (~0.5
            // RMS); a tiny gate lets the carrier through but still
            // exercises the gate code path so any future regression
            // here trips integration tests too.
            amplitude_threshold: 0.001,
            hold_until_calibrated: false,
            made_here: false,
        };
        engine
            .attach_timecode_input(0, rx, cfg)
            .expect("attach should succeed");
        (engine, tx)
    }

    #[test]
    fn timecode_attach_rejects_bad_deck_idx() {
        let mut engine = Engine::new(48_000.0, 64);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let err = engine
            .attach_timecode_input(99, rx, TimecodeInputConfig::default())
            .expect_err("idx 99 is out of range");
        assert!(matches!(err, TimecodeAttachError::InvalidDeck { .. }));
    }

    #[test]
    fn timecode_attach_rejects_sr_mismatch() {
        let mut engine = Engine::new(48_000.0, 64);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let cfg = TimecodeInputConfig {
            input_sample_rate: 44_100.0,
            ..TimecodeInputConfig::default()
        };
        let err = engine
            .attach_timecode_input(0, rx, cfg)
            .expect_err("44.1k input vs 48k engine should be rejected");
        assert!(matches!(
            err,
            TimecodeAttachError::SampleRateMismatch { .. }
        ));
    }

    #[test]
    fn timecode_attach_rejects_double_attach() {
        let mut engine = Engine::new(48_000.0, 64);
        let rb1 = HeapRb::<f32>::new(64);
        let (_tx1, rx1) = rb1.split();
        engine
            .attach_timecode_input(0, rx1, TimecodeInputConfig::default())
            .unwrap();
        let rb2 = HeapRb::<f32>::new(64);
        let (_tx2, rx2) = rb2.split();
        let err = engine
            .attach_timecode_input(0, rx2, TimecodeInputConfig::default())
            .expect_err("second attach should fail");
        assert!(matches!(err, TimecodeAttachError::AlreadyAttached { .. }));
    }

    #[test]
    fn timecode_lock_drives_deck_rate_and_plays() {
        // Synthesize forward unity timecode at 48 kHz, push it through
        // the input ringbuf, render the engine, assert the deck:
        // (a) is playing,
        // (b) has rate ≈ 1.0 from the decoder,
        // (c) the loaded track's playhead has advanced.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);

        // Stick a short loop onto the deck so we can read its position.
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        // We deliberately do NOT call set_playing(true) — the decoder
        // is supposed to do that on the first locked block.
        engine.deck_mut(0).quiesce_declick_for_test();
        assert!(!engine.deck(0).is_playing(), "deck should start paused");

        // Generate 4 blocks worth of forward unity timecode.
        let n = block * 4;
        let mut sig = vec![0.0_f32; n * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        gen.render(&mut sig, 1.0, 0.5);
        let pushed = tx.push_slice(&sig);
        assert_eq!(pushed, sig.len(), "ring should be large enough");

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        // Render a few blocks so the decoder primes and locks.
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }

        let last = engine
            .timecode_last_output(0)
            .expect("decoder ran at least once");
        assert!(
            last.confidence > 0.99,
            "synthetic input should lock 1.000 (got {})",
            last.confidence
        );
        assert!(
            (last.rate - 1.0).abs() < 0.01,
            "rate should be ≈1.0 (got {})",
            last.rate
        );
        assert!(
            engine.deck(0).is_playing(),
            "deck should be playing after lock"
        );
        // 4 blocks × 256 frames = 1024 output frames. Deck 0 advanced
        // at rate ≈ 1.0 → position ≈ 1024 frames. Allow some slack for
        // the M3.5 fade-in and decoder priming on the first block.
        let pos = engine.deck(0).position_frames();
        assert!(pos > 200.0, "deck position should advance (got {pos})");
        assert!(pos < 1100.0, "and not run away (got {pos})");
    }

    /// The stage rescue (P-33): with the set playing on INT, the DJ puts
    /// the new needle (or the new control record) down and recalibrates.
    /// The capture measures the carrier while INT plays on untouched —
    /// the calibration gate holds only a TC deck that has not started.
    #[test]
    #[allow(clippy::cast_precision_loss)]
    fn a_needle_calibrates_while_int_plays_on() {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 30 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Internal,
        });
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut sig = vec![0.0_f32; block * 2];
        let mut feed = |engine: &mut Engine, blocks: usize| {
            for _ in 0..blocks {
                gen.render(&mut sig, 1.0, 0.5);
                assert_eq!(tx.push_slice(&sig), sig.len());
                engine.render(&mut rt, &mut buf);
            }
        };
        let input = |engine: &Engine| {
            let i = engine.timecode_inputs[0].as_ref().expect("attached");
            (i.is_calibrating(), i.is_calibrated())
        };
        let seq = |engine: &Engine| {
            engine.timecode_inputs[0]
                .as_ref()
                .expect("attached")
                .installed_whitening()
                .1
        };
        feed(&mut engine, 750);
        let before = seq(&engine);
        engine.apply_command(Command::DeckCalibrateTimecode { idx: 0 });
        let start = engine.deck(0).position_frames();
        let mut measuring = false;
        let mut blocks = 0_usize;
        for _ in 0..1_500 {
            feed(&mut engine, 1);
            blocks += 1;
            measuring |= input(&engine).0;
            assert!(
                engine.deck(0).is_playing(),
                "INT stopped for the calibration"
            );
            assert_eq!(
                engine.control_mode[0],
                ControlMode::Internal,
                "the calibration took the deck"
            );
            if measuring && input(&engine) == (false, true) {
                break;
            }
        }
        assert!(measuring, "the recalibration never ran");
        assert_eq!(
            input(&engine),
            (false, true),
            "the needle did not calibrate under INT"
        );
        assert_ne!(seq(&engine), before, "no new whitening installed");
        // INT ran at unity through the capture: a frame of track per
        // frame of time, not a stall or a jump.
        let advanced = engine.deck(0).position_frames() - start;
        let expected = (blocks * block) as f64;
        assert!(
            (advanced - expected).abs() < expected / (blocks as f64),
            "INT moved {advanced} frames in {expected}"
        );
    }

    /// The interface goes mid-set and comes back (PRD §2.2, stage test
    /// 11): the deck carries on where the music stopped, still
    /// calibrated, wherever the record turned to meanwhile. Unless the
    /// deck is told, the record's lead over the track reads as position
    /// lost in a scratch, or as a skipped turn, and the track slides
    /// after it for minutes.
    #[test]
    fn a_deck_carries_on_when_its_interface_comes_back() {
        // A cable knocked, one turn of the record, a cable found again.
        for gone_secs in [0.5, 1.8, 20.0] {
            interface_gone_for(gone_secs);
        }
    }

    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn interface_gone_for(gone_secs: f64) {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 60 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        assert!(gen.enable_absolute(dub_timecode::Format::SeratoCv02, 0.35));
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut sig = vec![0.0_f32; block * 2];
        let secs = |s: f64| (s * f64::from(sr) / block as f64).round() as usize;
        for _ in 0..secs(14.0) {
            gen.render(&mut sig, 1.0, 0.5);
            assert_eq!(tx.push_slice(&sig), sig.len());
            engine.render(&mut rt, &mut buf);
        }
        let calibration = engine.timecode_inputs[0]
            .as_ref()
            .expect("attached")
            .installed_whitening();
        assert!(engine.deck(0).is_playing() && engine.tc_drift[0].drift_secs().abs() < 0.001);
        let stopped_at = engine.deck(0).position_secs();

        // Nothing renders, the record turns on.
        for _ in 0..secs(gone_secs) {
            gen.render(&mut sig, 1.0, 0.5);
        }
        let (new_tx, new_rx) = ringbuf::HeapRb::<f32>::new(48_000).split();
        tx = new_tx;
        assert!(engine.reconnect_timecode_input(0, new_rx).is_ok());

        let after = 3.0;
        for _ in 0..secs(after) {
            gen.render(&mut sig, 1.0, 0.5);
            assert_eq!(tx.push_slice(&sig), sig.len());
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            engine.deck(0).is_playing(),
            "gone {gone_secs} s: did not start again"
        );
        assert_eq!(
            engine.timecode_inputs[0]
                .as_ref()
                .expect("attached")
                .installed_whitening(),
            calibration,
            "gone {gone_secs} s: calibrated again"
        );
        let moved = engine.deck(0).position_secs() - stopped_at;
        assert!(
            (moved - after).abs() < 0.03,
            "gone {gone_secs} s: moved {moved:.3} s in {after} s, not from where it stopped"
        );
        assert!(
            engine.tc_drift[0].drift_secs().abs() < 0.001,
            "gone {gone_secs} s: still sliding by {:.3} s",
            engine.tc_drift[0].drift_secs()
        );
    }

    /// Rig, 2026-11-11: a THRU record decoded as timecode often enough to
    /// start the auto-calibration, which measured the music; back on TC
    /// the deck stuck at SETTLING PITCH 47 % until a manual Recalibrate.
    /// THRU and DUB FX inputs are never measured, a capture under way is
    /// dropped when the deck leaves for them, and the timecode the deck
    /// sees back on TC calibrates fresh.
    #[test]
    fn auto_calibration_never_measures_a_thru_or_fx_input() {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut sig = vec![0.0_f32; block * 2];
        let mut feed = |engine: &mut Engine, blocks: usize| {
            for _ in 0..blocks {
                gen.render(&mut sig, 1.0, 0.5);
                assert_eq!(tx.push_slice(&sig), sig.len());
                engine.render(&mut rt, &mut buf);
            }
        };
        let input = |engine: &Engine| {
            let i = engine.timecode_inputs[0].as_ref().expect("attached");
            (i.is_calibrating(), i.is_calibrated())
        };
        // 2 s of carrier on a THRU deck: nothing measured.
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Thru,
        });
        feed(&mut engine, 375);
        assert_eq!(input(&engine), (false, false), "measured a THRU input");

        // On TC the capture starts; leaving for DUB FX mid-capture drops it.
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Timecode,
        });
        let mut started = false;
        for _ in 0..200 {
            feed(&mut engine, 1);
            if input(&engine).0 {
                started = true;
                break;
            }
        }
        assert!(started, "TC never started a capture");
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Fx,
        });
        feed(&mut engine, 375);
        assert_eq!(input(&engine), (false, false), "measured a DUB FX input");

        // Back on TC the carrier calibrates from scratch.
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Timecode,
        });
        feed(&mut engine, 750);
        assert_eq!(input(&engine), (false, true), "TC did not calibrate");
    }

    /// Rig, 2026-11-27: after four minutes of records on THRU, deck A
    /// came back to TC reading PITCH −100.76 % and Calibrating 80 % with
    /// silence on its input. The music had decoded as a clean lock often
    /// enough to settle the pitch readout's wobble fit (four fifths of
    /// the progress) and leave its value where the music put it. THRU
    /// and DUB FX inputs never feed the readout; what TC learned before
    /// a THRU visit is still there after it, so flipping to THRU for a
    /// record and back costs no settle.
    #[test]
    fn the_pitch_readout_never_learns_a_thru_or_fx_input() {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut sig = vec![0.0_f32; block * 2];
        let mut feed = |engine: &mut Engine, rate: f64, blocks: usize| {
            for _ in 0..blocks {
                gen.render(&mut sig, rate, 0.5);
                assert_eq!(tx.push_slice(&sig), sig.len());
                engine.render(&mut rt, &mut buf);
            }
        };
        // 8 s of a clean carrier 3 % slow, on THRU then on DUB FX.
        for mode in [ControlMode::Thru, ControlMode::Fx] {
            engine.apply_command(Command::DeckSetControlMode { idx: 0, mode });
            feed(&mut engine, 0.97, 1_500);
            assert!(
                engine.tc_display_rate[0].settle_progress() == 0.0,
                "{mode:?} taught the wobble fit ({:.2})",
                engine.tc_display_rate[0].settle_progress()
            );
            assert!(
                (engine.tc_display_value[0] - 1.0).abs() < f64::EPSILON,
                "{mode:?} moved the pitch readout to {:.4}",
                engine.tc_display_value[0]
            );
        }

        // On TC the same carrier settles the fit and reads its pitch…
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Timecode,
        });
        feed(&mut engine, 0.97, 1_500);
        assert!(engine.tc_display_rate[0].settled(), "TC never settled");
        let on_tc = engine.tc_display_value[0];
        assert!((on_tc - 0.97).abs() < 0.005, "TC read {on_tc:.4}");

        // …and a THRU visit at another speed neither unsettles nor moves it.
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Thru,
        });
        feed(&mut engine, 1.04, 1_500);
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Timecode,
        });
        assert!(
            engine.tc_display_rate[0].settled(),
            "a THRU visit unsettled TC"
        );
        assert!(
            (engine.tc_display_value[0] - on_tc).abs() < f64::EPSILON,
            "a THRU visit moved the readout from {on_tc:.4} to {:.4}",
            engine.tc_display_value[0]
        );
    }

    /// Drive `engine` to a clean ABS lock: feed `gen` carrier one block
    /// at a time and render until the absolute tracker reports a
    /// position fix (or the frame budget runs out).
    fn render_to_abs_lock(
        engine: &mut Engine,
        tx: &mut ringbuf::HeapProd<f32>,
        gen: &mut dub_timecode::signal::Generator,
        rt: &mut RealtimeContext<'_>,
        block: usize,
    ) {
        let mut sig = vec![0.0_f32; block * 2];
        let mut buf = vec![0.0_f32; block * 2];
        for _ in 0..400 {
            gen.render(&mut sig, 1.0, 0.5);
            assert_eq!(tx.push_slice(&sig), sig.len());
            engine.render(rt, &mut buf);
            if engine
                .timecode_last_output(0)
                .is_some_and(|o| o.abs_position_frames.is_some())
            {
                return;
            }
        }
        panic!("absolute tracker never locked on synthetic carrier");
    }

    /// Acceptance #8 / M13: a loop set while timecode drives the deck wraps
    /// the playhead at the platter rate WITHOUT the groove-continuity heal
    /// slewing it forward against the wrap. The groove climbs monotonically
    /// while the playhead wraps in place, so the drift monitor must be
    /// suspended while a loop is active (re-anchored on exit) — otherwise it
    /// reads ever-growing "drift" and fights the loop.
    #[test]
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    fn timecode_loop_wraps_without_drift_fight() {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 8 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        assert!(gen.enable_absolute(dub_timecode::Format::SeratoCv02, 0.4));
        render_to_abs_lock(&mut engine, &mut tx, &mut gen, &mut rt, block);

        let mut sig = vec![0.0_f32; block * 2];
        let mut buf = vec![0.0_f32; block * 2];
        let mut step = |engine: &mut Engine, gen: &mut dub_timecode::signal::Generator| {
            gen.render(&mut sig, 1.0, 0.5);
            assert_eq!(tx.push_slice(&sig), sig.len());
            engine.render(&mut rt, &mut buf);
        };
        // Settle the drift anchor on a few clean locked blocks.
        for _ in 0..8 {
            step(&mut engine, &mut gen);
        }

        // Engage a 0.25 s loop around the current playhead via the real
        // command path (so the engage re-anchor fires exactly as production).
        let pos = engine.deck(0).position_frames();
        let lin = pos.floor();
        let lout = lin + 0.25 * f64::from(sr); // 12000 frames
        engine.apply_command(Command::DeckSetLoop {
            idx: 0,
            in_frames: lin,
            out_frames: lout,
        });

        // ~1.5 s of locked carrier at unity: the groove advances ~6
        // loop-lengths. Every block, the playhead must stay inside the loop
        // and the sticker-drift reading must NOT ramp (no heal fighting).
        let loop_blocks = (1.5 * f64::from(sr) / block as f64) as i32;
        let mut min_pos = f64::INFINITY;
        let mut max_pos = f64::NEG_INFINITY;
        for _ in 0..loop_blocks {
            step(&mut engine, &mut gen);
            let p = engine.deck(0).position_frames();
            assert!(
                (lin..lout).contains(&p),
                "playhead {p} escaped loop [{lin}, {lout})"
            );
            min_pos = min_pos.min(p);
            max_pos = max_pos.max(p);
            let drift = engine.tc_drift[0].drift_secs();
            assert!(
                drift.abs() < 0.025,
                "sticker drift ramped to {} ms — the heal is fighting the loop wrap",
                drift * 1000.0
            );
        }
        // It actually traversed + wrapped the loop, not sat in one spot.
        assert!(
            max_pos - min_pos > 0.5 * (lout - lin),
            "playhead barely moved in the loop ({min_pos}..{max_pos})"
        );

        // The timecode-loop render path is allocation-free.
        assert_no_alloc::assert_no_alloc(|| step(&mut engine, &mut gen));

        // Exit: clear the loop and keep driving. The playhead resumes forward
        // at the platter rate from where the loop left it — no heal-creep
        // recovering the loop's groove travel, no stall.
        engine.apply_command(Command::DeckClearLoop { idx: 0 });
        let exit_pos = engine.deck(0).position_frames();
        let resume = 64_i32;
        for _ in 0..resume {
            step(&mut engine, &mut gen);
        }
        let advanced = engine.deck(0).position_frames() - exit_pos;
        let expected = f64::from(resume) * block as f64; // unity, engine SR == track SR
        assert!(
            advanced > 0.5 * expected && advanced < 1.5 * expected,
            "post-exit advance {advanced} not ~{expected} (heal creep / stall on loop exit?)"
        );
    }

    /// The stage rescue (P-33, Daniel 2026-11-15): something breaks, the
    /// DJ switches to INT and the set plays on; the record stops under a
    /// resting needle while he looks at it; he starts it again and hands
    /// back to TC. The deck must carry on from where INT has it — the
    /// groove and the playhead parted on purpose, and that is not drift.
    /// The switch re-anchors the drift monitor for exactly this. Without
    /// it the 2 s the platter stood still read as −1.9 s of lost motion —
    /// under the 5 s fallback, with no lift or skid to re-anchor it — and
    /// the heal would pull the track back at 1 % for minutes.
    #[test]
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    fn int_back_to_tc_keeps_the_playhead_where_int_has_it() {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 30 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Timecode,
        });

        let mut rt = RealtimeContext::new();
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        assert!(gen.enable_absolute(dub_timecode::Format::SeratoCv02, 0.4));
        render_to_abs_lock(&mut engine, &mut tx, &mut gen, &mut rt, block);

        let mut sig = vec![0.0_f32; block * 2];
        let mut buf = vec![0.0_f32; block * 2];
        let secs = |s: f64| (s * f64::from(sr) / block as f64) as usize;
        let mut run = |engine: &mut Engine,
                       gen: &mut dub_timecode::signal::Generator,
                       rate: f64,
                       n: usize| {
            for _ in 0..n {
                gen.render(&mut sig, rate, 0.5);
                assert_eq!(tx.push_slice(&sig), sig.len());
                engine.render(&mut rt, &mut buf);
            }
        };
        run(&mut engine, &mut gen, 1.0, secs(1.0));
        assert!(
            engine.deck(0).is_playing(),
            "the platter never took the deck"
        );

        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Internal,
        });
        run(&mut engine, &mut gen, 0.0, secs(2.0));
        run(&mut engine, &mut gen, 1.0, secs(1.0));
        assert!(engine.deck(0).is_playing(), "INT stopped with the platter");

        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Timecode,
        });
        run(&mut engine, &mut gen, 1.0, secs(0.25));
        let handed_back = engine.deck(0).position_frames();
        run(&mut engine, &mut gen, 1.0, secs(2.0));
        let advanced = (engine.deck(0).position_frames() - handed_back) / f64::from(sr);
        let drift = engine.tc_drift[0].drift_secs();
        assert!(
            drift.abs() < 0.01,
            "the INT spell read as {:.0} ms of drift",
            drift * 1000.0
        );
        assert!(
            (advanced - 2.0).abs() < 0.005,
            "back on TC the deck moved {advanced:.4} s in 2 s — the heal is pulling it"
        );
    }

    #[test]
    #[allow(clippy::cast_precision_loss)] // block = 256, exact in f64
    fn groove_continuity_heals_lost_motion_but_not_seeks() {
        // PRD §5.4.3: drift (playhead motion lost while the needle
        // stayed in the groove) is healed back from the absolute groove
        // position; deliberate seeks re-anchor instead and must never
        // be fought.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 8 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        assert!(gen.enable_absolute(dub_timecode::Format::SeratoCv02, 0.4));
        render_to_abs_lock(&mut engine, &mut tx, &mut gen, &mut rt, block);

        let mut sig = vec![0.0_f32; block * 2];
        let mut buf = vec![0.0_f32; block * 2];
        let mut step = |engine: &mut Engine, gen: &mut dub_timecode::signal::Generator| {
            gen.render(&mut sig, 1.0, 0.5);
            assert_eq!(tx.push_slice(&sig), sig.len());
            engine.render(&mut rt, &mut buf);
        };
        // A couple of locked blocks so the drift monitor anchors.
        for _ in 0..8 {
            step(&mut engine, &mut gen);
        }

        // Simulate 10 ms of lost motion: the platter moved but the
        // playhead didn't (set directly — NOT via DeckSeek, which would
        // legitimately flag a remap). The heal is a bounded slew (≤1 %
        // of real time per block), so give it ~2.5 s of locked play to
        // bleed the correction in, then expect the playhead back on the
        // groove-continuous trajectory within the deadband.
        let before = engine.deck(0).position_frames();
        engine.deck_mut(0).set_position_frames(before - 480.0);
        let heal_blocks = 220_i32;
        for _ in 0..heal_blocks {
            step(&mut engine, &mut gen);
        }
        let healed = engine.deck(0).position_frames();
        let expected = before + f64::from(heal_blocks) * block as f64;
        assert!(
            (healed - expected).abs() < 400.0,
            "lost motion was not healed: at {healed}, expected ≈{expected}"
        );

        // A deliberate seek (cue jump) must stick.
        let target = engine.deck(0).position_frames() + 48_000.0;
        engine.apply_command(Command::DeckSeek {
            idx: 0,
            position_frames: target,
        });
        for _ in 0..8 {
            step(&mut engine, &mut gen);
        }
        let after_seek = engine.deck(0).position_frames();
        let expected = target + 8.0 * block as f64;
        assert!(
            (after_seek - expected).abs() < 600.0,
            "seek was healed away: at {after_seek}, expected ≈{expected}"
        );
    }

    #[test]
    fn calibration_gate_holds_autostart_until_measured() {
        // PRD §5.4 session-start gate: with `hold_until_calibrated`
        // (the app default), a clean locked carrier must NOT auto-start
        // an uncalibrated deck — Traktor-style "calibrating" hold. The
        // engine keeps decoding/calibrating during the hold; playback
        // begins only once measurements complete (exercised on-rig; the
        // full unlock needs ~5 s of carrier, so this test pins the hold
        // side only).
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let mut engine = Engine::new(sr, block);
        let rb = HeapRb::<f32>::new(48_000 * 2);
        let (mut tx, rx) = rb.split();
        let cfg = TimecodeInputConfig {
            confidence_threshold: 0.7,
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            amplitude_threshold: 0.001,
            hold_until_calibrated: true,
            ..TimecodeInputConfig::default()
        };
        engine.attach_timecode_input(0, rx, cfg).unwrap();
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut sig = vec![0.0_f32; block * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        for _ in 0..16 {
            gen.render(&mut sig, 1.0, 0.5);
            assert_eq!(tx.push_slice(&sig), sig.len());
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            engine.timecode_last_output(0).unwrap().confidence > 0.99,
            "carrier should be locked"
        );
        assert!(
            !engine.deck(0).is_playing(),
            "uncalibrated deck must hold (Traktor-style calibration gate)"
        );
    }

    /// Crossed plugs turned the carrier backward, the deck never saw a
    /// forward record to settle on, and it held its track for good while
    /// the panel said LOCKED (review, 2026-12-23).
    #[test]
    fn a_deck_with_crossed_cables_starts_and_plays_forward() {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let mut engine = Engine::new(sr, block);
        let (mut tx, rx) = HeapRb::<f32>::new(48_000 * 2).split();
        let cfg = TimecodeInputConfig {
            hold_until_calibrated: true,
            detect_vinyl: true,
            ..TimecodeInputConfig::default()
        };
        engine.attach_timecode_input(0, rx, cfg).unwrap();
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 30 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        let mut rt = RealtimeContext::new();
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        assert!(gen.enable_absolute(dub_timecode::Format::SeratoCv02, 0.4));
        gen.skip_cycles(60_000);
        let mut sig = vec![0.0_f32; block * 2];
        let mut buf = vec![0.0_f32; block * 2];
        let mut play = |engine: &mut Engine, secs: usize| {
            for _ in 0..secs * 48_000 / block {
                gen.render(&mut sig, 1.0, 0.5);
                for frame in sig.chunks_exact_mut(2) {
                    frame.swap(0, 1);
                }
                assert_eq!(tx.push_slice(&sig), sig.len());
                engine.render(&mut rt, &mut buf);
            }
        };
        play(&mut engine, 12);
        assert!(engine.deck(0).is_playing(), "held for good");
        let before = engine.deck(0).position_frames();
        play(&mut engine, 4);
        let played = (engine.deck(0).position_frames() - before) / 48_000.0;
        assert!((played - 4.0).abs() < 0.02, "played {played} s in 4 s");
    }

    #[test]
    fn calibration_hold_pins_position_under_abs_lock() {
        // While the calibration gate holds the deck, the record keeps
        // spinning — but the track must stay exactly where it was
        // loaded. Pre-fix, the LockedAbsolute arm advanced the playhead
        // (and the heal chased the groove) through the hold, so the
        // track "jumped to the future" when playback finally started.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let mut engine = Engine::new(sr, block);
        let rb = HeapRb::<f32>::new(48_000 * 2);
        let (mut tx, rx) = rb.split();
        let cfg = TimecodeInputConfig {
            confidence_threshold: 0.7,
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            amplitude_threshold: 0.001,
            hold_until_calibrated: true,
            ..TimecodeInputConfig::default()
        };
        engine.attach_timecode_input(0, rx, cfg).unwrap();
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 8 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();
        let loaded_at = engine.deck(0).position_frames();

        let mut rt = RealtimeContext::new();
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        assert!(gen.enable_absolute(dub_timecode::Format::SeratoCv02, 0.4));
        render_to_abs_lock(&mut engine, &mut tx, &mut gen, &mut rt, block);

        // Render until auto-calibration completes and the gate opens.
        // While held, the position must stay pinned to the load point;
        // the moment playback starts, it must start FROM that point —
        // not from wherever the record travelled during the hold (the
        // on-rig "track jumps to the future after calibrating" bug).
        let mut sig = vec![0.0_f32; block * 2];
        let mut buf = vec![0.0_f32; block * 2];
        let mut started_at: Option<f64> = None;
        for _ in 0..1500 {
            gen.render(&mut sig, 1.0, 0.5);
            assert_eq!(tx.push_slice(&sig), sig.len());
            engine.render(&mut rt, &mut buf);
            if engine.deck(0).is_playing() {
                started_at = Some(engine.deck(0).position_frames());
                break;
            }
            let pos = engine.deck(0).position_frames();
            assert!(
                (pos - loaded_at).abs() < 1.0,
                "held deck's position moved during calibration: {loaded_at} -> {pos}"
            );
        }
        let started_at = started_at.expect("deck should auto-start once calibrated");
        #[allow(clippy::cast_precision_loss)]
        let two_blocks = (block * 2) as f64;
        assert!(
            (started_at - loaded_at).abs() < two_blocks,
            "playback did not start from the load position: {loaded_at} -> {started_at}"
        );
    }

    #[test]
    fn timecode_loaded_deck_autostarts_on_a_spinning_platter() {
        // PRD §5.1.1 explicit-mode behaviour. Load a track onto a TC-mode
        // deck whose platter is *already* spinning a clean carrier. The
        // deck must start playing on the lock — "in TC, the record is
        // turning" is the operator asking it to play. This is the fix for
        // the reported bug where a freshly started deck refused to spin
        // until the user toggled INT→TC (the old load-arm gate, removed).
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);

        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: track,
            gain: 1.0,
        });
        engine.deck_mut(0).quiesce_declick_for_test();
        assert!(!engine.deck(0).is_playing(), "deck should start paused");

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);

        // Platter already spinning a clean forward carrier the moment the
        // track lands (= app start with the record running). The deck
        // locks and plays — no INT→TC toggle required.
        let n = block * 4;
        let mut sig = vec![0.0_f32; n * 2];
        gen.render(&mut sig, 1.0, 0.5);
        assert_eq!(tx.push_slice(&sig), sig.len());
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            engine.timecode_last_output(0).unwrap().confidence > 0.99,
            "carrier should lock cleanly"
        );
        assert!(
            engine.deck(0).is_playing(),
            "a TC-mode deck with a track loaded must play on a spinning platter"
        );
    }

    #[test]
    fn absolute_lock_drives_deck_position_exactly() {
        // M6 end-to-end: an AM-modulated CV02 carrier (position-encoded,
        // like a real pressing) locks the absolute LFSR tracker, and from
        // then on the deck playhead advances by *exactly* the groove
        // distance — the LockedAbsolute → advance_position_frames plumbing
        // — instead of integrating the (slightly noisy) carrier-phase rate.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);

        // Track SR == engine SR so input frames == track frames and the
        // expected advance needs no conversion.
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 4], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: track,
            gain: 1.0,
        });
        engine.deck_mut(0).quiesce_declick_for_test();

        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        assert!(gen.enable_absolute(dub_timecode::Format::SeratoCv02, 0.15));

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut sig = vec![0.0_f32; block * 2];
        // Slightly off-unity so "exact" is distinguishable from the
        // relative path's smoothed estimate.
        let rate = 1.02_f64;
        let push_and_render = |engine: &mut Engine,
                               tx: &mut ringbuf::HeapProd<f32>,
                               gen: &mut dub_timecode::signal::Generator,
                               rt: &mut RealtimeContext<'_>,
                               sig: &mut [f32],
                               buf: &mut [f32]| {
            gen.render(sig, rate, 0.5);
            assert_eq!(tx.push_slice(sig), sig.len());
            engine.render(rt, buf);
        };

        // Warm-up: relative lock is immediate; absolute acquisition
        // needs the slicer to prime + a verified 20-bit window
        // (~25–40 carrier cycles ≈ 6–10 blocks), and the playhead eases
        // onto the record over the next few tenths of a second (`follow`).
        for _ in 0..160 {
            push_and_render(&mut engine, &mut tx, &mut gen, &mut rt, &mut sig, &mut buf);
        }
        let out = engine.timecode_last_output(0).expect("decoded output");
        assert!(
            out.abs_position_frames.is_some(),
            "absolute tracker should be locked after warm-up (conf {})",
            out.abs_confidence
        );
        assert!(engine.deck(0).is_playing());

        // Measured stretch: every block's groove travel is
        // block · rate input frames. With the absolute path driving the
        // deck, the playhead advance must match to sub-frame accuracy.
        let p0 = engine.deck(0).position_frames();
        let blocks = 40_usize;
        for _ in 0..blocks {
            push_and_render(&mut engine, &mut tx, &mut gen, &mut rt, &mut sig, &mut buf);
        }
        let advance = engine.deck(0).position_frames() - p0;
        #[allow(clippy::cast_precision_loss)]
        let expected = (blocks * block) as f64 * rate;
        // Per-block absolute deltas are exact; the residual is a one-time
        // sub-cycle phase-fraction offset at the lock handover (it does
        // not accumulate). < 1 frame over 4 000+ is 0.02 % — the drift-
        // free win versus the relative path's unbounded integration.
        assert!(
            (advance - expected).abs() < 1.0,
            "deck advance {advance} should match groove travel {expected} \
             to sub-frame accuracy"
        );
    }

    /// A track loaded onto a record that is already turning starts one
    /// second before its start: the hand is still on the laptop, and by
    /// the time it reaches the platter the first beat would be gone and
    /// the record need winding back (Daniel, 2026-11-29; 2 s → 1 s
    /// 2026-12-05). A stopped record, or a deck on its own clock, loads at
    /// the start as ever.
    #[test]
    fn a_load_onto_a_turning_record_starts_one_second_early() {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let track =
            || Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 8], 48_000, 2).unwrap());
        let load = |engine: &mut Engine| {
            engine.apply_command(Command::DeckLoad {
                idx: 0,
                source: track(),
                gain: 1.0,
            });
        };
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut sig = vec![0.0_f32; block * 2];
        let mut turn = |engine: &mut Engine, blocks: usize, rate: f64| {
            for _ in 0..blocks {
                if rate == 0.0 {
                    sig.fill(0.0);
                } else {
                    gen.render(&mut sig, rate, 0.5);
                }
                assert_eq!(tx.push_slice(&sig), sig.len());
                engine.render(&mut rt, &mut buf);
            }
        };

        // Nothing turning yet: the start.
        load(&mut engine);
        assert!(engine.deck(0).position_frames().abs() < 1e-9);

        // The record turning, a tune playing: the next one loads early
        // and plays through the lead.
        turn(&mut engine, 60, 1.0);
        assert!(engine.deck(0).is_playing());
        load(&mut engine);
        let at = engine.deck(0).position_frames();
        assert!(
            (at + LOAD_LEAD_SECS * 48_000.0).abs() < 1.0,
            "loaded at {at}, not {LOAD_LEAD_SECS} s before the start"
        );
        assert!(
            (LOAD_LEAD_SECS - 1.0).abs() < f64::EPSILON,
            "the lead is one second (Daniel, 2026-12-05)"
        );
        turn(&mut engine, 100, 1.0);
        let moved = engine.deck(0).position_frames() - at;
        assert!(
            (moved - 100.0 * 256.0).abs() < 600.0,
            "the lead played {moved} frames in 100 blocks"
        );

        // The record stopped: the start again.
        turn(&mut engine, 200, 0.0);
        assert!(!engine.deck(0).is_playing());
        load(&mut engine);
        assert!(engine.deck(0).position_frames().abs() < 1e-9);

        // A hand on the record (well outside a fader's speeds): the start.
        turn(&mut engine, 60, 2.6);
        load(&mut engine);
        assert!(engine.deck(0).position_frames().abs() < 1e-9);

        // On its own clock: the start.
        turn(&mut engine, 60, 1.0);
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Internal,
        });
        load(&mut engine);
        assert!(engine.deck(0).position_frames().abs() < 1e-9);
    }

    #[test]
    fn a_traktor_record_at_45_is_named_and_plays_in_track_time() {
        // The app attaches with detection on. Traktor MK1 on a 45 rpm
        // platter, fader at +2 %: calibration names it, the panel hears
        // so, and from then on a second of play is 1.02 s of track — not
        // the 2.75 s the Serato reading it started with would give.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let mut engine = Engine::new(sr, block);
        let (mut tx, rx) = HeapRb::<f32>::new(48_000 * 2).split();
        let cfg = TimecodeInputConfig {
            detect_vinyl: true,
            input_sample_rate: sr,
            max_block_frames: block,
            confidence_threshold: 0.7,
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            amplitude_threshold: 0.001,
            hold_until_calibrated: false,
            ..TimecodeInputConfig::default()
        };
        engine
            .attach_timecode_input(0, rx, cfg)
            .expect("attach should succeed");
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2 * 40], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: track,
            gain: 1.0,
        });
        engine.deck_mut(0).quiesce_declick_for_test();

        let format = dub_timecode::Format::TraktorMk1;
        let mut gen = dub_timecode::signal::Generator::new(format, sr);
        assert!(gen.enable_absolute(format, 0.15));
        let rate = dub_timecode::PlatterSpeed::Rpm45.factor() * 1.02;
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut sig = vec![0.0_f32; block * 2];
        let mut play = |engine: &mut Engine, secs: f64| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let blocks = (secs * 48_000.0 / 256.0) as usize;
            for _ in 0..blocks {
                gen.render(&mut sig, rate, 0.5);
                assert_eq!(tx.push_slice(&sig), sig.len());
                engine.render(&mut rt, &mut buf);
            }
        };
        play(&mut engine, 6.0);
        let t = engine.deck(0).shared().load_timecode_telemetry();
        assert_eq!(t.vinyl, VINYL_TRAKTOR_MK1);
        assert_eq!(t.platter_rpm, 45);
        assert!(t.position_code, "MK1's position code went unseen");
        assert!(!t.detecting_vinyl);
        assert!(engine.deck(0).is_playing());

        let p0 = engine.deck(0).position_frames();
        play(&mut engine, 2.0);
        let secs = (engine.deck(0).position_frames() - p0) / 48_000.0;
        assert!(
            (secs - 2.0 * 1.02).abs() < 0.01,
            "two seconds at 45 +2 % moved the track {secs} s"
        );
        let t = engine.deck(0).shared().load_timecode_telemetry();
        assert!(
            (t.display_rate - 1.02).abs() < 0.002,
            "pitch reads {}",
            t.display_rate
        );
    }

    #[test]
    fn timecode_to_internal_keeps_held_pitch_not_unity() {
        // PRD §5.1.1 transition continuity + the removed auto-switch
        // bug. Lock a deck to a *non-unity* carrier (so "held" is
        // distinguishable from "forced unity"), then have the user flip
        // the deck-header switch to Internal while the platter is still
        // turning. Internal play must continue at the held platter rate
        // — not reset to 1.0, and not stall.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();

        let n = block * 6;
        let mut sig = vec![0.0_f32; n * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        gen.render(&mut sig, 0.9, 0.5);
        assert_eq!(tx.push_slice(&sig), sig.len());
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        for _ in 0..6 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(engine.deck(0).is_playing(), "deck plays under timecode");
        let held = engine.deck(0).rate();
        assert!(
            (held - 0.9).abs() < 0.05,
            "deck should track the ~0.9× platter (got {held})"
        );

        // User clicks INT on the switch while the record is still spinning.
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Internal,
        });
        // Render further blocks; the (now drained) input no longer drives
        // the deck because the mode is Internal.
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            engine.deck(0).is_playing(),
            "internal play continues — no stall on the switch"
        );
        let after = engine.deck(0).rate();
        assert!(
            (after - held).abs() < 0.005,
            "internal play keeps the held pitch (was {held}, now {after}); \
             the old code forced it to 1.0"
        );
    }

    /// Deck 1 on a record at +3 %, calibrated and playing: MWM Phase, which
    /// has no position code and runs fast in its Serato mode, or a needle.
    /// Fed a block at a time.
    struct AtPlusThree {
        engine: Engine,
        tx: ringbuf::HeapProd<f32>,
        gen: dub_timecode::signal::Generator,
        turn: f64,
        rt: RealtimeContext<'static>,
        out: Vec<f32>,
        sig: Vec<f32>,
    }

    impl AtPlusThree {
        const BLOCK: usize = 256;

        fn new(phase: bool) -> Self {
            let sr = 48_000.0_f32;
            let format = dub_timecode::Format::SeratoCv02;
            let mut engine = Engine::new(sr, Self::BLOCK);
            let (tx, rx) = HeapRb::<f32>::new(Self::BLOCK * 8).split();
            engine
                .attach_timecode_input(
                    0,
                    rx,
                    TimecodeInputConfig {
                        input_sample_rate: sr,
                        detect_vinyl: true,
                        count_synthetic: true,
                        ..TimecodeInputConfig::default()
                    },
                )
                .expect("attach");
            let track =
                Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 60], 48_000, 2).unwrap());
            engine.deck_mut(0).set_source(track);
            engine.apply_command(Command::DeckCalibrateTimecode { idx: 0 });
            let mut gen = dub_timecode::signal::Generator::new(format, sr);
            assert!(phase || gen.enable_absolute(format, 0.15));
            let mut rig = Self {
                engine,
                tx,
                gen,
                turn: if phase { 1.03 * 1.005_64 } else { 1.03 },
                rt: RealtimeContext::new(),
                out: vec![0.0; Self::BLOCK * 2],
                sig: vec![0.0; Self::BLOCK * 2],
            };
            rig.run(8.0, true);
            let t = rig.telemetry();
            assert!(t.counting == phase && t.pitch_settled && !t.phase_lost);
            assert!((rig.engine.deck(0).rate() - 1.03).abs() < 0.005);
            rig
        }

        fn telemetry(&self) -> crate::deck::TimecodeTelemetry {
            self.engine.deck(0).shared().load_timecode_telemetry()
        }

        /// One block, its signal gone after `frames`.
        fn block(&mut self, frames: usize) {
            self.gen.render(&mut self.sig, self.turn, 0.3);
            self.sig[frames * 2..].fill(0.0);
            assert_eq!(self.tx.push_slice(&self.sig), self.sig.len());
            self.engine.render(&mut self.rt, &mut self.out);
        }

        fn run(&mut self, secs: f64, signal: bool) {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            for _ in 0..(secs * 48_000.0) as usize / Self::BLOCK {
                self.block(if signal { Self::BLOCK } else { 0 });
            }
        }

        fn select(&mut self, mode: ControlMode) {
            self.engine
                .apply_command(Command::DeckSetControlMode { idx: 0, mode });
        }

        /// ▶ as the app sends it.
        fn press_play(&mut self) {
            self.select(ControlMode::Internal);
            self.engine.apply_command(Command::DeckPanicPlay { idx: 0 });
        }

        /// The song goes on through `secs` at +3 %, every block of it.
        #[track_caller]
        fn plays_on(&mut self, secs: f64, signal: bool) {
            let mut left = secs;
            while left > 0.0 {
                let from = self.engine.deck(0).position_frames();
                self.block(if signal { Self::BLOCK } else { 0 });
                let moved = (self.engine.deck(0).position_frames() - from) / 256.0;
                assert!(
                    (moved - 1.03).abs() < 0.01,
                    "{left:.3} s before the end the song moved at {moved}"
                );
                left -= 256.0 / 48_000.0;
            }
        }
    }

    #[test]
    fn a_dead_phase_leaves_the_song_playing_on_int() {
        // "it should automatically switch to int mode and play. then the
        // back to tc shoudl be manual" (Daniel, 2026-12-31).
        for last_frames in [0, 90, 131, 200] {
            let mut rig = AtPlusThree::new(true);
            rig.block(last_frames);
            rig.plays_on(0.2, false);
            assert_eq!(rig.engine.control_mode[0], ControlMode::Timecode);
            rig.plays_on(0.3, false);
            assert_eq!(rig.engine.control_mode[0], ControlMode::Internal);
            assert!(rig.telemetry().phase_lost);
            rig.plays_on(5.0, false);

            // Paused, and on again; TC with nothing to follow is INT.
            rig.engine.apply_command(Command::DeckPause { idx: 0 });
            rig.run(0.5, false);
            rig.press_play();
            rig.run(0.1, false);
            rig.plays_on(0.5, false);
            rig.select(ControlMode::Timecode);
            rig.plays_on(0.5, false);
            assert_eq!(rig.engine.control_mode[0], ControlMode::Internal);

            // Phase is back: the deck stays where it is until TC is pressed.
            rig.run(0.1, true);
            rig.plays_on(5.0, true);
            assert!(!rig.telemetry().phase_lost);
            assert_eq!(rig.engine.control_mode[0], ControlMode::Internal);
            rig.select(ControlMode::Timecode);
            rig.plays_on(1.0, true);
            assert_eq!(rig.engine.control_mode[0], ControlMode::Timecode);
        }
    }

    #[test]
    fn a_gap_in_phases_radio_is_not_heard() {
        for (gap, last_frames) in [(0.01, 0), (0.05, 131), (0.1, 0), (0.2, 90)] {
            let mut rig = AtPlusThree::new(true);
            rig.block(last_frames);
            rig.plays_on(gap, false);
            rig.plays_on(2.0, true);
            assert_eq!(rig.engine.control_mode[0], ControlMode::Timecode);
        }
    }

    #[test]
    fn a_lifted_needle_stops_the_song_and_play_takes_its_own_tempo() {
        // "when i lift and then press play its at 79 bpm which is correct"
        // (Daniel, 2026-12-31). It was luck: the speed the carrier was last
        // read at came out as 0.9 or 0.6 as well.
        for last_frames in [0, 90, 131, 200] {
            let mut rig = AtPlusThree::new(false);
            rig.block(last_frames);
            rig.run(1.0, false);
            assert!(!rig.engine.deck(0).is_playing());
            assert_eq!(rig.engine.control_mode[0], ControlMode::Timecode);
            rig.press_play();
            rig.run(0.1, false);
            assert!(rig.engine.deck(0).is_playing());
            assert!((rig.engine.deck(0).rate() - 1.0).abs() < 1e-9);
        }
        // Beside a record that plays on, the pitch stays, also after a
        // pause and after a hand on the waveform.
        let mut rig = AtPlusThree::new(false);
        rig.press_play();
        rig.plays_on(1.0, true);
        rig.engine
            .apply_command(Command::DeckSetRate { idx: 0, rate: 1.0 });
        rig.press_play();
        rig.plays_on(0.5, false);
    }

    #[test]
    fn int_beside_a_record_that_stands_plays_all_the_same() {
        // It kept the platter's last speed, which is none: the deck said it
        // played and nothing came out (found by the FLX2's evening,
        // 2026-12-26).
        let sr = 48_000.0_f32;
        let block = 256_usize;
        for start in [
            Command::DeckSetControlMode {
                idx: 0,
                mode: ControlMode::Internal,
            },
            Command::DeckPlay { idx: 0 },
        ] {
            let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
            let track =
                Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
            engine.deck_mut(0).set_source(track);
            let mut rt = RealtimeContext::new();
            let mut buf = vec![0.0_f32; block * 2];
            // The needle is on, the platter off.
            tx.push_slice(&vec![0.0_f32; block * 12]);
            for _ in 0..6 {
                engine.render(&mut rt, &mut buf);
            }
            engine.apply_command(start);
            for _ in 0..20 {
                engine.render(&mut rt, &mut buf);
            }
            assert!((engine.deck(0).rate() - 1.0).abs() < 1e-9);
            assert!(engine.deck(0).position_frames() > 4_000.0);
        }
    }

    #[test]
    fn thru_mode_passes_live_input_through() {
        // PRD §5.1.1 Thru. With the deck switched to Thru, the live
        // record's audio (the raw input the decoder drained this block)
        // is passed straight through to the output as loud as it came —
        // reusing the single timecode-input consumer, no second ring.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        // A loud song was on the deck, turned down by its auto-gain.
        engine.deck_mut(0).set_gain(0.5);
        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Thru,
        });

        // A constant stereo level stands in for the live record.
        let mut input = vec![0.0_f32; block * 2];
        for frame in input.chunks_exact_mut(2) {
            frame[0] = 0.25;
            frame[1] = -0.5;
        }
        assert_eq!(tx.push_slice(&input), input.len());

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        engine.render(&mut rt, &mut buf);

        // Sample a frame the decoder definitely drained.
        assert!(
            (buf[2 * 100] - 0.25).abs() < 1e-6,
            "left channel should pass through (got {})",
            buf[2 * 100]
        );
        assert!(
            (buf[2 * 100 + 1] + 0.5).abs() < 1e-6,
            "right channel should pass through (got {})",
            buf[2 * 100 + 1]
        );
    }

    #[test]
    fn thru_mode_unloads_the_loaded_file() {
        // Switching a deck to Thru unloads its file — the live record is
        // the source now, so going back to INT starts from an empty deck.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();
        assert!(engine.deck(0).source().is_some(), "track loaded");

        engine.apply_command(Command::DeckSetControlMode {
            idx: 0,
            mode: ControlMode::Thru,
        });

        let input = vec![0.1_f32; block * 2 * 4];
        assert_eq!(tx.push_slice(&input), input.len());
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            engine.deck(0).source().is_none(),
            "Thru must unload the loaded file"
        );
        assert!(
            engine.deck(0).position_frames().abs() < f64::EPSILON,
            "unloaded deck sits at position 0 (got {})",
            engine.deck(0).position_frames()
        );
    }

    #[test]
    fn timecode_silence_pauses_deck() {
        // Push pure silence through the input. The decoder reports
        // ~0 confidence; engine's confidence-gated policy mutes the
        // deck.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);

        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();

        // 2 blocks of silence into the input ring.
        let silence = vec![0.0_f32; block * 2 * 2];
        let pushed = tx.push_slice(&silence);
        assert_eq!(pushed, silence.len());

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        engine.render(&mut rt, &mut buf);
        engine.render(&mut rt, &mut buf);

        let last = engine.timecode_last_output(0).unwrap();
        assert!(
            last.confidence < 0.2,
            "silence should yield low confidence (got {})",
            last.confidence
        );
        assert!(
            !engine.deck(0).is_playing(),
            "low confidence should mute the deck"
        );
        // Output buffer should be silence — deck is paused, no other
        // decks loaded.
        for s in &buf {
            assert!(s.abs() < 0.01, "expected silence on output, got {s}");
        }
    }

    #[test]
    fn timecode_reverse_lock_drives_negative_rate() {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);

        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).set_position_frames(10_000.0); // start mid-track for reverse
        engine.deck_mut(0).quiesce_declick_for_test();

        let n = block * 4;
        let mut sig = vec![0.0_f32; n * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        gen.render(&mut sig, -1.0, 0.5);
        tx.push_slice(&sig);

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }

        let last = engine.timecode_last_output(0).unwrap();
        assert!(
            (last.rate - (-1.0)).abs() < 0.01,
            "reverse should give rate ≈-1.0 (got {})",
            last.rate
        );
        // Position should have moved backward from 10_000.
        assert!(
            engine.deck(0).position_frames() < 10_000.0,
            "reverse should walk position back from 10000 (got {})",
            engine.deck(0).position_frames()
        );
    }

    #[test]
    fn timecode_drive_path_is_alloc_free() {
        // Hot-loop steady-state: synthetic timecode in, decode, drive
        // deck transport. Must never allocate. This is the M5.3
        // RT-safety contract.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);

        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();

        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);

        // Pre-allocate the per-block working buffer and prime the
        // decoder with one block before entering the assert.
        let mut sig = vec![0.0_f32; block * 2];
        gen.render(&mut sig, 1.0, 0.5);
        tx.push_slice(&sig);

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        engine.render(&mut rt, &mut buf);

        assert_no_alloc::assert_no_alloc(|| {
            for _ in 0..50 {
                gen.render(&mut sig, 1.0, 0.5);
                let _ = tx.push_slice(&sig);
                engine.render(&mut rt, &mut buf);
            }
        });
    }

    #[test]
    fn timecode_detach_returns_input_for_main_thread_drop() {
        let mut engine = Engine::new(48_000.0, 64);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        engine
            .attach_timecode_input(0, rx, TimecodeInputConfig::default())
            .unwrap();
        let detached = engine.detach_timecode_input(0);
        assert!(detached.is_some(), "detach should return the input");
        // After detach the slot is free for another attach.
        let rb2 = HeapRb::<f32>::new(64);
        let (_tx2, rx2) = rb2.split();
        engine
            .attach_timecode_input(0, rx2, TimecodeInputConfig::default())
            .expect("re-attach after detach should succeed");
    }

    // ============================================================
    //  M5.4.5: command-channel attach (EngineHandle::attach_*)
    // ============================================================

    /// Synthetic forward-unity timecode helper used by the M5.4.5
    /// command-channel attach tests. Pushes one block of carrier into
    /// `tx`, drives the engine, returns the post-block decoder
    /// snapshot if there is one.
    fn drive_one_block_with_synth_carrier(
        engine: &mut Engine,
        tx: &mut ringbuf::HeapProd<f32>,
        gen: &mut dub_timecode::signal::Generator,
        sig: &mut [f32],
        rt: &mut RealtimeContext<'_>,
        buf: &mut [f32],
    ) {
        gen.render(sig, 1.0, 0.5);
        let _ = tx.push_slice(sig);
        engine.render(rt, buf);
    }

    #[test]
    fn handle_attach_to_empty_slot_starts_decoding() {
        // M5.4.5 happy path: build engine with handle, move the engine
        // through a render block (mimicking AudioOutput taking
        // ownership), then attach a timecode input mid-stream via the
        // handle. After the next render, decoder output should appear.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, block);

        // Pre-attach: nothing decoded.
        assert!(engine.timecode_last_output(0).is_none());

        // Build the input ringbuf on the main thread, push a few blocks
        // of synthetic carrier, then attach via handle. (In the live
        // CLI flow the calibrator thread is what populates the ring,
        // not the test, but the assert is the same: input audio +
        // attach → decode output.)
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rb = HeapRb::<f32>::new((sr as usize) * 2);
        let (mut tx, rx) = rb.split();

        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        let mut sig = vec![0.0_f32; block * 2];
        gen.render(&mut sig, 1.0, 0.5);
        let _ = tx.push_slice(&sig);

        handle
            .attach_timecode_input(
                0,
                rx,
                TimecodeInputConfig {
                    format: dub_timecode::Format::SeratoCv02,
                    detect_vinyl: false,
                    count_synthetic: false,
                    input_sample_rate: sr,
                    max_block_frames: block.max(64),
                    confidence_threshold: 0.7,
                    disengage_threshold: 0.5,
                    sticky_blocks_to_disengage: 1,
                    amplitude_threshold: 0.001,
                    hold_until_calibrated: false,
                    made_here: false,
                },
            )
            .expect("empty-slot attach should succeed");

        // First render: command channel is drained, AttachTimecodeInput
        // is applied, decoder primes on the buffered carrier.
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        for _ in 0..4 {
            drive_one_block_with_synth_carrier(
                &mut engine,
                &mut tx,
                &mut gen,
                &mut sig,
                &mut rt,
                &mut buf,
            );
        }

        let last = engine
            .timecode_last_output(0)
            .expect("decoder should have run after handle attach");
        assert!(
            last.confidence > 0.95,
            "synthetic input should lock high (got {})",
            last.confidence
        );
    }

    #[test]
    fn handle_attach_to_filled_slot_replaces_and_trashes_previous() {
        // M5.4.5 mid-stream re-attach: a deck already has a
        // TimecodeInput, the calibrator runs again (e.g. cartridge
        // swap), `attach_timecode_input` is called a second time. The
        // previous TimecodeInput must be trashed (sent back to main
        // thread for disposal), not dropped on the audio thread.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, block);

        let cfg = TimecodeInputConfig {
            format: dub_timecode::Format::SeratoCv02,
            detect_vinyl: false,
            count_synthetic: false,
            input_sample_rate: sr,
            max_block_frames: block.max(64),
            confidence_threshold: 0.7,
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            amplitude_threshold: 0.001,
            hold_until_calibrated: false,
            made_here: false,
        };

        // First attach.
        let rb1 = HeapRb::<f32>::new(1024);
        let (_tx1, rx1) = rb1.split();
        handle.attach_timecode_input(0, rx1, cfg).unwrap();

        // Drain the command channel into the engine so the slot is
        // actually filled by the time the second attach lands.
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        engine.render(&mut rt, &mut buf);

        // Second attach (different ringbuf; would replace).
        let rb2 = HeapRb::<f32>::new(1024);
        let (_tx2, rx2) = rb2.split();
        handle
            .attach_timecode_input(0, rx2, cfg)
            .expect("re-attach should succeed via command channel");

        // Drain the second command. The audio thread should now have
        // sent the displaced (first) TimecodeInput back through the
        // timecode trash channel.
        engine.render(&mut rt, &mut buf);

        // reclaim() drops the displaced box on the main thread and
        // returns 1 (one item drained).
        let n = handle.reclaim();
        assert_eq!(
            n, 1,
            "re-attach should have produced exactly one trashed TimecodeInput"
        );
        assert_eq!(
            handle.timecode_trash_overflow_count(),
            0,
            "trash channel should not have overflowed"
        );
    }

    #[test]
    fn handle_attach_rejects_invalid_deck_idx() {
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (_engine, mut handle) = Engine::new_with_handle(sr, block);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let err = handle
            .attach_timecode_input(99, rx, TimecodeInputConfig::default())
            .expect_err("idx 99 is out of range");
        assert!(matches!(err, TimecodeAttachError::InvalidDeck { .. }));
    }

    #[test]
    fn handle_attach_rejects_sr_mismatch_before_sending_command() {
        // Bad config caught early — the handle should not push a
        // bogus command into the channel.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, block);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let cfg = TimecodeInputConfig {
            input_sample_rate: 44_100.0,
            ..TimecodeInputConfig::default()
        };
        let err = handle
            .attach_timecode_input(0, rx, cfg)
            .expect_err("44.1k vs 48k engine should be rejected");
        assert!(matches!(
            err,
            TimecodeAttachError::SampleRateMismatch { .. }
        ));

        // Confirm nothing landed on the deck — render with no input
        // produces no decoder output.
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        engine.render(&mut rt, &mut buf);
        assert!(engine.timecode_last_output(0).is_none());
    }

    #[test]
    fn handle_attach_to_invalid_idx_does_not_leak() {
        // Defensive belt: even if a buggy command-channel attach gets
        // through to the audio thread with a bad idx (which can't
        // actually happen because EngineHandle::attach_timecode_input
        // validates), the engine-side handler must trash the box
        // rather than drop it on the audio thread.
        //
        // We can't construct that bad command via the handle (it
        // returns InvalidDeck before sending), so we drive
        // `apply_command` directly with a synthesised command — the
        // only test in this file that does so, justified because
        // we're pinning the audio-side leak-safety contract, not
        // the handle-side validation contract.
        let sr = 48_000.0_f32;
        let block = 64_usize;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, block);

        let cfg = TimecodeInputConfig {
            format: dub_timecode::Format::SeratoCv02,
            detect_vinyl: false,
            count_synthetic: false,
            input_sample_rate: sr,
            max_block_frames: block.max(64),
            confidence_threshold: 0.7,
            disengage_threshold: 0.5,
            sticky_blocks_to_disengage: 1,
            amplitude_threshold: 0.001,
            hold_until_calibrated: false,
            made_here: false,
        };
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let bogus_input = Box::new(TimecodeInput::new(rx, cfg));
        engine.apply_command(Command::AttachTimecodeInput {
            idx: 99,
            input: bogus_input,
        });
        // Bad idx should have routed the box to the timecode trash,
        // not dropped on the audio thread.
        assert_eq!(handle.timecode_trash_overflow_count(), 0);
        let n = handle.reclaim();
        assert_eq!(n, 1, "bad-idx box must trash, not leak or panic");
    }

    // ===================================================================
    // M7 (Thru Mode) — engine integration tests.
    //
    // These verify the engine-side dispatch: when a deck has a thru
    // source attached, `render_routed` calls `ThruSource::render_into`
    // for that deck's channel pair and SKIPS the Deck's own render path
    // entirely (the deck's transport doesn't advance even if a track is
    // loaded). When no thru source is attached, the deck renders
    // normally — proving the M0-M6 Track path is untouched.
    //
    // Thru behaviour itself (additive passthrough, alloc-free, stride/
    // offset correctness) is tested in `thru.rs`. Here we test the
    // engine's *routing* of audio between Track and Thru decks,
    // including the multi-deck case where one is Track and the other
    // is Thru, plus the additive M5.5.2 4-channel external-mixer
    // routing.
    // ===================================================================

    fn thru_cfg(sr: f32) -> ThruInputConfig {
        ThruInputConfig {
            max_block_frames: 1024,
            input_sample_rate: sr,
        }
    }

    /// Push `n` stereo frames of `(l, r)` into the producer. Defensive
    /// against the ring filling up (unlikely with capacity 4096 and
    /// n ≤ 1024, but the loop short-circuits gracefully).
    fn push_thru_input(tx: &mut ringbuf::HeapProd<f32>, n: usize, l: f32, r: f32) {
        for _ in 0..n {
            if tx.try_push(l).is_err() {
                return;
            }
            if tx.try_push(r).is_err() {
                return;
            }
        }
    }

    #[test]
    fn thru_attach_rejects_bad_deck_idx() {
        let mut engine = Engine::new(48_000.0, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let err = engine
            .attach_thru_source(DECK_COUNT, rx, thru_cfg(48_000.0))
            .unwrap_err();
        assert!(
            matches!(err, ThruAttachError::InvalidDeck { .. }),
            "expected InvalidDeck, got {err:?}"
        );
    }

    #[test]
    fn thru_attach_rejects_sr_mismatch() {
        let mut engine = Engine::new(48_000.0, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let cfg = ThruInputConfig {
            max_block_frames: 256,
            input_sample_rate: 44_100.0,
        };
        let err = engine.attach_thru_source(0, rx, cfg).unwrap_err();
        assert!(
            matches!(err, ThruAttachError::SampleRateMismatch { .. }),
            "expected SampleRateMismatch, got {err:?}"
        );
    }

    #[test]
    fn thru_attached_deck_skips_track_render_path() {
        // Setup: deck 0 has a (non-silent) Track loaded AND a Thru
        // source attached, but no audio pushed into the Thru ring.
        // The dispatch should hit ThruSource::render_into and skip
        // the Deck's track-render path, so the rendered output is
        // silence (underrun → 0.0 added to the zeroed output). The
        // Track is not rendered — this proves "Thru wins" over
        // Track when both are present.
        let sr = 48_000.0;
        let mut engine = Engine::new(sr, 256);

        // Load a non-silent track on deck 0.
        let track = Arc::new(Track::from_interleaved(vec![0.7; 8], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();

        // Attach an empty Thru source.
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        engine.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();

        let mut out = vec![1.0_f32; 4 * 2];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut out);

        // The render zeros the output buffer first, then the empty
        // Thru ring adds 0.0 → all samples zero. If the Track-render
        // path had run, we'd see ~0.7 here.
        for (i, s) in out.iter().enumerate() {
            assert!(s.abs() < 1e-9, "frame {i}: expected silence, got {s}");
        }
    }

    #[test]
    fn thru_attached_deck_passes_input_through() {
        let sr = 48_000.0;
        let mut engine = Engine::new(sr, 256);
        let rb = HeapRb::<f32>::new(8192);
        let (mut tx, rx) = rb.split();
        engine.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();

        push_thru_input(&mut tx, 64, 0.3, -0.4);
        let mut out = vec![0.0_f32; 64 * 2];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut out);
        for i in 0..64 {
            assert!(
                (out[i * 2] - 0.3).abs() < 1e-5,
                "frame {i} L = {} expected 0.3",
                out[i * 2]
            );
            assert!(
                (out[i * 2 + 1] - (-0.4)).abs() < 1e-5,
                "frame {i} R = {} expected -0.4",
                out[i * 2 + 1]
            );
        }
    }

    #[test]
    fn thru_render_does_not_advance_deck_transport() {
        // A Thru deck's track-side transport must not tick — the deck
        // has no notion of position when sourced from a real record.
        // Load a track on deck 0, attach Thru, render some blocks,
        // confirm the deck's position is exactly where it was at attach
        // time (zero, since set_source resets it).
        let sr = 48_000.0;
        let mut engine = Engine::new(sr, 256);
        let track = Arc::new(Track::from_interleaved(vec![0.5; 1024], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        let pos_before = engine.deck(0).position_frames();

        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        engine.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();

        let mut out = vec![0.0_f32; 256 * 2];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut out);
        engine.render(&mut rt, &mut out);
        engine.render(&mut rt, &mut out);

        let pos_after = engine.deck(0).position_frames();
        assert!(
            (pos_after - pos_before).abs() < 1e-9,
            "deck transport advanced under thru: {pos_before} -> {pos_after}"
        );
    }

    #[test]
    fn track_deck_unaffected_when_other_deck_is_thru() {
        // Two-deck setup: deck 0 in Thru (empty ring → silent), deck 1
        // in Track (playing). The 4-channel external-mixer routing
        // sends deck 0 → ch 0+1 and deck 1 → ch 2+3. Pin the contract:
        // deck 1's audio is unchanged by deck 0's Thru attachment.
        let sr = 48_000.0;
        let mut engine = Engine::new(sr, 256);

        // Deck 1: playing track of 0.5.
        let track = Arc::new(Track::from_interleaved(vec![0.5; 1024], 48_000, 2).unwrap());
        engine.deck_mut(1).set_source(track);
        engine.deck_mut(1).set_playing(true);
        engine.deck_mut(1).quiesce_declick_for_test();

        // Deck 0: Thru attached, empty ring → silent.
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        engine.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();

        let mut out = vec![0.0_f32; 16 * 4]; // 16 frames, 4 channels.
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut out, 4, &[Some(0), Some(2)]);

        for frame in 0..16 {
            assert!(out[frame * 4].abs() < 1e-9, "frame {frame} ch0 nonzero");
            assert!(out[frame * 4 + 1].abs() < 1e-9, "frame {frame} ch1 nonzero");
            assert!(
                (out[frame * 4 + 2] - 0.5).abs() < 1e-5,
                "frame {frame} ch2 = {} expected 0.5",
                out[frame * 4 + 2]
            );
            assert!(
                (out[frame * 4 + 3] - 0.5).abs() < 1e-5,
                "frame {frame} ch3 = {} expected 0.5",
                out[frame * 4 + 3]
            );
        }
    }

    #[test]
    fn thru_routing_to_4ch_lands_on_correct_pair() {
        // Deck 0 Thru → ch 2+3 on a 4-channel buffer. Confirm the
        // Thru audio lands on the right pair and ch 0+1 stay zero.
        let sr = 48_000.0;
        let mut engine = Engine::new(sr, 256);
        let rb = HeapRb::<f32>::new(8192);
        let (mut tx, rx) = rb.split();
        engine.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();

        push_thru_input(&mut tx, 32, 0.6, 0.6);
        let mut out = vec![0.0_f32; 32 * 4];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut out, 4, &[Some(2), None]);
        for frame in 0..32 {
            assert!(out[frame * 4].abs() < 1e-9, "frame {frame} ch0");
            assert!(out[frame * 4 + 1].abs() < 1e-9, "frame {frame} ch1");
            assert!(
                (out[frame * 4 + 2] - 0.6).abs() < 1e-5,
                "frame {frame} ch2 = {}",
                out[frame * 4 + 2]
            );
            assert!(
                (out[frame * 4 + 3] - 0.6).abs() < 1e-5,
                "frame {frame} ch3 = {}",
                out[frame * 4 + 3]
            );
        }
    }

    #[test]
    fn thru_render_respects_deck_gain() {
        let sr = 48_000.0;
        let mut engine = Engine::new(sr, 256);
        let rb = HeapRb::<f32>::new(8192);
        let (mut tx, rx) = rb.split();
        engine.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();
        engine.deck_mut(0).set_gain(0.5);

        push_thru_input(&mut tx, 32, 1.0, 1.0);
        let mut out = vec![0.0_f32; 32 * 2];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut out);
        for frame in 0..32 {
            assert!(
                (out[frame * 2] - 0.5).abs() < 1e-5,
                "frame {frame}: out_l = {} expected 0.5",
                out[frame * 2]
            );
        }
    }

    #[test]
    fn thru_render_is_alloc_free() {
        let sr = 48_000.0;
        let mut engine = Engine::new(sr, 256);
        let rb = HeapRb::<f32>::new(8192);
        let (mut tx, rx) = rb.split();
        engine.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();
        push_thru_input(&mut tx, 1024, 0.3, 0.4);
        let mut out = vec![0.0_f32; 256 * 2];
        let mut rt = RealtimeContext::new();
        assert_no_alloc::assert_no_alloc(|| {
            engine.render(&mut rt, &mut out);
        });
    }

    #[test]
    fn detach_thru_returns_source_for_main_thread_drop() {
        let sr = 48_000.0;
        let mut engine = Engine::new(sr, 256);
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        engine.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();
        assert!(engine.thru_attached(0));
        let detached = engine.detach_thru_source(0);
        assert!(detached.is_some(), "expected Some(ThruSource)");
        assert!(
            !engine.thru_attached(0),
            "slot should be empty after detach"
        );
        // The returned ThruSource owns its HeapCons; dropping it here
        // (on the test/main thread) is the correct disposal path.
        drop(detached);
    }

    // -- Command-channel attach path ---------------------------------

    /// Drive one block through the engine so any pending commands
    /// take effect. Uses the simplest stereo path; the command-side
    /// behaviour under test is independent of what audio comes out.
    fn pump_one_block(engine: &mut Engine, rt: &mut RealtimeContext<'_>) {
        let mut out = vec![0.0_f32; 256 * 2];
        engine.render(rt, &mut out);
    }

    #[test]
    fn handle_attach_thru_to_empty_slot_starts_dispatching() {
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        handle.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();
        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        assert!(engine.thru_attached(0));
        assert!(!engine.thru_attached(1));
    }

    #[test]
    fn handle_attach_thru_to_filled_slot_replaces_and_trashes_previous() {
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        handle.attach_thru_source(0, rx, thru_cfg(sr)).unwrap();
        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        // Second attach: displaces the first; old box should land in
        // the thru trash.
        let rb2 = HeapRb::<f32>::new(4096);
        let (_tx2, rx2) = rb2.split();
        handle.attach_thru_source(0, rx2, thru_cfg(sr)).unwrap();
        pump_one_block(&mut engine, &mut rt);
        assert_eq!(handle.thru_trash_overflow_count(), 0);
        let n = handle.reclaim();
        assert_eq!(
            n, 1,
            "expected exactly one displaced ThruSource to be reclaimed"
        );
    }

    #[test]
    fn handle_attach_thru_rejects_invalid_deck_idx() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let err = handle
            .attach_thru_source(DECK_COUNT, rx, thru_cfg(sr))
            .unwrap_err();
        assert!(matches!(err, ThruAttachError::InvalidDeck { .. }));
    }

    #[test]
    fn handle_attach_thru_rejects_sr_mismatch_before_sending_command() {
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let bad_cfg = ThruInputConfig {
            max_block_frames: 256,
            input_sample_rate: 44_100.0,
        };
        let err = handle.attach_thru_source(0, rx, bad_cfg).unwrap_err();
        assert!(matches!(err, ThruAttachError::SampleRateMismatch { .. }));
        // No command should have been enqueued.
        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        assert!(!engine.thru_attached(0));
    }

    // -------- M8 — BPM-tracked Thru attach --------

    #[test]
    fn handle_attach_thru_with_bpm_tracking_spawns_stream() {
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        let stream = handle
            .attach_thru_source_with_bpm_tracking(
                0,
                rx,
                thru_cfg(sr),
                dub_bpm::TrackerConfig {
                    sample_rate: 48_000,
                    channels: 1,
                    analysis_period_samples: 48_000,
                    bpm_range: dub_bpm::BpmRange::DEFAULT,
                },
            )
            .expect("attach with bpm");
        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        assert!(engine.thru_attached(0));
        // Drop the stream explicitly — joins the analysis thread.
        // If the analysis thread is wedged this test will hang.
        stream.shutdown();
    }

    #[test]
    fn handle_attach_thru_with_bpm_rejects_engine_sr_mismatch() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        // Tracker SR is 44.1k but engine is 48k → mismatch.
        let bad_tracker = dub_bpm::TrackerConfig {
            sample_rate: 44_100,
            channels: 1,
            analysis_period_samples: 44_100,
            bpm_range: dub_bpm::BpmRange::DEFAULT,
        };
        let err = handle
            .attach_thru_source_with_bpm_tracking(0, rx, thru_cfg(sr), bad_tracker)
            .unwrap_err();
        assert!(matches!(
            err,
            ThruAttachWithBpmError::SampleRateMismatch { .. }
        ));
    }

    #[test]
    fn handle_attach_thru_with_bpm_rejects_invalid_tracker_config() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        // analysis_period_samples = 0 is rejected by BpmTracker::new
        // → propagates up as BadTrackerConfig.
        let bad_tracker = dub_bpm::TrackerConfig {
            sample_rate: 48_000,
            channels: 1,
            analysis_period_samples: 0,
            bpm_range: dub_bpm::BpmRange::DEFAULT,
        };
        let err = handle
            .attach_thru_source_with_bpm_tracking(0, rx, thru_cfg(sr), bad_tracker)
            .unwrap_err();
        assert!(matches!(err, ThruAttachWithBpmError::BadTrackerConfig(_)));
    }

    #[test]
    fn handle_attach_thru_with_bpm_forwards_invalid_deck_idx() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let err = handle
            .attach_thru_source_with_bpm_tracking(
                DECK_COUNT,
                rx,
                thru_cfg(sr),
                dub_bpm::TrackerConfig::at(48_000),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            ThruAttachWithBpmError::Thru(ThruAttachError::InvalidDeck { .. })
        ));
    }

    // -------- M9 — peaks-tracked Thru attach --------

    #[test]
    fn handle_attach_thru_with_peaks_tracking_spawns_stream() {
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        let stream = handle
            .attach_thru_source_with_peaks_tracking(
                0,
                rx,
                thru_cfg(sr),
                dub_peaks::PeakStreamConfig::at(48_000),
            )
            .expect("attach with peaks");
        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        assert!(engine.thru_attached(0));
        stream.shutdown();
    }

    #[test]
    fn handle_attach_thru_with_peaks_rejects_engine_sr_mismatch() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let bad_cfg = dub_peaks::PeakStreamConfig {
            sample_rate: 44_100,
            samples_per_chunk: 64,
            buffer_capacity_secs: 1,
            bands_enabled: false,
            onset_enabled: false,
        };
        let err = handle
            .attach_thru_source_with_peaks_tracking(0, rx, thru_cfg(sr), bad_cfg)
            .unwrap_err();
        assert!(matches!(
            err,
            ThruAttachWithPeaksError::SampleRateMismatch { .. }
        ));
    }

    #[test]
    fn handle_attach_thru_with_peaks_rejects_invalid_chunk_size() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let bad_cfg = dub_peaks::PeakStreamConfig {
            sample_rate: 48_000,
            samples_per_chunk: 0,
            buffer_capacity_secs: 1,
            bands_enabled: false,
            onset_enabled: false,
        };
        let err = handle
            .attach_thru_source_with_peaks_tracking(0, rx, thru_cfg(sr), bad_cfg)
            .unwrap_err();
        assert!(matches!(err, ThruAttachWithPeaksError::BadPeaksConfig(_)));
    }

    #[test]
    fn handle_attach_thru_with_peaks_forwards_invalid_deck_idx() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let err = handle
            .attach_thru_source_with_peaks_tracking(
                DECK_COUNT,
                rx,
                thru_cfg(sr),
                dub_peaks::PeakStreamConfig::at(48_000),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            ThruAttachWithPeaksError::Thru(ThruAttachError::InvalidDeck { .. })
        ));
    }

    #[test]
    fn handle_attach_thru_with_peaks_captures_envelope_e2e() {
        // End-to-end: push samples onto the input ring, pump the
        // engine through `render_routed`, and verify the
        // PeakStream's buffer accumulates chunks reflecting the
        // input envelope.
        //
        // Sequencing matters: the engine drains the attach command
        // at the top of `render_routed`, *then* renders. So if the
        // input ring is empty at the moment of the very first pump,
        // we'd capture a block of zeros before the operator-pushed
        // data lands. To pin a clean assertion, we push data BEFORE
        // any pump, so the very first render block already sees the
        // input we want to verify.
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(8192);
        let (mut tx, rx) = rb.split();
        let stream = handle
            .attach_thru_source_with_peaks_tracking(
                0,
                rx,
                thru_cfg(sr),
                dub_peaks::PeakStreamConfig {
                    sample_rate: 48_000,
                    samples_per_chunk: 64,
                    buffer_capacity_secs: 1,
                    bands_enabled: false,
                    onset_enabled: false,
                },
            )
            .expect("attach with peaks");

        // Push 512 stereo frames of constant (0.5, 0.5) into the
        // input ring BEFORE the engine drains the attach command.
        // 512 frames × 2 channels = 1024 floats; mono-downmix →
        // 512 mono samples → 8 chunks of 64 at rms 0.5.
        for _ in 0..512 {
            tx.try_push(0.5_f32).unwrap();
            tx.try_push(0.5_f32).unwrap();
        }

        // Pump 2 blocks of 256 frames each → drains 512 stereo
        // frames exactly. The first pump also processes the attach
        // command, which is intentional: real-world the audio
        // thread's first render after attach IS where capture
        // starts.
        let mut rt = RealtimeContext::new();
        for _ in 0..2 {
            pump_one_block(&mut engine, &mut rt);
        }
        assert!(engine.thru_attached(0));

        // Wait for the decimator to drain its 20 ms poll. 8 chunks
        // is the ground truth; the buffer may already have more
        // queued from any partial under-runs in later blocks, but
        // the FIRST 8 chunks are the input we pushed and must all
        // be exactly 0.5.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while stream.len() < 8 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            stream.len() >= 8,
            "expected ≥8 chunks captured, got {}",
            stream.len()
        );
        let snap = stream.buffer().snapshot();
        for (i, c) in snap.chunks[..8].iter().enumerate() {
            assert!(
                (c.rms - 0.5).abs() < 1e-5,
                "chunk {i} rms = {}, expected 0.5",
                c.rms
            );
            assert!(
                (c.max - 0.5).abs() < 1e-5,
                "chunk {i} max = {}, expected 0.5",
                c.max
            );
            assert!(
                (c.min - 0.5).abs() < 1e-5,
                "chunk {i} min = {}, expected 0.5",
                c.min
            );
        }
        stream.shutdown();
    }

    // -------- M9 — combined BPM + peaks telemetry attach --------

    #[test]
    fn handle_attach_thru_with_telemetry_spawns_both_streams() {
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        let (bpm, peaks) = handle
            .attach_thru_source_with_telemetry(
                0,
                rx,
                thru_cfg(sr),
                dub_bpm::TrackerConfig {
                    sample_rate: 48_000,
                    channels: 1,
                    analysis_period_samples: 48_000,
                    bpm_range: dub_bpm::BpmRange::DEFAULT,
                },
                dub_peaks::PeakStreamConfig::at(48_000),
            )
            .expect("attach with telemetry");
        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        assert!(engine.thru_attached(0));
        // Both must shut down cleanly.
        bpm.shutdown();
        peaks.shutdown();
    }

    #[test]
    fn handle_attach_thru_with_telemetry_rejects_bpm_sr_mismatch() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let err = handle
            .attach_thru_source_with_telemetry(
                0,
                rx,
                thru_cfg(sr),
                dub_bpm::TrackerConfig {
                    sample_rate: 44_100,
                    channels: 1,
                    analysis_period_samples: 44_100,
                    bpm_range: dub_bpm::BpmRange::DEFAULT,
                },
                dub_peaks::PeakStreamConfig::at(48_000),
            )
            .unwrap_err();
        assert!(matches!(
            err,
            ThruAttachWithTelemetryError::BpmSampleRateMismatch { .. }
        ));
    }

    #[test]
    fn handle_attach_thru_with_telemetry_rejects_peaks_sr_mismatch() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let bad_peaks = dub_peaks::PeakStreamConfig {
            sample_rate: 44_100,
            samples_per_chunk: 64,
            buffer_capacity_secs: 1,
            bands_enabled: false,
            onset_enabled: false,
        };
        let err = handle
            .attach_thru_source_with_telemetry(
                0,
                rx,
                thru_cfg(sr),
                dub_bpm::TrackerConfig::at(48_000),
                bad_peaks,
            )
            .unwrap_err();
        assert!(matches!(
            err,
            ThruAttachWithTelemetryError::PeaksSampleRateMismatch { .. }
        ));
    }

    // -------- M26 — options-struct taps attach --------

    #[test]
    fn handle_attach_thru_with_taps_none_is_plain_attach() {
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        let handles = handle
            .attach_thru_source_with_taps(0, rx, thru_cfg(sr), ThruTaps::default())
            .expect("attach with no taps");
        assert!(handles.bpm.is_none());
        assert!(handles.peaks.is_none());
        assert!(handles.record_rx.is_none());
        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        assert!(engine.thru_attached(0));
    }

    #[test]
    fn handle_attach_thru_with_taps_record_delivers_stereo_input() {
        use ringbuf::traits::Consumer as _;
        // Full path: input ring → ThruSource render → record ring.
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(4096);
        let (mut tx, rx) = rb.split();
        for _ in 0..256 {
            tx.try_push(0.25).unwrap();
            tx.try_push(-0.5).unwrap();
        }
        let taps = ThruTaps {
            record: Some(std::sync::Arc::default()),
            ..ThruTaps::default()
        };
        let mut handles = handle
            .attach_thru_source_with_taps(0, rx, thru_cfg(sr), taps)
            .expect("attach with record tap");
        assert!(handles.bpm.is_none());
        assert!(handles.peaks.is_none());
        let mut record_rx = handles
            .record_rx
            .take()
            .expect("record consumer present when requested");

        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        pump_one_block(&mut engine, &mut rt);

        let mut captured = vec![0.0_f32; 2048];
        let n = record_rx.pop_slice(&mut captured);
        assert!(
            n >= 512,
            "expected at least the 256 queued frames in the record ring, got {n} samples"
        );
        for i in 0..256 {
            assert!(
                (captured[i * 2] - 0.25).abs() < 1e-6
                    && (captured[i * 2 + 1] - (-0.5)).abs() < 1e-6,
                "frame {i}: record tap must carry the raw interleaved input"
            );
        }
    }

    /// The interface is opened again in the middle of a side: the recording
    /// goes on with the new stream, in the same ring and the same count.
    #[test]
    fn a_recording_goes_on_when_the_record_comes_in_on_a_new_stream() {
        use ringbuf::traits::Consumer as _;
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let stream = |value: f32| {
            let (mut tx, rx) = HeapRb::<f32>::new(4096).split();
            for _ in 0..512 {
                tx.try_push(value).unwrap();
            }
            (tx, rx)
        };
        let lost = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (tx, rx) = stream(0.25);
        let taps = ThruTaps {
            record: Some(std::sync::Arc::clone(&lost)),
            ..ThruTaps::default()
        };
        let mut handles = handle
            .attach_thru_source_with_taps(0, rx, thru_cfg(sr), taps)
            .expect("attach with record tap");
        let mut record_rx = handles.record_rx.take().expect("record consumer");
        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        let mut captured = vec![0.0_f32; 4096];
        let n = record_rx.pop_slice(&mut captured);
        assert!(captured[..n].contains(&0.25));

        drop(tx);
        let (_tx, rx) = stream(0.75);
        assert!(
            engine.reconnect_thru_source(0, rx).is_ok(),
            "deck 0 is live"
        );
        let count = engine.thru_loss_count(0).expect("a tapped deck counts");
        assert!(std::sync::Arc::ptr_eq(&count, &lost));
        pump_one_block(&mut engine, &mut rt);
        let n = record_rx.pop_slice(&mut captured);
        assert!(captured[..n].contains(&0.75), "the recording ended");

        let (_tx, rx) = stream(0.0);
        assert!(engine.reconnect_thru_source(1, rx).is_err(), "nothing on B");
        assert!(engine.thru_loss_count(1).is_none());
    }

    #[test]
    fn handle_attach_thru_with_taps_all_three_spawns_streams() {
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(4096);
        let (_tx, rx) = rb.split();
        let taps = ThruTaps {
            bpm: Some(dub_bpm::TrackerConfig::at(48_000)),
            peaks: Some(dub_peaks::PeakStreamConfig::at(48_000)),
            record: Some(std::sync::Arc::default()),
        };
        let mut handles = handle
            .attach_thru_source_with_taps(0, rx, thru_cfg(sr), taps)
            .expect("attach with all taps");
        assert!(handles.record_rx.is_some());
        let mut rt = RealtimeContext::new();
        pump_one_block(&mut engine, &mut rt);
        assert!(engine.thru_attached(0));
        // Both analysis threads must shut down cleanly.
        handles
            .bpm
            .take()
            .expect("bpm stream present when requested")
            .shutdown();
        handles
            .peaks
            .take()
            .expect("peaks stream present when requested")
            .shutdown();
    }

    #[test]
    fn handle_attach_thru_with_taps_forwards_invalid_deck() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let taps = ThruTaps {
            record: Some(std::sync::Arc::default()),
            ..ThruTaps::default()
        };
        let err = handle
            .attach_thru_source_with_taps(DECK_COUNT, rx, thru_cfg(sr), taps)
            .unwrap_err();
        assert!(matches!(
            err,
            ThruAttachWithTelemetryError::Thru(ThruAttachError::InvalidDeck { .. })
        ));
    }

    #[test]
    fn handle_attach_thru_with_taps_rejects_bpm_sr_mismatch() {
        let sr = 48_000.0;
        let (_engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let taps = ThruTaps {
            bpm: Some(dub_bpm::TrackerConfig::at(44_100)),
            peaks: None,
            record: Some(std::sync::Arc::default()),
        };
        let err = handle
            .attach_thru_source_with_taps(0, rx, thru_cfg(sr), taps)
            .unwrap_err();
        assert!(matches!(
            err,
            ThruAttachWithTelemetryError::BpmSampleRateMismatch { .. }
        ));
    }

    #[test]
    fn handle_apply_command_bad_idx_thru_attach_routes_to_trash() {
        // Bypass `attach_thru_source`'s validation by hand-crafting a
        // bogus AttachThruSource command directly and feeding it to
        // the engine. The engine must not panic and must NOT drop the
        // box on the audio thread.
        let sr = 48_000.0;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 256);
        let rb = HeapRb::<f32>::new(64);
        let (_tx, rx) = rb.split();
        let bogus = Box::new(ThruSource::new(rx, thru_cfg(sr)));
        engine.apply_command(Command::AttachThruSource {
            idx: 99,
            source: bogus,
        });
        assert_eq!(handle.thru_trash_overflow_count(), 0);
        let n = handle.reclaim();
        assert_eq!(n, 1, "bad-idx box must trash, not leak");
    }

    // --- M10.6b Panic-Play tests --------------------------------------
    //
    // The engine-side state machine (PRD §6.1.2). Covered:
    //
    //  - engage with attached timecode input: deck rate is sourced
    //    from `LiftPolicy::last_locked_rate()`, normalised to a
    //    positive forward value, and the policy is force-disengaged.
    //  - engage without timecode input: falls back to the deck's
    //    commanded rate, same normalisation.
    //  - engage normalises near-zero or negative last-known rates
    //    to unity forward (PRD §6.1.2: "runs the audio track
    //    forward").
    //  - while engaged, `drive_timecode_inputs` ignores
    //    `DropoutHoldRate` intents (the deck doesn't pause).
    //  - while engaged, a `Locked` intent (clean re-lock above the
    //    engage threshold) auto-cancels panic and hands control
    //    back to normal timecode handling.
    //  - explicit cancel pauses the deck and clears the flag.
    //  - cancel on a non-engaged deck is a no-op (transport
    //    unchanged).
    //  - the shared atomic flag is kept in sync across all transitions.

    fn locked_output(rate: f64) -> dub_timecode::DecodeOutput {
        dub_timecode::DecodeOutput {
            rate,
            position_secs: 0.0,
            amplitude: 0.5,
            confidence: 0.95,
            abs_position_frames: None,
            abs_confidence: 0.0,
        }
    }

    fn dropout_output() -> dub_timecode::DecodeOutput {
        dub_timecode::DecodeOutput {
            rate: 0.0,
            position_secs: 0.0,
            amplitude: 0.0,
            confidence: 0.0,
            abs_position_frames: None,
            abs_confidence: 0.0,
        }
    }

    /// Drive a single synthetic decoder block through the deck-0
    /// policy without going through the real ringbuf / decoder path.
    /// Returns the resulting `LiftIntent` for assertions.
    fn step_policy(
        engine: &mut Engine,
        idx: usize,
        out: dub_timecode::DecodeOutput,
    ) -> timecode::LiftIntent {
        engine.timecode_inputs[idx]
            .as_mut()
            .expect("test must attach timecode input first")
            .policy_mut()
            .step(out)
    }

    #[test]
    fn panic_play_engages_at_the_shown_pitch() {
        let (mut engine, _tx) = engine_with_tc_deck0(48_000.0, 64);
        // A record driving the deck, by a direct policy step, and the
        // pitch the header shows for it.
        engine.tc_display_value[0] = 1.05;
        assert!(matches!(
            step_policy(&mut engine, 0, locked_output(1.05)),
            timecode::LiftIntent::Locked { .. }
        ));

        engine.engage_panic_play(0, false);

        let deck = engine.deck(0);
        assert!(deck.is_playing(), "engage_panic_play must start the deck");
        assert!(
            (deck.rate() - 1.05).abs() < 1e-9,
            "deck rate should match the shown pitch, got {}",
            deck.rate()
        );
        assert!(
            engine.panic_play_states[0].engaged,
            "panic state must be engaged"
        );
        // Force-disengage side effect: policy is no longer engaged
        // so the next Locked-above-engage-threshold sample is a
        // clean re-lock that auto-cancels panic (next test).
        assert!(!engine.timecode_inputs[0]
            .as_ref()
            .unwrap()
            .policy()
            .is_engaged());
    }

    #[test]
    fn panic_play_auto_cancels_on_clean_relock_through_render() {
        // End-to-end test that exercises drive_timecode_inputs'
        // panic branch through the real `engine.render` path with
        // a synthesized CV02 carrier. Mirrors the
        // `timecode_lock_drives_deck_rate_and_plays` setup but
        // engages panic before the carrier is pushed, then verifies
        // the auto-cancel happens once the synthetic carrier
        // arrives at the policy's engage threshold.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);

        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();

        // A record at +5 %, as the header shows it.
        engine.tc_display_value[0] = 1.05;
        let _ = step_policy(&mut engine, 0, locked_output(1.05));
        engine.engage_panic_play(0, false);
        assert!(engine.panic_play_states[0].engaged);
        assert!((engine.deck(0).rate() - 1.05).abs() < 1e-9);

        // Now push 4 blocks of clean synthetic carrier and render —
        // the policy will engage on the first block, drive_timecode
        // _inputs will see Locked while in panic mode, and auto-
        // cancel.
        let n = block * 4;
        let mut sig = vec![0.0_f32; n * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        gen.render(&mut sig, 1.0, 0.5);
        tx.push_slice(&sig);

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }

        assert!(
            !engine.panic_play_states[0].engaged,
            "clean re-lock through drive_timecode_inputs must auto-cancel panic"
        );
        assert!(
            !engine.deck(0).shared().load_panic_play(),
            "shared atomic must reflect auto-cancel"
        );
        assert!(
            engine.deck(0).is_playing(),
            "deck must continue playing under timecode control after auto-cancel"
        );
        assert!(
            (engine.deck(0).rate() - 1.0).abs() < 0.05,
            "deck rate must reflect the new timecode-driven rate (~1.0), got {}",
            engine.deck(0).rate()
        );
    }

    /// User-initiated internal (Panic) Play hands control *back* to
    /// the timecode driver once the carrier has been solidly re-locked
    /// for `PANIC_RELOCK_BLOCKS_TO_HANDBACK` consecutive blocks — the
    /// "internal play running, DJ drops the control record back on,
    /// playback continues under timecode" flow (operator's step 5/7).
    ///
    /// A *brief* re-lock must NOT exit panic: the debounce window
    /// rejects transient input noise / dust-tick locks so the deck
    /// can't be yanked out of internal play the instant the operator
    /// presses Play with no record down (the M11d.5 dogfooding guard,
    /// now a re-lock debounce instead of a permanent block). The
    /// engine-internal (`user_initiated == false`) case is covered by
    /// `panic_play_auto_cancels_on_clean_relock_through_render`.
    #[test]
    fn panic_play_user_initiated_hands_back_on_sustained_relock() {
        use ringbuf::traits::Producer;
        let sr = 48_000.0_f32;
        let block = 64;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        engine.deck_mut(0).quiesce_declick_for_test();

        engine.tc_display_value[0] = 1.05;
        let _ = step_policy(&mut engine, 0, locked_output(1.05));
        engine.engage_panic_play(0, true);
        assert!(engine.panic_play_states[0].engaged);
        assert!(engine.panic_play_states[0].user_initiated);
        let held_rate = engine.deck(0).rate();
        assert!((held_rate - 1.05).abs() < 1e-9);

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);

        // Phase 1: a short clean lock, fewer blocks than the debounce
        // window (and allowing for decoder priming). Panic must survive
        // and the deck must hold its internal rate.
        let short_blocks = 2usize;
        let mut sig = vec![0.0_f32; block * short_blocks * 2];
        gen.render(&mut sig, 1.0, 0.5);
        tx.push_slice(&sig);
        for _ in 0..short_blocks {
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            engine.panic_play_states[0].engaged,
            "a sub-debounce re-lock must NOT exit user-initiated panic"
        );
        assert!(
            (engine.deck(0).rate() - held_rate).abs() < 1e-9,
            "deck must hold its internal rate during the debounce window; got {}",
            engine.deck(0).rate()
        );

        // Phase 2: keep the clean lock going well past the debounce
        // window. Panic hands back: timecode authority resumes, the deck
        // follows the decoded ~1.0 rate, and the panic flags clear.
        let more_blocks = 20usize;
        let mut sig2 = vec![0.0_f32; block * more_blocks * 2];
        gen.render(&mut sig2, 1.0, 0.5);
        tx.push_slice(&sig2);
        for _ in 0..more_blocks {
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            !engine.panic_play_states[0].engaged,
            "a sustained re-lock must hand control back to timecode"
        );
        assert!(
            !engine.panic_play_states[0].user_initiated,
            "hand-back must clear the user_initiated flag"
        );
        assert!(
            !engine.deck(0).shared().load_panic_play(),
            "shared panic-visible atomic must clear on hand-back"
        );
        assert!(
            engine.deck(0).is_playing(),
            "deck keeps playing — now under timecode control"
        );
        assert!(
            (engine.deck(0).rate() - 1.0).abs() < 0.05,
            "deck now follows the decoded timecode rate (~1.0), got {}",
            engine.deck(0).rate()
        );
    }

    /// M11d.5 — a deck with **no track loaded** must NOT have its
    /// `is_playing` flag flipped on by the timecode driver's non-
    /// panic `Locked` branch. The user observed deck B "playing"
    /// without any user input after engaging Timecode mode on an
    /// audio interface where some signal (mic bleed / noise) on
    /// deck B's pair was decoded by the policy as a clean carrier.
    /// Without this guard the position poll's `is_playing` was
    /// truthy on a deck that had no audible output, surfacing a
    /// confusing "deck is playing nothing" state. Loaded tracks
    /// still get the canonical auto-start (covered by
    /// `timecode_lock_drives_deck_rate_and_plays`).
    #[test]
    fn timecode_locked_does_not_auto_start_deck_without_source() {
        use ringbuf::traits::Producer;
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        // No `set_source` — deck is sourceless on purpose.
        engine.deck_mut(0).quiesce_declick_for_test();
        assert!(!engine.deck(0).is_playing());
        assert!(engine.deck(0).source().is_none());

        // Push enough synthetic carrier that the policy locks.
        let n = block * 4;
        let mut sig = vec![0.0_f32; n * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        gen.render(&mut sig, 1.0, 0.5);
        tx.push_slice(&sig);

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }

        // Policy must have locked (sanity check the test).
        let last = engine
            .timecode_last_output(0)
            .expect("decoder ran at least once");
        assert!(last.confidence > 0.99);

        // The crux: the deck must remain paused because nothing is
        // loaded. Without the guard `is_playing` would be true and
        // the UI would render a phantom playback indicator.
        assert!(
            !engine.deck(0).is_playing(),
            "sourceless deck must stay paused even when the policy emits Locked"
        );
    }

    /// M11d.5 — `cancel_panic_play` must clear the
    /// `user_initiated` flag so a subsequent engine-internal
    /// auto-engage from `DropoutHoldRate` (PRD §5.4.2 Repeat
    /// hookup) inherits the canonical "auto-cancel on clean
    /// re-lock" semantic instead of the sticky user-initiated
    /// behaviour.
    #[test]
    fn cancel_panic_clears_user_initiated_flag() {
        let (mut engine, _tx) = engine_with_tc_deck0(48_000.0, 64);
        let _ = step_policy(&mut engine, 0, locked_output(1.0));
        engine.engage_panic_play(0, true);
        assert!(engine.panic_play_states[0].engaged);
        assert!(engine.panic_play_states[0].user_initiated);

        engine.cancel_panic_play(0);
        assert!(!engine.panic_play_states[0].engaged);
        assert!(
            !engine.panic_play_states[0].user_initiated,
            "cancel_panic_play must clear the user-initiated sticky flag"
        );
    }

    #[test]
    fn panic_play_locked_intent_clears_engaged_flag() {
        // Direct test of the panic-mode `Locked` branch inside
        // drive_timecode_inputs without needing a synthetic
        // carrier: build the same scenario by hand by reaching
        // into the engine's panic state + decks + policy and
        // invoking the auto-cancel branch via the dispatch logic.
        //
        // We do this by:
        //   1. Engaging panic mode with a known held rate.
        //   2. Stepping the policy with a confident sample so its
        //      next `drive` (or direct `step`) returns Locked.
        //   3. Manually invoking the auto-cancel code path the
        //      same way drive_timecode_inputs would.
        let (mut engine, _tx) = engine_with_tc_deck0(48_000.0, 64);
        let _ = step_policy(&mut engine, 0, locked_output(1.0));
        engine.engage_panic_play(0, false);
        assert!(engine.panic_play_states[0].engaged);

        // Step the policy with a fresh confident sample. Because
        // engage just force-disengaged it, this is a *new*
        // engagement and `is_engaged()` is now true again.
        let intent = step_policy(&mut engine, 0, locked_output(0.98));
        assert!(matches!(intent, timecode::LiftIntent::Locked { .. }));

        // Mirror what drive_timecode_inputs does in the panic
        // branch on receiving Locked:
        if let timecode::LiftIntent::Locked { rate } = intent {
            let deck = &mut engine.decks[0];
            deck.set_rate(rate);
            if !deck.is_playing() {
                deck.set_playing(true);
            }
            deck.set_panic_play_visible(false);
            engine.panic_play_states[0].engaged = false;
        }

        assert!(
            !engine.panic_play_states[0].engaged,
            "Locked intent in panic branch must clear engaged flag"
        );
        assert!((engine.deck(0).rate() - 0.98).abs() < 1e-9);
        assert!(
            !engine.deck(0).shared().load_panic_play(),
            "shared atomic must reflect cancelled panic state"
        );
    }

    #[test]
    fn panic_play_dropout_intent_does_not_pause_deck() {
        // While panicked, a DropoutHoldRate intent must NOT pause
        // the deck — that's the entire point of Panic-Play (the
        // PRD §6.1.2 example: DJ cleans the needle while the
        // audience hears the track keep playing).
        let (mut engine, _tx) = engine_with_tc_deck0(48_000.0, 64);
        let _ = step_policy(&mut engine, 0, locked_output(1.0));
        engine.engage_panic_play(0, false);
        assert!(engine.deck(0).is_playing());

        // Force-disengage was applied; a low-confidence sample now
        // returns DropoutHoldRate from the cold-disengaged state.
        let intent = step_policy(&mut engine, 0, dropout_output());
        assert!(matches!(
            intent,
            timecode::LiftIntent::DropoutHoldRate { .. }
        ));

        // Mirror drive_timecode_inputs' panic-branch dropout
        // handling — it's a no-op.
        if let timecode::LiftIntent::DropoutHoldRate { .. } = intent {
            // (no-op branch — by design)
        }

        assert!(
            engine.deck(0).is_playing(),
            "panic-mode dropout must not pause the deck"
        );
        assert!(
            engine.panic_play_states[0].engaged,
            "panic must stay engaged through a dropout"
        );
    }

    #[test]
    fn panic_play_without_timecode_input_uses_deck_rate() {
        // No timecode input attached → fall back to the deck's
        // commanded rate. This is the M10.6c-and-beyond path where
        // a user mistakenly invokes panic on a Casual-Play / Prep-
        // mode deck. The engine doesn't error (FFI gating is the
        // UI's job) — it just plays at the deck's current rate,
        // which is effectively a degenerate Casual-Play resume.
        let mut engine = Engine::new(48_000.0, 64);
        engine.deck_mut(0).set_rate(0.85);

        engine.engage_panic_play(0, false);

        assert!(engine.deck(0).is_playing());
        assert!(
            (engine.deck(0).rate() - 0.85).abs() < 1e-9,
            "fallback held rate should mirror deck's commanded rate"
        );
        assert!(engine.panic_play_states[0].engaged);
    }

    #[test]
    fn panic_play_in_a_backspin_goes_forward_at_the_shown_pitch() {
        // PRD §6.1.2: the track runs forward even if the DJ was
        // scratching in reverse, and at the mix's tempo, not the hand's.
        let (mut engine, _tx) = engine_with_tc_deck0(48_000.0, 64);
        engine.tc_display_value[0] = 1.02;
        let _ = step_policy(&mut engine, 0, locked_output(-1.2));

        engine.engage_panic_play(0, false);

        assert!((engine.deck(0).rate() - 1.02).abs() < 1e-9);
    }

    #[test]
    fn panic_play_normalises_below_floor_rate_to_unity() {
        // Very small last-known rate (DJ was stopped on the
        // groove) → engage at 1.0× forward so the audience hears
        // something rather than DC-locked silence.
        let (mut engine, _tx) = engine_with_tc_deck0(48_000.0, 64);
        let _ = step_policy(&mut engine, 0, locked_output(0.01));

        engine.engage_panic_play(0, false);

        assert!(
            (engine.deck(0).rate() - 1.0).abs() < 1e-9,
            "near-zero held rate must normalise to unity forward"
        );
    }

    #[test]
    fn cancel_panic_play_clears_state_and_leaves_transport() {
        // M10.6d behaviour change (Serato INT→ABS toggle): manual
        // cancel clears the engaged flag + atomic but *does not*
        // touch deck transport. The next `drive_timecode_inputs`
        // block decides — Locked → keeps playing at platter rate,
        // Dropout → pauses naturally (see follow-up tests).
        let (mut engine, _tx) = engine_with_tc_deck0(48_000.0, 64);
        let _ = step_policy(&mut engine, 0, locked_output(1.0));
        engine.engage_panic_play(0, false);
        assert!(engine.deck(0).is_playing());
        assert!(engine.deck(0).shared().load_panic_play());
        let pre_rate = engine.deck(0).rate();

        engine.cancel_panic_play(0);

        assert!(!engine.panic_play_states[0].engaged);
        assert!(
            engine.deck(0).is_playing(),
            "cancel must not touch is_playing — the timecode driver \
             gets the next say (Locked keeps it playing, Dropout will \
             pause it on the next block)"
        );
        assert!(
            (engine.deck(0).rate() - pre_rate).abs() < 1e-9,
            "cancel must not touch rate either"
        );
        assert!(
            !engine.deck(0).shared().load_panic_play(),
            "cancel must clear the shared UI atomic"
        );
    }

    #[test]
    fn cancel_panic_play_then_locked_intent_keeps_deck_playing() {
        // Serato INT→ABS path. The cartridge is healthy: the
        // moment we cancel panic, the timecode driver sees a
        // Locked intent and the deck stays audible.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);

        // Pre-seed last_locked_rate so the panic snapshot has
        // a meaningful rate to hold.
        let _ = step_policy(&mut engine, 0, locked_output(1.05));
        engine.engage_panic_play(0, false);
        engine.cancel_panic_play(0);
        assert!(engine.deck(0).is_playing());
        assert!(!engine.panic_play_states[0].engaged);

        // Push a few blocks of clean synthetic carrier. The decoder
        // produces a confident sample, the policy re-engages (it
        // was force-disengaged by engage_panic_play, but cancel
        // doesn't undo that), and drive_timecode_inputs applies
        // Locked through the non-panic branch.
        let n = block * 4;
        let mut sig = vec![0.0_f32; n * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);
        gen.render(&mut sig, 1.0, 0.5);
        tx.push_slice(&sig);

        for _ in 0..4 {
            engine.drive_timecode_inputs();
        }

        assert!(
            engine.deck(0).is_playing(),
            "post-cancel + Locked intent: deck stays playing"
        );
        assert!(
            (engine.deck(0).rate() - 1.0).abs() < 0.02,
            "rate should follow the synthetic carrier (~1.0×, got {})",
            engine.deck(0).rate()
        );
    }

    #[test]
    fn cancel_panic_play_then_silence_pauses_deck() {
        // End-zone redesign (replaces the M10.6e §5.4.2 cancel-into-
        // silence re-engage). Cancelling internal (Panic) Play hands
        // transport back to the timecode driver (M10.6d). If the
        // carrier is then silent (no record / needle up), the deck
        // PAUSES and holds position — it does NOT re-engage internal
        // play. A dropout never switches to internal play any more;
        // internal play is reserved for the explicit internal-Play
        // button.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let _ = step_policy(&mut engine, 0, locked_output(1.0));
        engine.engage_panic_play(0, false);
        engine.cancel_panic_play(0);
        assert!(engine.deck(0).is_playing());
        assert!(!engine.panic_play_states[0].engaged);

        // Push silence — the gate kills it, decoder produces low
        // confidence, policy is already disengaged (force_disengaged
        // on engage), so step returns DropoutHoldRate. The driver's
        // non-panic Dropout arm now pauses the deck.
        let n = block * 4;
        let silence = vec![0.0_f32; n * 2];
        tx.push_slice(&silence);

        for _ in 0..4 {
            engine.drive_timecode_inputs();
        }

        assert!(
            !engine.deck(0).is_playing(),
            "post-cancel + silence: a dropout pauses the deck (no \
             more §5.4.2 re-engage)"
        );
        assert!(
            !engine.panic_play_states[0].engaged,
            "silence must NOT re-engage panic / internal play"
        );
        assert!(
            !engine.deck(0).shared().load_panic_play(),
            "shared panic-visible atomic must stay clear"
        );
    }

    #[test]
    fn dropout_hold_rate_pauses_deck() {
        // End-zone redesign (replaces the M10.6e §5.4.2 "Repeat"
        // auto-Panic-on-dropout). A deck playing under timecode whose
        // carrier goes silent (needle lifted, or signal lost) PAUSES
        // and holds position. It must NOT auto-engage internal (Panic)
        // Play — that fired identically on a normal needle lift, which
        // the operator reported as the wrong behaviour. Telling the
        // record's run-out (end zone) apart from a lift needs
        // absolute-position decoding (M6); until then a dropout pauses.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);

        // Bring the policy up to a clean lock at 1.0× so the deck
        // is in the normal "playing under timecode" state we want
        // to test the dropout path from.
        let _ = step_policy(&mut engine, 0, locked_output(1.0));
        let _ = step_policy(&mut engine, 0, locked_output(1.0));
        let _ = step_policy(&mut engine, 0, locked_output(1.0));
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).set_rate(1.0);
        assert!(
            !engine.panic_play_states[0].engaged,
            "precondition: not in panic before dropout"
        );

        // Sustained silence — the LiftPolicy grace window expires
        // and the driver receives DropoutHoldRate on subsequent
        // blocks. The 4× block worth of silence covers the engine's
        // grace window comfortably.
        let n = block * 4;
        let silence = vec![0.0_f32; n * 2];
        tx.push_slice(&silence);

        for _ in 0..4 {
            engine.drive_timecode_inputs();
        }

        assert!(
            !engine.deck(0).is_playing(),
            "a run-out / lift dropout must pause the deck, not go internal"
        );
        assert!(
            !engine.panic_play_states[0].engaged,
            "dropout must NOT auto-engage internal play (no more §5.4.2 auto-Repeat)"
        );
        assert!(
            !engine.deck(0).shared().load_panic_play(),
            "shared panic-visible atomic must stay clear on a dropout"
        );
    }

    #[test]
    fn timecode_lift_pauses_deck_then_redrop_resumes() {
        // Full lift→pause→re-drop→resume cycle through the real render
        // path (replaces the M10.6e auto-engaged-panic recovery test).
        // A deck playing under timecode whose carrier disappears (needle
        // lifted) pauses and holds position — not internal play. Dropping
        // the needle back on resumes playback under timecode authority.
        let sr = 48_000.0_f32;
        let block = 256_usize;
        let (mut engine, mut tx) = engine_with_tc_deck0(sr, block);
        let track =
            Arc::new(Track::from_interleaved(vec![0.5_f32; 48_000 * 2], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(track);
        engine.deck_mut(0).quiesce_declick_for_test();

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0_f32; block * 2];
        let mut gen = dub_timecode::signal::Generator::new(dub_timecode::Format::SeratoCv02, sr);

        // Drop the needle: clean carrier → deck plays under timecode.
        let mut sig = vec![0.0_f32; block * 4 * 2];
        gen.render(&mut sig, 1.0, 0.5);
        tx.push_slice(&sig);
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            engine.deck(0).is_playing(),
            "clean carrier should play the deck under timecode"
        );
        assert!(
            !engine.panic_play_states[0].engaged,
            "timecode playback must not engage internal play"
        );
        let pos_played = engine.deck(0).position_frames();

        // Lift the needle: silence → deck pauses, holds position.
        let silence = vec![0.0_f32; block * 4 * 2];
        tx.push_slice(&silence);
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            !engine.deck(0).is_playing(),
            "needle lift must pause the deck, not switch to internal play"
        );
        assert!(
            !engine.panic_play_states[0].engaged,
            "needle lift must NOT engage internal play"
        );
        let pos_paused = engine.deck(0).position_frames();
        // Position holds across the lift. Allow ≈3 blocks (768 frames at
        // block=256) of slack for the policy's sticky window + declick
        // tail before the deck actually pauses.
        assert!(
            pos_paused >= pos_played && (pos_paused - pos_played) < 768.0,
            "paused deck should hold position; played={pos_played}, paused={pos_paused}"
        );

        // Re-drop the needle: clean carrier returns → resume timecode.
        let mut sig2 = vec![0.0_f32; block * 4 * 2];
        gen.render(&mut sig2, 1.0, 0.5);
        tx.push_slice(&sig2);
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(
            engine.deck(0).is_playing(),
            "re-dropping the needle resumes timecode playback"
        );
        assert!(
            !engine.panic_play_states[0].engaged,
            "resume is under timecode, not internal play"
        );
    }

    #[test]
    fn cancel_panic_play_on_non_engaged_deck_is_noop() {
        // Idempotent cancel: a stray cancel on a deck that isn't
        // in panic must not touch transport. This matters because
        // the M10.6c UI's "click panic glyph" sends panic+cancel
        // toggles; if the UI's state ever desyncs from the engine,
        // we don't want a spurious cancel to silence a deck.
        let mut engine = Engine::new(48_000.0, 64);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).set_rate(1.5);

        engine.cancel_panic_play(0);

        assert!(
            engine.deck(0).is_playing(),
            "cancel on non-engaged deck must leave transport alone"
        );
        assert!((engine.deck(0).rate() - 1.5).abs() < 1e-9);
    }

    #[test]
    fn panic_play_state_default_is_disengaged() {
        let engine = Engine::new(48_000.0, 64);
        for i in 0..DECK_COUNT {
            assert!(!engine.panic_play_states[i].engaged);
            assert!(!engine.deck(i).shared().load_panic_play());
        }
    }

    #[test]
    fn panic_play_engage_is_alloc_free() {
        // RT-safety: engage must not allocate on the audio thread.
        let (mut engine, _tx) = engine_with_tc_deck0(48_000.0, 64);
        let _ = step_policy(&mut engine, 0, locked_output(1.0));

        assert_no_alloc::assert_no_alloc(|| {
            engine.engage_panic_play(0, false);
            engine.cancel_panic_play(0);
        });
    }

    // ---- M17 §7.3: Instant Doubles ----

    /// The point of the feature: deck B gets deck A's track at deck A's
    /// playhead, sample-accurately, with no decode. The source is an
    /// `Arc<Track>`, so "duplicate" is a refcount bump — both decks
    /// share one buffer.
    #[test]
    // Exact comparison is the assertion: these values are *copied*
    // between decks, not computed, so anything short of bit equality
    // would be a weaker claim than "sample-accurate".
    #[allow(clippy::float_cmp)]
    fn instant_double_copies_the_track_and_the_playhead() {
        let mut engine = Engine::new(48_000.0, 64);
        let track = Arc::new(Track::from_interleaved(vec![0.5; 200_000], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: Arc::clone(&track),
            gain: 0.8,
        });
        engine.apply_command(Command::DeckSeek {
            idx: 0,
            position_frames: 12_345.75,
        });

        engine.apply_command(Command::DeckInstantDouble { from: 0, to: 1 });

        let src = engine
            .deck(0)
            .source()
            .expect("source deck keeps its track");
        let dst = engine.deck(1).source().expect("destination deck is loaded");
        assert!(
            Arc::ptr_eq(src, dst),
            "one buffer, two decks — not a second decode"
        );
        assert_eq!(
            engine.deck(1).position_frames(),
            engine.deck(0).position_frames(),
            "PRD §7.3: position alignment is sample-accurate"
        );
        assert_eq!(
            engine.deck(1).gain(),
            0.8,
            "same track means the same load-time normalization"
        );
    }

    /// Juggling starts from a playing deck; a double that lands paused
    /// would have to be started by hand and would no longer be in sync.
    /// Under timecode the driver overwrites both on the next block, so
    /// mirroring is harmless there.
    #[test]
    // Exact comparison is the assertion: these values are *copied*
    // between decks, not computed, so anything short of bit equality
    // would be a weaker claim than "sample-accurate".
    #[allow(clippy::float_cmp)]
    fn instant_double_mirrors_transport_so_the_copy_runs_in_sync() {
        let mut engine = Engine::new(48_000.0, 64);
        let track = Arc::new(Track::from_interleaved(vec![0.5; 200_000], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: track,
            gain: 1.0,
        });
        engine.apply_command(Command::DeckPlay { idx: 0 });
        engine.apply_command(Command::DeckSetRate { idx: 0, rate: 1.5 });

        engine.apply_command(Command::DeckInstantDouble { from: 0, to: 1 });

        assert!(engine.deck(1).is_playing());
        assert_eq!(engine.deck(1).rate(), 1.5);
    }

    /// The copy is the tune as it runs: in its loop, and with its key held or
    /// not. The first deck keeps both, and what the other one had is gone
    /// with its track.
    #[test]
    fn an_instant_double_is_in_the_same_loop_and_key() {
        use dub_stretch::StretchBackend::{DubOwn, ResamplerOnly};
        for (loop_region, key_lock) in [
            (Some((10_000.0, 10_400.0)), (true, DubOwn)),
            (None, (false, ResamplerOnly)),
        ] {
            let mut engine = Engine::new(48_000.0, 64);
            let track = Arc::new(Track::from_interleaved(vec![0.5; 200_000], 48_000, 2).unwrap());
            for idx in 0..2 {
                engine.apply_command(Command::DeckLoad {
                    idx,
                    source: Arc::clone(&track),
                    gain: 1.0,
                });
            }
            engine.deck_mut(1).set_loop(100.0, 900.0);
            engine.deck_mut(1).set_key_lock_as((!key_lock.0, DubOwn));
            engine.deck_mut(0).set_key_lock_as(key_lock);
            engine.deck_mut(0).set_position_frames(10_200.0);
            if let Some((start, stop)) = loop_region {
                engine.deck_mut(0).set_loop(start, stop);
            }

            engine.apply_command(Command::DeckInstantDouble { from: 0, to: 1 });

            for idx in 0..2 {
                assert_eq!(engine.deck(idx).loop_region(), loop_region, "deck {idx}");
                assert_eq!(engine.deck(idx).key_lock(), key_lock, "deck {idx}");
                let at = engine.deck(idx).position_frames();
                assert!((at - 10_200.0).abs() < 1e-9, "deck {idx} at {at}");
            }
        }
    }

    /// §7.3: "If the destination deck has a track loaded, it is
    /// replaced (no confirmation; this is a performance feature)" — and
    /// the audio thread must not be the one to free it.
    #[test]
    fn instant_double_bounces_the_replaced_track_to_the_trash_channel() {
        let a = Arc::new(Track::from_interleaved(vec![0.5; 4096], 48_000, 2).unwrap());
        let b = Arc::new(Track::from_interleaved(vec![0.25; 4096], 48_000, 2).unwrap());

        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        engine.deck_mut(0).set_source(Arc::clone(&a));
        engine.deck_mut(1).set_source(Arc::clone(&b));
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.deck_mut(1).quiesce_declick_for_test();

        // Track B: us + deck 1 = 2.
        assert_eq!(Arc::strong_count(&b), 2);

        engine.apply_command(Command::DeckInstantDouble { from: 0, to: 1 });
        // Span the de-click ramp so the displaced source is harvested.
        let mut buf = vec![0.0f32; 2048];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buf);
        engine.render(&mut rt, &mut buf);

        assert_eq!(
            Arc::strong_count(&b),
            2,
            "deck B's displaced track: us + the trash channel slot, never dropped \
             on the audio thread"
        );
        // The invariant is that the displaced track leaves through the
        // channel, not how many ramps the swap stacked: mirroring the
        // transport and swapping the source are two de-clicks, and the
        // machinery bounces whatever each one displaces.
        assert!(
            handle.reclaim() >= 1,
            "the displaced track must come back for disposal"
        );
        assert_eq!(handle.trash_overflow_count(), 0);
        assert_eq!(
            Arc::strong_count(&b),
            1,
            "after reclaim, deck B's old track is ours alone — dropped on the \
             main thread, never on the audio thread"
        );
    }

    /// Every start, stop and cue starts a fade, and each fade used to send
    /// a reference to the *playing* track to the trash, which is only
    /// emptied by the next load. After 32 of them they were forgotten
    /// instead, and a track with a forgotten reference is never freed: a
    /// few hundred megabytes gone for each one a DJ worked with.
    #[test]
    fn starts_stops_and_cues_leave_nothing_of_the_track_behind() {
        let first = Arc::new(Track::from_interleaved(vec![0.5; 96_000], 48_000, 2).unwrap());
        let next = Arc::new(Track::from_interleaved(vec![0.25; 96_000], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 128);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 256];
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: Arc::clone(&first),
            gain: 1.0,
        });
        for i in 0..100 {
            engine.apply_command(Command::DeckPlay { idx: 0 });
            engine.render(&mut rt, &mut buf);
            engine.apply_command(Command::DeckSeek {
                idx: 0,
                position_frames: f64::from(i) * 100.0,
            });
            engine.render(&mut rt, &mut buf);
            engine.apply_command(Command::DeckPause { idx: 0 });
            engine.render(&mut rt, &mut buf);
        }
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: next,
            gain: 1.0,
        });
        engine.render(&mut rt, &mut buf);
        handle.reclaim();
        assert_eq!(handle.trash_overflow_count(), 0);
        assert_eq!(Arc::strong_count(&first), 1, "only ours is left");
    }

    /// The double onto a stopped deck makes three changes in one go. The
    /// track it replaced was let go of in the middle one, and nobody else
    /// held it: freed on the audio thread, or never.
    #[test]
    fn an_instant_double_onto_a_stopped_deck_gives_its_track_back() {
        let a = Arc::new(Track::from_interleaved(vec![0.5; 96_000], 48_000, 2).unwrap());
        let b = Arc::new(Track::from_interleaved(vec![0.25; 96_000], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 128);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 256];
        for (idx, source) in [(0, &a), (1, &b)] {
            engine.apply_command(Command::DeckLoad {
                idx,
                source: Arc::clone(source),
                gain: 1.0,
            });
        }
        engine.apply_command(Command::DeckPlay { idx: 0 });
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }
        engine.apply_command(Command::DeckInstantDouble { from: 0, to: 1 });
        assert!(
            Arc::strong_count(&b) > 1,
            "not let go of on the audio thread"
        );
        for _ in 0..4 {
            engine.render(&mut rt, &mut buf);
        }
        handle.reclaim();
        assert_eq!(handle.trash_overflow_count(), 0);
        assert_eq!(Arc::strong_count(&b), 1, "only ours is left");
    }

    /// A cue is where the DJ wants to be. Outside the loop, the loop used to
    /// fold the jump straight back into itself.
    #[test]
    fn a_cue_outside_the_loop_ends_it_and_one_inside_keeps_it() {
        let track = Arc::new(Track::from_interleaved(vec![0.5; 960_000], 48_000, 2).unwrap());
        for (cue, stays) in [
            (50_000.0, true),
            (40_000.0, true),
            (200_000.0, false),
            (1_000.0, false),
            (88_000.0, false),
        ] {
            let mut engine = Engine::new(48_000.0, 128);
            let mut rt = RealtimeContext::new();
            let mut buf = vec![0.0f32; 256];
            engine.apply_command(Command::DeckLoad {
                idx: 0,
                source: Arc::clone(&track),
                gain: 1.0,
            });
            engine.apply_command(Command::DeckPlay { idx: 0 });
            engine.deck_mut(0).set_position_frames(40_000.0);
            engine.deck_mut(0).set_loop(40_000.0, 88_000.0);
            engine.render(&mut rt, &mut buf);
            engine.apply_command(Command::DeckSeek {
                idx: 0,
                position_frames: cue,
            });
            engine.render(&mut rt, &mut buf);
            let at = engine.deck(0).position_frames();
            assert!(
                (at - cue - 128.0).abs() < 1.0,
                "cued to {cue}, playing at {at}"
            );
            assert_eq!(engine.deck(0).loop_region().is_some(), stays, "cue {cue}");
        }
    }

    #[test]
    fn instant_double_from_an_empty_deck_leaves_the_destination_alone() {
        let mut engine = Engine::new(48_000.0, 64);
        let track = Arc::new(Track::from_interleaved(vec![0.5; 4096], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: Arc::clone(&track),
            gain: 1.0,
        });

        engine.apply_command(Command::DeckInstantDouble { from: 0, to: 1 });

        let dst = engine
            .deck(1)
            .source()
            .expect("destination keeps its track");
        assert!(
            Arc::ptr_eq(dst, &track),
            "doubling from an empty deck must not clear a loaded one"
        );
    }

    #[test]
    // Exact comparison is the assertion: these values are *copied*
    // between decks, not computed, so anything short of bit equality
    // would be a weaker claim than "sample-accurate".
    #[allow(clippy::float_cmp)]
    fn instant_double_onto_the_same_deck_is_a_no_op() {
        let mut engine = Engine::new(48_000.0, 64);
        let track = Arc::new(Track::from_interleaved(vec![0.5; 4096], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: Arc::clone(&track),
            gain: 1.0,
        });
        engine.apply_command(Command::DeckSeek {
            idx: 0,
            position_frames: 1024.0,
        });

        engine.apply_command(Command::DeckInstantDouble { from: 0, to: 0 });

        assert_eq!(engine.deck(0).position_frames(), 1024.0);
        assert!(Arc::ptr_eq(
            engine.deck(0).source().expect("still loaded"),
            &track
        ));
    }

    #[test]
    fn instant_double_out_of_range_deck_is_a_no_op() {
        let mut engine = Engine::new(48_000.0, 64);
        let track = Arc::new(Track::from_interleaved(vec![0.5; 4096], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: track,
            gain: 1.0,
        });
        engine.apply_command(Command::DeckInstantDouble { from: 0, to: 9 });
        engine.apply_command(Command::DeckInstantDouble { from: 9, to: 1 });
        assert!(engine.deck(1).source().is_none());
    }

    /// The command runs on the audio thread, so it may not allocate.
    /// An `Arc::clone` is a refcount bump; the displaced `Arc` leaves
    /// through the trash channel rather than being dropped here.
    #[test]
    fn instant_double_is_alloc_free() {
        let a = Arc::new(Track::from_interleaved(vec![0.5; 4096], 48_000, 2).unwrap());
        let b = Arc::new(Track::from_interleaved(vec![0.25; 4096], 48_000, 2).unwrap());
        let (mut engine, _handle) = Engine::new_with_handle(48_000.0, 64);
        engine.deck_mut(0).set_source(a);
        engine.deck_mut(1).set_source(b);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.deck_mut(1).quiesce_declick_for_test();
        let mut buf = vec![0.0f32; 128];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buf);

        assert_no_alloc::assert_no_alloc(|| {
            engine.apply_command(Command::DeckInstantDouble { from: 0, to: 1 });
            engine.render(&mut rt, &mut buf);
        });
    }

    // ---- M17 §7.1: sampler wiring ----

    /// §7.1: the sample plays *over* the decks, on the deck's own
    /// output bus, and after the FX — so a deck mid-track keeps its
    /// audio and the horn lands on top of it.
    #[test]
    fn a_sampler_voice_sums_onto_its_deck_bus_without_replacing_the_deck() {
        let mut engine = Engine::new(48_000.0, 64);
        let deck_track = Arc::new(Track::from_interleaved(vec![0.4; 8192], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(deck_track);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();

        let sample = Arc::new(Track::from_interleaved(vec![0.5; 8192], 48_000, 2).unwrap());
        engine.apply_command(Command::SamplerLoad {
            slot: 0,
            source: sample,
        });
        engine.apply_command(Command::SamplerSetGain { slot: 0, gain: 1.0 });
        engine.apply_command(Command::SamplerTrigger { slot: 0, deck: 0 });

        let mut buf = vec![0.0f32; 512 * 2];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buf);

        // Past the voice's attack ramp the bus carries deck + sample.
        let tail = &buf[400 * 2..];
        assert!(
            tail.iter().all(|s| *s > 0.5),
            "deck 0.4 + sample 0.5 should sum, got {:?}",
            &tail[..4]
        );
    }

    #[test]
    fn the_sampler_level_moves_the_rack_without_a_step_and_leaves_the_slots_alone() {
        let mut engine = Engine::new(48_000.0, 2);
        let clip = Arc::new(Track::from_interleaved(vec![0.5; 96_000], 48_000, 2).unwrap());
        engine.apply_command(Command::SamplerLoad {
            slot: 0,
            source: clip,
        });
        engine.apply_command(Command::SamplerSetGain { slot: 0, gain: 0.8 });
        engine.apply_command(Command::SamplerTrigger { slot: 0, deck: 0 });
        let mut out = vec![0.0f32; 512 * 2];
        let mut rt = RealtimeContext::new();
        for _ in 0..4 {
            engine.render(&mut rt, &mut out);
        }
        let mut last = out[1022];
        assert!((last - 0.4).abs() < 1e-3, "{last}");
        engine.apply_command(Command::SamplerLevel(0.25));
        for _ in 0..30 {
            engine.render(&mut rt, &mut out);
            for s in out.iter().step_by(2) {
                assert!((s - last).abs() < 0.002, "a step of {}", s - last);
                last = *s;
            }
        }
        assert!((last - 0.1).abs() < 1e-3, "{last}");
        assert!((engine.samplers[0].gain() - 0.8).abs() < 1e-6);
    }

    #[test]
    fn a_sampler_voice_renders_only_onto_the_deck_it_is_assigned_to() {
        let mut engine = Engine::new(48_000.0, 64);
        let sample = Arc::new(Track::from_interleaved(vec![0.5; 8192], 48_000, 2).unwrap());
        engine.apply_command(Command::SamplerLoad {
            slot: 1,
            source: sample,
        });
        engine.apply_command(Command::SamplerSetGain { slot: 1, gain: 1.0 });
        engine.apply_command(Command::SamplerTrigger { slot: 1, deck: 1 });

        // Four channels, external-mixer routing: deck A on 0+1, deck B
        // on 2+3.
        let mut buf = vec![0.0f32; 256 * 4];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut buf, 4, &[Some(0), Some(2)]);

        assert!(
            buf.chunks_exact(4).all(|f| f[0] == 0.0 && f[1] == 0.0),
            "deck A's pair must stay silent"
        );
        assert!(
            buf.chunks_exact(4).any(|f| f[2] > 0.0),
            "deck B's pair carries it"
        );
    }

    /// A+B: one press, both mixer channels.
    #[test]
    fn a_sampler_voice_can_land_on_both_deck_buses() {
        let mut engine = Engine::new(48_000.0, 64);
        let sample = Arc::new(Track::from_interleaved(vec![0.5; 8192], 48_000, 2).unwrap());
        engine.apply_command(Command::SamplerLoad {
            slot: 0,
            source: sample,
        });
        engine.apply_command(Command::SamplerSetGain { slot: 0, gain: 1.0 });
        engine.apply_command(Command::SamplerTrigger {
            slot: 0,
            deck: crate::sampler::SAMPLER_OUTPUT_BOTH,
        });
        let mut buf = vec![0.0f32; 256 * 4];
        let mut rt = RealtimeContext::new();
        engine.render_routed(&mut rt, &mut buf, 4, &[Some(0), Some(2)]);
        assert!(
            buf.chunks_exact(4).any(|f| f[0] > 0.0),
            "deck A's pair carries it"
        );
        assert!(
            buf.chunks_exact(4).any(|f| f[2] > 0.0),
            "and so does deck B's"
        );
    }

    /// And the same sample, once. Each deck used to read on from where the
    /// other had stopped, so A+B played at double speed with a gap in each.
    #[test]
    fn a_sampler_voice_on_both_decks_plays_once_on_each() {
        let ramp: Vec<f32> = (0..8192)
            .flat_map(|i| {
                #[allow(clippy::cast_precision_loss)]
                let v = i as f32 / 8192.0;
                [v, v]
            })
            .collect();
        let sample = Arc::new(Track::from_interleaved(ramp, 48_000, 2).unwrap());
        let take = |deck: u8| {
            let mut engine = Engine::new(48_000.0, 256);
            engine.apply_command(Command::SamplerLoad {
                slot: 0,
                source: Arc::clone(&sample),
            });
            engine.apply_command(Command::SamplerSetGain { slot: 0, gain: 1.0 });
            engine.apply_command(Command::SamplerTrigger { slot: 0, deck });
            let mut rt = RealtimeContext::new();
            let mut all = Vec::new();
            for _ in 0..8 {
                let mut buf = vec![0.0f32; 256 * 4];
                engine.render_routed(&mut rt, &mut buf, 4, &[Some(0), Some(2)]);
                all.extend(buf);
            }
            all
        };
        let (alone, both) = (take(0), take(crate::sampler::SAMPLER_OUTPUT_BOTH));
        for (a, b) in alone.chunks_exact(4).zip(both.chunks_exact(4)) {
            assert!((a[0] - b[0]).abs() < 1e-6, "deck A: {} not {}", b[0], a[0]);
            assert!((a[0] - b[2]).abs() < 1e-6, "deck B: {} not {}", b[2], a[0]);
        }
    }

    #[test]
    fn loading_a_sampler_slot_returns_the_displaced_sample_through_the_trash() {
        let first = Arc::new(Track::from_interleaved(vec![0.5; 1024], 48_000, 2).unwrap());
        let second = Arc::new(Track::from_interleaved(vec![0.25; 1024], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);

        engine.apply_command(Command::SamplerLoad {
            slot: 2,
            source: Arc::clone(&first),
        });
        assert_eq!(Arc::strong_count(&first), 2, "us + the voice");

        engine.apply_command(Command::SamplerLoad {
            slot: 2,
            source: second,
        });
        assert_eq!(
            Arc::strong_count(&first),
            2,
            "us + the trash channel — never dropped on the audio thread"
        );
        assert_eq!(handle.reclaim(), 1);
        assert_eq!(Arc::strong_count(&first), 1, "ours alone after reclaim");

        engine.apply_command(Command::SamplerClear { slot: 2 });
        assert_eq!(handle.reclaim(), 1, "clearing returns the sample too");
    }

    #[test]
    fn a_sampler_slot_out_of_range_bounces_the_sample_rather_than_dropping_it() {
        let sample = Arc::new(Track::from_interleaved(vec![0.5; 512], 48_000, 2).unwrap());
        let (mut engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        engine.apply_command(Command::SamplerLoad {
            slot: 9,
            source: Arc::clone(&sample),
        });
        assert_eq!(Arc::strong_count(&sample), 2, "us + the trash channel");
        assert_eq!(handle.reclaim(), 1);
    }

    #[test]
    fn sampler_rendering_is_alloc_free() {
        let (mut engine, _handle) = Engine::new_with_handle(48_000.0, 64);
        let deck_track = Arc::new(Track::from_interleaved(vec![0.4; 8192], 48_000, 2).unwrap());
        engine.deck_mut(0).set_source(deck_track);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        let sample = Arc::new(Track::from_interleaved(vec![0.5; 8192], 48_000, 2).unwrap());
        engine.apply_command(Command::SamplerLoad {
            slot: 0,
            source: sample,
        });
        engine.apply_command(Command::SamplerSetGain { slot: 0, gain: 1.0 });

        let mut buf = vec![0.0f32; 128];
        let mut rt = RealtimeContext::new();
        engine.render(&mut rt, &mut buf);

        assert_no_alloc::assert_no_alloc(|| {
            engine.apply_command(Command::SamplerTrigger { slot: 0, deck: 0 });
            engine.render(&mut rt, &mut buf);
            engine.apply_command(Command::SamplerTrigger { slot: 0, deck: 0 });
            engine.render(&mut rt, &mut buf);
            engine.apply_command(Command::SamplerStop { slot: 0 });
            engine.render(&mut rt, &mut buf);
        });
    }

    /// The handle is what the FFI drives; a slot that does not exist
    /// must come back as an error with the sample intact rather than
    /// vanishing.
    #[test]
    fn the_handle_rejects_an_out_of_range_sampler_slot() {
        let (_engine, mut handle) = Engine::new_with_handle(48_000.0, 64);
        let sample = Arc::new(Track::from_interleaved(vec![0.5; 512], 48_000, 2).unwrap());
        let (err, returned) = handle
            .sampler_load(9, Arc::clone(&sample))
            .expect_err("slot 9 does not exist");
        assert!(matches!(err, CommandError::InvalidDeck { .. }));
        assert!(Arc::ptr_eq(&returned, &sample), "the sample comes back");
        assert!(handle.sampler_trigger(9, 0).is_err());
        assert!(
            handle.sampler_trigger(0, 9).is_err(),
            "and a deck that does not exist"
        );
        assert!(handle.sampler_set_gain(9, 1.0).is_err());
    }

    /// The pad lights and its sweep moves off what the render loop
    /// publishes — the same atomics the handle reads.
    #[test]
    fn the_handle_sees_a_sounding_voice_and_its_progress() {
        let (mut engine, handle) = Engine::new_with_handle(48_000.0, 64);
        let sample = Arc::new(Track::from_interleaved(vec![0.5; 1024 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::SamplerLoad {
            slot: 3,
            source: sample,
        });
        engine.apply_command(Command::SamplerSetGain { slot: 3, gain: 1.0 });
        let mut buf = vec![0.0f32; 512 * 2];
        let mut rt = RealtimeContext::new();

        engine.render(&mut rt, &mut buf);
        assert!(
            !handle.sampler_shared().is_playing(3),
            "idle until triggered"
        );

        engine.apply_command(Command::SamplerTrigger { slot: 3, deck: 0 });
        engine.render(&mut rt, &mut buf);
        assert!(handle.sampler_shared().is_playing(3));
        let progress = handle.sampler_shared().progress(3);
        assert!(
            (progress - 0.5).abs() < 1e-2,
            "half way through, got {progress}"
        );

        engine.render(&mut rt, &mut buf);
        assert!(!handle.sampler_shared().is_playing(3), "the one-shot ended");
        assert!(handle.sampler_shared().progress(3).abs() < f32::EPSILON);
    }

    // ---- PRD §7.2: Quick Scratch ----

    fn quick_scratch_rig() -> (Engine, EngineHandle, Arc<Track>, Arc<Track>) {
        let (mut engine, handle) = Engine::new_with_handle(48_000.0, 64);
        let tune = Arc::new(Track::from_interleaved(vec![0.3; 96_000 * 2], 48_000, 2).unwrap());
        let horn = Arc::new(Track::from_interleaved(vec![0.6; 4_800 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: Arc::clone(&tune),
            gain: 0.5,
        });
        engine.apply_command(Command::SamplerLoad {
            slot: 2,
            source: Arc::clone(&horn),
        });
        engine.apply_command(Command::SamplerSetGain { slot: 2, gain: 0.8 });
        (engine, handle, tune, horn)
    }

    /// The on-air case: the tune keeps running underneath and comes
    /// back in time, not to where the scratch began.
    #[test]
    fn a_playing_deck_slips_and_returns_in_time() {
        let (mut engine, _handle, tune, horn) = quick_scratch_rig();
        engine.deck_mut(0).set_position_frames(10_000.0);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();

        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: None,
            record: None,
        });
        assert!(
            Arc::ptr_eq(engine.deck(0).source().unwrap(), &horn),
            "the sample is on the deck"
        );
        assert!(
            engine.deck(0).position_frames().abs() < 1e-9,
            "under the needle, from the top"
        );
        assert!(
            (engine.deck(0).gain() - 0.8).abs() < 1e-6,
            "with the sample's auto-gain"
        );
        assert_eq!(engine.deck(0).quick_scratch_slot(), Some(2));
        assert!(engine.deck(0).is_playing());

        // Ten blocks of 64 frames pass while the horn is scratched.
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 64 * 2];
        for _ in 0..10 {
            engine.render(&mut rt, &mut buf);
        }

        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune));
        assert!(
            (engine.deck(0).position_frames() - 10_640.0).abs() < 1e-6,
            "back in time — 640 frames on, got {}",
            engine.deck(0).position_frames()
        );
        assert!(
            (engine.deck(0).gain() - 0.5).abs() < 1e-6,
            "its own gain back"
        );
        assert!(engine.deck(0).is_playing());
        assert_eq!(engine.deck(0).quick_scratch_slot(), None);
    }

    /// The idle-deck case: a cued record gets its cue back exactly.
    #[test]
    fn a_paused_deck_freezes_and_returns_to_the_frame() {
        let (mut engine, _handle, tune, _horn) = quick_scratch_rig();
        engine.deck_mut(0).set_position_frames(4_242.0);
        engine.deck_mut(0).set_playing(false);

        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: None,
            record: None,
        });
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 64 * 2];
        for _ in 0..10 {
            engine.render(&mut rt, &mut buf);
        }
        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });

        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune));
        assert!((engine.deck(0).position_frames() - 4_242.0).abs() < 1e-9);
        assert!(!engine.deck(0).is_playing());
    }

    #[test]
    fn an_empty_deck_engages_and_releases_to_empty_and_idle() {
        let (mut engine, handle, _tune, horn) = quick_scratch_rig();
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 1,
            slot: 2,
            double_to: None,
            record: None,
        });
        assert!(Arc::ptr_eq(engine.deck(1).source().unwrap(), &horn));
        // The platter runs the sample.
        engine.deck_mut(1).set_playing(true);
        engine.apply_command(Command::DeckQuickScratchRelease { deck: 1 });
        assert!(
            engine.deck(1).source().is_none(),
            "nothing was parked, nothing comes back"
        );
        assert!(
            !engine.deck(1).is_playing(),
            "and it is idle, not playing nothing"
        );
        assert!(!handle.deck_state(1).unwrap().is_playing);
        assert_eq!(engine.deck(1).quick_scratch_slot(), None);
    }

    /// The rig case that bit: B empty, A on air. The double lands on B,
    /// plays; release must leave B empty *and idle* — the next press has
    /// to see it as free and double again.
    #[test]
    fn an_empty_host_is_idle_again_after_release_so_the_next_press_doubles() {
        let (mut engine, handle, tune, horn) = quick_scratch_rig();
        engine.set_deck_control_mode(1, ControlMode::Timecode);
        engine.deck_mut(0).set_playing(true);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 64 * 2];

        for round in 0..2 {
            engine.apply_command(Command::DeckQuickScratchEngage {
                deck: 0,
                slot: 2,
                double_to: Some(1),
                record: None,
            });
            assert!(
                Arc::ptr_eq(engine.deck(1).source().unwrap(), &tune),
                "round {round}: the tune is on B"
            );
            assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &horn));
            for _ in 0..8 {
                engine.render(&mut rt, &mut buf);
            }
            engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
            for _ in 0..8 {
                engine.render(&mut rt, &mut buf);
            }
            assert!(
                engine.deck(1).source().is_none(),
                "round {round}: B is empty again"
            );
            assert!(!engine.deck(1).is_playing(), "round {round}: and idle");
            assert!(
                !handle.deck_state(1).unwrap().is_playing,
                "round {round}: the shell sees it idle"
            );
            assert_eq!(engine.control_mode[1], ControlMode::Timecode);
            assert!(
                engine.deck(0).is_playing(),
                "round {round}: A has the tune, playing"
            );
        }
    }

    #[test]
    fn an_empty_slot_or_a_release_with_nothing_engaged_does_nothing() {
        let (mut engine, _handle, tune, _horn) = quick_scratch_rig();
        engine.deck_mut(0).set_position_frames(777.0);
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 5,
            double_to: None,
            record: None,
        });
        assert!(
            Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune),
            "a mis-press must not empty the deck"
        );
        assert_eq!(engine.deck(0).quick_scratch_slot(), None);
        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert!((engine.deck(0).position_frames() - 777.0).abs() < 1e-9);
    }

    /// Pressing qs1 while qs2 is engaged swaps the sample; the park is
    /// untouched, so the tune still comes back to where it was.
    #[test]
    fn engaging_another_slot_swaps_the_sample_and_keeps_the_park() {
        let (mut engine, _handle, tune, _horn) = quick_scratch_rig();
        let stab = Arc::new(Track::from_interleaved(vec![0.2; 2_400 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::SamplerLoad {
            slot: 0,
            source: Arc::clone(&stab),
        });
        engine.deck_mut(0).set_position_frames(5_000.0);
        engine.deck_mut(0).set_playing(false);

        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: None,
            record: None,
        });
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 0,
            double_to: None,
            record: None,
        });
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &stab));
        assert_eq!(engine.deck(0).quick_scratch_slot(), Some(0));

        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune));
        assert!((engine.deck(0).position_frames() - 5_000.0).abs() < 1e-9);
    }

    /// A real load over a scratch is the way out that can never strand
    /// the deck: the park is dropped through the trash channel and the
    /// new track simply lands.
    #[test]
    fn loading_over_a_scratch_abandons_the_park_through_the_trash() {
        let (mut engine, mut handle, tune, _horn) = quick_scratch_rig();
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: None,
            record: None,
        });
        let next = Arc::new(Track::from_interleaved(vec![0.1; 48_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: Arc::clone(&next),
            gain: 1.0,
        });
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &next));
        assert_eq!(engine.deck(0).quick_scratch_slot(), None);
        // The parked tune's Arc came back to the main thread.
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 4_096 * 2];
        engine.render(&mut rt, &mut buf);
        engine.render(&mut rt, &mut buf);
        assert!(handle.reclaim() >= 1);
        drop(engine);
        assert_eq!(
            Arc::strong_count(&tune),
            1,
            "nothing still holds the parked tune"
        );
    }

    #[test]
    fn quick_scratch_is_alloc_free_on_the_audio_thread() {
        let (mut engine, _handle, _tune, _horn) = quick_scratch_rig();
        engine.deck_mut(0).set_playing(true);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 128];
        engine.render(&mut rt, &mut buf);
        assert_no_alloc::assert_no_alloc(|| {
            engine.apply_command(Command::DeckQuickScratchEngage {
                deck: 0,
                slot: 2,
                double_to: None,
                record: None,
            });
            engine.render(&mut rt, &mut buf);
            engine.apply_command(Command::DeckQuickScratchEngage {
                deck: 0,
                slot: 2,
                double_to: None,
                record: None,
            });
            engine.render(&mut rt, &mut buf);
            engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
            engine.render(&mut rt, &mut buf);
        });
    }

    /// A short word in slot 2, pressed: a whole turn long and coming round.
    fn pressed(horn: &Track, every_turn: bool, semitones: i32) -> Arc<Track> {
        Arc::new(dub_io::press_sample(horn, 1.8, every_turn, semitones).unwrap())
    }

    /// The pressed record goes on in the slot's place, and the word is back
    /// at the same place of every turn, forwards and backwards.
    #[test]
    fn a_pressed_record_comes_back_every_turn_both_ways() {
        let (mut engine, _handle, tune, horn) = quick_scratch_rig();
        let record = pressed(&horn, true, 0);
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: None,
            record: Some(Arc::clone(&record)),
        });
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &record));
        assert!((engine.deck(0).gain() - 0.8).abs() < 1e-6);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 128];
        for rate in [1.0, -1.0] {
            engine.deck_mut(0).set_position_frames(0.0);
            engine.deck_mut(0).set_rate(rate);
            engine.deck_mut(0).set_playing(true);
            engine.deck_mut(0).quiesce_declick_for_test();
            // Four and a half turns, the word a tenth of a second of each.
            let mut sounding = [0usize; 5];
            for block in 0..(86_400 * 9 / 2) / 64 {
                buf.fill(0.0);
                engine.render(&mut rt, &mut buf);
                if buf.iter().any(|s| s.abs() > 0.3) {
                    sounding[block * 64 / 86_400] += 1;
                }
            }
            // Backwards the word is at the end of every turn, so the half
            // turn left over has none of it.
            let last = if rate > 0.0 { 74..=77 } else { 0..=1 };
            for (turn, blocks) in sounding.iter().enumerate() {
                let want = if turn == 4 { last.clone() } else { 74..=77 };
                assert!(
                    want.contains(blocks),
                    "rate {rate}, turn {turn}: {blocks} blocks"
                );
            }
            let at = engine.deck(0).position_frames();
            assert!(
                (at - rate * 4.5 * 86_400.0).abs() < 64.0,
                "rate {rate}: at {at}"
            );
            assert!(!engine.deck(0).shared().load_at_end());
        }
        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune));
    }

    /// Pressed again mid-scratch: the same place on the platter, however
    /// many turns in. The one that plays once goes on in its own lap, where
    /// the word still is.
    #[test]
    fn pressing_it_again_keeps_the_place_on_the_platter() {
        let (mut engine, mut handle, _tune, horn) = quick_scratch_rig();
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: None,
            record: Some(pressed(&horn, true, 0)),
        });
        let far = 5.0 * 86_400.0 + 1_234.0;
        engine.deck_mut(0).set_position_frames(far);

        let deep = pressed(&horn, true, -5);
        engine.apply_command(Command::DeckQuickScratchRecord {
            deck: 0,
            record: Arc::clone(&deep),
        });
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &deep));
        assert!((engine.deck(0).position_frames() - far).abs() < 1e-9);
        assert_eq!(engine.deck(0).quick_scratch_slot(), Some(2));

        engine.apply_command(Command::DeckQuickScratchRecord {
            deck: 0,
            record: pressed(&horn, false, -5),
        });
        assert!((engine.deck(0).position_frames() - 1_234.0).abs() < 1e-6);

        let back = pressed(&horn, true, 0);
        engine.apply_command(Command::DeckQuickScratchRecord {
            deck: 0,
            record: Arc::clone(&back),
        });
        assert!((engine.deck(0).position_frames() - 1_234.0).abs() < 1e-6);

        // Every record that came off is back with the main thread.
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 4_096 * 2];
        engine.render(&mut rt, &mut buf);
        engine.render(&mut rt, &mut buf);
        assert!(handle.reclaim() >= 2);
        assert_eq!(Arc::strong_count(&deep), 1);
    }

    /// Without a scratch there is no record to press again: the tune stays,
    /// and what came goes back.
    #[test]
    fn a_record_for_no_scratch_goes_to_the_trash() {
        let (mut engine, mut handle, tune, horn) = quick_scratch_rig();
        let stray = pressed(&horn, true, 0);
        for command in [
            Command::DeckQuickScratchRecord {
                deck: 0,
                record: Arc::clone(&stray),
            },
            Command::DeckQuickScratchEngage {
                deck: 0,
                slot: 5,
                double_to: None,
                record: Some(Arc::clone(&stray)),
            },
        ] {
            engine.apply_command(command);
        }
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune));
        assert_eq!(engine.deck(0).quick_scratch_slot(), None);
        assert_eq!(handle.reclaim(), 2);
        assert_eq!(Arc::strong_count(&stray), 1);
    }

    /// With key lock and without: put on, pressed again twice, taken off,
    /// and nothing allocated, freed or clicking on the way.
    #[test]
    fn a_pressed_record_goes_on_and_changes_without_a_click_or_an_allocation() {
        for key_lock in [false, true] {
            let (mut engine, _handle, _tune, horn) = quick_scratch_rig();
            engine.deck_mut(0).set_key_lock(key_lock);
            engine.deck_mut(0).set_rate(1.04);
            engine.deck_mut(0).set_playing(true);
            engine.deck_mut(0).quiesce_declick_for_test();
            // Constant levels: any step in the sound is a click.
            let whole = |every| {
                let turn = Track::from_interleaved(vec![0.6; 96_000 * 2], 48_000, 2).unwrap();
                Arc::new(dub_io::press_sample(&turn, 2.0, every, 0).unwrap())
            };
            let mut records = [Some(whole(true)), Some(whole(true)), Some(whole(false))];
            let mut rt = RealtimeContext::new();
            let mut buf = vec![0.0f32; 128];
            let mut out: Vec<f32> = Vec::with_capacity(64 * 200);
            engine.render(&mut rt, &mut buf);
            for block in 0..200 {
                buf.fill(0.0);
                let record = (block % 50 == 40)
                    .then(|| records.get_mut(block / 50).and_then(Option::take))
                    .flatten();
                assert_no_alloc::assert_no_alloc(|| {
                    match record {
                        Some(record) if block < 50 => {
                            engine.apply_command(Command::DeckQuickScratchEngage {
                                deck: 0,
                                slot: 2,
                                double_to: None,
                                record: Some(record),
                            });
                        }
                        Some(record) => {
                            engine
                                .apply_command(Command::DeckQuickScratchRecord { deck: 0, record });
                        }
                        None if block == 190 => {
                            engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
                        }
                        None => {}
                    }
                    engine.render(&mut rt, &mut buf);
                });
                out.extend(buf.iter().step_by(2));
            }
            let step = out
                .windows(2)
                .map(|w| (w[1] - w[0]).abs())
                .fold(0.0, f32::max);
            assert!(step < 0.012, "key lock {key_lock}: a step of {step}");
            drop(horn);
        }
    }

    /// The on-air case, other deck idle: the tune is doubled onto the
    /// other deck and keeps playing there; release doubles it back at
    /// the other deck's live position and leaves it playing.
    #[test]
    fn a_playing_deck_doubles_the_tune_to_the_idle_deck_and_takes_it_back_live() {
        let (mut engine, handle, tune, horn) = quick_scratch_rig();
        engine.deck_mut(0).set_position_frames(10_000.0);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();

        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: Some(1),
            record: None,
        });
        assert!(
            Arc::ptr_eq(engine.deck(0).source().unwrap(), &horn),
            "the sample is on deck A"
        );
        assert!(
            Arc::ptr_eq(engine.deck(1).source().unwrap(), &tune),
            "the tune is on deck B"
        );
        assert!(
            (engine.deck(1).position_frames() - 10_000.0).abs() < 1e-9,
            "at the frame it left A"
        );
        assert!(engine.deck(1).is_playing(), "and playing there");
        assert!(
            (engine.deck(1).gain() - 0.5).abs() < 1e-6,
            "with the tune's own gain"
        );

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 64 * 2];
        engine.deck_mut(1).quiesce_declick_for_test();
        for _ in 0..10 {
            engine.render(&mut rt, &mut buf);
        }
        let live = engine.deck(1).position_frames();
        assert!(live > 10_000.0, "B has been playing the tune: {live}");
        // Published at the top of the block, so it trails the deck's
        // block-end position by one block.
        let shared = handle.deck_shared(0).unwrap();
        let published = shared.load_quick_scratch_parked_secs();
        assert!(
            (published - live / 48_000.0).abs() < 2.0 * 64.0 / 48_000.0,
            "the header shows where B has the tune: {published} vs {}",
            live / 48_000.0
        );

        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune));
        assert!(
            (engine.deck(0).position_frames() - live).abs() < 1e-9,
            "A took the tune at B's live frame: {} vs {live}",
            engine.deck(0).position_frames()
        );
        assert!(engine.deck(0).is_playing());
        assert!(
            engine.deck(1).source().is_none(),
            "B reverts to what it had — nothing, so it is empty again"
        );
        assert_eq!(engine.deck(0).quick_scratch_slot(), None);
    }

    fn engage(engine: &mut Engine, double_to: Option<u8>) {
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to,
            record: None,
        });
    }

    /// Whatever was looped, on either deck, is looped again afterwards; a
    /// loop changed on the way comes back changed.
    #[test]
    fn loops_go_over_with_the_tune_and_come_back() {
        let (mut engine, _handle, _tune, _horn) = quick_scratch_rig();
        let cued = Arc::new(Track::from_interleaved(vec![0.2; 96_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: cued,
            gain: 1.0,
        });
        engine.deck_mut(1).set_loop(100.0, 900.0);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).set_position_frames(10_200.0);
        engine.deck_mut(0).set_loop(10_000.0, 10_400.0);

        engage(&mut engine, Some(1));
        assert_eq!(engine.deck(0).loop_region(), None, "none on the sample");
        assert_eq!(engine.deck(1).loop_region(), Some((10_000.0, 10_400.0)));
        assert!((engine.deck(1).position_frames() - 10_200.0).abs() < 1e-9);
        engine.deck_mut(1).set_loop(10_000.0, 10_800.0);
        // One on the sample is the sample's.
        engine.deck_mut(0).set_loop(0.0, 1_000.0);

        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert_eq!(engine.deck(0).loop_region(), Some((10_000.0, 10_800.0)));
        assert_eq!(engine.deck(1).loop_region(), Some((100.0, 900.0)));

        // Let go on the other deck, it is let go.
        engage(&mut engine, Some(1));
        engine.deck_mut(1).clear_loop();
        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert_eq!(engine.deck(0).loop_region(), None);
    }

    /// Unheard or standing, the tune is in its loop all the same.
    #[test]
    fn a_parked_tune_stays_in_its_loop() {
        for playing in [true, false] {
            let (mut engine, _handle, _tune, _horn) = quick_scratch_rig();
            engine.deck_mut(0).set_playing(playing);
            engine.deck_mut(0).set_position_frames(10_200.0);
            engine.deck_mut(0).set_loop(10_000.0, 10_400.0);
            engage(&mut engine, None);
            let mut rt = RealtimeContext::new();
            let mut buf = vec![0.0f32; 64 * 2];
            for _ in 0..10 {
                engine.render(&mut rt, &mut buf);
            }
            engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
            let at = if playing { 10_040.0 } else { 10_200.0 };
            assert_eq!(engine.deck(0).loop_region(), Some((10_000.0, 10_400.0)));
            assert!(
                (engine.deck(0).position_frames() - at).abs() < 1e-6,
                "at {}",
                engine.deck(0).position_frames()
            );
        }
    }

    #[test]
    fn key_lock_goes_over_with_the_tune_and_each_deck_keeps_its_own() {
        use dub_stretch::StretchBackend::{DubOwn, ResamplerOnly};
        let (mut engine, _handle, _tune, _horn) = quick_scratch_rig();
        let on = (true, DubOwn);
        let off = (false, ResamplerOnly);
        engine.deck_mut(0).set_playing(true);
        for (a, b) in [(on, off), (off, on)] {
            engine.deck_mut(0).set_key_lock_as(a);
            engine.deck_mut(1).set_key_lock_as(b);
            engage(&mut engine, Some(1));
            assert_eq!(engine.deck(1).key_lock(), a, "the tune's");
            engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
            assert_eq!(engine.deck(1).key_lock(), b, "deck B's own");
            assert_eq!(engine.deck(0).key_lock(), a);
        }
        // Switched on deck B, it was switched for the tune.
        engine.deck_mut(0).set_key_lock_as(off);
        engine.deck_mut(1).set_key_lock_as(off);
        engage(&mut engine, Some(1));
        engine.deck_mut(1).set_key_lock_as(on);
        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert_eq!(engine.deck(0).key_lock(), on);
        assert_eq!(engine.deck(1).key_lock(), off);
    }

    /// Deck A on a turntable: it turns at `rate` for `secs`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn turns(engine: &mut Engine, rate: f64, secs: f64) {
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 64 * 2];
        engine.deck_mut(0).set_rate(rate);
        engine.deck_mut(0).set_playing(rate != 0.0);
        for _ in 0..(secs * 750.0) as usize {
            engine.render(&mut rt, &mut buf);
        }
    }

    fn two_turntables() -> (Engine, EngineHandle) {
        let (mut engine, handle, _tune, _horn) = quick_scratch_rig();
        let long = Arc::new(Track::from_interleaved(vec![0.3; 960_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: long,
            gain: 1.0,
        });
        for idx in 0..2 {
            engine.set_deck_control_mode(idx, ControlMode::Timecode);
        }
        engine.tc_display_value[0] = 1.03;
        (engine, handle)
    }

    /// A record that plays and is held for the scratch: the tune goes on on
    /// the other deck, on its own clock, at the pitch the record had.
    #[test]
    fn a_tune_held_for_the_scratch_plays_on_the_other_deck() {
        for scratched in [false, true] {
            let (mut engine, _handle) = two_turntables();
            turns(&mut engine, 1.03, 1.0);
            if scratched {
                // Longer than it may stand, but it does not stand.
                for _ in 0..20 {
                    turns(&mut engine, 0.7, 0.1);
                    turns(&mut engine, 0.0, 0.05);
                    turns(&mut engine, -0.7, 0.1);
                }
            }
            turns(&mut engine, 0.0, 1.5);
            let at = engine.deck(0).position_frames();

            engage(&mut engine, Some(1));

            assert_eq!(engine.control_mode[1], ControlMode::Internal);
            assert!(
                engine.deck(1).is_playing(),
                "scratched {scratched}: it waits"
            );
            assert!((engine.deck(1).rate() - 1.03).abs() < 1e-9);
            turns(&mut engine, 0.0, 1.0);
            let at = at + 48_000.0 * 1.03;
            assert!((engine.deck(1).position_frames() - at).abs() < 1.0);

            engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
            assert!((engine.deck(0).position_frames() - at).abs() < 1.0);
            assert_eq!(engine.control_mode[1], ControlMode::Timecode);
            // Straight back under the sample, it still plays.
            engage(&mut engine, Some(1));
            assert!(engine.deck(1).is_playing());
        }
    }

    /// A deck that is not playing gives the tune as it is, and the other
    /// deck stays under its own record (Daniel, 2026-12-29).
    #[test]
    fn a_tune_that_does_not_play_goes_over_standing() {
        // Stopped, never started, and wound to its place by hand.
        for how in 0..3 {
            let (mut engine, _handle) = two_turntables();
            match how {
                0 => {
                    turns(&mut engine, 1.0, 1.0);
                    turns(&mut engine, 0.0, 2.5);
                }
                1 => {}
                _ => {
                    for rate in [0.8, -0.6, 1.2, -0.3] {
                        turns(&mut engine, rate, 0.3);
                    }
                    turns(&mut engine, 0.0, 0.3);
                }
            }
            let at = engine.deck(0).position_frames();
            engage(&mut engine, Some(1));
            assert_eq!(engine.control_mode[1], ControlMode::Timecode, "how {how}");
            turns(&mut engine, 0.0, 0.5);
            assert!(!engine.deck(1).is_playing(), "how {how}: it started");
            assert!((engine.deck(1).position_frames() - at).abs() < 1e-6);
            // The other deck's record starts it.
            engine.deck_mut(1).set_rate(1.0);
            engine.deck_mut(1).set_playing(true);
            turns(&mut engine, 0.0, 0.5);
            engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
            assert!((engine.deck(0).position_frames() - at - 24_000.0).abs() < 70.0);
            assert!(engine.deck(1).source().is_none(), "it had none");
        }
    }

    /// On INT what is stopped is stopped, and what plays plays.
    #[test]
    fn on_int_a_deck_is_taken_at_its_word() {
        for plays in [false, true] {
            let (mut engine, _handle) = two_turntables();
            turns(&mut engine, 1.0, 1.0);
            engine.set_deck_control_mode(0, ControlMode::Internal);
            engine.deck_mut(0).set_playing(plays);
            engage(&mut engine, Some(1));
            assert_eq!(engine.deck(1).is_playing(), plays);
        }
    }

    /// It ran on the other deck, so it is back in time even when that deck
    /// has got another record meanwhile.
    #[test]
    fn a_held_tune_that_went_on_is_back_in_time() {
        let (mut engine, _handle) = two_turntables();
        turns(&mut engine, 1.03, 1.0);
        turns(&mut engine, 0.0, 0.5);
        let at = engine.deck(0).position_frames();
        engage(&mut engine, Some(1));
        let next = Arc::new(Track::from_interleaved(vec![0.2; 9_600 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: next,
            gain: 1.0,
        });
        turns(&mut engine, 0.0, 1.0);
        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        let off = engine.deck(0).position_frames() - at - 48_000.0 * 1.03;
        assert!(off.abs() < 1.0, "{off} frames off");
    }

    /// Nothing is on it, whatever its platter does.
    #[test]
    fn an_empty_deck_is_free_to_host() {
        let (mut engine, handle, _tune, _horn) = quick_scratch_rig();
        engine.deck_mut(1).set_playing(true);
        assert!(handle.free_to_host(1));
    }

    #[test]
    fn a_deck_lends_the_tune_it_has() {
        let (mut engine, handle, _tune, _horn) = quick_scratch_rig();
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 64 * 2];
        let mut can = |engine: &mut Engine| {
            for _ in 0..4 {
                engine.render(&mut rt, &mut buf);
            }
            handle.has_a_tune_to_lend(0)
        };
        assert!(can(&mut engine), "standing at its start");
        engine.deck_mut(0).set_position_frames(95_600.0);
        engine.deck_mut(0).set_playing(true);
        assert!(can(&mut engine), "nearly over");
        assert!(!can(&mut engine), "it is over");
        engine.deck_mut(0).set_position_frames(5_000.0);
        assert!(can(&mut engine));
        for mode in [ControlMode::Thru, ControlMode::Fx] {
            engine.set_deck_control_mode(0, mode);
            assert!(!can(&mut engine), "{mode:?}: it is not what plays");
        }
    }

    /// Off its end the track is silent, and the deck free, though the record
    /// turns on; before its start it is about to come in.
    #[test]
    fn a_deck_that_has_run_out_is_free_to_host() {
        let (mut engine, handle, _tune, _horn) = quick_scratch_rig();
        let short = Arc::new(Track::from_interleaved(vec![0.2; 640 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: short,
            gain: 1.0,
        });
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 64 * 2];
        engine.deck_mut(1).set_position_frames(-320.0);
        engine.deck_mut(1).set_playing(true);
        engine.render(&mut rt, &mut buf);
        assert!(!handle.free_to_host(1), "in its lead-in");
        for _ in 0..8 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(!handle.free_to_host(1), "playing");
        for _ in 0..20 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(handle.deck_state(1).unwrap().is_playing);
        assert!(handle.free_to_host(1), "run out");
    }

    /// The host had a record cued: it gets it back at its cue, paused,
    /// in its own mode, the moment the tune leaves.
    #[test]
    fn the_host_gets_its_cued_record_back_at_release() {
        let (mut engine, mut handle, tune, _horn) = quick_scratch_rig();
        let cued = Arc::new(Track::from_interleaved(vec![0.2; 96_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: Arc::clone(&cued),
            gain: 0.7,
        });
        engine.deck_mut(1).set_position_frames(3_000.0);
        engine.deck_mut(1).set_playing(false);
        engine.set_deck_control_mode(1, ControlMode::Timecode);
        engine.deck_mut(0).set_playing(true);

        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: Some(1),
            record: None,
        });
        assert!(Arc::ptr_eq(engine.deck(1).source().unwrap(), &tune));
        assert_eq!(engine.control_mode[1], ControlMode::Internal);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 64 * 2];
        for _ in 0..10 {
            engine.render(&mut rt, &mut buf);
        }

        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert!(
            Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune),
            "the tune is back on A"
        );
        assert!(
            Arc::ptr_eq(engine.deck(1).source().unwrap(), &cued),
            "B has its record back"
        );
        assert!(
            (engine.deck(1).position_frames() - 3_000.0).abs() < 1e-9,
            "at its cue"
        );
        assert!(!engine.deck(1).is_playing(), "paused, as it was");
        assert!((engine.deck(1).gain() - 0.7).abs() < 1e-6);
        assert_eq!(
            engine.control_mode[1],
            ControlMode::Timecode,
            "in its own mode"
        );
        // Nothing leaked: the tune's Arc on B went through the trash.
        engine.render(&mut rt, &mut buf);
        engine.render(&mut rt, &mut buf);
        assert!(handle.reclaim() >= 1);
    }

    /// The host plays the tune on its internal clock at the originating
    /// deck's pitch — no record spinning needed there, and the beat does
    /// not move when the tune crosses. Its own mode comes back at
    /// release.
    #[test]
    fn the_host_runs_the_double_internally_at_the_carried_pitch_until_its_next_load() {
        let (mut engine, _handle, tune, _horn) = quick_scratch_rig();
        engine.set_deck_control_mode(1, ControlMode::Timecode);
        // Deck A is under timecode: the platter's instantaneous rate is
        // whatever the last block saw, the smoothed pitch is what the
        // readout shows — and what crosses.
        engine.deck_mut(0).set_rate(1.11);
        engine.tc_display_value[0] = 1.03;
        engine.deck_mut(0).set_playing(true);

        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: Some(1),
            record: None,
        });
        assert_eq!(
            engine.control_mode[1],
            ControlMode::Internal,
            "the host is on its own clock"
        );
        assert!(
            (engine.deck(1).rate() - 1.03).abs() < 1e-9,
            "at A's smoothed pitch, got {}",
            engine.deck(1).rate()
        );
        assert!(engine.deck(1).is_playing());

        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert_eq!(
            engine.control_mode[1],
            ControlMode::Timecode,
            "its own mode is back the moment the tune leaves"
        );
        assert!(
            engine.deck(1).source().is_none(),
            "and it is empty again, as it was"
        );
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune));
    }

    /// A record on THRU is playing whatever its deck's transport says, and
    /// the double took the deck off THRU to host the tune: the record cut
    /// out in the room.
    #[test]
    fn a_deck_on_thru_or_dub_fx_never_hosts() {
        for mode in [ControlMode::Thru, ControlMode::Fx] {
            let (mut engine, handle, _tune, _horn) = quick_scratch_rig();
            let mut rt = RealtimeContext::new();
            let mut buf = vec![0.0f32; 128];
            engine.render(&mut rt, &mut buf);
            assert!(handle.free_to_host(1), "a stopped file deck does");
            engine.set_deck_control_mode(1, mode);
            engine.render(&mut rt, &mut buf);
            assert!(!handle.free_to_host(1), "and the app knows it");
            engine.deck_mut(0).set_playing(true);
            engine.apply_command(Command::DeckQuickScratchEngage {
                deck: 0,
                slot: 2,
                double_to: Some(1),
                record: None,
            });
            assert_eq!(engine.control_mode[1], mode, "still the live record");
            assert!(engine.deck(1).source().is_none());
            assert_eq!(engine.deck(0).quick_scratch_slot(), Some(2));
        }
    }

    /// The press and the release change track, place and level in one go.
    /// Only the last of the three was faded, so the first two cut: a step
    /// of half the full level, on every press.
    #[test]
    fn a_quick_scratch_goes_in_and_out_without_a_click() {
        for double_to in [None, Some(1)] {
            let (mut engine, _handle, _tune, _horn) = quick_scratch_rig();
            engine.deck_mut(0).set_position_frames(10_000.0);
            engine.deck_mut(0).set_playing(true);
            engine.deck_mut(0).quiesce_declick_for_test();
            let mut rt = RealtimeContext::new();
            let mut all = [Vec::new(), Vec::new()];
            for block in 0..40 {
                if block == 10 {
                    engine.apply_command(Command::DeckQuickScratchEngage {
                        deck: 0,
                        slot: 2,
                        double_to,
                        record: None,
                    });
                }
                if block == 25 {
                    engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
                }
                let mut buf = vec![0.0f32; 128 * 4];
                engine.render_routed(&mut rt, &mut buf, 4, &[Some(0), Some(2)]);
                for f in buf.chunks_exact(4) {
                    all[0].push(f[0]);
                    all[1].push(f[2]);
                }
            }
            for (deck, out) in all.iter().enumerate() {
                let (at, step) = out
                    .windows(2)
                    .map(|w| (w[1] - w[0]).abs())
                    .enumerate()
                    .fold((0, 0.0), |m, s| if s.1 > m.1 { s } else { m });
                assert!(
                    step < 0.012,
                    "double {double_to:?}, deck {deck}: a step of {step} at frame {at}"
                );
            }
        }
    }

    /// The host was loaded over mid-scratch: the double is gone, so
    /// release leaves the host with its new record — but its mode still
    /// comes back with that load, since the hosting is over.
    #[test]
    fn a_host_loaded_over_keeps_the_new_record_and_gets_its_mode_back() {
        let (mut engine, _handle, _tune, _horn) = quick_scratch_rig();
        engine.set_deck_control_mode(1, ControlMode::Timecode);
        engine.deck_mut(0).set_playing(true);
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: Some(1),
            record: None,
        });
        assert_eq!(engine.control_mode[1], ControlMode::Internal);
        let next = Arc::new(Track::from_interleaved(vec![0.1; 48_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: Arc::clone(&next),
            gain: 1.0,
        });
        assert_eq!(engine.control_mode[1], ControlMode::Timecode);
        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert!(Arc::ptr_eq(engine.deck(1).source().unwrap(), &next));
    }

    /// The rig case: B on timecode with a silent carrier (needle up),
    /// paused at its cue; A on internal play. Double across, run a few
    /// blocks, release, run a few more — B must be back at its cue,
    /// paused, on timecode, and idle enough for the next press to
    /// double again.
    #[test]
    fn a_timecode_host_with_a_silent_carrier_is_paused_again_after_release() {
        let sr = 48_000.0_f32;
        let block = 64_usize;
        let (mut engine, handle) = Engine::new_with_handle(sr, block);
        // Silent timecode input on deck B: attached, nothing pushed.
        let rb = HeapRb::<f32>::new(block * 4);
        let (_tx, rx) = rb.split();
        engine
            .attach_timecode_input(1, rx, TimecodeInputConfig::default())
            .unwrap();
        let tune = Arc::new(Track::from_interleaved(vec![0.3; 96_000 * 2], 48_000, 2).unwrap());
        let cued = Arc::new(Track::from_interleaved(vec![0.2; 96_000 * 2], 48_000, 2).unwrap());
        let horn = Arc::new(Track::from_interleaved(vec![0.6; 4_800 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 0,
            source: Arc::clone(&tune),
            gain: 1.0,
        });
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: Arc::clone(&cued),
            gain: 1.0,
        });
        engine.apply_command(Command::SamplerLoad {
            slot: 0,
            source: horn,
        });
        engine.set_deck_control_mode(0, ControlMode::Internal);
        engine.set_deck_control_mode(1, ControlMode::Timecode);
        engine.deck_mut(1).set_position_frames(3_000.0);
        engine.deck_mut(1).set_playing(false);

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; block * 2];
        for _ in 0..8 {
            engine.render(&mut rt, &mut buf);
        }
        assert!(engine.deck(0).is_playing());
        assert!(
            !engine.deck(1).is_playing(),
            "B idle under a silent carrier"
        );

        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 0,
            double_to: Some(1),
            record: None,
        });
        for _ in 0..8 {
            engine.render(&mut rt, &mut buf);
        }
        assert_eq!(engine.control_mode[1], ControlMode::Internal);
        assert!(engine.deck(1).is_playing(), "B hosts the tune, playing");

        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        for _ in 0..8 {
            engine.render(&mut rt, &mut buf);
        }
        assert_eq!(engine.control_mode[1], ControlMode::Timecode);
        assert!(Arc::ptr_eq(engine.deck(1).source().unwrap(), &cued));
        assert!(
            !engine.deck(1).is_playing(),
            "B is paused again — not running on its own clock"
        );
        assert!(
            (engine.deck(1).position_frames() - 3_000.0).abs() < 1e-9,
            "at its cue, got {}",
            engine.deck(1).position_frames()
        );
        assert!(
            !handle.deck_state(1).unwrap().is_playing,
            "and the shell would see it idle, so the next press doubles again"
        );
    }

    /// The DJ flipping the host's switch themselves wins over the
    /// pending restore.
    #[test]
    fn the_hosts_own_switch_cancels_the_pending_mode_restore() {
        let (mut engine, _handle, _tune, _horn) = quick_scratch_rig();
        engine.set_deck_control_mode(1, ControlMode::Timecode);
        engine.deck_mut(0).set_playing(true);
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: Some(1),
            record: None,
        });
        engine.set_deck_control_mode(1, ControlMode::Internal);
        assert!(engine.double_host_prior_mode[1].is_none());
        let next = Arc::new(Track::from_interleaved(vec![0.1; 48_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: next,
            gain: 1.0,
        });
        assert_eq!(
            engine.control_mode[1],
            ControlMode::Internal,
            "the DJ's choice stands"
        );
    }

    /// The other deck was loaded over during the scratch: the double is
    /// gone, so release falls back to the ghost clock — still in time.
    #[test]
    fn a_double_that_was_loaded_over_falls_back_to_the_ghost() {
        let (mut engine, _handle, tune, _horn) = quick_scratch_rig();
        engine.deck_mut(0).set_position_frames(10_000.0);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: Some(1),
            record: None,
        });
        let next = Arc::new(Track::from_interleaved(vec![0.1; 48_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: Arc::clone(&next),
            gain: 1.0,
        });
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 64 * 2];
        for _ in 0..10 {
            engine.render(&mut rt, &mut buf);
        }
        engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
        assert!(Arc::ptr_eq(engine.deck(0).source().unwrap(), &tune));
        assert!(
            (engine.deck(0).position_frames() - 10_640.0).abs() < 1e-6,
            "ghost: 640 frames on, got {}",
            engine.deck(0).position_frames()
        );
        assert!(
            Arc::ptr_eq(engine.deck(1).source().unwrap(), &next),
            "B keeps its new track"
        );
    }

    /// No double when the shell does not ask for one (the other deck
    /// was playing) — the tune ghosts underneath as before.
    #[test]
    fn without_a_double_the_other_deck_is_untouched() {
        let (mut engine, _handle, _tune, _horn) = quick_scratch_rig();
        let other = Arc::new(Track::from_interleaved(vec![0.2; 48_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: Arc::clone(&other),
            gain: 1.0,
        });
        engine.deck_mut(0).set_playing(true);
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: None,
            record: None,
        });
        assert!(Arc::ptr_eq(engine.deck(1).source().unwrap(), &other));
    }

    /// Doubling onto a deck that is itself mid-scratch drops that park
    /// (through the trash), the same as a load over it would.
    #[test]
    fn doubling_onto_a_scratching_deck_abandons_its_park() {
        let (mut engine, mut handle, _tune, _horn) = quick_scratch_rig();
        let b_tune = Arc::new(Track::from_interleaved(vec![0.2; 48_000 * 2], 48_000, 2).unwrap());
        engine.apply_command(Command::DeckLoad {
            idx: 1,
            source: Arc::clone(&b_tune),
            gain: 1.0,
        });
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 1,
            slot: 2,
            double_to: None,
            record: None,
        });
        assert_eq!(engine.deck(1).quick_scratch_slot(), Some(2));

        engine.deck_mut(0).set_playing(true);
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: Some(1),
            record: None,
        });
        assert_eq!(
            engine.deck(1).quick_scratch_slot(),
            None,
            "B's park is gone"
        );
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 4_096 * 2];
        engine.render(&mut rt, &mut buf);
        engine.render(&mut rt, &mut buf);
        assert!(
            handle.reclaim() >= 1,
            "B's parked tune came back through the trash"
        );
    }

    #[test]
    fn a_doubled_quick_scratch_is_alloc_free() {
        let (mut engine, _handle, _tune, _horn) = quick_scratch_rig();
        engine.deck_mut(0).set_playing(true);
        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 128];
        engine.render(&mut rt, &mut buf);
        assert_no_alloc::assert_no_alloc(|| {
            engine.apply_command(Command::DeckQuickScratchEngage {
                deck: 0,
                slot: 2,
                double_to: Some(1),
                record: None,
            });
            engine.render(&mut rt, &mut buf);
            engine.apply_command(Command::DeckQuickScratchRelease { deck: 0 });
            engine.render(&mut rt, &mut buf);
        });
    }

    /// The header prints where the parked tune is; under slip it moves.
    #[test]
    fn the_parked_position_is_published_and_moves_under_slip() {
        let (mut engine, handle, _tune, _horn) = quick_scratch_rig();
        engine.deck_mut(0).set_position_frames(48_000.0);
        engine.deck_mut(0).set_playing(true);
        engine.deck_mut(0).quiesce_declick_for_test();
        engine.apply_command(Command::DeckQuickScratchEngage {
            deck: 0,
            slot: 2,
            double_to: None,
            record: None,
        });
        let shared = handle.deck_shared(0).unwrap();
        assert_eq!(shared.load_quick_scratch_slot(), Some(2));
        assert!((shared.load_quick_scratch_parked_secs() - 1.0).abs() < 1e-9);

        let mut rt = RealtimeContext::new();
        let mut buf = vec![0.0f32; 4_800 * 2];
        engine.render(&mut rt, &mut buf);
        assert!((shared.load_quick_scratch_parked_secs() - 1.1).abs() < 1e-9);
    }
}

#[cfg(test)]
mod siren_bank_tests {
    //! What the bank sounds like through the deck bus, as a fence:
    //! their level and how promptly they report idle. Both were wrong
    //! once — two chip shots sat ten dB over the others, and the
    //! Sine voice reported "sounding" for two silent seconds after its
    //! release, which the meter faithfully drew as a needle that would
    //! not fall.

    use super::*;
    use crate::realtime::RealtimeContext;

    /// The bank's common level: 3 dB under the −14 LUFS track target the
    /// sampler's auto-gain and the HK628's output trim aim at
    /// (`SIREN_BUS_TRIM`).
    const TARGET_LUFS: f64 = -17.0;
    /// The snare's: 2 dB over the tones, the balance Daniel picked the three
    /// drums at. A hit is over before the ear has finished adding it up.
    const SNARE_LUFS: f64 = -15.0;

    struct Rendered {
        lufs: f64,
        /// Seconds until the output last exceeded −60 dBFS.
        audible_until: f32,
        /// Seconds until `siren_state` returned to 0.
        idle_at: f32,
    }

    /// Key `id` pressed, and let go after a second and a half. The snare is
    /// measured with its room where the knob was voiced (55 %), and by its
    /// first 400 ms, one loudness block: averaged over the tail, a hit reads
    /// quieter the longer it rings.
    fn render_shot(id: usize, snare: u8) -> Rendered {
        const SR: u32 = 48_000;
        #[allow(clippy::cast_precision_loss)]
        let sr = SR as f32;
        let (mut engine, mut handle) = Engine::new_with_handle(sr, 64);
        let mut rt = RealtimeContext::new();
        let mut out = vec![0.0_f32; 256 * 2];
        handle.set_siren_snare(snare).unwrap();
        handle.deck(0).set_siren_snare_dub(0.55).unwrap();
        handle
            .deck(0)
            .fire_siren_preset(u8::try_from(id).unwrap(), 0)
            .unwrap();
        let mut all: Vec<f32> = Vec::new();
        let mut idle_block: Option<usize> = None;
        let blocks = SR as usize * 8 / 256;
        for b in 0..blocks {
            if b == SR as usize * 3 / 2 / 256 {
                let id = u8::try_from(id).unwrap();
                handle.deck(0).let_go_siren(id).unwrap();
            }
            out.fill(0.0);
            engine.render(&mut rt, &mut out);
            all.extend_from_slice(&out);
            if idle_block.is_none() && b > 2 && engine.deck(0).load_siren_state() == 0 {
                idle_block = Some(b);
            }
        }
        #[allow(clippy::cast_precision_loss)]
        let audible_until = all
            .iter()
            .rposition(|s| s.abs() > 0.001)
            .map_or(0.0, |i| i as f32 / 2.0 / sr);
        #[allow(clippy::cast_precision_loss)]
        let idle_at = idle_block.map_or(f32::INFINITY, |b| b as f32 * 256.0 / sr);
        let heard = if SIREN_BANK[id].voice == SirenVoiceId::Snare {
            &all[..19_200 * 2]
        } else {
            &all[..]
        };
        let lufs = dub_dsp::measure_clip_loudness(heard, SR, 2)
            .lufs_i
            .expect("a shot is loud enough to measure");
        Rendered {
            lufs,
            audible_until,
            idle_at,
        }
    }

    #[test]
    fn siren_bank_shots_are_level_matched() {
        for (id, shot) in SIREN_BANK.iter().enumerate() {
            let (drums, target) = if shot.voice == SirenVoiceId::Snare {
                (0..3, SNARE_LUFS)
            } else {
                (1..2, TARGET_LUFS)
            };
            for snare in drums {
                let lufs = render_shot(id, snare).lufs;
                assert!(
                    (lufs - target).abs() <= 1.0,
                    "{} ({snare}) measures {lufs:.1} LUFS, target {target} ± 1",
                    shot.name
                );
            }
        }
    }

    #[test]
    fn siren_bank_shots_report_idle_as_soon_as_they_are_quiet() {
        for (id, shot) in SIREN_BANK.iter().enumerate() {
            let r = render_shot(id, 1);
            assert!(r.idle_at.is_finite(), "{} never reported idle", shot.name);
            let lag = r.idle_at - r.audible_until;
            assert!(
                lag <= 0.3,
                "{} stayed 'sounding' {lag:.2} s after it went quiet",
                shot.name
            );
        }
    }
}
