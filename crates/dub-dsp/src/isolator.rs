//! A three-band isolator: a mixer channel's HIGH, MID and LOW.
//!
//! Two crossovers of the kind loudspeakers have (Linkwitz-Riley, 24 dB per
//! octave), so a band turned all the way down is gone and not just quieter,
//! which is what a sound-system mixer is played for. The three add up to a
//! flat response at every setting that is flat; only the phase turns, as it
//! does in every isolator.
//!
//! Real-time safe: coefficients at construction, multiply-adds after that.

use crate::glide::{knob_glide_coeff, Glide};
use crate::svf::{Coeffs, Svf};

/// Where the bands meet, in Hz: under the snare's body, over the voice's.
const CROSSOVERS: [f32; 2] = [240.0, 2_500.0];
const BUTTERWORTH_Q: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// A knob this close to its middle is in the middle.
const MIDDLE: f32 = 0.015;

/// A band's gain with its knob at `at` (0 all the way left, 1 right): gone,
/// as it is in the middle, 6 dB up.
#[must_use]
pub fn isolator_gain(at: f32) -> f32 {
    let off = at.clamp(0.0, 1.0) - 0.5;
    if off.abs() < MIDDLE {
        1.0
    } else if off < 0.0 {
        let left = (at.max(0.0)) / (0.5 - MIDDLE);
        left * left
    } else {
        1.0 + (off - MIDDLE) / (0.5 - MIDDLE)
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Split {
    first: Svf,
    low: Svf,
    high: Svf,
}

impl Split {
    #[inline]
    fn run(&mut self, x: f32, c: Coeffs) -> (f32, f32) {
        let (low, _, high) = self.first.run(x, c);
        (self.low.run(low, c).0, self.high.run(high, c).2)
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Channel {
    at_low: Split,
    at_high: Split,
    /// The upper crossover turns the phase of what goes through it; the low
    /// band has to turn with it or they meet askew.
    turned: Svf,
}

/// One stereo channel's three knobs.
#[derive(Debug)]
pub struct Isolator {
    c: [Coeffs; 2],
    channels: [Channel; 2],
    low: Glide,
    mid: Glide,
    high: Glide,
    glide: f32,
}

impl Isolator {
    /// All three in the middle.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            c: CROSSOVERS.map(|hz| Coeffs::new(hz, BUTTERWORTH_Q, sample_rate)),
            channels: [Channel::default(); 2],
            low: Glide::new(1.0),
            mid: Glide::new(1.0),
            high: Glide::new(1.0),
            glide: knob_glide_coeff(sample_rate),
        }
    }

    /// Turn LOW, 0 to 1.
    pub fn set_low(&mut self, at: f32) {
        self.low.set(isolator_gain(at), false);
    }

    /// Turn MID, 0 to 1.
    pub fn set_mid(&mut self, at: f32) {
        self.mid.set(isolator_gain(at), false);
    }

    /// Turn HIGH, 0 to 1.
    pub fn set_high(&mut self, at: f32) {
        self.high.set(isolator_gain(at), false);
    }

    /// One frame through.
    #[inline]
    pub fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let gains = [
            self.low.next(self.glide),
            self.mid.next(self.glide),
            self.high.next(self.glide),
        ];
        let c = self.c;
        let mut out = [0.0; 2];
        for ((y, x), ch) in out.iter_mut().zip(frame).zip(&mut self.channels) {
            let (low, rest) = ch.at_low.run(x, c[0]);
            let (mid, high) = ch.at_high.run(rest, c[1]);
            let (l, b, h) = ch.turned.run(low, c[1]);
            let low = l - b / BUTTERWORTH_Q + h;
            *y = low * gains[0] + mid * gains[1] + high * gains[2];
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::gain_db;

    const SR: f32 = 48_000.0;

    fn at(hz: f32, turn: impl Fn(&mut Isolator)) -> f32 {
        let mut iso = Isolator::new(SR);
        turn(&mut iso);
        gain_db(hz, SR, |x| {
            for f in x.chunks_exact_mut(2) {
                let y = iso.process([f[0], f[1]]);
                f.copy_from_slice(&y);
            }
        })
    }

    #[test]
    fn in_the_middle_it_is_not_there() {
        for hz in [
            40.0, 100.0, 240.0, 700.0, 1_500.0, 2_500.0, 6_000.0, 15_000.0,
        ] {
            let db = at(hz, |_| {});
            assert!(db.abs() < 0.05, "{hz} Hz: {db} dB");
            let db = at(hz, |i| {
                i.set_low(0.51);
                i.set_mid(0.49);
                i.set_high(0.5);
            });
            assert!(db.abs() < 0.05, "{hz} Hz, a hair off: {db} dB");
        }
    }

    #[test]
    fn a_band_turned_down_is_gone_and_the_others_stay() {
        assert!(at(60.0, |i| i.set_low(0.0)) < -45.0);
        assert!(at(100.0, |i| i.set_low(0.0)) < -28.0);
        assert!(at(1_000.0, |i| i.set_low(0.0)).abs() < 0.3);
        assert!(at(800.0, |i| i.set_mid(0.0)) < -30.0);
        assert!(at(60.0, |i| i.set_mid(0.0)).abs() < 0.3);
        assert!(at(12_000.0, |i| i.set_mid(0.0)).abs() < 0.3);
        assert!(at(12_000.0, |i| i.set_high(0.0)) < -45.0);
        assert!(at(700.0, |i| i.set_high(0.0)).abs() < 0.3);
    }

    #[test]
    fn all_the_way_right_is_6_db() {
        for (hz, turn) in [
            (50.0, Isolator::set_low as fn(&mut Isolator, f32)),
            (800.0, Isolator::set_mid),
            (12_000.0, Isolator::set_high),
        ] {
            let db = at(hz, |i| turn(i, 1.0));
            assert!((db - 6.0).abs() < 0.3, "{hz} Hz: {db} dB");
        }
    }

    #[test]
    fn the_knob_has_no_jump_in_it() {
        let mut last = isolator_gain(0.0);
        assert_eq!(last, 0.0);
        for i in 1..=1_000 {
            let g = isolator_gain(i as f32 / 1_000.0);
            assert!(g >= last && g - last < 0.006, "{last} → {g} at {i}");
            last = g;
        }
        assert!((last - 2.0).abs() < 1e-6);
    }
}
