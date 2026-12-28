//! The sound-system siren: the held, transistor-style box behind the
//! standard dub siren (the NJD SE-1 of the UK systems, and the Benidub DS01
//! and Rigsmith NS1 after it).
//!
//! Dub's first bank copied the Rigsmith GS1 — a lickshot box, guns and
//! lasers off sound chips — with one clean sine for the siren proper, and it
//! did not sound like the box a dub DJ means (Daniel, 2026-12-22). What the
//! old boxes have in common, and this voice models:
//!
//! - **It is held.** It sounds while the button is down; let go and the echo
//!   carries it. [`BoxSiren::press`] / [`BoxSiren::let_go`], no fixed length.
//! - **A square, rounded off.** The NJD's oscillator is a two-transistor
//!   astable whose output runs through cascaded low-passes; the pulse width
//!   moves with the pitch. Driven into a soft clip, not a clean sine.
//! - **A lopsided sweep.** The LFO is a square charging a capacitor through a
//!   diode: quick one way, slow the other. That unevenness *is* the wail.
//! - **Pitch in octaves**, as an RC oscillator's is, with a little drift.
//!
//! One thing the old boxes could not do: given a beat ([`BoxSiren::set_beat`])
//! the sweep keeps to it, as the laser and the echo do (Daniel, 2026-12-28).
//!
//! No schematic was published and none was copied: the shapes are from
//! public descriptions of the circuits, the pitches and speeds were picked by
//! ear against the listening bench Daniel chose from.
//!
//! ## Real-time safety
//!
//! Coefficients that need `exp` are resolved in [`BoxSiren::new`]. Per
//! sample: polynomial `exp2` and a rational `tanh`, no transcendental, no
//! allocation.

use crate::blep::poly_blep;
use crate::echo::one_pole_coeff;
use crate::glide::Glide;

/// The shape of a tone's sweep.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxTone {
    /// Jumps up and falls away: the classic siren.
    Fall,
    /// Up and down, unevenly.
    Wail,
    /// Climbs and drops.
    Rise,
    /// Two notes, back and forth.
    TwoTone,
    /// One note, chopped: the test tone.
    Pulse,
}

/// One of the box's tones.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxPatch {
    /// Display name, as printed on the key.
    pub name: &'static str,
    /// The sweep's shape.
    pub tone: BoxTone,
    /// The bottom of the sweep, Hz, at speed 1.
    pub base_hz: f32,
    /// How far the sweep reaches above it.
    pub octaves: f32,
    /// Sweeps per second at speed 1.
    pub rate_hz: f32,
    /// Output level, matched across the bank (`dub-engine`
    /// `siren_bank_shots_are_level_matched`).
    pub volume: f32,
}

/// The box's tones, in key order. Pitch and speed are what the DUB knob's
/// zero plays; at the knob's 55 % (speed 0.81) they are the settings of the
/// bench take Daniel picked: Fall at 330 Hz and 4.7 sweeps a second, Wail at
/// 300 Hz, Rise at 260, Two-Tone at 520.
const BOX_PATCHES: [BoxPatch; 5] = [
    BoxPatch {
        name: "Fall",
        tone: BoxTone::Fall,
        base_hz: 409.0,
        octaves: 1.5,
        rate_hz: 5.78,
        volume: 0.196,
    },
    BoxPatch {
        name: "Wail",
        tone: BoxTone::Wail,
        base_hz: 372.0,
        octaves: 1.4,
        rate_hz: 2.89,
        volume: 0.196,
    },
    BoxPatch {
        name: "Rise",
        tone: BoxTone::Rise,
        base_hz: 322.0,
        octaves: 1.7,
        rate_hz: 2.89,
        volume: 0.196,
    },
    BoxPatch {
        name: "Two-Tone",
        tone: BoxTone::TwoTone,
        base_hz: 644.0,
        octaves: 0.42,
        rate_hz: 5.78,
        volume: 0.2,
    },
    BoxPatch {
        name: "Pulse",
        tone: BoxTone::Pulse,
        base_hz: 409.0,
        octaves: 0.0,
        rate_hz: 5.78,
        volume: 0.237,
    },
];

/// Number of tones on the box.
pub const BOX_PATCH_COUNT: usize = BOX_PATCHES.len();

/// Tone `id` (clamped to the last).
#[must_use]
pub fn box_patch(id: usize) -> &'static BoxPatch {
    &BOX_PATCHES[id.min(BOX_PATCH_COUNT - 1)]
}

/// Sweeps a beat may hold, most first. No dotted lengths, which would trip
/// over the tune.
const SWEEPS_PER_BEAT: [f32; 4] = [4.0, 2.0, 1.0, 0.5];
/// The beats after which every one of them starts over.
const LONGEST_SWEEP_BEATS: f64 = 2.0;

/// The one of [`SWEEPS_PER_BEAT`] nearest `want`, by ratio.
fn sweeps_per_beat(want: f32) -> f32 {
    let nearest = |n: &f32| want >= n * std::f32::consts::FRAC_1_SQRT_2;
    SWEEPS_PER_BEAT.into_iter().find(nearest).unwrap_or(0.5)
}

/// The shortest a press sounds. A key tapped for 20 ms is a stab, not a tick.
const MIN_HOLD_SECS: f32 = 0.12;
/// Fades of the box's own gate: fast on, a short fall off.
const ATTACK_SECS: f32 = 0.002;
const RELEASE_SECS: f32 = 0.030;
/// The fastest the pitch capacitor moves, whatever the tone.
const CAP_FLOOR_SECS: f32 = 0.002;
/// Corners of the three low-passes that round the square off.
const ROUNDING_HZ: [f32; 3] = [1_500.0, 2_600.0, 5_000.0];
/// How hard the rounded square drives the soft clip.
const DRIVE: f32 = 1.5;
/// How far the pulse narrows from a square at the top of the sweep.
const WIDTH_MOVE: f32 = 0.13;
/// Pitch drift: octaves of white noise, and the one-pole that slows it.
const DRIFT_OCTAVES: f32 = 0.02;
const DRIFT_COEFF_48K: f32 = 0.0006;
/// Under this the gate is shut and the voice is idle.
const ENV_FLOOR: f32 = 1.0e-4;

/// Shape of one sweep: the part of the cycle the LFO is high, and the
/// capacitor's charge and discharge times as fractions of the cycle.
const fn sweep(tone: BoxTone) -> (f32, f32, f32) {
    match tone {
        BoxTone::Fall => (0.12, 0.02, 0.42),
        BoxTone::Wail => (0.50, 0.22, 0.30),
        BoxTone::Rise => (0.88, 0.42, 0.02),
        BoxTone::TwoTone | BoxTone::Pulse => (0.50, 0.0, 0.0),
    }
}

/// The voice. One per deck; monophonic, as the box is.
#[derive(Debug)]
pub struct BoxSiren {
    dt: f32,
    patch: BoxPatch,
    pressed: bool,
    min_hold: u32,
    hold_left: u32,

    /// The DUB knob's speed: pitch and sweep together, live under the hand.
    speed: Glide,
    volume: Glide,
    glide_coeff: f32,

    /// The deck's beat in seconds, 0 for none: the sweep runs free.
    beat_secs: f32,
    /// Beats since the key went down, within [`LONGEST_SWEEP_BEATS`]. The
    /// sweep is read off it, so the knob changes how many fit a beat and
    /// never where they fall.
    beats: f64,
    per_beat: f32,

    lfo: f32,
    cap: f32,
    phase: f32,
    env: f32,
    rounding: [f32; 3],
    rounding_coeff: [f32; 3],
    attack: f32,
    release: f32,
    cap_floor: f32,

    drift: f32,
    drift_coeff: f32,
    drift_gain: f32,
    noise: u32,
}

impl BoxSiren {
    /// A silent box for `sample_rate`. Calls `exp`: build it at setup.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let min_hold = (MIN_HOLD_SECS * sr) as u32;
        Self {
            dt: 1.0 / sr,
            patch: BOX_PATCHES[0],
            pressed: false,
            min_hold,
            hold_left: 0,
            speed: Glide::new(1.0),
            volume: Glide::new(1.0),
            // ~10 ms: a turn of the knob bends the pitch, never steps it.
            glide_coeff: one_pole_coeff(16.0, sr),
            beat_secs: 0.0,
            beats: 0.0,
            per_beat: 1.0,
            lfo: 0.0,
            cap: 0.0,
            phase: 0.0,
            env: 0.0,
            rounding: [0.0; 3],
            rounding_coeff: ROUNDING_HZ.map(|hz| one_pole_coeff(hz, sr)),
            attack: 1.0 / (ATTACK_SECS * sr),
            release: 1.0 / (RELEASE_SECS * sr),
            cap_floor: 1.0 / (CAP_FLOOR_SECS * sr),
            drift: 0.0,
            // The same wander at any rate: a slower pole on faster noise,
            // and the noise raised by what the slower pole takes out.
            drift_coeff: DRIFT_COEFF_48K * 48_000.0 / sr,
            drift_gain: DRIFT_OCTAVES * (sr / 48_000.0).sqrt(),
            noise: 7,
        }
    }

    /// The beat the next press keeps its sweeps on, in ms (0 = none: the
    /// tone's own pace). RT-safe.
    pub fn set_beat(&mut self, beat_ms: f32) {
        self.beat_secs = beat_ms.max(0.0) * 0.001;
        self.fit_sweep();
    }

    /// Time from one sweep to the next, ms.
    #[must_use]
    pub fn sweep_ms(&self) -> f32 {
        if self.beat_secs > 0.0 {
            1_000.0 * self.beat_secs / self.per_beat
        } else {
            1_000.0 / (self.patch.rate_hz * self.speed.target())
        }
    }

    fn fit_sweep(&mut self) {
        let own = self.patch.rate_hz * self.speed.target();
        self.per_beat = sweeps_per_beat(own * self.beat_secs);
    }

    /// Hold tone `id` down. Pressed over a tone still sounding, the pitch
    /// slides to the new one and nothing clicks. RT-safe.
    pub fn press(&mut self, id: usize) {
        self.patch = *box_patch(id);
        let silent = self.env <= ENV_FLOOR;
        if silent {
            self.cap = 0.0;
            self.phase = 0.0;
            self.rounding = [0.0; 3];
            self.speed.snap();
        }
        self.volume.set(self.patch.volume, silent);
        self.lfo = 0.0;
        self.beats = 0.0;
        self.fit_sweep();
        self.pressed = true;
        self.hold_left = self.min_hold;
    }

    /// Let the button go: the tone falls away over a few hundredths of a
    /// second, after its shortest stab. RT-safe.
    pub fn let_go(&mut self) {
        self.pressed = false;
    }

    /// Stop now, short stab or not. RT-safe.
    pub fn release(&mut self) {
        self.pressed = false;
        self.hold_left = 0;
    }

    /// The DUB knob's speed (1 = the tone's own, lower = deeper and slower
    /// together, as a tape slows). Live while the tone is held. RT-safe.
    pub fn set_speed(&mut self, speed: f32) {
        self.speed
            .set(speed.clamp(0.25, 4.0), self.env <= ENV_FLOOR);
        self.fit_sweep();
    }

    /// Whether anything is sounding.
    #[must_use]
    pub fn is_sounding(&self) -> bool {
        self.pressed || self.hold_left > 0 || self.env > ENV_FLOOR
    }

    /// Wire value for the UI indicator (`0` idle · `1` sounding).
    #[must_use]
    pub fn state_code(&self) -> u8 {
        u8::from(self.is_sounding())
    }

    /// Add the siren to the pair at `offset` of every `stride` samples.
    /// RT-safe; returns at once when idle.
    pub fn process_block(&mut self, out: &mut [f32], stride: usize, offset: usize) {
        debug_assert!(stride >= 2 && offset + 2 <= stride);
        if !self.is_sounding() {
            return;
        }
        let (high_for, charge, discharge) = sweep(self.patch.tone);
        for frame in out.chunks_exact_mut(stride) {
            let s = self.next(high_for, charge, discharge);
            frame[offset] += s;
            frame[offset + 1] += s;
        }
        if !self.pressed && self.hold_left == 0 && self.env <= ENV_FLOOR {
            self.env = 0.0;
        }
    }

    #[inline]
    fn next(&mut self, high_for: f32, charge: f32, discharge: f32) -> f32 {
        let speed = self.speed.next(self.glide_coeff);
        let volume = self.volume.next(self.glide_coeff);
        let held = self.pressed || self.hold_left > 0;
        self.hold_left = self.hold_left.saturating_sub(1);

        // The LFO: a square, and the capacitor it charges.
        let lfo_inc = if self.beat_secs > 0.0 {
            let beat_inc = self.dt / self.beat_secs;
            self.beats += f64::from(beat_inc);
            if self.beats >= LONGEST_SWEEP_BEATS {
                self.beats -= LONGEST_SWEEP_BEATS;
            }
            #[allow(clippy::cast_possible_truncation)]
            let sweeps = (self.beats * f64::from(self.per_beat)) as f32;
            self.lfo = sweeps - sweeps.floor();
            beat_inc * self.per_beat
        } else {
            let inc = self.patch.rate_hz * speed * self.dt;
            self.lfo += inc;
            if self.lfo >= 1.0 {
                self.lfo -= 1.0;
            }
            inc
        };
        let high = self.lfo < high_for;
        let pulse_tone = self.patch.tone == BoxTone::Pulse;
        let target = if high && held && !pulse_tone {
            1.0
        } else {
            0.0
        };
        let span = if target > self.cap { charge } else { discharge };
        let step = if span > 0.0 {
            (lfo_inc / span).min(self.cap_floor)
        } else {
            self.cap_floor
        };
        self.cap += (target - self.cap) * step;

        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        #[allow(clippy::cast_precision_loss)]
        let white = self.noise as f32 / u32::MAX as f32 - 0.5;
        self.drift += (white * self.drift_gain - self.drift) * self.drift_coeff;

        // The oscillator: a pulse that narrows as the pitch climbs, its DC
        // taken out so the drive below bends both sides alike.
        let c = self.cap;
        let hz = self.patch.base_hz * speed * exp2(self.patch.octaves * c + self.drift);
        let inc = (hz * self.dt).min(0.45);
        self.phase += inc;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        let duty = 0.5 - WIDTH_MOVE * c;
        let falling = if self.phase >= duty {
            self.phase - duty
        } else {
            self.phase - duty + 1.0
        };
        let naive = if self.phase < duty { 1.0 } else { -1.0 };
        let mut x =
            naive + poly_blep(self.phase, inc) - poly_blep(falling, inc) - (2.0 * duty - 1.0);

        let open = held && (high || !pulse_tone);
        let (gate, slope) = if open {
            (1.0, self.attack)
        } else {
            (0.0, self.release)
        };
        self.env += (gate - self.env) * slope;

        for (z, k) in self.rounding.iter_mut().zip(self.rounding_coeff) {
            *z += (x - *z) * k;
            x = *z;
        }
        soft_tanh(x * self.env * DRIVE) * volume
    }
}

/// `2^x` for the sweep's range: the exponent set in the float's bits, the
/// fraction a fifth-order polynomial (within 3 parts in a million).
#[inline]
fn exp2(x: f32) -> f32 {
    let x = x.clamp(-30.0, 30.0);
    let whole = x.floor();
    let f = x - whole;
    let frac = 1.0
        + f * (std::f32::consts::LN_2
            + f * (0.240_226_5 + f * (0.055_504_1 + f * (0.009_618_1 + f * 0.001_504_1))));
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let bits = ((whole as i32 + 127) as u32) << 23;
    f32::from_bits(bits) * frac
}

/// `tanh`, as its continued fraction to the seventh order: within 1 part in
/// ten thousand over the drive's range, and bounded past it.
#[inline]
fn soft_tanh(x: f32) -> f32 {
    let x = x.clamp(-4.5, 4.5);
    let q = x * x;
    let y = x * (135_135.0 + q * (17_325.0 + q * (378.0 + q)))
        / (135_135.0 + q * (62_370.0 + q * (3_150.0 + q * 28.0)));
    y.clamp(-1.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blep::measure::mean_abs;

    const SR: f32 = 48_000.0;

    fn secs(s: f32) -> usize {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = (s * SR) as usize;
        n
    }

    fn render(v: &mut BoxSiren, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0_f32; frames * 2];
        for block in out.chunks_mut(256) {
            v.process_block(block, 2, 0);
        }
        out.chunks_exact(2).map(|f| f[0]).collect()
    }

    /// The pitch, cycle by cycle: `(seconds, Hz)` at each rising zero.
    fn pitch(x: &[f32]) -> Vec<(f32, f32)> {
        let mut last: Option<f32> = None;
        let mut path = Vec::new();
        for i in 1..x.len() {
            if x[i - 1] < 0.0 && x[i] >= 0.0 {
                #[allow(clippy::cast_precision_loss)]
                let t = i as f32 - x[i] / (x[i] - x[i - 1]);
                if let Some(l) = last {
                    path.push((t / SR, SR / (t - l)));
                }
                last = Some(t);
            }
        }
        path
    }

    fn held(id: usize, speed: f32, s: f32) -> Vec<f32> {
        let mut v = BoxSiren::new(SR);
        v.set_speed(speed);
        v.press(id);
        render(&mut v, secs(s))
    }

    fn range(path: &[(f32, f32)]) -> (f32, f32) {
        path.iter()
            .fold((f32::MAX, 0.0), |(lo, hi), p| (lo.min(p.1), hi.max(p.1)))
    }

    #[test]
    fn it_sounds_as_long_as_it_is_held_and_stops_when_let_go() {
        for id in 0..BOX_PATCH_COUNT {
            let mut v = BoxSiren::new(SR);
            v.press(id);
            let long = render(&mut v, secs(6.0));
            assert!(
                mean_abs(&long[secs(5.0)..]) > 0.02,
                "{} died while held",
                box_patch(id).name
            );
            v.let_go();
            let _ = render(&mut v, secs(0.4));
            assert!(!v.is_sounding(), "{} hung", box_patch(id).name);
            assert_eq!(mean_abs(&render(&mut v, 512)), 0.0);
        }
    }

    #[test]
    fn a_tap_is_a_stab_and_not_a_tick() {
        let mut v = BoxSiren::new(SR);
        v.press(0);
        let _ = render(&mut v, 256);
        v.let_go();
        let rest = render(&mut v, secs(0.5));
        assert!(mean_abs(&rest[..secs(0.1)]) > 0.02, "the tap was cut short");
        assert!(mean_abs(&rest[secs(0.4)..]) < 1e-3);
    }

    /// The unevenness that makes the wail: Fall spends far longer coming
    /// down than going up, Rise the other way round.
    #[test]
    fn the_sweeps_are_lopsided() {
        let falling_share = |id: usize| {
            let path = pitch(&held(id, 1.0, 2.0));
            let (mut down, mut up) = (0.0, 0.0);
            for w in path.windows(2) {
                let dt = w[1].0 - w[0].0;
                if w[1].1 < w[0].1 {
                    down += dt;
                } else {
                    up += dt;
                }
            }
            down / (down + up)
        };
        assert!(falling_share(0) > 0.75, "Fall: {}", falling_share(0));
        assert!(falling_share(2) < 0.25, "Rise: {}", falling_share(2));
    }

    /// The clean sine dived to 45 Hz at the bottom of the DUB knob, because
    /// its sweep was in Hz and did not come down with it. In octaves the
    /// sweep keeps its shape and the siren stays a siren.
    #[test]
    fn every_tone_keeps_its_sweep_at_any_speed() {
        for id in 0..BOX_PATCH_COUNT {
            let (lo, hi) = range(&pitch(&held(id, 1.0, 2.0)));
            let (dlo, dhi) = range(&pitch(&held(id, 0.65, 3.0)));
            let name = box_patch(id).name;
            assert!(dlo > 180.0 && hi < 1_600.0, "{name}: {dlo}–{hi} Hz");
            let (native, deep) = ((hi / lo).log2(), (dhi / dlo).log2());
            assert!(
                (native - deep).abs() < 0.12,
                "{name}: {native} octaves became {deep}"
            );
        }
    }

    /// The DUB knob is live: turned while the key is down, the siren comes
    /// down with it, and no sample steps.
    #[test]
    fn the_knob_bends_a_held_siren() {
        let mut v = BoxSiren::new(SR);
        v.press(4);
        let before = render(&mut v, secs(0.5));
        v.set_speed(0.65);
        let after = render(&mut v, secs(1.0));
        let (_, was) = range(&pitch(&before));
        let (now, _) = range(&pitch(&after[secs(0.5)..]));
        assert!((now / was - 0.65).abs() < 0.03, "{was} Hz became {now} Hz");
    }

    /// Frames at which a sweep starts, of `frames` rendered one by one.
    fn sweep_starts(v: &mut BoxSiren, frames: usize) -> Vec<usize> {
        let mut last = v.lfo;
        let mut starts = Vec::new();
        let mut frame = [0.0_f32; 2];
        for n in 0..frames {
            v.process_block(&mut frame, 2, 0);
            if v.lfo < last {
                starts.push(n);
            }
            last = v.lfo;
        }
        starts
    }

    /// Given a beat, every tone sweeps on it from the press on, near the pace
    /// it has by itself, however long it is held.
    #[test]
    fn with_a_beat_the_sweeps_fall_on_it() {
        for bpm in [62.0_f32, 75.0, 90.0, 110.0, 140.0, 174.0] {
            let beat = 60.0 / bpm;
            for id in 0..BOX_PATCH_COUNT {
                for speed in [1.0_f32, 0.65] {
                    let mut v = BoxSiren::new(SR);
                    v.set_speed(speed);
                    v.press(id);
                    let own = v.sweep_ms();
                    v.set_beat(beat * 1_000.0);
                    v.press(id);
                    let on = v.sweep_ms();
                    let name = box_patch(id).name;
                    let ratio = (on / own).max(own / on);
                    assert!(ratio < 1.42, "{name} at {bpm}: {on} ms, by itself {own}");
                    let per_beat = beat * 1_000.0 / on;
                    assert!(SWEEPS_PER_BEAT.iter().any(|n| (n - per_beat).abs() < 1e-3));
                    let starts = sweep_starts(&mut v, secs(4.0));
                    assert!(starts.len() > 2, "{name} at {bpm}: {} sweeps", starts.len());
                    for (k, &at) in starts.iter().enumerate() {
                        #[allow(clippy::cast_precision_loss)]
                        let (at, want) = (at as f32, (k + 1) as f32 * on * 0.001 * SR);
                        assert!((at - want).abs() < 3.0, "{name} at {bpm}: {at}, not {want}");
                    }
                }
            }
        }
    }

    /// The knob turned under a held key changes how many sweeps a beat has;
    /// those that follow are where they would have been all along.
    #[test]
    fn the_knob_never_takes_a_held_siren_off_the_beat() {
        let beat = 60.0 / 75.0_f32;
        let mut v = BoxSiren::new(SR);
        v.set_beat(beat * 1_000.0);
        v.press(0);
        let first = v.sweep_ms();
        let turned = secs(0.83);
        let _ = sweep_starts(&mut v, turned);
        v.set_speed(0.5);
        let then = v.sweep_ms();
        assert!(then > first * 1.9, "{first} ms stayed {then}");
        let every = then * 0.001 * SR;
        let starts = sweep_starts(&mut v, secs(4.0));
        assert!(starts.len() > 6);
        // The turn itself may start one early.
        for &at in starts.iter().filter(|at| **at > 1) {
            #[allow(clippy::cast_precision_loss)]
            let sweeps = (turned + at) as f32 / every;
            let off = (sweeps - sweeps.round()).abs() * every;
            assert!(off < 3.0, "{off} frames off the beat");
        }
    }

    /// A press without a beat goes back to the tone's own pace.
    #[test]
    fn without_a_beat_the_sweep_is_its_own() {
        let mut v = BoxSiren::new(SR);
        v.set_beat(800.0);
        v.press(1);
        assert!((v.sweep_ms() - 400.0).abs() < 1e-2);
        v.set_beat(0.0);
        v.press(1);
        assert!((v.sweep_ms() - 1_000.0 / 2.89).abs() < 1e-2);
    }

    /// Between a sine (nothing above 1.5 kHz) and a raw square: warm.
    #[test]
    fn it_is_a_rounded_square_and_not_a_sine() {
        let x = held(4, 1.0, 0.08);
        let x = &x[secs(0.01)..];
        let f = 409.0;
        let third = crate::blep::measure::tone(x, 3.0 * f, SR);
        let first = crate::blep::measure::tone(x, f, SR);
        let db = 20.0 * (third / first).log10();
        assert!((-20.0..=-9.0).contains(&db), "third harmonic at {db} dB");
    }

    /// Pressing, letting go, re-pressing and changing tone mid-hold are all
    /// smooth: no sample-to-sample step beyond what the tone itself makes.
    #[test]
    fn no_press_or_change_of_tone_clicks() {
        let steepest = |x: &[f32]| {
            x.windows(2)
                .fold(0.0_f32, |m, w| m.max((w[1] - w[0]).abs()))
        };
        let own = (0..BOX_PATCH_COUNT)
            .map(|id| steepest(&held(id, 1.0, 1.0)))
            .fold(0.0, f32::max);
        let mut v = BoxSiren::new(SR);
        let mut all = Vec::new();
        for (id, hold) in [(0, 0.31), (3, 0.17), (1, 0.23), (4, 0.4), (2, 0.05)] {
            v.press(id);
            all.extend(render(&mut v, secs(hold)));
        }
        v.let_go();
        all.extend(render(&mut v, secs(0.02)));
        v.press(0);
        all.extend(render(&mut v, secs(0.2)));
        v.release();
        all.extend(render(&mut v, secs(0.4)));
        // On a beat, with the knob stepping the sweep from one length to
        // the next in the middle of one.
        v.set_beat(800.0);
        for id in 0..BOX_PATCH_COUNT {
            v.set_speed(1.0);
            v.press(id);
            all.extend(render(&mut v, secs(0.33)));
            v.set_speed(0.5);
            all.extend(render(&mut v, secs(0.27)));
        }
        v.release();
        all.extend(render(&mut v, secs(0.4)));
        assert!(
            steepest(&all) <= own * 1.1,
            "a step of {} against the tone's own {own}",
            steepest(&all)
        );
    }

    #[test]
    fn it_adds_to_the_bus_and_leaves_the_rest_alone() {
        let mut v = BoxSiren::new(SR);
        let mut bus = vec![0.25_f32; 64 * 4];
        v.process_block(&mut bus, 4, 2);
        assert!(bus.iter().all(|s| *s == 0.25), "idle changed the bus");
        v.press(0);
        for _ in 0..20 {
            bus.fill(0.25);
            v.process_block(&mut bus, 4, 2);
        }
        assert!(bus.chunks(4).all(|f| f[0] == 0.25 && f[1] == 0.25));
        assert!(bus.chunks(4).any(|f| (f[2] - 0.25).abs() > 0.02));
        assert!(bus.chunks(4).all(|f| f[2] == f[3]));
    }

    #[test]
    fn it_sounds_the_same_at_any_sample_rate() {
        let at = |sr: f32| {
            let mut v = BoxSiren::new(sr);
            v.press(0);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let mut out = vec![0.0_f32; sr as usize * 2 * 2];
            v.process_block(&mut out, 2, 0);
            let crossings = out
                .chunks_exact(2)
                .zip(out.chunks_exact(2).skip(1))
                .filter(|(a, b)| a[0] < 0.0 && b[0] >= 0.0)
                .count();
            (crossings, mean_abs(&out))
        };
        let (n48, l48) = at(48_000.0);
        for sr in [44_100.0, 96_000.0] {
            let (n, l) = at(sr);
            assert!(n.abs_diff(n48) * 50 < n48, "{sr}: {n} cycles, 48 k {n48}");
            assert!((l / l48 - 1.0).abs() < 0.03, "{sr}: level {l}, 48 k {l48}");
        }
    }

    #[test]
    fn the_cheap_maths_is_close_enough() {
        for i in -300..=300 {
            #[allow(clippy::cast_precision_loss)]
            let x = i as f32 / 100.0;
            assert!((exp2(x) / x.exp2() - 1.0).abs() < 1e-5, "2^{x}");
            assert!((soft_tanh(x) - x.tanh()).abs() < 2e-4, "tanh {x}");
        }
        assert!(soft_tanh(100.0) <= 1.0 && soft_tanh(-100.0) >= -1.0);
    }

    #[test]
    fn a_held_siren_renders_without_allocating() {
        let mut v = BoxSiren::new(SR);
        let mut out = vec![0.0_f32; 512];
        assert_no_alloc::assert_no_alloc(|| {
            for id in 0..BOX_PATCH_COUNT {
                v.set_beat(if id % 2 == 0 { 0.0 } else { 800.0 });
                v.press(id);
                v.set_speed(0.7);
                for _ in 0..40 {
                    v.process_block(&mut out, 2, 0);
                }
            }
            v.let_go();
            for _ in 0..100 {
                v.process_block(&mut out, 2, 0);
            }
        });
        assert!(out.iter().all(|s| s.is_finite()));
    }
}
