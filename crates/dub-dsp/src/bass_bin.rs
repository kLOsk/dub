//! **BASS BIN** — the one big filter knob of a dub desk.
//!
//! King Tubby worked an Altec high-pass by hand: eleven clicks from "nothing
//! happens" to "only the hats are left", and back down on the drop. This is
//! that move, with the other half added: a switch turns the same knob into a
//! low-pass, so the tune can sink into the bass as well as climb out of it.
//!
//! ## Model
//!
//! Three poles (18 dB per octave), the slope a passive studio filter of that
//! kind has and steep enough that a kick is *gone* two clicks up rather than
//! turned down. A one-pole and a resonant two-pole share a cutoff; the
//! two-pole's Q lifts the corner by a decibel or so, which is what makes a
//! passive filter's steps talk. Both halves run all the time, so the switch
//! between them is a crossfade of two warm filters and never a jump.
//!
//! Both are topology-preserving (trapezoidal) integrators, which stay stable
//! while the cutoff moves: the clicks of the knob are glided, not stepped.
//!
//! ## Real-time safety
//!
//! Each click's coefficient comes from a table made at construction. Nothing
//! on the audio thread allocates, locks or calls a transcendental.

use crate::glide::{knob_glide_coeff, Glide, Switch};

/// The knob's clicks, in Hz: 70 Hz to 7.5 kHz.
pub const BASS_BIN_STEPS: [f32; 11] = [
    70.0, 110.0, 160.0, 240.0, 360.0, 540.0, 800.0, 1_200.0, 1_800.0, 3_500.0, 7_500.0,
];

/// Q of the two-pole half. With the one-pole beside it 1.0 is maximally
/// flat; this lifts the corner a little over 1 dB.
const CORNER_Q: f32 = 1.4;

/// One channel's integrators for one half (high-pass or low-pass).
#[derive(Debug, Clone, Copy, Default)]
struct Poles {
    one: f32,
    ic1: f32,
    ic2: f32,
}

/// This sample's coefficients, shared by every channel and both halves.
#[derive(Clone, Copy)]
struct Coeffs {
    /// One-pole: `g / (1 + g)`.
    one: f32,
    a1: f32,
    a2: f32,
    a3: f32,
}

impl Coeffs {
    #[inline]
    fn at(g: f32) -> Self {
        let a1 = 1.0 / (1.0 + g * (g + 1.0 / CORNER_Q));
        let a2 = g * a1;
        Self {
            one: g / (1.0 + g),
            a1,
            a2,
            a3: g * a2,
        }
    }
}

impl Poles {
    /// The one-pole's low half of `x`.
    #[inline]
    fn low(&mut self, x: f32, c: Coeffs) -> f32 {
        let v = (x - self.one) * c.one;
        let low = v + self.one;
        self.one = low + v;
        low
    }

    /// The two-pole's `(band, low)` of `x`.
    #[inline]
    fn two(&mut self, x: f32, c: Coeffs) -> (f32, f32) {
        let v3 = x - self.ic2;
        let v1 = c.a1 * self.ic1 + c.a2 * v3;
        let v2 = self.ic2 + c.a2 * self.ic1 + c.a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        (v1, v2)
    }

    #[inline]
    fn high_pass(&mut self, x: f32, c: Coeffs) -> f32 {
        let x = x - self.low(x, c);
        let (band, low) = self.two(x, c);
        x - band / CORNER_Q - low
    }

    #[inline]
    fn low_pass(&mut self, x: f32, c: Coeffs) -> f32 {
        let x = self.low(x, c);
        self.two(x, c).1
    }
}

/// The filter: an insert, processed in place.
#[derive(Debug)]
pub struct BassBin {
    switch: Switch,
    /// Which half is heard: 0 takes the bass out, 1 takes the top out.
    tops: Switch,
    g: Glide,
    knob_glide: f32,
    step_g: [f32; BASS_BIN_STEPS.len()],
    high: [Poles; 2],
    low: [Poles; 2],
}

impl BassBin {
    /// The filter for `sample_rate`, switched out, on its first click.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let step_g = BASS_BIN_STEPS.map(|hz| {
            let fc = hz.min(sample_rate * 0.45);
            (std::f32::consts::PI * fc / sample_rate).tan()
        });
        Self {
            switch: Switch::new(false, sample_rate),
            tops: Switch::new(false, sample_rate),
            g: Glide::new(step_g[0]),
            knob_glide: knob_glide_coeff(sample_rate),
            step_g,
            high: [Poles::default(); 2],
            low: [Poles::default(); 2],
        }
    }

    /// In or out of the path.
    pub fn set_in(&mut self, on: bool) {
        self.switch.set(on);
    }

    /// Turn the knob to click `step` (past the last is the last).
    pub fn set_step(&mut self, step: usize) {
        let g = self.step_g[step.min(self.step_g.len() - 1)];
        self.g.set(g, self.switch.is_silent());
    }

    /// `false` takes the bass out below the click, `true` takes the top out
    /// above it.
    pub fn set_tops_out(&mut self, on: bool) {
        self.tops.set(on);
        if self.switch.is_silent() {
            self.tops.snap();
        }
    }

    /// Filter one stereo pair of `out` in place.
    pub fn process_block(&mut self, out: &mut [f32], stride: usize, offset: usize) {
        debug_assert!(stride >= 2 && offset + 2 <= stride);
        if self.switch.is_silent() {
            // What it last held is not for the next time it comes in.
            self.high = [Poles::default(); 2];
            self.low = [Poles::default(); 2];
            return;
        }
        for frame in out.chunks_exact_mut(stride) {
            let c = Coeffs::at(self.g.next(self.knob_glide));
            let (wet, tops) = (self.switch.next(), self.tops.next());
            for ch in 0..2 {
                let x = frame[offset + ch];
                let high = self.high[ch].high_pass(x, c);
                let low = self.low[ch].low_pass(x, c);
                let y = high + (low - high) * tops;
                frame[offset + ch] = x + (y - x) * wet;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::{gain_db, tone};

    const SR: f32 = 48_000.0;

    fn bin(step: usize, tops_out: bool) -> BassBin {
        let mut b = BassBin::new(SR);
        b.set_step(step);
        b.set_tops_out(tops_out);
        b.set_in(true);
        b
    }

    fn at(step: usize, tops_out: bool, hz: f32) -> f32 {
        let mut b = bin(step, tops_out);
        gain_db(hz, SR, |x| b.process_block(x, 2, 0))
    }

    #[test]
    fn the_bass_goes_at_18_db_an_octave_and_the_top_is_left_alone() {
        // 800 Hz: an octave under is 18 dB down, two are 36.
        let (one, two) = (at(6, false, 400.0), at(6, false, 200.0));
        assert!((-19.5..=-14.0).contains(&one), "an octave under: {one:.1}");
        assert!(
            (-38.0..=-33.5).contains(&two),
            "two octaves under: {two:.1}"
        );
        assert!(at(6, false, 6_000.0).abs() < 0.3);
    }

    #[test]
    fn the_other_half_takes_the_top_out_the_same_way() {
        let (one, two) = (at(6, true, 1_600.0), at(6, true, 3_200.0));
        assert!((-19.5..=-14.0).contains(&one), "an octave over: {one:.1}");
        assert!((-39.0..=-33.5).contains(&two), "two octaves over: {two:.1}");
        assert!(at(6, true, 100.0).abs() < 0.3);
    }

    #[test]
    fn the_corner_talks_but_never_booms() {
        for tops in [false, true] {
            let most = (0..60)
                .map(|i| at(6, tops, 200.0 * 1.07_f32.powi(i)))
                .fold(f32::MIN, f32::max);
            assert!((0.5..=2.5).contains(&most), "corner at {most:.1} dB");
        }
    }

    #[test]
    fn every_click_is_stable_at_every_rate_while_the_knob_is_thrown_about() {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            let mut b = BassBin::new(sr);
            b.set_in(true);
            let mut peak = 0.0_f32;
            for k in 0..400 {
                b.set_step((k * 7) % 11);
                b.set_tops_out(k % 5 == 0);
                let mut x = tone(90.0 + 13.0 * k as f32, sr, 256, 0.8);
                b.process_block(&mut x, 2, 0);
                peak = x.iter().fold(peak, |p, s| p.max(s.abs()));
            }
            assert!(peak < 2.5, "{sr}: {peak}");
        }
    }

    #[test]
    fn switched_out_it_is_not_there() {
        let mut b = bin(6, false);
        b.set_in(false);
        let mut x = tone(100.0, SR, 512, 0.5);
        b.process_block(&mut x, 2, 0);
        let clean = tone(100.0, SR, 512, 0.5);
        let mut y = clean.clone();
        b.process_block(&mut y, 2, 0);
        assert_eq!(y, clean);
    }
}
