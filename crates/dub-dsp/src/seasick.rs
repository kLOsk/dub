//! **SEASICK** — the phaser, for the swirl Lee Perry put over everything.
//!
//! ## Model
//!
//! The Black Ark's was a Mu-Tron Bi-Phase: two six-stage phasers, each with
//! its own sweep, run one into the other. So is this. The two sweeps turn at
//! different speeds and in opposite directions, so the notches cross and the
//! pattern takes a long time to come round again.
//!
//! Two things a big system asks for:
//!
//! - **The bass stays.** Six stages put the lowest notch at 0.27 of the
//!   sweep frequency, so the sweep starts at 450 Hz and that notch never
//!   comes under 120 Hz. The feedback path has its own bass cut, or the
//!   resonance would pile up at the bottom, where the stages do nothing.
//! - **It works in mono.** Left and right sweep together. A phaser that
//!   sweeps them apart is wide on headphones and half gone when the rig
//!   sums the pair, which most sound systems do.
//!
//! ## Real-time safety
//!
//! The stages' coefficient is read from a table over the sweep, between its
//! entries, so a slow sweep never steps. The sweep itself is a polynomial.

use crate::glide::{knob_glide_coeff, Glide, Switch};

const STAGES: usize = 6;
const TABLE: usize = 512;

/// The sweep, end to end, at full depth.
const SWEEP_LOW_HZ: f32 = 450.0;
const SWEEP_HIGH_HZ: f32 = 4_500.0;

/// The second phaser's sweep against the first: slower, and the other way.
/// The golden ratio is the last number to repeat itself.
const SECOND_RATE: f64 = -0.618_034;

/// Bass cut in the feedback path.
const RESONANCE_FLOOR_HZ: f32 = 220.0;

/// Most of the output that is fed back with the knob full.
const RESONANCE_MAX: f32 = 0.88;

/// One phaser on one channel.
#[derive(Debug, Clone, Copy, Default)]
struct Chain {
    z: [f32; STAGES],
    back: f32,
    floor: f32,
}

impl Chain {
    /// One sample through the six stages with coefficient `a`; `resonance`
    /// of the last output goes round again.
    #[inline]
    fn next(&mut self, x: f32, a: f32, resonance: f32, floor: f32) -> f32 {
        self.floor += (self.back - self.floor) * floor;
        let mut s = x + soft(self.back - self.floor) * resonance;
        for z in &mut self.z {
            let y = a * s + *z;
            *z = s - a * y;
            s = y;
        }
        self.back = s;
        s
    }
}

/// The phaser: an insert, processed in place.
#[derive(Debug)]
pub struct Seasick {
    switch: Switch,
    table: Box<[f32]>,
    /// Where each of the two sweeps is, in turns, 0..1.
    turn: [f64; 2],
    per_sample: f64,
    sample_rate: f32,
    depth: Glide,
    again: Glide,
    mix: Glide,
    knob_glide: f32,
    floor: f32,
    chains: [[Chain; 2]; 2],
}

impl Seasick {
    /// The phaser for `sample_rate`, switched out. Allocates its table.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let table = (0..=TABLE)
            .map(|i| {
                #[allow(clippy::cast_precision_loss)]
                let t = i as f32 / TABLE as f32;
                let hz = SWEEP_LOW_HZ * (SWEEP_HIGH_HZ / SWEEP_LOW_HZ).powf(t);
                let g = (std::f32::consts::PI * hz / sample_rate).tan();
                (g - 1.0) / (g + 1.0)
            })
            .collect();
        let mut s = Self {
            switch: Switch::new(false, sample_rate),
            table,
            turn: [0.0, 0.5],
            per_sample: 0.0,
            sample_rate,
            depth: Glide::new(0.8),
            again: Glide::new(0.4),
            mix: Glide::new(1.0),
            knob_glide: knob_glide_coeff(sample_rate),
            floor: 1.0 - (-std::f32::consts::TAU * RESONANCE_FLOOR_HZ / sample_rate).exp(),
            chains: [[Chain::default(); 2]; 2],
        };
        s.set_speed(0.3);
        s
    }

    /// In or out of the path.
    pub fn set_in(&mut self, on: bool) {
        self.switch.set(on);
    }

    /// Turns of the first wheel per second, 0.02..8.
    pub fn set_speed(&mut self, hz: f32) {
        self.per_sample = f64::from(hz.clamp(0.02, 8.0) / self.sample_rate);
    }

    /// How much of the sweep is used, 0..1.
    pub fn set_depth(&mut self, depth: f32) {
        self.depth
            .set(depth.clamp(0.0, 1.0), self.switch.is_silent());
    }

    /// Resonance, 0..1: from soft to nasal.
    pub fn set_again(&mut self, again: f32) {
        self.again
            .set(again.clamp(0.0, 1.0), self.switch.is_silent());
    }

    /// How deep the notches cut, 0..1; full is as deep as they go.
    pub fn set_mix(&mut self, mix: f32) {
        self.mix.set(mix.clamp(0.0, 1.0), self.switch.is_silent());
    }

    /// Where the two wheels are, in turns, 0..1: what the box draws.
    #[must_use]
    pub fn wheels(&self) -> [f64; 2] {
        self.turn
    }

    /// The stages' coefficient at `turn` of a sweep.
    #[inline]
    fn coeff(&self, turn: f64, depth: f32) -> f32 {
        #[allow(clippy::cast_possible_truncation)]
        let at = 0.5 + 0.5 * wave(turn as f32) * depth;
        #[allow(clippy::cast_precision_loss)]
        let i = at.clamp(0.0, 1.0) * (TABLE as f32 - 1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = i as usize;
        #[allow(clippy::cast_precision_loss)]
        let part = i - n as f32;
        self.table[n] + (self.table[n + 1] - self.table[n]) * part
    }

    /// Phase one stereo pair of `out` in place.
    pub fn process_block(&mut self, out: &mut [f32], stride: usize, offset: usize) {
        debug_assert!(stride >= 2 && offset + 2 <= stride);
        if self.switch.is_silent() {
            self.chains = [[Chain::default(); 2]; 2];
            return;
        }
        for frame in out.chunks_exact_mut(stride) {
            let depth = self.depth.next(self.knob_glide);
            let again = self.again.next(self.knob_glide);
            // Half and half is the deepest a notch gets; past it a phaser
            // turns into a vibrato, so half is where the knob ends.
            let half = 0.5 * self.mix.next(self.knob_glide);
            let wet = self.switch.next();
            // Resonance adds level between the notches; cutting them takes
            // some away.
            let level = (1.0 + 0.36 * half) / (1.0 + 0.5 * again * half);
            let a = [
                self.coeff(self.turn[0], depth),
                self.coeff(self.turn[1], depth),
            ];
            for ch in 0..2 {
                let x = frame[offset + ch];
                let mut y = x;
                for (chain, &a) in self.chains.iter_mut().zip(&a) {
                    let s = chain[ch].next(y, a, again * RESONANCE_MAX, self.floor);
                    y = (y + (s - y) * half) * level;
                }
                frame[offset + ch] = x + (y - x) * wet;
            }
            self.turn[0] = (self.turn[0] + self.per_sample).rem_euclid(1.0);
            self.turn[1] = (self.turn[1] + self.per_sample * SECOND_RATE).rem_euclid(1.0);
        }
    }
}

/// A sine near enough for a sweep (within 0.1 %), `turn` in turns.
#[inline]
pub(crate) fn wave(turn: f32) -> f32 {
    let x = 2.0 * (turn - turn.floor()) - 1.0;
    let y = -4.0 * x * (1.0 - x.abs());
    y * (0.775 + 0.225 * y.abs())
}

/// Straight at low level, bending to ±1.
#[inline]
fn soft(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::{gain_db, tone};

    const SR: f32 = 48_000.0;

    /// Stopped with both wheels where they stand.
    fn still(again: f32) -> Seasick {
        let mut p = Seasick::new(SR);
        p.per_sample = 0.0;
        p.set_again(again);
        p.set_in(true);
        p
    }

    fn sweep(again: f32) -> Vec<(f32, f32)> {
        (0..90)
            .map(|i| {
                let hz = 40.0 * 1.07_f32.powi(i);
                let mut p = still(again);
                (hz, gain_db(hz, SR, |x| p.process_block(x, 2, 0)))
            })
            .collect()
    }

    #[test]
    fn the_wave_is_a_sine() {
        for i in 0..100 {
            let t = i as f32 / 100.0;
            let want = (t * std::f32::consts::TAU).sin();
            assert!((wave(t) - want).abs() < 2e-3, "{t}: {} {want}", wave(t));
        }
    }

    #[test]
    fn it_cuts_deep_notches_and_leaves_the_bass() {
        let s = sweep(0.4);
        let deepest = s.iter().map(|&(_, g)| g).fold(f32::MAX, f32::min);
        assert!(deepest < -18.0, "deepest notch {deepest:.1} dB");
        for &(hz, g) in s.iter().filter(|(hz, _)| *hz < 70.0) {
            assert!(g.abs() < 2.5, "{hz:.0} Hz at {g:.1} dB");
        }
    }

    #[test]
    fn full_resonance_sings_without_blowing_up() {
        let most = sweep(1.0)
            .into_iter()
            .map(|(_, g)| g)
            .fold(f32::MIN, f32::max);
        assert!((3.0..=16.0).contains(&most), "{most:.1} dB");
        let mut p = Seasick::new(SR);
        p.set_again(1.0);
        p.set_speed(8.0);
        p.set_in(true);
        let mut x = tone(700.0, SR, 48_000 * 4, 0.9);
        p.process_block(&mut x, 2, 0);
        let peak = x.iter().fold(0.0_f32, |p, s| p.max(s.abs()));
        assert!(peak < 4.0, "{peak}");
    }

    #[test]
    fn both_speakers_sweep_together() {
        let mut p = Seasick::new(SR);
        p.set_speed(2.0);
        p.set_in(true);
        let mut x = tone(900.0, SR, 9_600, 0.5);
        p.process_block(&mut x, 2, 0);
        assert!(x.chunks_exact(2).all(|f| f[0].to_bits() == f[1].to_bits()));
    }

    #[test]
    fn the_wheels_turn_against_each_other_at_the_speed_set() {
        let mut p = Seasick::new(SR);
        p.set_speed(0.25);
        p.set_in(true);
        let mut x = tone(900.0, SR, 48_000, 0.5);
        p.process_block(&mut x, 2, 0);
        let [a, b] = p.wheels();
        assert!((a - 0.25).abs() < 1e-3, "{a}");
        assert!((b - (0.5 - 0.25 * 0.618)).abs() < 1e-3, "{b}");
    }
}
