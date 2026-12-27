//! A limiter for the sum of two records.
//!
//! An analogue mixer has room above full level; a sound card has none, and
//! two loud records on one beat ask for twice of it. This turns the sum down
//! for as long as it is over, looking 1.5 ms ahead so the peak itself is
//! caught, and is not there the rest of the time.

/// The most that comes out.
const CEILING: f32 = 0.97;
const LOOK_AHEAD_SECS: f32 = 0.0015;
/// How long it takes to let go by two thirds.
const RELEASE_SECS: f32 = 0.12;
/// Room for the look-ahead at 192 kHz.
const ROOM: usize = 320;

/// A stereo limiter; both sides are turned down alike.
#[derive(Debug)]
pub struct Limiter {
    held: [[f32; 2]; ROOM],
    at: usize,
    ahead: usize,
    /// The gain that is due, and the steps left to it.
    gain: f32,
    step: f32,
    due: f32,
    hold: usize,
    release: f32,
}

impl Limiter {
    /// Not limiting.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let ahead = ((LOOK_AHEAD_SECS * sample_rate) as usize).clamp(1, ROOM);
        Self {
            held: [[0.0; 2]; ROOM],
            at: 0,
            ahead,
            gain: 1.0,
            step: 0.0,
            due: 1.0,
            hold: 0,
            release: 1.0 - (-1.0 / (RELEASE_SECS * sample_rate)).exp(),
        }
    }

    /// One frame in, the one from 1.5 ms ago out.
    #[inline]
    pub fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let out = self.held[self.at];
        self.held[self.at] = frame;
        self.at = (self.at + 1) % self.ahead;

        let peak = frame[0].abs().max(frame[1].abs());
        let wanted = if peak > CEILING { CEILING / peak } else { 1.0 };
        if wanted < self.due {
            // Down in a straight line, there when this frame comes out.
            #[allow(clippy::cast_precision_loss)]
            let step = (wanted - self.gain) / self.ahead as f32;
            self.due = wanted;
            self.step = self.step.min(step);
            self.hold = self.ahead;
        } else if wanted < 1.0 && wanted <= self.due * 1.05 {
            self.hold = self.ahead;
        }
        if self.hold > 0 {
            self.hold -= 1;
            self.gain = (self.gain + self.step).max(self.due);
        } else {
            self.step = 0.0;
            self.gain += (1.0 - self.gain) * self.release;
            self.due = self.gain;
        }
        // The line above is there in time but for rounding.
        out.map(|x| (x * self.gain).clamp(-1.0, 1.0))
    }
}

/// What a sound card has: beyond this it cuts.
const FULL: f32 = 1.0;
/// Frames it looks through at a time.
const STRETCH: usize = 512;

/// Turns a deck down where it and what is played over it come to more than
/// the sound card has.
///
/// For a deck under a hand: it holds nothing back, so nothing comes later,
/// and up to full level what goes in comes out, bit for bit. It sees a peak
/// coming only as far as the block it is given reaches, and turns down on
/// the spot where that is not far enough.
#[derive(Debug)]
pub struct Overload {
    /// How far down it is: 0 is not at all. Kept as this and not as the
    /// gain, which near 1 has no digits left for the last of the way back.
    down: f32,
    release: f32,
    /// The most a gain may fall from one frame to the next, given notice.
    fall: f32,
    due: [f32; STRETCH],
}

impl Overload {
    /// Not turning anything down.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            down: 0.0,
            release: 1.0 - (-1.0 / (RELEASE_SECS * sample_rate)).exp(),
            fall: 1.0 / (LOOK_AHEAD_SECS * sample_rate),
            due: [1.0; STRETCH],
        }
    }

    /// Whether it is turning down now.
    #[must_use]
    pub fn is_working(&self) -> bool {
        self.down > 0.0
    }

    /// The stereo pair at `offset` of interleaved frames `stride` wide.
    pub fn process_block(&mut self, out: &mut [f32], stride: usize, offset: usize) {
        for part in out.chunks_mut(stride * STRETCH) {
            let mut over = false;
            for (due, f) in self.due.iter_mut().zip(part.chunks_exact(stride)) {
                let peak = f[offset].abs().max(f[offset + 1].abs());
                *due = if peak > FULL { FULL / peak } else { 1.0 };
                over |= peak > FULL;
            }
            if !over && !self.is_working() {
                continue;
            }
            let frames = part.len() / stride;
            for i in (1..frames).rev() {
                self.due[i - 1] = self.due[i - 1].min(self.due[i] + self.fall);
            }
            for (due, f) in self.due.iter().zip(part.chunks_exact_mut(stride)) {
                let back = self.down * (1.0 - self.release);
                // The last ten-thousandth would take for ever.
                self.down = (1.0 - due).max(if back < 1e-4 { 0.0 } else { back });
                for x in &mut f[offset..offset + 2] {
                    *x = (*x * (1.0 - self.down)).clamp(-FULL, FULL);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::tone;

    /// One stereo pair in the middle of four channels, in blocks of `block`.
    fn over(x: &[f32], block: usize) -> Vec<f32> {
        let mut guard = Overload::new(SR);
        let mut wide: Vec<f32> = x
            .chunks_exact(2)
            .flat_map(|f| [9.0, f[0], f[1], -9.0])
            .collect();
        for b in wide.chunks_mut(block * 4) {
            guard.process_block(b, 4, 1);
        }
        assert!(wide.chunks_exact(4).all(|f| f[0] == 9.0 && f[3] == -9.0));
        wide.chunks_exact(4).flat_map(|f| [f[1], f[2]]).collect()
    }

    #[test]
    fn a_deck_up_to_full_level_is_left_alone_to_the_bit() {
        let x = tone(220.0, SR, 48_000, 1.0);
        for block in [64, 333, 2_048] {
            assert_eq!(over(&x, block), x);
        }
    }

    /// A deck and a sample at the auto gain's ceiling, both: +4.6 dB over,
    /// which the interface cut.
    #[test]
    fn a_sample_over_a_loud_deck_is_turned_down_and_not_cut() {
        let x = tone(110.0, SR, 96_000, 1.7);
        for block in [64, 512, 4_096] {
            let y = over(&x, block);
            let top = y.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            assert!(top <= 1.0, "out at {top}");
            // What is left once the tone itself is taken out.
            let half = &y[y.len() / 2..];
            let left: Vec<f64> = half.iter().step_by(2).map(|s| f64::from(*s)).collect();
            let w = std::f64::consts::TAU * 110.0 / f64::from(SR);
            let (mut a, mut b) = (0.0, 0.0);
            for (i, s) in left.iter().enumerate() {
                a += s * (w * i as f64).sin();
                b += s * (w * i as f64).cos();
            }
            let n = left.len() as f64;
            let (a, b) = (2.0 * a / n, 2.0 * b / n);
            let dirt = left
                .iter()
                .enumerate()
                .map(|(i, s)| (s - a * (w * i as f64).sin() - b * (w * i as f64).cos()).powi(2))
                .sum::<f64>()
                / n;
            let db = 10.0 * (dirt / ((a * a + b * b) / 2.0)).log10();
            assert!(db < -30.0, "{db:.1} dB of dirt in blocks of {block}");
        }
    }

    #[test]
    fn it_lets_go_when_the_sample_is_over() {
        let mut x = tone(110.0, SR, 9_600, 1.7);
        x.extend(tone(110.0, SR, 96_000, 0.8));
        let y = over(&x, 256);
        let n = y.len();
        assert_eq!(y[n - 9_600..], x[n - 9_600..]);
    }

    const SR: f32 = 48_000.0;

    fn run(x: &[f32]) -> Vec<f32> {
        let mut l = Limiter::new(SR);
        x.chunks_exact(2)
            .flat_map(|f| l.process([f[0], f[1]]))
            .collect()
    }

    #[test]
    fn under_full_level_it_only_waits() {
        let x = tone(220.0, SR, 4_800, 0.9);
        let y = run(&x);
        let wait = 72 * 2;
        assert_eq!(&y[wait..], &x[..x.len() - wait]);
    }

    #[test]
    fn two_loud_records_come_out_under_full_level_and_unbent() {
        let x = tone(60.0, SR, 48_000, 1.9);
        let y = run(&x);
        let top = y.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!(top <= 0.985, "out at {top}");
        // Turned down, not cut off: a clipped sine would be a square, 3 dB
        // louder than its peak says.
        let half = &y[y.len() / 2..];
        let rms = (half.iter().map(|s| s * s).sum::<f32>() / half.len() as f32).sqrt();
        assert!((rms / top - 0.707).abs() < 0.04, "crest {}", rms / top);
    }

    #[test]
    fn a_kick_out_of_nothing_is_caught() {
        let mut x = vec![0.0_f32; 9_600];
        x[4_800..5_200].fill(1.8);
        let y = run(&x);
        assert!(y.iter().all(|s| s.abs() <= 0.985));
        let after = run(&[x, tone(220.0, SR, 48_000, 0.5)].concat());
        let back = after[after.len() - 4_800..]
            .iter()
            .fold(0.0_f32, |m, s| m.max(*s));
        assert!((back - 0.5).abs() < 0.005, "never let go: {back}");
    }
}
