//! A **spring reverb**: the electromechanical tank at the heart of the dub
//! sound (King Tubby's Fisher, Lee "Scratch" Perry's Grampian, and the one
//! built into the Roland RE-201 Space Echo), and the thing Tubby famously
//! *kicked* for thunder.
//!
//! ## Model
//!
//! A spring carries low notes faster than high ones, up to a transition
//! frequency of 4–5 kHz past which it carries next to nothing. An impulse
//! therefore comes out as a short upward chirp, and every trip along the coil
//! bends it further: drip, drip, wash. This is the structure Välimäki, Parker
//! and Abel give for it ("Parametric Spring Reverberation Effect", JAES 2010;
//! Parker's cheaper form, EURASIP JASP 2011), written from the papers:
//!
//! - a delay line with **negative feedback**, and inside that loop a cascade
//!   of [`STAGES`] first-order all-passes, which is what bends the chirp;
//! - the loop run at a fifth of the rate, so that its top *is* the transition
//!   frequency: the cascade's slowest point falls there, and it costs a fifth;
//! - the delay **wandering** by a fraction of a millisecond, so later echoes
//!   smear into a wash. Held still, a loop rings at the same notes for ever.
//! - the faint second set of echoes above the transition (30 dB down) is left
//!   out, as Parker suggests.
//!
//! [`SPRINGS`] springs of different length run side by side, as in a tank.
//! [`SpringReverb::kick`] is the boot.
//!
//! The model before this one (until 2026-12-23) had five all-passes of 5 to
//! 13 ms in a still loop. Those do not bend anything; they are a small box
//! with resonances, up to 19 dB of them, and it sounded of metal (Daniel).
//!
//! ## Real-time safety
//!
//! All storage is allocated in [`SpringReverb::new`]; `process_block`, the
//! setters and `kick` are bounded float math over it: no allocation, lock,
//! syscall or transcendental on the audio thread (`set_params` resolves a
//! coefficient and stays off it). Verified under `assert_no_alloc`.

use crate::echo::one_pole_coeff;
use crate::glide::{knob_glide_coeff, Glide};

/// Springs in the tank. Four, so that they run in one vector.
const SPRINGS: usize = 4;
/// One value per spring.
type Lanes = [f32; SPRINGS];

/// All-passes a chirp goes through on each trip, and their coefficient: some
/// 2 ms for the lowest notes and 40 ms for those at the transition.
const STAGES: usize = 100;
const BEND: f32 = 0.62;

/// The rate the loops run at, near enough; half of it is the transition.
const LOOP_RATE_HZ: f32 = 9_600.0;
/// Where the band ends on the way in and out, against the loop's rate.
const BAND: f32 = 0.42;
/// The four sections of an eighth-order Butterworth.
const BAND_Q: [f32; 4] = [0.509_8, 0.601_3, 0.9, 2.562_9];

/// How long a trip along each spring takes, ms: there and back is the loop,
/// and what is heard is the far end.
const TRIP_MS: Lanes = [29.3, 33.7, 38.9, 44.1];
/// A spring is wound one way or the other.
const WOUND: Lanes = [1.0, -1.0, 1.0, -1.0];
/// How far the loops wander, ms, and how fast: two rates to each spring, none
/// of them in step.
const WANDER_MS: f32 = 0.6;
const WANDER_HZ: [Lanes; 2] = [[0.71, 0.93, 1.13, 0.83], [2.17, 1.79, 2.61, 3.07]];

/// The coil is not perfect: a wave is thrown back a little at every flaw, so
/// each trip arrives with company, and the trips run together into a wash
/// instead of a flutter. Two diffusers in the way back, ms to each spring.
const FLAW_MS: [Lanes; 2] = [[4.3, 5.3, 6.1, 3.7], [11.9, 9.7, 13.3, 10.9]];
const FLAW: f32 = 0.45;

/// Springs pass little bass.
const FLOOR_HZ: f32 = 90.0;
/// Brings the tank to the level its WET has always meant.
const MAKEUP: f32 = 0.6;
/// Keeps a dying loop out of the denormals; far below hearing.
const TICKLE: f32 = 1.0e-20;
const SILENCE: f32 = 1.0e-15;

/// A second-order low-pass section.
#[derive(Debug, Clone, Copy, Default)]
struct Section {
    b0: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl Section {
    fn low_pass(hz: f32, q: f32, sample_rate: f32) -> Self {
        let w = std::f32::consts::TAU * hz / sample_rate;
        let alpha = w.sin() / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 - w.cos()) / 2.0 / a0,
            a1: -2.0 * w.cos() / a0,
            a2: (1.0 - alpha) / a0,
            ..Self::default()
        }
    }

    #[inline]
    fn next(&mut self, x: f32) -> f32 {
        let y = self.b0 * x + self.z1;
        self.z1 = 2.0 * self.b0 * x - self.a1 * y + self.z2;
        self.z2 = self.b0 * x - self.a2 * y;
        y
    }
}

/// Resolution of the knob→damping tables (precomputed so that no `exp` runs
/// on the audio thread).
const MACRO_LUT_LEN: usize = 65;

/// `table` read at `n` (0..1), between its entries.
fn look_up(table: &[f32; MACRO_LUT_LEN], n: f32) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let at = n.clamp(0.0, 1.0) * (MACRO_LUT_LEN - 1) as f32;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let i = (at as usize).min(MACRO_LUT_LEN - 2);
    #[allow(clippy::cast_precision_loss)]
    let frac = at - i as f32;
    table[i] * (1.0 - frac) + table[i + 1] * frac
}

/// A spring-reverb processor. Insert it on a signal: [`SpringReverb::process_block`]
/// adds the reverb tail to whatever is already in the buffer.
#[derive(Debug)]
pub struct SpringReverb {
    /// Samples to one step of the loops, and how far into it we are.
    ratio: u32,
    count: u32,
    band_in: [Section; 4],
    band_out: [Section; 4],

    bend: Box<[Lanes]>,
    line: Box<[Lanes]>,
    mask: usize,
    write: usize,
    /// The loop and the tap at the far end, in steps.
    loop_len: Lanes,
    tap_len: [usize; SPRINGS],
    wander: f32,
    /// The diffusers' rings, one after the other, and their lengths.
    flaws: [Box<[Lanes]>; 2],
    flaw_len: [[usize; SPRINGS]; 2],
    /// Two slow oscillators to each spring: sine, cosine, and their pace.
    sway: [[Lanes; 2]; 2],
    pace: [Lanes; 2],
    damp: Lanes,
    floor: Lanes,
    floor_coeff: f32,
    tickle: f32,

    /// The loop gain, gliding: DECAY taken in steps zippered.
    feedback: Glide,
    damp_coeff: f32,
    loop_glide: f32,
    /// The wet level, gliding: WET taken in steps zippered.
    wet: Glide,
    knob_glide: f32,
    /// Audio has run since construction or [`SpringReverb::reset`]; until
    /// then a knob is taken at once.
    primed: bool,
    /// Pending "kick" excitation injected over the next few samples.
    kick_left: u32,
    kick_level: f32,
    noise: u32,
    /// The loop's rate, for `set_params`.
    loop_rate: f32,
    /// Damping coefficient across the macro's range and the TONE knob's.
    macro_damp: [f32; MACRO_LUT_LEN],
    tone_damp: [f32; MACRO_LUT_LEN],
}

/// The dark end of the Expert TONE knob: the loop low-pass of a dark,
/// dripping tank. The knob is log-spaced from here to [`TONE_HZ_MAX`].
pub const TONE_HZ_MIN: f32 = 800.0;
/// The bright end of the Expert TONE knob: a bright, splashy tank. A spring
/// carries nothing higher.
pub const TONE_HZ_MAX: f32 = 4_000.0;

/// The damping cutoff a TONE knob position (0..1) selects, in Hz — the same
/// curve the table is built from, for the UI's readout.
#[must_use]
pub fn tone_hz(norm: f32) -> f32 {
    let n = norm.clamp(0.0, 1.0);
    TONE_HZ_MIN * (TONE_HZ_MAX / TONE_HZ_MIN).powf(n)
}

impl SpringReverb {
    /// Allocate a spring reverb for `sample_rate`. **Not RT-safe** (allocates
    /// the tank); call at setup.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ratio = (sample_rate / LOOP_RATE_HZ).round().max(1.0) as u32;
        #[allow(clippy::cast_precision_loss)]
        let loop_rate = sample_rate / ratio as f32;
        let band = BAND_Q.map(|q| Section::low_pass(BAND * loop_rate, q, sample_rate));

        let steps = |ms: f32| ms * loop_rate / 1_000.0;
        let loop_len = TRIP_MS.map(|ms| steps(2.0 * ms));
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let tap_len = TRIP_MS.map(|ms| steps(ms) as usize);
        let wander = steps(WANDER_MS);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let longest = (loop_len.iter().fold(0.0_f32, |a, b| a.max(*b)) + wander) as usize + 8;
        let cap = longest.next_power_of_two();

        let mut macro_damp = [0.0; MACRO_LUT_LEN];
        let mut tone_damp = [0.0; MACRO_LUT_LEN];
        for (i, (m_slot, t_slot)) in macro_damp.iter_mut().zip(tone_damp.iter_mut()).enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let m = i as f32 / (MACRO_LUT_LEN - 1) as f32;
            *m_slot = one_pole_coeff(3_600.0 - m * 1_400.0, loop_rate);
            *t_slot = one_pole_coeff(tone_hz(m), loop_rate);
        }
        Self {
            ratio,
            count: 0,
            band_in: band,
            band_out: band,
            bend: vec![[0.0; SPRINGS]; STAGES].into_boxed_slice(),
            line: vec![[0.0; SPRINGS]; cap].into_boxed_slice(),
            mask: cap - 1,
            write: 0,
            loop_len,
            tap_len,
            wander,
            flaws: std::array::from_fn(|_| vec![[0.0; SPRINGS]; cap].into_boxed_slice()),
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            flaw_len: FLAW_MS.map(|lane| lane.map(|ms| steps(ms).max(1.0) as usize)),
            sway: [[[0.0; SPRINGS], [1.0; SPRINGS]]; 2],
            pace: WANDER_HZ
                .map(|lane| lane.map(|hz| 2.0 * (std::f32::consts::PI * hz / loop_rate).sin())),
            damp: [0.0; SPRINGS],
            floor: [0.0; SPRINGS],
            floor_coeff: one_pole_coeff(FLOOR_HZ, loop_rate),
            tickle: TICKLE,
            feedback: Glide::new(0.84),
            damp_coeff: one_pole_coeff(2_600.0, loop_rate),
            loop_glide: knob_glide_coeff(loop_rate),
            wet: Glide::new(0.5),
            knob_glide: knob_glide_coeff(sample_rate),
            primed: false,
            kick_left: 0,
            kick_level: 0.0,
            noise: 0x9e37_79b9,
            loop_rate,
            macro_damp,
            tone_damp,
        }
    }

    /// Live-update the tail: `decay` (0..1 feedback → length), `damping_hz`
    /// (loop low-pass cutoff; lower = darker/shorter highs), `wet` (0..1 wet
    /// gain added to the dry). Coefficients resolved off-RT.
    pub fn set_params(&mut self, decay: f32, damping_hz: f32, wet: f32, _sample_rate: f32) {
        self.damp_coeff = one_pole_coeff(damping_hz, self.loop_rate);
        self.set_decay(decay);
        self.set_wet(wet);
    }

    /// Set only the wet mix (0..1). RT-safe; once audio runs it glides.
    pub fn set_wet(&mut self, wet: f32) {
        self.wet.set(wet.clamp(0.0, 1.0), !self.primed);
    }

    /// Expert DECAY: the tank's feedback (0..1 → tail length). Pure
    /// assignment, RT-safe; the damping is left where TONE put it.
    pub fn set_decay(&mut self, decay: f32) {
        self.feedback.set(decay.clamp(0.0, 0.97), !self.primed);
    }

    /// Expert TONE (0..1, dark → bright): the loop low-pass, from the
    /// `tone_damp` table so no `exp` runs on the audio thread. RT-safe.
    pub fn set_tone(&mut self, norm: f32) {
        self.damp_coeff = look_up(&self.tone_damp, norm);
    }

    /// Advanced **super-knob**: one 0..1 macro grows the tank — 0 = a small,
    /// short, bright room; 1 = a huge, dark, crashing dub tank. RT-safe: the
    /// damping comes from the precomputed `macro_damp` table (no `exp`), so the
    /// engine can call this from the audio thread.
    pub fn set_macro(&mut self, m: f32) {
        let m = m.clamp(0.0, 1.0);
        self.damp_coeff = look_up(&self.macro_damp, m);
        self.set_decay(0.6 + m * 0.37);
        self.set_wet(0.1 + m * 0.8);
    }

    /// Silence the tank and drop a kick not yet played. The storage is a few
    /// thousand values, so the audio thread may call it: a unit coming
    /// back in starts clean instead of replaying what it held.
    pub fn reset(&mut self) {
        self.line.fill([0.0; SPRINGS]);
        self.bend.fill([0.0; SPRINGS]);
        for ring in &mut self.flaws {
            ring.fill([0.0; SPRINGS]);
        }
        for s in self.band_in.iter_mut().chain(&mut self.band_out) {
            (s.z1, s.z2) = (0.0, 0.0);
        }
        (self.damp, self.floor) = ([0.0; SPRINGS], [0.0; SPRINGS]);
        self.kick_left = 0;
        self.feedback.snap();
        self.wet.snap();
        self.primed = false;
    }

    /// Whack the spring — inject a thunder-crash impulse (`level` 0..1).
    pub fn kick(&mut self, level: f32) {
        self.kick_level = level.clamp(0.0, 1.0);
        self.kick_left = 64; // a short excitation burst
    }

    /// Process one stereo block in place, adding the reverb tail:
    /// `out[f·stride + offset ..][..2] += wet · spring(dry)`.
    /// RT-safe: bounded loop, indexed loads/stores, no allocation.
    pub fn process_block(&mut self, out: &mut [f32], stride: usize, offset: usize) {
        debug_assert!(stride >= 2 && offset + 2 <= stride);
        for frame in out.chunks_exact_mut(stride) {
            let wet = self.tick(0.5 * (frame[offset] + frame[offset + 1]));
            frame[offset] += wet;
            frame[offset + 1] += wet;
        }
    }

    /// One sample through the tank: `dry` in, the wet (already at the
    /// `wet` level) out. For a host that mixes the tail itself — the
    /// Space Echo fading its onboard reverb in and out. RT-safe.
    #[inline]
    pub fn tick(&mut self, dry: f32) -> f32 {
        self.primed = true;
        // Kick excitation (a short noise burst into the springs).
        let mut x = dry + self.tickle;
        if self.kick_left > 0 {
            self.kick_left -= 1;
            self.noise = self
                .noise
                .wrapping_mul(1_664_525)
                .wrapping_add(1_013_904_223);
            #[allow(clippy::cast_precision_loss)]
            let n = (self.noise >> 9) as f32 / (1u32 << 23) as f32 - 1.0;
            x += n * self.kick_level;
        }
        for s in &mut self.band_in {
            x = s.next(x);
        }

        self.count += 1;
        let mut y = 0.0;
        if self.count >= self.ratio {
            self.count = 0;
            #[allow(clippy::cast_precision_loss)]
            let hold = self.ratio as f32;
            y = self.step(x) * hold;
        }
        for s in &mut self.band_out {
            y = s.next(y);
        }
        let wet = y * MAKEUP * self.wet.next(self.knob_glide);
        if wet.abs() < SILENCE {
            0.0
        } else {
            wet
        }
    }

    /// One step of the loops.
    #[allow(clippy::needless_range_loop)] // `l` is the spring, across all of them
    fn step(&mut self, x: f32) -> f32 {
        let feedback = self.feedback.next(self.loop_glide);
        self.tickle = -self.tickle;

        // The far end of each loop, where it has wandered to.
        for ([sin, cos], pace) in self.sway.iter_mut().zip(&self.pace) {
            for l in 0..SPRINGS {
                sin[l] += pace[l] * cos[l];
                cos[l] -= pace[l] * sin[l];
            }
        }
        let mut v = [0.0; SPRINGS];
        for l in 0..SPRINGS {
            let sway = 0.6 * self.sway[0][0][l] + 0.4 * self.sway[1][0][l];
            let back = self.read(l, self.loop_len[l] + self.wander * sway);
            self.damp[l] += (back - self.damp[l]) * self.damp_coeff;
            self.floor[l] += (self.damp[l] - self.floor[l]) * self.floor_coeff;
            v[l] = self.damp[l] - self.floor[l];
        }
        for (ring, len) in self.flaws.iter_mut().zip(&self.flaw_len) {
            let mut kept = [0.0; SPRINGS];
            for l in 0..SPRINGS {
                let old = ring[self.write.wrapping_sub(len[l]) & self.mask][l];
                kept[l] = v[l] + FLAW * old;
                v[l] = old - FLAW * kept[l];
            }
            ring[self.write] = kept;
        }
        for l in 0..SPRINGS {
            v[l] = x * WOUND[l] - v[l] * feedback + self.tickle;
        }

        // The coil: low notes run ahead, high ones fall behind.
        // (Spelt out a spring at a time, the compiler runs all four at once.)
        for z in &mut self.bend {
            let y = [
                BEND * v[0] + z[0],
                BEND * v[1] + z[1],
                BEND * v[2] + z[2],
                BEND * v[3] + z[3],
            ];
            *z = [
                v[0] - BEND * y[0],
                v[1] - BEND * y[1],
                v[2] - BEND * y[2],
                v[3] - BEND * y[3],
            ];
            v = y;
        }

        self.line[self.write] = v;
        let mut out = 0.0;
        for (l, tap) in self.tap_len.iter().enumerate() {
            out += self.line[self.write.wrapping_sub(*tap) & self.mask][l];
        }
        self.write = (self.write + 1) & self.mask;
        out * 0.5
    }

    /// Spring `l`'s line, `delay` steps back, through four points: with two,
    /// a wandering loop loses its top on every trip.
    #[inline]
    fn read(&self, l: usize, delay: f32) -> f32 {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let whole = delay as usize;
        #[allow(clippy::cast_precision_loss)]
        let f = delay - whole as f32;
        let at = |back: usize| self.line[self.write.wrapping_sub(back) & self.mask][l];
        let (a, b, c, d) = (at(whole - 1), at(whole), at(whole + 1), at(whole + 2));
        let (up, down, far) = (f + 1.0, f - 1.0, f - 2.0);
        -f * down * far / 6.0 * a + up * down * far / 2.0 * b - up * f * far / 2.0 * c
            + up * f * down / 6.0 * d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    #[test]
    fn tone_table_matches_the_off_rt_coefficient() {
        // The Expert TONE knob reads a table on the audio thread; it must land
        // where `set_params` (the off-RT `exp` path) would for the same Hz.
        let mut a = SpringReverb::new(SR);
        let mut b = SpringReverb::new(SR);
        for i in 0..=8 {
            let n = i as f32 / 8.0;
            a.set_tone(n);
            b.set_params(0.6, tone_hz(n), 0.5, SR);
            assert!(
                (a.damp_coeff - b.damp_coeff).abs() < 1e-6,
                "tone {n}: table {} vs exp {}",
                a.damp_coeff,
                b.damp_coeff
            );
        }
        assert!((tone_hz(0.0) - TONE_HZ_MIN).abs() < 1e-3);
        assert!((tone_hz(1.0) - TONE_HZ_MAX).abs() < 1e-2);
    }

    #[test]
    fn decay_and_tone_are_independent() {
        // DECAY leaves the damping where TONE put it, and TONE leaves the
        // feedback where DECAY put it — two knobs, two parameters.
        let mut s = SpringReverb::new(SR);
        s.set_tone(0.25);
        let damp = s.damp_coeff;
        s.set_decay(0.9);
        assert!((s.damp_coeff - damp).abs() < 1e-9);
        assert!((s.feedback.target() - 0.9).abs() < 1e-6);
        s.set_tone(0.75);
        assert!((s.feedback.target() - 0.9).abs() < 1e-6);
        assert!(s.damp_coeff > damp, "brighter tone = larger coefficient");
    }

    fn rms(a: &[f32]) -> f32 {
        if a.is_empty() {
            return 0.0;
        }
        (a.iter().map(|&x| x * x).sum::<f32>() / a.len() as f32).sqrt()
    }

    /// Feed an impulse through the reverb and return the wet tail only.
    fn impulse_tail(rev: &mut SpringReverb, n: usize) -> Vec<f32> {
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let x = if i == 0 { 1.0 } else { 0.0 };
            let mut buf = [x, x];
            rev.process_block(&mut buf, 2, 0);
            out.push(buf[0] - x); // subtract the dry passthrough → wet only
        }
        out
    }

    /// When the first echo's energy at `hz` arrives, ms: the middle of it, in
    /// a narrow band.
    fn arrival_ms(tail: &[f32], hz: f32) -> f32 {
        let (w, r) = (std::f32::consts::TAU * hz / SR, 0.995_f32);
        let (mut a, mut b, mut sum, mut at) = (0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32);
        for (i, x) in tail.iter().enumerate() {
            let y = x + 2.0 * r * w.cos() * a - r * r * b;
            (b, a) = (a, y);
            sum += y * y;
            at += y * y * i as f32;
        }
        at / sum * 1_000.0 / SR
    }

    /// What makes it a spring: low notes run ahead of high ones.
    #[test]
    fn an_impulse_comes_out_bent() {
        let mut rev = SpringReverb::new(SR);
        rev.set_params(0.0, 4_000.0, 1.0, SR);
        let tail = impulse_tail(&mut rev, SR as usize / 5);
        let path = [600.0, 2_000.0, 3_200.0, 3_900.0].map(|hz| arrival_ms(&tail, hz));
        assert!(path.windows(2).all(|w| w[1] > w[0]), "{path:?}");
        assert!(path[3] > path[0] + 8.0, "hardly a chirp: {path:?}");
    }

    /// The tank before this one rang: up to 29 dB on fixed notes in its tail,
    /// heard as metal. Noise hits, their spectra averaged, may stand no
    /// further out than an ideal room's (which measures 11).
    #[test]
    fn the_tail_rings_on_no_note() {
        const N: usize = 24_000;
        let hits: Vec<Vec<f32>> = (0..16_u32)
            .map(|k| {
                let mut rev = SpringReverb::new(SR);
                rev.set_params(0.88, 2_600.0, 1.0, SR);
                let mut seed = 77 + 104_729 * k;
                let mut out = Vec::with_capacity(12_000 + N);
                for i in 0..12_000 + N {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let n = (seed >> 9) as f32 / (1u32 << 22) as f32 - 1.0;
                    out.push(rev.tick(n * (-(i as f32) / 1_500.0).exp()));
                }
                out.split_off(12_000)
            })
            .collect();
        let level: Vec<f32> = (0..200)
            .map(|k| {
                let step = std::f32::consts::TAU * 400.0 * 1.01_f32.powi(k) / SR;
                let power: f32 = hits
                    .iter()
                    .map(|h| {
                        let (mut re, mut im) = (0.0, 0.0);
                        for (i, s) in h.iter().enumerate() {
                            let win = (std::f32::consts::PI * i as f32 / N as f32).sin();
                            let (sn, cs) = (step * i as f32).sin_cos();
                            re += s * win * cs;
                            im += s * win * sn;
                        }
                        re * re + im * im
                    })
                    .sum();
                10.0 * power.max(1.0e-20).log10()
            })
            .collect();
        for (k, w) in level.windows(21).enumerate() {
            let out = w[10] - w.iter().sum::<f32>() / 21.0;
            assert!(out < 11.0, "rings {out} dB out at step {k}");
        }
    }

    #[test]
    fn impulse_response_spreads_then_decays() {
        let mut rev = SpringReverb::new(SR);
        rev.set_params(0.85, 2_600.0, 1.0, SR);
        let tail = impulse_tail(&mut rev, SR as usize); // 1 s
                                                        // Energy is spread over time (a tail), not a single spike.
        let early = rms(&tail[100..4_000]);
        let mid = rms(&tail[8_000..16_000]);
        assert!(early > 1e-4, "no early reverb energy: {early}");
        assert!(mid > 1e-5, "tail died too fast: {mid}");
        // And it decays: late is quieter than early.
        let late = rms(&tail[40_000..48_000]);
        assert!(
            late < early,
            "tail did not decay: early {early} late {late}"
        );
        assert!(tail.iter().all(|s| s.is_finite()));
    }

    #[test]
    fn tail_eventually_decays_to_near_silence() {
        let mut rev = SpringReverb::new(SR);
        rev.set_params(0.85, 2_600.0, 1.0, SR);
        let tail = impulse_tail(&mut rev, SR as usize * 6); // 6 s
        let end = rms(&tail[(SR as usize * 5)..]);
        assert!(end < 1e-3, "reverb never decayed: {end}");
    }

    #[test]
    fn kick_produces_a_decaying_tail() {
        let mut rev = SpringReverb::new(SR);
        rev.set_params(0.85, 2_600.0, 1.0, SR);
        rev.kick(1.0);
        let mut out = Vec::new();
        for _ in 0..SR as usize {
            let mut buf = [0.0f32, 0.0];
            rev.process_block(&mut buf, 2, 0);
            out.push(buf[0]);
        }
        let early = rms(&out[100..4_000]);
        let late = rms(&out[40_000..48_000]);
        assert!(early > 1e-3, "kick produced no sound: {early}");
        assert!(late < early, "kick tail did not decay");
        assert!(out.iter().all(|s| s.is_finite() && s.abs() <= 4.0));
    }

    /// Reset silences a ringing tank and drops a kick not yet played —
    /// what the engine relies on when the unit comes back in.
    #[test]
    fn reset_silences_the_tank_and_drops_a_pending_kick() {
        let mut rev = SpringReverb::new(SR);
        rev.set_params(0.85, 2_600.0, 1.0, SR);
        rev.kick(1.0);
        let mut buf = [0.0f32; 2 * 4_800];
        rev.process_block(&mut buf, 2, 0);
        assert!(buf.iter().any(|s| s.abs() > 1e-3), "the kick rang nothing");
        rev.kick(1.0);
        rev.reset();
        let mut after = [0.0f32; 2 * 4_800];
        rev.process_block(&mut after, 2, 0);
        assert!(
            after.iter().all(|&s| s == 0.0),
            "the tank rang on after reset"
        );
    }

    #[test]
    fn dry_is_preserved_and_wet_added() {
        let mut rev = SpringReverb::new(SR);
        rev.set_params(0.8, 2_600.0, 0.5, SR);
        // First sample: the springs are empty, so wet ≈ 0 and dry passes through.
        let mut buf = [0.7f32, 0.7];
        rev.process_block(&mut buf, 2, 0);
        assert!((buf[0] - 0.7).abs() < 1e-3, "dry not preserved: {}", buf[0]);
    }

    #[test]
    fn macro_grows_the_tank() {
        let tail = |m: f32| {
            let mut rev = SpringReverb::new(SR);
            rev.set_macro(m);
            let t = impulse_tail(&mut rev, SR as usize * 2);
            rms(&t[(SR as usize)..])
        };
        assert!(tail(0.9) > tail(0.2), "macro did not grow the tail");
    }

    #[test]
    fn process_block_is_alloc_free() {
        let mut rev = SpringReverb::new(SR);
        let mut buf = vec![0.0f32; 256 * 4];
        for (i, s) in buf.iter_mut().enumerate() {
            *s = ((i as f32) * 0.01).sin();
        }
        assert_no_alloc::assert_no_alloc(|| {
            rev.set_params(0.85, 3_000.0, 0.6, SR);
            rev.kick(0.8);
            for _ in 0..256 {
                rev.process_block(&mut buf, 4, 2);
            }
        });
    }
}
