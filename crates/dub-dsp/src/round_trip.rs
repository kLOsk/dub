//! **Round Trip** — the tape echo, and the box the record swap hangs on.
//!
//! A loop of tape runs past one record head and three playback heads. The
//! heads stand half a beat, three quarters and a whole beat down the tape,
//! because the motor's speed is set from the record's tempo: whatever heads
//! are up, the repeats land with the tune. TIME bends the motor away from
//! that and back, and like any motor it takes a moment, so the echoes on the
//! tape slide in pitch.
//!
//! ## The loop
//!
//! What comes off the longest head goes round again at the level AGAIN sets.
//! Every pass loses some top and some bottom and is squeezed a little by the
//! tape, so repeats get darker and thinner as they die. The loop's response
//! is normalised to a peak of exactly one, which puts the edge of running
//! away at one place on the knob ([`AGAIN_EDGE`]): under it every echo dies,
//! past it the tape feeds itself and howls until it is turned back. The tape
//! can only hold so much, so the howl has a ceiling.
//!
//! ## HOLD and the record swap
//!
//! A held loop is copied, not re-recorded: no filter, no gain, whole samples
//! from the head to the tape. It is the same after a minute as after a beat,
//! and it takes nothing new in. The copy fades in over the live signal, so
//! there is no seam where the loop closes.
//!
//! [`RoundTrip::catch_last`] is HOLD for a swap. The echo may have been
//! switched off until that moment, so a second tape always keeps what the
//! switch kept off the first; the two together are the tune as it was
//! heard, and the last beat of it is what goes round.
//! [`RoundTrip::let_go`] ends it: the loop goes back to being an echo and
//! dies in a few repeats, whatever AGAIN says.
//!
//! ## Reading between samples
//!
//! The heads read with a four-point curve rather than [`crate::sinc`]: all
//! they read goes through the tape's own 6 kHz roll-off, which is where the
//! curve still agrees with it to a tenth of a decibel. The held loop reads
//! on whole samples and is exact.
//!
//! ## Real-time safety
//!
//! Both tapes are allocated in [`RoundTrip::new`]. Clearing them is one
//! store: `filled` says how much of the tape counts. Everything else is
//! arithmetic.

use crate::glide::{knob_glide_coeff, Glide, Switch};
use crate::seasick::wave;

/// The heads, as parts of a beat.
pub const HEADS: [f64; 3] = [0.5, 0.75, 1.0];

/// Where AGAIN's red zone starts: the loop feeds itself from here.
pub const AGAIN_EDGE: f32 = 0.8;

/// Longest the last head can be from the record head, in seconds: a beat at
/// 50 BPM with the motor at half speed.
const TAPE_SECS: f32 = 2.4;
const SHORTEST_BEAT_SECS: f64 = 0.1;

/// The motor: how quickly it answers, and the most it can bend the tape
/// against the heads (0.7 is a fifth up or most of two octaves down).
const MOTOR_SECS: f64 = 0.07;
const MOTOR_MAX_BEND: f64 = 0.7;

/// What a pass takes off: the roll-off's corner and Q, and the bass cut.
const TOP_HZ: f32 = 6_200.0;
const TOP_Q: f32 = 0.62;
const BOTTOM_HZ: f32 = 90.0;
/// The bass cut on the way out: the loop thins as it goes round, but a held
/// one has to carry the room by itself and keeps its weight.
const OUT_BOTTOM_HZ: f32 = 40.0;

/// How hot the tape takes a level before it bends, and how lopsided it is
/// about it (the second harmonic that makes tape sound warm).
const TAPE_HEADROOM: f32 = 1.25;
const TAPE_BIAS: f32 = 0.09;

/// WOBBLE at full: how far the wow, the flutter and the drift move the
/// heads, in seconds. The wow bends the pitch 1.2 %, the flutter 0.5 %.
const WOW: (f64, f32) = (0.55, 0.0035);
const FLUTTER: (f64, f32) = (6.1, 0.000_13);
const DRIFT_SECS: f32 = 0.0012;

/// The fade between the live tape and the held copy.
const HOLD_FADE_SECS: f32 = 0.010;

/// Most of itself the loop keeps while it is let go: gone in six repeats.
const DYING: f32 = 0.5;
/// Where a dying loop counts as dead (−60 dB).
const DEAD: f32 = 1e-3;

/// What the loop is doing about the record swap.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ride {
    /// An echo like any other.
    Free,
    /// Holding what it caught; the longest head alone is heard.
    Caught,
    /// Let go, dying away under the next tune.
    Dying,
}

/// The tape's tone for one pass: a two-pole roll-off and a one-pole bass
/// cut, scaled so its loudest frequency passes at exactly one.
#[derive(Debug, Clone, Copy)]
struct Pass {
    a1: f32,
    a2: f32,
    a3: f32,
    floor: f32,
    level: f32,
    ic1: f32,
    ic2: f32,
    low: f32,
}

impl Pass {
    fn new(bottom_hz: f32, sample_rate: f32) -> Self {
        let g = (std::f32::consts::PI * TOP_HZ.min(sample_rate * 0.4) / sample_rate).tan();
        let a1 = 1.0 / (1.0 + g * (g + 1.0 / TOP_Q));
        let mut pass = Self {
            a1,
            a2: g * a1,
            a3: g * g * a1,
            floor: 1.0 - (-std::f32::consts::TAU * bottom_hz / sample_rate).exp(),
            level: 1.0,
            ic1: 0.0,
            ic2: 0.0,
            low: 0.0,
        };
        pass.level = 1.0 / pass.loudest(sample_rate);
        pass
    }

    /// The most any frequency gains in one pass. Worked out, not measured:
    /// an engine builds two of these on the thread that opens the window.
    fn loudest(self, sample_rate: f32) -> f32 {
        // `next`'s first two poles are s = tan(ω/2) / g through the bilinear
        // transform; the bass cut is (1 − f)(1 − z⁻¹) / (1 − (1 − f) z⁻¹).
        let g = f64::from(self.a2 / self.a1);
        let damping = (1.0 / f64::from(self.a1) - 1.0) / g - g;
        let keep = 1.0 - f64::from(self.floor);
        let gain = |hz: f64| {
            let half = std::f64::consts::PI * hz / f64::from(sample_rate);
            let w = half.tan() / g;
            let top = 1.0 / (1.0 - w * w).hypot(damping * w);
            let cos = (2.0 * half).cos();
            let cut = (2.0 - 2.0 * cos) / (1.0 - 2.0 * keep * cos + keep * keep);
            top * keep * cut.sqrt()
        };
        let highest = 0.49 * f64::from(sample_rate);
        #[allow(clippy::cast_possible_truncation)]
        let loudest = (0..400)
            .map(|k| 100.0 * 1.013_f64.powi(k))
            .take_while(|&hz| hz < highest)
            .map(gain)
            .fold(1e-3, f64::max) as f32;
        loudest
    }

    #[inline]
    fn next(&mut self, x: f32) -> f32 {
        let v3 = x - self.ic2;
        let v1 = self.a1 * self.ic1 + self.a2 * v3;
        let v2 = self.ic2 + self.a2 * self.ic1 + self.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        self.low += (v2 - self.low) * self.floor;
        (v2 - self.low) * self.level
    }

    fn clear(&mut self) {
        (self.ic1, self.ic2, self.low) = (0.0, 0.0, 0.0);
    }
}

/// The motor: a beat's length on the tape, in samples, that follows where it
/// is told with some weight.
#[derive(Debug, Clone, Copy)]
struct Motor {
    beat: f64,
    bend: f64,
    target: f64,
    pull: f64,
    drag: f64,
}

impl Motor {
    fn new(beat: f64, sample_rate: f32) -> Self {
        let w = 1.0 / (MOTOR_SECS * f64::from(sample_rate));
        Self {
            beat,
            bend: 0.0,
            target: beat,
            pull: w * w,
            drag: 2.0 * w,
        }
    }

    fn snap(&mut self) {
        self.beat = self.target;
        self.bend = 0.0;
    }

    #[inline]
    fn next(&mut self) -> f64 {
        let away = self.target - self.beat;
        if away.abs() < 1e-3 && self.bend.abs() < 1e-6 {
            self.snap();
            return self.beat;
        }
        self.bend = (self.bend + away * self.pull - self.bend * self.drag)
            .clamp(-MOTOR_MAX_BEND, MOTOR_MAX_BEND);
        self.beat += self.bend;
        self.beat
    }
}

/// The tape echo.
#[derive(Debug)]
pub struct RoundTrip {
    sample_rate: f32,
    tape: Box<[f32]>,
    /// What the switch kept off the tape: with it, the tune as it was heard.
    spare: Box<[f32]>,
    mask: usize,
    write: usize,
    filled: usize,

    motor: Motor,
    beat_secs: f64,
    /// The tempo last told, which a held loop takes up when it is let go.
    told_secs: f64,
    time: f64,
    heads_up: [bool; 3],
    heard: [Switch; 3],
    fed_back: [Switch; 3],
    longest: usize,

    feed: Switch,
    again_knob: f32,
    again: Glide,
    wet_knob: f32,
    wet: Glide,
    /// While the loop carries the room it is as loud as the tune was.
    at_least_unity: Switch,
    wobble: Glide,
    knob_glide: f32,

    hold: Switch,
    ride: Ride,
    /// How much of the spare tape the head hears: it fades in at a catch.
    spare_in: Switch,
    /// The copy takes the spare along, whole, from a catch until it ends.
    copy_spare: bool,

    loop_tone: Pass,
    out_tone: Pass,

    wow: f64,
    flutter: f64,
    noise: u32,
    drift: f32,
    drift_to: f32,
    drift_left: u32,
    drift_glide: f32,

    /// Mean square of the output, over about 150 ms.
    level: f32,
    level_glide: f32,
}

impl RoundTrip {
    /// The echo for `sample_rate`, switched off. Allocates both tapes.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let len = ((sample_rate * (TAPE_SECS + 0.05)) as usize + 8).next_power_of_two();
        let beat_secs = 0.5;
        let mut echo = Self {
            sample_rate,
            tape: vec![0.0; len].into_boxed_slice(),
            spare: vec![0.0; len].into_boxed_slice(),
            mask: len - 1,
            write: 0,
            filled: 0,
            motor: Motor::new(beat_secs * f64::from(sample_rate), sample_rate),
            beat_secs,
            told_secs: beat_secs,
            time: 0.0,
            heads_up: [false, true, false],
            heard: [Switch::new(false, sample_rate); 3],
            fed_back: [Switch::new(false, sample_rate); 3],
            longest: 1,
            feed: Switch::new(false, sample_rate),
            again_knob: 0.45,
            again: Glide::new(0.0),
            wet_knob: 0.7,
            wet: Glide::new(0.0),
            at_least_unity: Switch::new(false, sample_rate),
            wobble: Glide::new(0.25),
            knob_glide: knob_glide_coeff(sample_rate),
            hold: Switch::over(HOLD_FADE_SECS, false, sample_rate),
            ride: Ride::Free,
            spare_in: Switch::new(false, sample_rate),
            copy_spare: false,
            loop_tone: Pass::new(BOTTOM_HZ, sample_rate),
            out_tone: Pass::new(OUT_BOTTOM_HZ, sample_rate),
            wow: 0.0,
            flutter: 0.0,
            noise: 0x2545_F491,
            drift: 0.0,
            drift_to: 0.0,
            drift_left: 0,
            drift_glide: 1.0 - (-std::f32::consts::TAU * 0.8 / sample_rate).exp(),
            level: 0.0,
            level_glide: 1.0 - (-1.0 / (0.15 * sample_rate)).exp(),
        };
        echo.aim_heads();
        echo.aim_motor();
        echo.aim_levels();
        echo.clear();
        echo
    }

    /// Put clean tape on and every knob where it is set.
    pub fn clear(&mut self) {
        self.filled = 0;
        self.motor.snap();
        self.loop_tone.clear();
        self.out_tone.clear();
        self.level = 0.0;
        for i in 0..3 {
            self.heard[i].snap();
            self.fed_back[i].snap();
        }
        for g in [&mut self.again, &mut self.wet, &mut self.wobble] {
            g.snap();
        }
        self.hold.snap();
        self.spare_in.snap();
        self.at_least_unity.snap();
        self.feed.snap();
    }

    /// The switch: what is played goes onto the tape, or no longer does.
    /// Either way what is on it keeps sounding.
    pub fn set_feed(&mut self, on: bool) {
        self.feed.set(on);
        if on && self.ride == Ride::Dying {
            self.free();
        }
    }

    /// Which heads are up: ½, ¾ and 1 beat. None up is taken as the last
    /// one, so the box is never mute by accident.
    pub fn set_heads(&mut self, up: [bool; 3]) {
        self.heads_up = if up == [false; 3] {
            [false, false, true]
        } else {
            up
        };
        self.longest = self.heads_up.iter().rposition(|&h| h).unwrap_or(2);
        self.aim_heads();
        self.aim_motor();
    }

    /// The length of a beat, in seconds: the tempo the heads stand to.
    /// A held loop keeps the time it was caught at and goes over to this one
    /// when it is let go: by then the next record is playing.
    pub fn set_beat_secs(&mut self, secs: f64) {
        if secs.is_finite() && secs > 0.0 {
            self.told_secs = secs;
            self.keep_time();
        }
    }

    fn keep_time(&mut self) {
        if !self.hold.is_on() {
            self.beat_secs = self.told_secs;
            self.aim_motor();
        }
    }

    /// TIME, −1..1: 0 is on the beat, the ends are half the time and twice
    /// it. Bends a held loop too.
    pub fn set_time(&mut self, time: f32) {
        self.time = f64::from(time.clamp(-1.0, 1.0));
        self.aim_motor();
    }

    /// AGAIN, 0..1: one repeat, up to [`AGAIN_EDGE`] where the echo no
    /// longer dies, and past it.
    pub fn set_again(&mut self, knob: f32) {
        self.again_knob = knob.clamp(0.0, 1.0);
        if self.ride == Ride::Dying {
            self.free();
        }
        self.aim_levels();
    }

    /// WET, 0..1: the echo's level. 0.85 is as loud as what went in.
    pub fn set_wet(&mut self, knob: f32) {
        self.wet_knob = knob.clamp(0.0, 1.0);
        self.aim_levels();
    }

    /// WOBBLE, 0..1: how worn the transport is.
    pub fn set_wobble(&mut self, knob: f32) {
        self.wobble.set(knob.clamp(0.0, 1.0), self.filled == 0);
    }

    /// HOLD: what is on the tape goes round as it is, until it is let off.
    pub fn set_hold(&mut self, on: bool) {
        self.hold.set(on);
        if !on {
            self.free();
            self.keep_time();
        }
    }

    /// Whether the loop is held, by HOLD or by a catch.
    #[must_use]
    pub fn is_held(&self) -> bool {
        self.hold.is_on()
    }

    /// Hold the last beat as it was heard, whether or not it was going into
    /// the echo, at the level it was heard at.
    /// A loop that is held already is what stays.
    pub fn catch_last(&mut self) {
        if !self.hold.is_on() {
            self.hold.set(true);
            self.spare_in.set(true);
            self.copy_spare = true;
        }
        self.ride = Ride::Caught;
        self.aim_heads();
        self.aim_levels();
    }

    /// Let a caught loop go: it dies away in a few repeats.
    pub fn let_go(&mut self) {
        self.hold.set(false);
        self.spare_in.set(false);
        self.ride = Ride::Dying;
        self.aim_levels();
        self.keep_time();
    }

    /// The longest head's distance, in seconds: how long the loop is.
    #[must_use]
    pub fn loop_secs(&self) -> f64 {
        self.motor.target * HEADS[self.longest] / f64::from(self.sample_rate)
    }

    /// The output's level, 0..1 (RMS).
    #[must_use]
    pub fn level(&self) -> f32 {
        self.level.sqrt()
    }

    fn free(&mut self) {
        self.ride = Ride::Free;
        self.spare_in.set(false);
        self.aim_heads();
        self.aim_levels();
    }

    fn aim_heads(&mut self) {
        let alone = self.ride != Ride::Free;
        for i in 0..3 {
            let last = i == self.longest;
            self.heard[i].set(self.heads_up[i] && (last || !alone));
            self.fed_back[i].set(last);
        }
    }

    fn aim_motor(&mut self) {
        let sr = f64::from(self.sample_rate);
        let head = HEADS[self.longest];
        let secs = (self.beat_secs * self.time.exp2())
            .max(SHORTEST_BEAT_SECS)
            .min(f64::from(TAPE_SECS) / head);
        // The longest head on a whole sample: the held loop copies from it.
        self.motor.target = (secs * sr * head).round() / head;
        if self.filled == 0 {
            self.motor.snap();
        }
    }

    fn aim_levels(&mut self) {
        let snap = self.filled == 0;
        let mut again = self.again_knob / AGAIN_EDGE;
        let wet = self.wet_knob * self.wet_knob * 1.384;
        if self.ride == Ride::Dying {
            again = again.min(DYING);
        }
        self.at_least_unity.set(self.ride != Ride::Free);
        self.again.set(again, snap);
        self.wet.set(wet, snap);
    }

    /// `of` read `back` samples behind the record head, between samples.
    #[inline]
    fn read(&self, of: &[f32], back: f64) -> f32 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let whole = back as usize;
        if whole + 3 > self.filled || whole < 2 {
            return 0.0;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
        let t = (back - whole as f64) as f32;
        let at = |i: usize| of[self.write.wrapping_sub(i) & self.mask];
        let (a, b, c, d) = (at(whole - 1), at(whole), at(whole + 1), at(whole + 2));
        let slope_b = 0.5 * (c - a);
        let slope_c = 0.5 * (d - b);
        let bend = b - c;
        (((2.0 * bend + slope_b + slope_c) * t - 3.0 * bend - 2.0 * slope_b - slope_c) * t
            + slope_b)
            * t
            + b
    }

    /// How far the transport's faults have moved the heads, in samples.
    #[inline]
    fn wander(&mut self) -> f64 {
        let sr = self.sample_rate;
        self.wow = (self.wow + WOW.0 / f64::from(sr)).fract();
        self.flutter = (self.flutter + FLUTTER.0 / f64::from(sr)).fract();
        if self.drift_left == 0 {
            self.noise ^= self.noise << 13;
            self.noise ^= self.noise >> 17;
            self.noise ^= self.noise << 5;
            #[allow(clippy::cast_precision_loss)]
            let n = (self.noise >> 8) as f32 / 8_388_608.0 - 1.0;
            self.drift_to = n;
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let next = (sr * 0.4) as u32;
            self.drift_left = next;
        }
        self.drift_left -= 1;
        self.drift += (self.drift_to - self.drift) * self.drift_glide;
        let much = self.wobble.next(self.knob_glide);
        #[allow(clippy::cast_possible_truncation)]
        let moved = WOW.1 * wave(self.wow as f32)
            + FLUTTER.1 * wave(self.flutter as f32)
            + DRIFT_SECS * self.drift;
        f64::from(moved * much * sr)
    }

    /// One sample: what is `sent` to the echo in, the echo alone out.
    /// `tune` is what a catch holds, the record as the room hears it,
    /// which may not be what is sent.
    #[inline]
    pub fn tick(&mut self, sent: f32, tune: f32) -> f32 {
        let beat = self.motor.next();
        let wander = self.wander();

        let spare_in = self.spare_in.next();
        let (mut out, mut back) = (0.0, 0.0);
        for (i, head) in HEADS.into_iter().enumerate() {
            if self.heard[i].is_silent() && self.fed_back[i].is_silent() {
                continue;
            }
            let at = beat * head + wander;
            let mut r = self.read(&self.tape, at);
            if spare_in > 0.0 && i == self.longest {
                r += self.read(&self.spare, at) * spare_in;
            }
            out += r * self.heard[i].next();
            back += r * self.fed_back[i].next();
        }

        let fed = sent * self.feed.next();
        let again = self.loop_tone.next(back) * self.again.next(self.knob_glide);
        let live = tape(fed + again);
        let whole = tape(tune + again);
        let hold = self.hold.next();
        let (on_tape, off_tape) = if hold > 0.0 {
            // While it is caught the fade starts from the whole tune, the
            // way the first copy of the loop ends; there is no seam.
            let from = if self.ride == Ride::Caught {
                whole
            } else {
                live
            };
            let at = beat * HEADS[self.longest];
            let mut kept = self.read(&self.tape, at);
            if self.copy_spare {
                kept += self.read(&self.spare, at);
            }
            (from + (kept - from) * hold, 0.0)
        } else {
            self.copy_spare = false;
            (live, whole - live)
        };
        self.tape[self.write] = flush(on_tape);
        self.spare[self.write] = flush(off_tape);
        self.write = (self.write + 1) & self.mask;
        self.filled = (self.filled + 1).min(self.mask);

        let wet = self.wet.next(self.knob_glide);
        let wet = wet + (1.0 - wet).max(0.0) * self.at_least_unity.next();
        let out = self.out_tone.next(out) * wet;
        self.level += (out * out - self.level) * self.level_glide;
        if self.ride == Ride::Dying && self.level < DEAD * DEAD {
            self.free();
        }
        out
    }
}

/// What the tape makes of a level: straight at the bottom, squeezed at the
/// top, a little more on one side than the other.
#[inline]
fn tape(x: f32) -> f32 {
    let bent = |x: f32| {
        let x = (x / TAPE_HEADROOM).clamp(-3.0, 3.0);
        x * (27.0 + x * x) / (27.0 + 9.0 * x * x) * TAPE_HEADROOM
    };
    bent(x + TAPE_BIAS) - bent(TAPE_BIAS)
}

#[inline]
fn flush(x: f32) -> f32 {
    if x.abs() < 1.0e-20 {
        0.0
    } else {
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    /// The formula against the filter itself: no frequency gains, and the
    /// loudest passes at one.
    #[test]
    fn one_pass_lets_its_loudest_frequency_through_at_one() {
        for sample_rate in [44_100.0_f32, 48_000.0, 96_000.0] {
            for bottom in [BOTTOM_HZ, OUT_BOTTOM_HZ] {
                let mut loudest = 0.0_f64;
                for k in 0..24 {
                    let hz = 150.0 * 1.2_f64.powi(k);
                    let mut pass = Pass::new(bottom, sample_rate);
                    let step = std::f64::consts::TAU * hz / f64::from(sample_rate);
                    let (mut re, mut im) = (0.0_f64, 0.0_f64);
                    for n in 0..8_192 {
                        let h = f64::from(pass.next(if n == 0 { 1.0 } else { 0.0 }));
                        re += h * (step * f64::from(n)).cos();
                        im -= h * (step * f64::from(n)).sin();
                    }
                    loudest = loudest.max(re.hypot(im));
                }
                assert!(loudest < 1.001, "{sample_rate} {bottom}: gains, {loudest}");
                assert!(loudest > 0.98, "{sample_rate} {bottom}: loses, {loudest}");
            }
        }
    }

    /// A Round Trip with one head up, no wobble, wet at unity, fed.
    fn echo(head: usize, again: f32) -> RoundTrip {
        let mut e = RoundTrip::new(SR);
        let mut up = [false; 3];
        up[head] = true;
        e.set_heads(up);
        e.set_beat_secs(0.5);
        e.set_wobble(0.0);
        e.set_wet(0.85);
        e.set_again(again);
        e.set_feed(true);
        e.clear();
        e
    }

    /// The next record's tempo arrives while the last one's beat is held.
    #[test]
    fn let_go_the_echo_takes_the_tempo_it_was_told_while_held() {
        for caught in [false, true] {
            let mut e = echo(2, 0.5);
            for i in 0..secs(2.0) {
                go(&mut e, hits(i));
            }
            if caught {
                e.catch_last();
            } else {
                e.set_hold(true);
            }
            e.set_beat_secs(0.4);
            assert!((e.loop_secs() - 0.5).abs() < 1e-3, "the held loop moved");
            if caught {
                e.let_go();
            } else {
                e.set_hold(false);
            }
            let now = e.loop_secs();
            assert!((now - 0.4).abs() < 1e-3, "caught {caught}: {now}");
        }
    }

    /// One sample of a tune that is all sent to the echo.
    fn go(e: &mut RoundTrip, x: f32) -> f32 {
        e.tick(x, x)
    }

    fn secs(s: f32) -> usize {
        (s * SR) as usize
    }

    fn sine(hz: f32, i: usize) -> f32 {
        (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(SR)).sin() as f32
    }

    /// A drum-like hit every beat: a decaying tone.
    fn hits(i: usize) -> f32 {
        let t = (i % secs(0.5)) as f32 / SR;
        0.8 * (-t * 18.0).exp() * (std::f32::consts::TAU * 180.0 * t).sin()
    }

    fn peak(x: &[f32]) -> f32 {
        x.iter().fold(0.0, |p, s| p.max(s.abs()))
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
    }

    /// The sharpest corner: a click is one the music does not have.
    fn sharpest(x: &[f32]) -> f32 {
        x.windows(3)
            .map(|w| (w[0] - 2.0 * w[1] + w[2]).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn each_head_repeats_where_it_stands_on_the_beat() {
        for (head, part) in HEADS.iter().enumerate() {
            let mut e = echo(head, 0.0);
            let out: Vec<f32> = (0..secs(1.0))
                .map(|i| go(&mut e, if i < 48 { sine(1_000.0, i) } else { 0.0 }))
                .collect();
            let first = out.iter().position(|s| s.abs() > 0.05).unwrap_or(0);
            let want = 0.5 * part * f64::from(SR);
            assert!(
                (first as f64 - want).abs() < 40.0,
                "head {head}: {first}, wanted {want}"
            );
        }
    }

    #[test]
    fn repeats_get_darker_and_thinner() {
        let mut e = echo(2, 0.75);
        let mut state = 1_u32;
        let out: Vec<f32> = (0..secs(3.2))
            .map(|i| {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let n = (state >> 9) as f32 / (1 << 22) as f32 - 1.0;
                go(&mut e, if i < secs(0.2) { n * 0.3 } else { 0.0 })
            })
            .collect();
        // Corners against level: how much top there is.
        let top = |k: usize| {
            let from = secs(0.5 * (k + 1) as f32 + 0.02);
            let part = &out[from..from + secs(0.15)];
            let edge: Vec<f32> = part.windows(2).map(|w| w[1] - w[0]).collect();
            rms(&edge) / rms(part)
        };
        assert!(top(2) < top(0) * 0.85, "{} {}", top(0), top(2));
        assert!(top(4) < top(2), "{} {}", top(2), top(4));
    }

    #[test]
    fn under_the_red_mark_it_dies_and_past_it_it_howls_to_a_ceiling() {
        let run = |again: f32| {
            let mut e = echo(0, again);
            let out: Vec<f32> = (0..secs(30.0))
                .map(|i| go(&mut e, if i < secs(0.5) { hits(i) } else { 0.0 }))
                .collect();
            (
                rms(&out[secs(2.0)..secs(4.0)]),
                rms(&out[secs(28.0)..]),
                peak(&out),
            )
        };
        let (early, late, _) = run(0.74);
        assert!(late < early * 0.2, "under the mark: {early} then {late}");
        let (early, late, most) = run(1.0);
        assert!(late > early, "past the mark: {early} then {late}");
        assert!(late > 0.3, "a howl, not a hum: {late}");
        assert!(most < 1.8, "{most}");
    }

    #[test]
    fn a_held_loop_is_the_same_after_a_minute() {
        let mut e = echo(2, 0.6);
        for i in 0..secs(3.0) {
            go(&mut e, hits(i));
        }
        e.set_hold(true);
        // Everything played from here on stays off the tape.
        let out: Vec<f32> = (0..secs(61.0))
            .map(|i| go(&mut e, sine(3_000.0, i)))
            .collect();
        let beat = secs(0.5);
        let (first, last) = (&out[2 * beat..3 * beat], &out[120 * beat..121 * beat]);
        let off = first
            .iter()
            .zip(last)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(rms(first) > 0.02, "something is held: {}", rms(first));
        assert!(off < 1e-3, "it changed by {off}");
    }

    #[test]
    fn a_catch_holds_the_last_beat_though_the_echo_was_off() {
        let mut e = echo(2, 0.5);
        e.set_feed(false);
        e.set_wet(0.3);
        e.clear();
        let mut heard = Vec::new();
        for i in 0..secs(3.25) {
            let x = hits(i);
            heard.push(x);
            assert!(go(&mut e, x).abs() < 1e-6, "nothing was sent to it");
        }
        e.catch_last();
        // The record runs on, unheard, until the needle goes up with a thump.
        let out: Vec<f32> = (secs(3.25)..secs(13.25))
            .map(|i| match i - secs(3.25) {
                k if k < secs(0.3) => go(&mut e, hits(i)),
                k if k < secs(0.4) => go(&mut e, 0.9),
                _ => go(&mut e, 0.0),
            })
            .collect();
        let beat = secs(0.5);
        let was = rms(&heard[heard.len() - beat..]);
        for k in [0, 1, 7, 18] {
            let now = rms(&out[k * beat..(k + 1) * beat]);
            assert!(
                (now / was - 1.0).abs() < 0.25,
                "beat {k}: {now}, the tune was {was}"
            );
        }
        // No seam: nothing in the held loop is sharper than the hits are.
        let limit = sharpest(&heard) * 1.3;
        assert!(sharpest(&out) < limit, "{} over {limit}", sharpest(&out));
    }

    #[test]
    fn let_go_it_dies_even_with_again_in_the_red() {
        let mut e = echo(2, 1.0);
        e.set_feed(false);
        e.clear();
        for i in 0..secs(2.0) {
            go(&mut e, hits(i));
        }
        e.catch_last();
        for _ in 0..secs(4.0) {
            go(&mut e, 0.0);
        }
        e.let_go();
        let out: Vec<f32> = (0..secs(8.0)).map(|i| go(&mut e, hits(i))).collect();
        let (first, later) = (rms(&out[..secs(0.5)]), rms(&out[secs(4.0)..secs(4.5)]));
        assert!(first > 0.05, "it does not stop dead: {first}");
        assert!(later < first * 0.02, "still going: {first} then {later}");
        assert_eq!(e.ride, Ride::Free, "and the box is an echo again");
    }

    #[test]
    fn time_bends_the_pitch_and_never_clicks() {
        let mut e = echo(2, 0.0);
        let mut out = Vec::new();
        for i in 0..secs(4.0) {
            if i == secs(2.0) {
                e.set_time(-0.5);
            }
            if i == secs(3.0) {
                e.set_time(0.6);
            }
            out.push(go(&mut e, 0.5 * sine(400.0, i)));
        }
        let steady = sharpest(&out[secs(1.0)..secs(2.0)]);
        let bent = sharpest(&out[secs(2.0)..]);
        // Bent up by the most the motor can, 1.7×, a tone's corners grow by
        // its square; a jump would be fifty times that.
        assert!(bent < steady * 3.5, "{steady} then {bent}");
        assert!(bent > steady * 1.2, "it did not bend at all");
        assert!((e.loop_secs() - 0.5 * 0.6_f64.exp2()).abs() < 1e-3);
    }

    #[test]
    fn no_switch_or_head_clicks_with_the_loop_ringing() {
        let mut e = echo(2, 0.7);
        let mut out = Vec::new();
        for i in 0..secs(12.0) {
            match i / secs(1.0) {
                3 => e.set_heads([true, true, true]),
                4 => e.set_heads([true, false, false]),
                5 => e.set_heads([false, true, false]),
                6 => e.set_hold(true),
                7 => e.set_hold(false),
                8 => e.set_feed(false),
                9 => e.set_feed(true),
                _ => {}
            }
            out.push(go(&mut e, 0.3 * sine(220.0, i)));
        }
        let steady = sharpest(&out[secs(1.0)..secs(3.0)]);
        let all = sharpest(&out[secs(3.0)..]);
        assert!(all < steady * 6.0, "{steady} then {all}");
    }
}
