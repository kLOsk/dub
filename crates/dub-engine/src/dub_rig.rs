//! The DUB FX rig: what a deck becomes when it is switched to DUB FX.
//!
//! One turntable plays the records; the deck beside it is a table of
//! effects. Four boxes, wired the way a dub desk is:
//!
//! ```text
//!  record ─► BASS BIN ─► SEASICK ─┬──────────────────────► its own channel
//!                                 │ TRIM
//!  siren, samples ────────────────┼─┬────────────────────► the FX channel
//!                                 ├─┴─► Round Trip ─┬────►       ″
//!                                 └───► THUNDER TANK◄┴───►       ″
//! ```
//!
//! The filter and the phaser sit *in* the record's path, because taking the
//! bass out of a tune means the tune loses it. The echo and the springs are
//! fed from it and come back alone on the FX channel, so the mixer has the
//! tune on one fader and the dub on the other. Their switches cut what goes
//! in, never what is ringing.
//!
//! ## What goes in
//!
//! [`RigSource::Record`] is the other deck, inside Dub, whatever it plays:
//! a file under timecode or a real record on THRU. [`RigSource::Send`] is
//! the FX deck's own input, patched from the mixer's send; the mixer already
//! has that sound, so it is not played back at it unless one of the two
//! path boxes is in, which would otherwise do nothing to be heard.
//! [`RigSource::Mic`] is the same input with a microphone in it, heard as it
//! is too.
//!
//! ## The record swap
//!
//! One press of CHANGE waits for the record's next beat, holds the last one
//! in the echo and mutes the record, a hair before that beat falls. Once the
//! old record is off, by the needle or by another track loaded, its channel
//! opens again: the DJ has the fader down and cues the next one in the
//! headphones, on the mixer, as many as they like (Daniel, 2026-12-25).
//! Nothing of that reaches the echo or the springs. A second press feeds
//! them again and lets the loop die away under the new tune.
//!
//! The mute is the rig's: leaving DUB FX fades the record back in, so a
//! deck is never left silent by a box that is no longer there.
//!
//! Everything here runs on the audio thread: no allocation, no locks.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering};

use dub_dsp::{BassBin, RoundTrip, Seasick, SpringReverb};

use crate::timecode::{PassthroughLevel, TimecodeInput};

/// Frames handled at a time.
const CHUNK: usize = 256;

/// The record's mute and the send's way through: 5 ms, like every switch.
const FADE_SECS: f32 = 0.005;

/// The swap is over this long before the beat it waited for: the loop is up
/// before its first kick and the record gone before its next.
const BEFORE_THE_BEAT_SECS: f64 = 0.006;

/// A press this close behind a beat means that beat, as a part of one: a
/// hand is late by tens of milliseconds, and the next beat is far away.
const LATE_BEATS: f64 = 0.125;

/// The old record counts as off once its channel has been this far under the
/// tune, or under [`OFF_LEVEL`], for [`OFF_SECS`]. On three real sides that
/// never happens inside the music; with the needle up they are 50 dB down
/// and more, and a run-out groove is not quiet enough.
const OFF_UNDER_THE_TUNE: f32 = 2.5e-4;
/// −55 dBFS, as a mean square: a tune that was hardly there.
const OFF_LEVEL: f32 = 3.2e-6;
const OFF_SECS: f32 = 1.0;
/// Levels are read over this long, and the tune's over [`TUNE_SECS`].
const LISTEN_SECS: f32 = 0.05;
const TUNE_SECS: f32 = 3.0;

/// The FX channel's limiter: a howling echo gets no louder than this.
const LIMIT_KNEE: f32 = 0.8;
const LIMIT_CEILING: f32 = 0.98;

/// What the rig works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum RigSource {
    /// The deck beside it, inside Dub.
    #[default]
    Record = 0,
    /// The mixer's send, on the FX deck's own input.
    Send = 1,
    /// A microphone on that input, summed to both sides.
    Mic = 2,
}

/// A box with a switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RigBox {
    /// In or out of the record's path.
    BassBin = 0,
    /// In or out of the record's path.
    Seasick = 1,
    /// Fed or not; its tail rings on.
    ThunderTank = 2,
    /// Fed or not; its repeats ring on.
    RoundTrip = 3,
}

/// One thing a hand does to the rig.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RigMove {
    /// What goes in.
    Source(RigSource),
    /// A box's switch.
    Switch {
        /// Whose switch.
        of: RigBox,
        /// In, or fed.
        on: bool,
    },
    /// The filter: click `step` (0..=10), taking the bass out or the top.
    BassBin {
        /// Click of [`dub_dsp::BASS_BIN_STEPS`].
        step: u8,
        /// Take the top out instead of the bass.
        tops_out: bool,
    },
    /// The phaser. `speed_hz` is turns of the first wheel per second, the
    /// rest 0..1.
    Seasick {
        /// Turns per second.
        speed_hz: f32,
        /// How much of the sweep.
        depth: f32,
        /// Resonance.
        again: f32,
        /// How deep the notches cut.
        mix: f32,
    },
    /// The springs, all 0..1.
    Tank {
        /// Length of the tail.
        long: f32,
        /// Dark to bright.
        bright: f32,
        /// Level.
        wet: f32,
    },
    /// Hit the tank, 0..1. It thunders whether or not it is fed.
    HitTank {
        /// How hard.
        level: f32,
    },
    /// The tape echo's knobs; see [`RoundTrip`].
    RoundTrip {
        /// Heads up: ½, ¾ and 1 beat.
        heads: [bool; 3],
        /// −1..1, 0 on the beat.
        time: f32,
        /// 0..1, feeding itself past [`dub_dsp::AGAIN_EDGE`].
        again: f32,
        /// 0..1.
        wet: f32,
        /// 0..1.
        wobble: f32,
    },
    /// The length of a beat, in seconds.
    Beat {
        /// As the room hears it.
        secs: f64,
    },
    /// The echo's HOLD.
    Hold(bool),
    /// CHANGE RECORD was pressed. The other deck's beat line, in its track's
    /// frames, for the press that ends a tune; NaN when nothing is known.
    Change {
        /// Any beat of the track.
        beat: f64,
        /// Frames between beats there.
        period: f64,
    },
}

/// Where the record swap is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum RigChange {
    /// The record plays.
    #[default]
    Playing = 0,
    /// Pressed; waiting for the beat.
    Waiting = 1,
    /// The echo holds the room and the old record is silent.
    Holding = 2,
    /// The echo holds the room, the old record is off and its channel is
    /// open for the next one to be cued.
    Cueing = 3,
}

/// What the screen reads of the rig, written once a block.
#[derive(Debug, Default)]
pub struct RigShared {
    change: AtomicU8,
    held: AtomicBool,
    echo_level: AtomicU32,
    tank_level: AtomicU32,
    wheels: [AtomicU32; 2],
    loop_secs: AtomicU32,
}

/// [`RigShared`], read.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RigSnapshot {
    /// Where the record swap is.
    pub change: RigChange,
    /// Whether the echo is held, by HOLD or by the swap.
    pub held: bool,
    /// The echo's level (RMS).
    pub echo_level: f32,
    /// The springs' level (RMS).
    pub tank_level: f32,
    /// Where the phaser's two wheels are, in turns.
    pub wheels: [f32; 2],
    /// How long the echo's loop is, in seconds.
    pub loop_secs: f32,
}

impl RigShared {
    /// The latest block's state.
    #[must_use]
    pub fn load(&self) -> RigSnapshot {
        let f = |a: &AtomicU32| f32::from_bits(a.load(Ordering::Relaxed));
        RigSnapshot {
            change: match self.change.load(Ordering::Relaxed) {
                1 => RigChange::Waiting,
                2 => RigChange::Holding,
                3 => RigChange::Cueing,
                _ => RigChange::Playing,
            },
            held: self.held.load(Ordering::Relaxed),
            echo_level: f(&self.echo_level),
            tank_level: f(&self.tank_level),
            wheels: [f(&self.wheels[0]), f(&self.wheels[1])],
            loop_secs: f(&self.loop_secs),
        }
    }
}

/// Where the rig reads and writes this block.
pub(crate) struct Patch<'a> {
    pub(crate) out: &'a mut [f32],
    pub(crate) stride: usize,
    /// First channel of the record's pair, when there is a record deck.
    pub(crate) record: Option<usize>,
    /// First channel of the FX pair, already carrying siren and samples.
    pub(crate) fx: usize,
    /// The FX deck's own input.
    pub(crate) input: Option<&'a TimecodeInput>,
    /// TRIM: the level into the effects, linear.
    pub(crate) trim: f32,
    /// The record deck's playhead and speed at the block's start, in track
    /// frames and track frames per frame, while it plays a track.
    pub(crate) head: Option<(f64, f64)>,
}

#[derive(Debug, Clone, Copy)]
enum Change {
    Playing,
    Pressed { beat: f64, period: f64 },
    Waiting { frames: u32 },
    Holding,
    Cueing,
}

/// Listens to the record's channel, before the mute, for the needle going up.
#[derive(Debug)]
struct Needle {
    window: usize,
    glide: f32,
    sum: f32,
    frames: usize,
    /// The tune's level, as a mean square.
    tune: f32,
    /// Windows in a row the channel has been as good as empty.
    quiet: u32,
}

impl Needle {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn new(sample_rate: f32) -> Self {
        Self {
            window: (LISTEN_SECS * sample_rate).max(1.0) as usize,
            glide: 1.0 - (-LISTEN_SECS / TUNE_SECS).exp(),
            sum: 0.0,
            frames: 0,
            tune: 0.0,
            quiet: 0,
        }
    }

    /// One chunk of the channel. With `on` the tune is playing and its level
    /// is learned; without, the answer is whether it is off.
    #[allow(clippy::cast_precision_loss)]
    fn is_off(&mut self, out: &[f32], stride: usize, record: usize, on: bool) -> bool {
        for f in out.chunks_exact(stride) {
            self.sum += 0.5 * (f[record] * f[record] + f[record + 1] * f[record + 1]);
        }
        self.frames += out.len() / stride;
        if self.frames >= self.window {
            let level = self.sum / self.frames as f32;
            self.sum = 0.0;
            self.frames = 0;
            if on {
                self.tune += (level - self.tune) * self.glide;
                self.quiet = 0;
            } else if level < (self.tune * OFF_UNDER_THE_TUNE).max(OFF_LEVEL) {
                self.quiet += 1;
            } else {
                self.quiet = 0;
            }
        }
        self.quiet as f32 * LISTEN_SECS >= OFF_SECS
    }
}

/// The four boxes and their wiring.
#[derive(Debug)]
pub(crate) struct DubRig {
    sample_rate: f32,
    source: RigSource,
    bass_bin: BassBin,
    seasick: Seasick,
    tank: SpringReverb,
    tape: RoundTrip,
    /// The two path boxes' switches: with one in, the send is heard.
    in_path: [bool; 2],
    tank_fed: Ramp,
    change: Change,
    /// The record's way to its own channel: 1 heard, 0 muted.
    record_heard: Ramp,
    /// The record's way into the echo and the springs: shut while it is
    /// changed.
    record_fed: Ramp,
    needle: Needle,
    /// The input's way to the FX channel.
    input_heard: Ramp,
    tank_level: f32,
    level_glide: f32,
    bus: Box<[f32]>,
    strip: Box<[f32]>,
}

/// A straight fade between 0 and 1.
#[derive(Debug, Clone, Copy)]
struct Ramp {
    at: f32,
    to: f32,
    step: f32,
}

impl Ramp {
    fn new(at: f32, sample_rate: f32) -> Self {
        Self {
            at,
            to: at,
            step: 1.0 / (FADE_SECS * sample_rate).max(1.0),
        }
    }

    #[inline]
    fn next(&mut self) -> f32 {
        self.at += (self.to - self.at).clamp(-self.step, self.step);
        self.at
    }
}

impl DubRig {
    /// The rig for `sample_rate`, every box out. Allocates.
    pub(crate) fn new(sample_rate: f32) -> Self {
        let mut tank = SpringReverb::new(sample_rate);
        tank.set_decay(0.8);
        tank.set_tone(0.5);
        tank.set_wet(0.5);
        Self {
            sample_rate,
            source: RigSource::Record,
            bass_bin: BassBin::new(sample_rate),
            seasick: Seasick::new(sample_rate),
            tank,
            tape: RoundTrip::new(sample_rate),
            in_path: [false; 2],
            tank_fed: Ramp::new(0.0, sample_rate),
            change: Change::Playing,
            record_heard: Ramp::new(1.0, sample_rate),
            record_fed: Ramp::new(1.0, sample_rate),
            needle: Needle::new(sample_rate),
            input_heard: Ramp::new(0.0, sample_rate),
            tank_level: 0.0,
            level_glide: 1.0 - (-1.0 / (0.15 * sample_rate)).exp(),
            bus: vec![0.0; CHUNK * 2].into_boxed_slice(),
            strip: vec![0.0; CHUNK].into_boxed_slice(),
        }
    }

    /// A deck has just become DUB FX: clean tape, still springs.
    pub(crate) fn switch_on(&mut self) {
        self.tape.set_hold(false);
        self.tape.clear();
        self.tank.reset();
        self.let_in();
    }

    /// The deck is something else again. The record comes back, see
    /// [`Self::bring_back`].
    pub(crate) fn switch_off(&mut self) {
        self.let_in();
    }

    /// The record plays, to the room and into the boxes.
    fn let_in(&mut self) {
        self.change = Change::Playing;
        self.record_heard.to = 1.0;
        self.record_fed.to = 1.0;
    }

    /// The old record is off: its channel is the next one's now, still kept
    /// from the echo and the springs.
    pub(crate) fn next_record(&mut self) {
        if matches!(self.change, Change::Holding) {
            self.change = Change::Cueing;
            self.record_heard.to = 1.0;
        }
    }

    /// Fade the record deck's pair back in after a swap the rig did not get
    /// to finish. Nothing to do once it is up.
    pub(crate) fn bring_back(&mut self, out: &mut [f32], stride: usize, record: usize) {
        if self.record_heard.at >= 1.0 {
            return;
        }
        for frame in out.chunks_exact_mut(stride) {
            let heard = self.record_heard.next();
            frame[record] *= heard;
            frame[record + 1] *= heard;
        }
    }

    /// Do what a hand did.
    pub(crate) fn apply(&mut self, m: RigMove) {
        match m {
            RigMove::Source(s) => self.source = s,
            RigMove::Switch { of, on } => match of {
                RigBox::BassBin => {
                    self.bass_bin.set_in(on);
                    self.in_path[0] = on;
                }
                RigBox::Seasick => {
                    self.seasick.set_in(on);
                    self.in_path[1] = on;
                }
                RigBox::ThunderTank => self.tank_fed.to = f32::from(u8::from(on)),
                RigBox::RoundTrip => self.tape.set_feed(on),
            },
            RigMove::BassBin { step, tops_out } => {
                self.bass_bin.set_step(usize::from(step));
                self.bass_bin.set_tops_out(tops_out);
            }
            RigMove::Seasick {
                speed_hz,
                depth,
                again,
                mix,
            } => {
                self.seasick.set_speed(speed_hz);
                self.seasick.set_depth(depth);
                self.seasick.set_again(again);
                self.seasick.set_mix(mix);
            }
            RigMove::Tank { long, bright, wet } => {
                self.tank.set_decay(0.55 + 0.41 * long.clamp(0.0, 1.0));
                self.tank.set_tone(bright);
                self.tank.set_wet(wet);
            }
            RigMove::HitTank { level } => self.tank.kick(level),
            RigMove::RoundTrip {
                heads,
                time,
                again,
                wet,
                wobble,
            } => {
                self.tape.set_heads(heads);
                self.tape.set_time(time);
                self.tape.set_again(again);
                self.tape.set_wet(wet);
                self.tape.set_wobble(wobble);
            }
            RigMove::Beat { secs } => self.tape.set_beat_secs(secs),
            RigMove::Hold(on) => {
                // The swap has the loop; HOLD is lit through it and is not
                // what lets it go.
                if !matches!(self.change, Change::Holding | Change::Cueing) {
                    self.tape.set_hold(on);
                }
            }
            RigMove::Change { beat, period } => self.press_change(beat, period),
        }
    }

    fn press_change(&mut self, beat: f64, period: f64) {
        match self.change {
            Change::Playing => self.change = Change::Pressed { beat, period },
            Change::Pressed { .. } | Change::Waiting { .. } => self.change = Change::Playing,
            Change::Holding | Change::Cueing => {
                self.tape.set_feed(false);
                self.tape.let_go();
                self.let_in();
            }
        }
    }

    /// Frames from the block's start to the beat a press meant.
    fn frames_to_the_beat(&mut self, head: Option<(f64, f64)>, beat: f64, period: f64) -> u32 {
        let Some((pos, speed)) = head else { return 0 };
        let known = beat.is_finite() && period.is_finite() && period > 0.0;
        if !known || speed < 1e-3 {
            return 0;
        }
        self.tape
            .set_beat_secs(period / speed / f64::from(self.sample_rate));
        let next = beat + ((pos - beat) / period).ceil() * period;
        let left = next - pos;
        if (period - left) < period * LATE_BEATS {
            return 0;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let frames = (left / speed - BEFORE_THE_BEAT_SECS * f64::from(self.sample_rate))
            .min(f64::from(self.sample_rate) * 4.0) as u32;
        frames
    }

    /// One block through the rig. `heard` gets what the echo's strip draws:
    /// everything the FX channel plays but the input. Returns the level of
    /// what went in, after TRIM.
    pub(crate) fn run(
        &mut self,
        patch: Patch<'_>,
        mut heard: impl FnMut(&[f32]),
    ) -> PassthroughLevel {
        let Patch {
            out,
            stride,
            record,
            fx,
            input,
            trim,
            head,
        } = patch;
        if let Change::Pressed { beat, period } = self.change {
            self.change = Change::Waiting {
                frames: self.frames_to_the_beat(head, beat, period),
            };
        }
        self.input_heard.to = match self.source {
            RigSource::Record => 0.0,
            RigSource::Send => f32::from(u8::from(self.in_path != [false; 2])),
            RigSource::Mic => 1.0,
        };

        let mut level = PassthroughLevel::default();
        for (k, chunk) in out.chunks_mut(CHUNK * stride).enumerate() {
            let frames = chunk.len() / stride;
            if let Some(r) = record {
                let on = !matches!(self.change, Change::Holding);
                if self.needle.is_off(chunk, stride, r, on) {
                    self.next_record();
                }
            }
            if self.source == RigSource::Record {
                self.bus[..frames * 2].fill(0.0);
                if let Some(r) = record {
                    self.bass_bin.process_block(chunk, stride, r);
                    self.seasick.process_block(chunk, stride, r);
                    for (b, frame) in self.bus.chunks_exact_mut(2).zip(chunk.chunks_exact(stride)) {
                        b[0] = frame[r] * trim;
                        b[1] = frame[r + 1] * trim;
                    }
                }
            } else {
                let bus = &mut self.bus[..frames * 2];
                match input {
                    Some(i) => {
                        i.passthrough_into(bus, k * CHUNK, trim, self.source == RigSource::Mic);
                    }
                    None => bus.fill(0.0),
                }
                self.bass_bin.process_block(bus, 2, 0);
                self.seasick.process_block(bus, 2, 0);
            }

            for (f, frame) in chunk.chunks_exact_mut(stride).enumerate() {
                let fed = self.record_fed.next();
                let fed = if self.source == RigSource::Record {
                    fed
                } else {
                    1.0
                };
                let input = [self.bus[f * 2] * fed, self.bus[f * 2 + 1] * fed];
                level.feed(input);
                self.frame(frame, f, record, fx, input);
            }
            heard(&self.strip[..frames]);
        }
        level
    }

    #[inline]
    fn frame(
        &mut self,
        frame: &mut [f32],
        at: usize,
        record: Option<usize>,
        fx: usize,
        input: [f32; 2],
    ) {
        if let Change::Waiting { frames } = self.change {
            self.change = if frames == 0 {
                self.record_heard.to = 0.0;
                self.record_fed.to = 0.0;
                self.tape.catch_last();
                Change::Holding
            } else {
                Change::Waiting { frames: frames - 1 }
            };
        }

        let played_on = 0.5 * (frame[fx] + frame[fx + 1]);
        let tune = record.map_or(0.0, |r| 0.5 * (frame[r] + frame[r + 1]));
        let sent = 0.5 * (input[0] + input[1]) + played_on;
        let echo = self.tape.tick(sent, tune);
        let springs = self.tank.tick((sent + echo) * self.tank_fed.next());
        self.tank_level += (springs * springs - self.tank_level) * self.level_glide;

        self.strip[at] = played_on + echo + springs;
        let through = self.input_heard.next();
        for (ch, x) in input.into_iter().enumerate() {
            let y = &mut frame[fx + ch];
            *y = limit(*y + x * through + echo + springs);
        }
        if let Some(r) = record {
            let heard = self.record_heard.next();
            frame[r] *= heard;
            frame[r + 1] *= heard;
        }
    }

    /// Tell the screen.
    pub(crate) fn publish(&self, to: &RigShared) {
        let put = |a: &AtomicU32, v: f32| a.store(v.to_bits(), Ordering::Relaxed);
        let change = match self.change {
            Change::Playing => RigChange::Playing,
            Change::Pressed { .. } | Change::Waiting { .. } => RigChange::Waiting,
            Change::Holding => RigChange::Holding,
            Change::Cueing => RigChange::Cueing,
        };
        to.change.store(change as u8, Ordering::Relaxed);
        to.held.store(self.tape.is_held(), Ordering::Relaxed);
        put(&to.echo_level, self.tape.level());
        put(&to.tank_level, self.tank_level.sqrt());
        #[allow(clippy::cast_possible_truncation)]
        {
            let [a, b] = self.seasick.wheels();
            put(&to.wheels[0], a as f32);
            put(&to.wheels[1], b as f32);
            put(&to.loop_secs, self.tape.loop_secs() as f32);
        }
    }
}

/// Untouched below the knee, bending to a ceiling it never passes.
#[inline]
fn limit(x: f32) -> f32 {
    let a = x.abs();
    if a <= LIMIT_KNEE {
        return x;
    }
    let range = LIMIT_CEILING - LIMIT_KNEE;
    let y = ((a - LIMIT_KNEE) / range).min(3.0);
    let bent = y * (27.0 + y * y) / (27.0 + 9.0 * y * y);
    (LIMIT_KNEE + range * bent).copysign(x)
}
