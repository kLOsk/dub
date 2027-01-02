//! The vinyl curve. A record is cut with the bass turned down and the treble
//! turned up, and a phono input turns both back. The SL 1's only amplifies:
//! a record through THRU came out of it thin and quiet (Daniel, 2027-01-01),
//! so Dub does the other half here, and everything above `dub-audio` gets
//! from this box what it gets from any other.

use std::f64::consts::TAU;

use super::packets::RATE;

/// One channel's way through the playback curve (RIAA), 0 dB at 1 kHz.
#[derive(Debug, Clone, Copy)]
pub(super) struct VinylCurve {
    /// What the fraction below keeps of its last two outputs.
    poles: [f64; 2],
    /// And adds of its last two inputs.
    zeros: [f64; 2],
    gain: f64,
    below: f64,
    state: [f64; 2],
    last: f64,
    out: f64,
}

impl VinylCurve {
    pub(super) fn new() -> Self {
        let rate = f64::from(RATE);
        let falls_in = |secs: f64| (-1.0 / (rate * secs)).exp();
        // The two corners in the bass are the standard's own. The third,
        // 75 us, lies so near the top of what 44.1 kHz can carry that its
        // place is fitted, with a zero to help: within 0.24 dB of the
        // standard from 20 Hz to 20 kHz.
        let (bass, mid) = (falls_in(3_180e-6), falls_in(318e-6));
        let (treble, fitted) = (0.725_642, -0.195_625);
        Self {
            poles: [bass + treble, -bass * treble],
            zeros: [-(mid + fitted), mid * fitted],
            gain: 0.232_232_515,
            // The curve lifts what lies still tenfold. No needle brings
            // anything down there but the warp of the record.
            below: (-TAU * 7.0 / rate).exp(),
            state: [0.0; 2],
            last: 0.0,
            out: 0.0,
        }
    }

    pub(super) fn next(&mut self, sample: f32) -> f32 {
        let held = f64::from(sample) * self.gain
            + self.poles[0] * self.state[0]
            + self.poles[1] * self.state[1];
        let curved = held + self.zeros[0] * self.state[0] + self.zeros[1] * self.state[1];
        self.state = [held, self.state[0]];
        self.out = curved - self.last + self.below * self.out;
        self.last = curved;
        #[allow(clippy::cast_possible_truncation)] // a sample
        {
            self.out as f32
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What comes out of a tone at `hz`, in dB of what goes in.
    fn gain_at(hz: f64) -> f64 {
        let mut curve = VinylCurve::new();
        let (mut told, mut heard) = (0.0, 0.0);
        for n in 0..RATE * 2 {
            let sample = (TAU * hz * f64::from(n) / f64::from(RATE)).sin() * 0.1;
            #[allow(clippy::cast_possible_truncation)]
            let out = f64::from(curve.next(sample as f32));
            if n >= RATE {
                told += sample * sample;
                heard += out * out;
            }
        }
        10.0 * (heard / told).log10()
    }

    /// The standard's own table.
    #[test]
    fn a_record_comes_out_as_it_was_mixed() {
        for (hz, want) in [
            (50.0, 16.95),
            (100.0, 13.09),
            (200.0, 8.22),
            (500.0, 2.65),
            (1_000.0, 0.0),
            (2_000.0, -2.59),
            (5_000.0, -8.21),
            (10_000.0, -13.73),
            (20_000.0, -19.62),
        ] {
            let got = gain_at(hz);
            assert!((got - want).abs() < 0.3, "{hz} Hz: {got:.2} for {want}");
        }
    }

    #[test]
    fn what_lies_still_does_not_get_through() {
        let mut curve = VinylCurve::new();
        let last = (0..RATE * 2).map(|_| curve.next(0.01)).last();
        assert!(last.is_some_and(|s| s.abs() < 1e-4), "{last:?}");
    }
}
