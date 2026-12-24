//! Reading a record between its samples.
//!
//! A deck rarely plays a track one stored sample per output sample: the
//! file is at 44.1 kHz and the interface at 48, or the platter is off zero.
//! What lies between two samples then has to be worked out. A straight line
//! between them is the cheapest answer and a poor one: on six library tracks
//! at 0 % it took 2 dB off the top octave and left false sound 16 dB under
//! the music there (2026-12-23). A sampled signal has an exact answer, the
//! sum of a `sin x / x` around every sample; this takes the nearest
//! [`REACH`] either side, windowed.
//!
//! **Faster than one sample per sample** the record holds more treble than
//! the output can carry, and what does not fit folds back down as false
//! sound. The reader widens its curve with the speed, which filters that
//! treble off, as the pitch of a real record running that fast carries it
//! out of hearing. Up to [`WIDEST`] times; past that a scratch is a blur.
//!
//! Read exactly on a sample at record speed or below, the answer is that
//! sample, bit for bit. Forwards and backwards read the same.
//!
//! No allocation and no lock after [`table`] has been called once, which
//! whoever owns an audio path does while being built.

use std::sync::OnceLock;

/// Samples read either side of the place asked for, at record speed or
/// below.
pub const REACH: usize = 16;
/// Speed up to which the curve widens to keep treble from folding.
pub const WIDEST: f64 = 4.0;
/// Most frames one read takes in: the size of the buffer a caller fills.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
pub const MOST_FRAMES: usize = 2 * REACH * WIDEST as usize;

/// Points of the curve kept between two samples; straight lines between
/// those are more than 100 dB below the curve's height off it.
const FINE: usize = 512;
/// Shape of the window: 80 dB down past the slope.
const BETA: f64 = 8.0;

/// Frames one read takes in at record speed or below.
const NEAR: usize = 2 * REACH;
/// Frames worked on at once.
const LANES: usize = 4;

/// The windowed curve, worked out once.
pub struct SincTable {
    /// One half of it, from its middle out.
    curve: Box<[f32]>,
    /// The same curve as every read at record speed or below needs it: for
    /// each of [`FINE`] places between two frames, what each frame around
    /// it counts for. Nearly every read there is, laid out so that several
    /// frames go at once.
    near: Box<[[f32; NEAR]]>,
}

/// The one table every reader shares. The first call builds it.
pub fn table() -> &'static SincTable {
    static TABLE: OnceLock<SincTable> = OnceLock::new();
    TABLE.get_or_init(SincTable::build)
}

/// Bessel's `I0`, for the Kaiser window.
fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term) = (1.0f64, 1.0f64);
    for k in 1..60 {
        term *= (x / 2.0 / f64::from(k)).powi(2);
        sum += term;
    }
    sum
}

impl SincTable {
    fn build() -> Self {
        #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
        let curve: Box<[f32]> = (0..=REACH * FINE + 1)
            .map(|i| {
                // Exact on the samples themselves, where rounding in `sin`
                // would leave a trace of every neighbour.
                if i % FINE == 0 {
                    return if i == 0 { 1.0 } else { 0.0 };
                }
                let x = i as f64 / FINE as f64;
                let across = x / REACH as f64;
                if across >= 1.0 {
                    return 0.0;
                }
                let turn = std::f64::consts::PI * x;
                let window = bessel_i0(BETA * (1.0 - across * across).sqrt()) / bessel_i0(BETA);
                (turn.sin() / turn * window) as f32
            })
            .collect();
        let near = (0..=FINE)
            .map(|place| {
                let row: [f32; NEAR] = std::array::from_fn(|k| {
                    if k < REACH {
                        curve[(REACH - 1 - k) * FINE + place]
                    } else {
                        curve[(k - REACH + 1) * FINE - place]
                    }
                });
                // To one in all, so a held level comes back as it is.
                let whole: f32 = row.iter().sum();
                row.map(|weight| weight / whole)
            })
            .collect();
        Self { curve, near }
    }

    /// How a read at `pos`, moving `step` frames per output frame, takes in
    /// the record: the first frame it needs and how many.
    #[must_use]
    #[inline]
    pub fn span(pos: f64, step: f64) -> (i64, usize) {
        let reach = Self::reach(step);
        #[allow(clippy::cast_possible_truncation, clippy::cast_possible_wrap)]
        let first = pos.floor() as i64 - reach as i64 + 1;
        (first, 2 * reach)
    }

    #[inline]
    fn widen(step: f64) -> f64 {
        let speed = step.abs();
        // This way round a NaN reads as record speed.
        if speed > 1.0 {
            speed.min(WIDEST)
        } else {
            1.0
        }
    }

    #[inline]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    #[allow(clippy::cast_precision_loss)]
    fn reach(step: f64) -> usize {
        (REACH as f64 * Self::widen(step)).ceil() as usize
    }

    /// The record at `pos`, given the frames [`Self::span`] asked for.
    #[must_use]
    #[inline]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    pub fn read(&self, frames: &[[f32; 2]], pos: f64, step: f64) -> [f32; 2] {
        let past = (pos - pos.floor()) as f32;
        if let Ok(frames) = <&[[f32; 2]; NEAR]>::try_from(frames) {
            return self.read_near(frames, past);
        }
        let widen = Self::widen(step);
        let half = frames.len() / 2;
        // Places on the kept curve moved per frame of the record.
        let stride = FINE as f32 / widen as f32;
        let last = (REACH * FINE) as f32;
        let (before, after) = frames.split_at(half);
        let (mut sum, mut whole) = ([0.0f32; 2], 0.0f32);
        let mut add = |frame: &[f32; 2], away: f32| {
            let at = (away * stride).min(last);
            let i = at as usize;
            let (a, b) = (self.curve[i], self.curve[i + 1]);
            let weight = a + (b - a) * (at - i as f32);
            sum[0] += frame[0] * weight;
            sum[1] += frame[1] * weight;
            whole += weight;
        };
        for (k, frame) in before.iter().rev().enumerate() {
            add(frame, k as f32 + past);
        }
        for (k, frame) in after.iter().enumerate() {
            add(frame, (k + 1) as f32 - past);
        }
        // Over the weights' own sum rather than the width they should add up
        // to: a held level comes back as it is, wherever it is read.
        [sum[0] / whole, sum[1] / whole]
    }

    /// [`Self::read`] at record speed or below, `past` the frame in the
    /// middle.
    #[inline]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    fn read_near(&self, frames: &[[f32; 2]; NEAR], past: f32) -> [f32; 2] {
        let at = past * FINE as f32;
        let place = (at as usize).min(FINE - 1);
        let along = at - place as f32;
        let (low, high) = (&self.near[place], &self.near[place + 1]);
        let (mut left, mut right) = ([0.0f32; LANES], [0.0f32; LANES]);
        for from in (0..NEAR).step_by(LANES) {
            for lane in 0..LANES {
                let k = from + lane;
                let weight = low[k] + (high[k] - low[k]) * along;
                left[lane] += frames[k][0] * weight;
                right[lane] += frames[k][1] * weight;
            }
        }
        [left.iter().sum(), right.iter().sum()]
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
mod tests {
    use super::*;

    fn read(record: &[f32], pos: f64, step: f64) -> f32 {
        let (first, count) = SincTable::span(pos, step);
        let frames: Vec<[f32; 2]> = (0..count as i64)
            .map(|k| {
                let i = (first + k).clamp(0, record.len() as i64 - 1) as usize;
                [record[i]; 2]
            })
            .collect();
        table().read(&frames, pos, step)[0]
    }

    fn tone(hz: f64, rate: f64, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| (std::f64::consts::TAU * hz * n as f64 / rate).sin() as f32 * 0.5)
            .collect()
    }

    /// Level of `hz` in `signal` and of everything else, in dB re 0.5.
    fn level_and_rest(signal: &[f32], hz: f64, rate: f64) -> (f64, f64) {
        let (mut s, mut c) = (0.0f64, 0.0f64);
        let n = signal.len() as f64;
        let angle = |k: usize| std::f64::consts::TAU * hz * k as f64 / rate;
        for (k, v) in signal.iter().enumerate() {
            s += f64::from(*v) * angle(k).sin();
            c += f64::from(*v) * angle(k).cos();
        }
        let (s, c) = (2.0 * s / n, 2.0 * c / n);
        let rest = signal
            .iter()
            .enumerate()
            .map(|(k, v)| (f64::from(*v) - s * angle(k).sin() - c * angle(k).cos()).powi(2))
            .sum::<f64>()
            / n;
        let db = |x: f64| 20.0 * x.max(1e-12).log10();
        (
            db((s * s + c * c).sqrt() / 0.5),
            db((2.0 * rest).sqrt() / 0.5),
        )
    }

    /// Play `record` for `len` output samples at `step`, clear of its ends.
    fn play(record: &[f32], step: f64, len: usize) -> Vec<f32> {
        (0..len)
            .map(|n| read(record, 200.0 + n as f64 * step, step))
            .collect()
    }

    #[test]
    fn on_a_sample_the_answer_is_that_sample() {
        let record: Vec<f32> = (0..200).map(|n| ((n * 37) % 101) as f32 / 101.0).collect();
        for step in [0.0, 0.3, 1.0, -1.0] {
            for at in 0..200 {
                assert_eq!(read(&record, f64::from(at), step), record[at as usize]);
            }
        }
    }

    /// What the straight line got wrong: a 44.1 kHz file on a 48 kHz
    /// interface, level and false sound through the treble.
    #[test]
    fn a_file_at_44_1_plays_at_48_without_losing_its_treble() {
        let step = 44_100.0 / 48_000.0;
        for hz in [100.0, 1_000.0, 5_000.0, 10_000.0, 14_000.0, 17_000.0] {
            let out = play(&tone(hz, 44_100.0, 30_000), step, 24_000);
            let (level, rest) = level_and_rest(&out, hz, 48_000.0);
            assert!(level.abs() < 0.05, "{hz} Hz: {level:.2} dB");
            assert!(rest < -70.0, "{hz} Hz: false sound at {rest:.1} dB");
        }
    }

    /// Through a scratch's speeds: what fits comes out whole, what does not
    /// is gone rather than folded back into the music.
    #[test]
    fn sped_up_treble_leaves_and_does_not_fold_back() {
        for step in [1.5, 2.0, 3.0] {
            let out = play(&tone(3_000.0, 48_000.0, 60_000), step, 16_000);
            let (level, rest) = level_and_rest(&out, 3_000.0 * step, 48_000.0);
            assert!(
                level.abs() < 0.1 && rest < -60.0,
                "x{step}: {level:.2}, {rest:.1}"
            );

            let gone = 48_000.0 / 2.0 / step * 1.25;
            let out = play(&tone(gone, 48_000.0, 60_000), step, 16_000);
            let loudest = out.iter().fold(0.0f32, |m, v| m.max(v.abs())) / 0.5;
            assert!(
                loudest < 0.01,
                "x{step}: {gone:.0} Hz still there at {loudest}"
            );
        }
    }

    #[test]
    fn backwards_reads_what_forwards_reads() {
        let record = tone(4_321.0, 44_100.0, 4_000);
        for n in 0..500 {
            let at = 300.0 + f64::from(n) * 0.918_75;
            assert_eq!(read(&record, at, 0.918_75), read(&record, at, -0.918_75));
        }
    }

    /// The speed changes all the time under a hand; the sound may not step
    /// where the curve starts to widen.
    #[test]
    fn the_curve_widens_without_a_step() {
        let record = tone(9_000.0, 48_000.0, 2_000);
        let mut last: Option<f32> = None;
        for n in 0..4_000 {
            let step = 0.9 + f64::from(n) * 0.001;
            let now = read(&record, 1_000.37, step);
            if let Some(last) = last {
                assert!((now - last).abs() < 2e-3, "at x{step}: {last} to {now}");
            }
            last = Some(now);
        }
    }

    #[test]
    fn a_nonsense_speed_reads_at_record_speed() {
        let record = tone(1_000.0, 48_000.0, 400);
        assert_eq!(read(&record, 100.4, f64::NAN), read(&record, 100.4, 1.0));
    }
}
