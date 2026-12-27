//! The one-knob filter of a mixer channel: left takes the top out, right
//! takes the bass out, the middle is nothing at all.
//!
//! Four poles with a little resonance, so the corner talks as it moves.

use crate::glide::{knob_glide_coeff, Glide, Switch};
use crate::svf::{Coeffs, Svf};

/// A knob this close to its middle is off.
const MIDDLE: f32 = 0.03;
/// Where the two sweeps begin and end, in Hz.
const LOW_PASS: [f32; 2] = [18_000.0, 90.0];
const HIGH_PASS: [f32; 2] = [25.0, 7_000.0];
/// The two halves' resonance: together 2 dB up at the corner.
const QS: [f32; 2] = [0.6, 1.5];
/// The corner is worked out this often, in frames.
const EVERY: u32 = 16;

/// One stereo channel's filter knob.
#[derive(Debug)]
pub struct SweepFilter {
    sample_rate: f32,
    /// In or out, and which of the two.
    wet: Switch,
    bass_out: Switch,
    /// How far from the middle, 0 to 1.
    depth: Glide,
    depth_now: f32,
    glide: f32,
    due: u32,
    low: [Coeffs; 2],
    high: [Coeffs; 2],
    state: [[[Svf; 2]; 2]; 2],
}

impl SweepFilter {
    /// In the middle.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let mut filter = Self {
            sample_rate,
            wet: Switch::new(false, sample_rate),
            bass_out: Switch::new(false, sample_rate),
            depth: Glide::new(0.0),
            depth_now: 0.0,
            glide: knob_glide_coeff(sample_rate),
            due: 0,
            low: QS.map(|q| Coeffs::new(LOW_PASS[0], q, sample_rate)),
            high: QS.map(|q| Coeffs::new(HIGH_PASS[0], q, sample_rate)),
            state: [[[Svf::default(); 2]; 2]; 2],
        };
        filter.tune(0.0);
        filter
    }

    /// Turn it, 0 (all the way left) to 1.
    pub fn set(&mut self, at: f32) {
        let off = at.clamp(0.0, 1.0) - 0.5;
        let depth = (off.abs() - MIDDLE) / (0.5 - MIDDLE);
        let out = self.wet.is_silent();
        if depth > 0.0 {
            self.bass_out.set(off > 0.0);
            if out {
                self.bass_out.snap();
            }
        }
        self.wet.set(depth > 0.0);
        self.depth.set(depth.clamp(0.0, 1.0), out);
    }

    fn tune(&mut self, depth: f32) {
        let at = |[from, to]: [f32; 2]| from * (to / from).powf(depth);
        let sr = self.sample_rate;
        self.low = QS.map(|q| Coeffs::new(at(LOW_PASS), q, sr));
        self.high = QS.map(|q| Coeffs::new(at(HIGH_PASS), q, sr));
    }

    /// One frame through.
    #[inline]
    pub fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
        if self.wet.is_silent() {
            // What it last held is not for the next time it comes in.
            self.state = [[[Svf::default(); 2]; 2]; 2];
            self.due = 0;
            return frame;
        }
        let depth = self.depth.next(self.glide);
        if self.due == 0 {
            self.due = EVERY;
            if (depth - self.depth_now).abs() > 1e-5 {
                self.depth_now = depth;
                self.tune(depth);
            }
        }
        self.due -= 1;
        let (wet, bass_out) = (self.wet.next(), self.bass_out.next());
        let mut out = [0.0; 2];
        for ((y, x), [low, high]) in out.iter_mut().zip(frame).zip(&mut self.state) {
            let l = low[0].run(x, self.low[0]).0;
            let l = low[1].run(l, self.low[1]).0;
            let h = high[0].run(x, self.high[0]).2;
            let h = high[1].run(h, self.high[1]).2;
            let filtered = l + (h - l) * bass_out;
            *y = x + (filtered - x) * wet;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::{gain_db, tone};

    const SR: f32 = 48_000.0;

    fn run(f: &mut SweepFilter, x: &mut [f32]) {
        for f2 in x.chunks_exact_mut(2) {
            let y = f.process([f2[0], f2[1]]);
            f2.copy_from_slice(&y);
        }
    }

    fn at(knob: f32, hz: f32) -> f32 {
        let mut f = SweepFilter::new(SR);
        f.set(knob);
        gain_db(hz, SR, |x| run(&mut f, x))
    }

    #[test]
    fn the_middle_is_the_music_itself() {
        let mut f = SweepFilter::new(SR);
        f.set(0.51);
        let dry = tone(440.0, SR, 4_800, 0.5);
        let mut wet = dry.clone();
        run(&mut f, &mut wet);
        assert_eq!(dry, wet);
    }

    #[test]
    fn left_takes_the_top_and_right_takes_the_bass() {
        assert!(at(0.0, 2_000.0) < -60.0, "{}", at(0.0, 2_000.0));
        assert!(at(0.0, 40.0).abs() < 3.0);
        assert!(at(1.0, 200.0) < -60.0, "{}", at(1.0, 200.0));
        assert!(at(1.0, 14_000.0).abs() < 3.0);
        // Just off the middle nothing much is missing yet.
        assert!(at(0.45, 1_000.0).abs() < 0.5);
        assert!(at(0.55, 1_000.0).abs() < 0.5);
    }

    #[test]
    fn a_sweep_across_has_no_click_in_it() {
        let mut f = SweepFilter::new(SR);
        let mut x = tone(110.0, SR, 48_000, 0.5);
        for (i, block) in x.chunks_mut(256).enumerate() {
            f.set((i as f32 / 187.0).min(1.0));
            run(&mut f, block);
        }
        // 110 Hz at 0.5 moves 0.007 a sample; a click is a jump.
        let jump = x
            .chunks_exact(2)
            .map(|f| f[0])
            .collect::<Vec<_>>()
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max);
        assert!(jump < 0.02, "a jump of {jump}");
    }
}
