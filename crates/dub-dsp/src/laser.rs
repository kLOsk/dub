//! The siren box's **laser**: one falling zap a tap, and a stream of them
//! while the key is held.
//!
//! The chip version it replaced ([`crate::sn76477`]) was at the bottom of its
//! sweep within a tenth of a second and sat there buzzing. What the ear takes
//! for a laser is a fall that never stops falling: even in octaves from the
//! first sample to the last, and fading as it goes (Daniel picked this one by
//! ear, 2026-12-23).
//!
//! A narrow pulse that widens on the way down, rounded off and lightly
//! driven. Zaps overlap: held, the next one fires over the end of the last.
//!
//! ## Real-time safety
//!
//! The fall is a table made in [`Laser::new`]. Everything after is bounded
//! float math over inline state: no allocation, lock, syscall or
//! transcendental. Verified under `assert_no_alloc`.

use crate::blep::pulse;
use crate::dub_snare::soft_tanh;
use crate::echo::one_pole_coeff;

/// Where the fall starts, and how far it goes.
const TOP_HZ: f32 = 3_400.0;
const FALL_OCTAVES: f32 = 3.6;
/// A touch quicker at the top, so the first instant reads as a strike.
const FALL_SHAPE: f32 = 0.85;
/// The fall, and the zap with its fade, seconds.
const FALL_SECS: f32 = 0.27;
const ZAP_SECS: f32 = 0.32;
const FADE_SECS: f32 = 0.05;
const ATTACK_SECS: f32 = 0.000_8;
/// How much of its level a zap has lost at the bottom.
const DIES: f32 = 0.8;
/// How narrow the pulse is at the top; a square at the bottom.
const NARROW: f32 = 0.2;
const ROUND_HZ: f32 = 6_100.0;
const DRIVE: f32 = 1.7;
/// Level-matched to the siren bank (`siren_bank_shots_are_level_matched`).
const VOLUME: f32 = 0.207;

const FALL_STEPS: usize = 128;
/// Zaps that can overlap: at the DUB knob's slowest each lasts 0.49 s, and
/// they fire no closer than a sixth of a second.
const ZAPS: usize = 4;

#[derive(Debug, Clone, Copy)]
struct Zap {
    /// Seconds into itself, at its own speed; past [`ZAP_SECS`] it is over.
    at: f32,
    phase: f32,
    round: [f32; 2],
}

const OVER: Zap = Zap {
    at: ZAP_SECS,
    phase: 0.0,
    round: [0.0; 2],
};

/// The laser voice. Additive: [`Laser::process_block`] sums into the deck's
/// output pair.
#[derive(Debug)]
pub struct Laser {
    dt: f32,
    fall_hz: [f32; FALL_STEPS + 1],
    /// The rounding at half speed and at its own: slowed, a zap is darker.
    round_ends: [f32; 2],
    round_coeff: f32,
    zaps: [Zap; ZAPS],
    newest: usize,
    speed: f32,
    /// Samples from one zap to the next while the key is down, and to the
    /// next one now; 0 = the key is up.
    every: u32,
    left: u32,
}

impl Laser {
    /// A silent voice. Makes the fall's table — not for the audio thread.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = sample_rate.max(1.0);
        #[allow(clippy::cast_precision_loss)]
        let fall_hz = std::array::from_fn(|i| {
            let u = i as f32 / FALL_STEPS as f32;
            TOP_HZ * (-FALL_OCTAVES * u.powf(FALL_SHAPE)).exp2()
        });
        let round_ends = [0.5, 1.0].map(|speed| one_pole_coeff(ROUND_HZ * speed, sr));
        Self {
            dt: 1.0 / sr,
            fall_hz,
            round_ends,
            round_coeff: round_ends[1],
            zaps: [OVER; ZAPS],
            newest: 0,
            speed: 1.0,
            every: 0,
            left: 0,
        }
    }

    /// The key goes down: a zap now, and one every `every_ms` until
    /// [`Laser::let_go`]. RT-safe.
    pub fn press(&mut self, every_ms: f32) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let every = (every_ms * 0.001 / self.dt) as u32;
        self.every = every.max(1);
        self.left = self.every;
        self.fire();
    }

    /// The key comes up: no more of them. The zap in the air plays out.
    /// RT-safe.
    pub fn let_go(&mut self) {
        self.every = 0;
    }

    /// How fast it plays, 1 = its own: lower is deeper and longer. A zap in
    /// the air bends with it. RT-safe.
    pub fn set_speed(&mut self, speed: f32) {
        self.speed = speed.clamp(0.25, 4.0);
        let [half, own] = self.round_ends;
        self.round_coeff = half + (own - half) * (self.speed * 2.0 - 1.0).clamp(0.0, 1.0);
    }

    /// Whether anything sounds or is about to.
    #[must_use]
    pub fn is_sounding(&self) -> bool {
        self.every > 0 || self.zaps.iter().any(|z| z.at < ZAP_SECS)
    }

    /// `0` idle, `1` sounding: the other voices' wire values.
    #[must_use]
    pub fn state_code(&self) -> u8 {
        u8::from(self.is_sounding())
    }

    /// Sum the voice into `out[f·stride + offset ..][..2]`. RT-safe.
    pub fn process_block(&mut self, out: &mut [f32], stride: usize, offset: usize) {
        debug_assert!(stride >= 2 && offset + 2 <= stride);
        if !self.is_sounding() {
            return;
        }
        for frame in out.chunks_exact_mut(stride) {
            if self.every > 0 {
                self.left -= 1;
                if self.left == 0 {
                    self.left = self.every;
                    self.fire();
                }
            }
            let mut s = 0.0;
            for i in 0..ZAPS {
                if self.zaps[i].at < ZAP_SECS {
                    s += self.tick(i);
                }
            }
            frame[offset] += s;
            frame[offset + 1] += s;
        }
    }

    fn fire(&mut self) {
        self.newest = (self.newest + 1) % ZAPS;
        self.zaps[self.newest] = Zap { at: 0.0, ..OVER };
    }

    #[inline]
    fn tick(&mut self, i: usize) -> f32 {
        let z = &mut self.zaps[i];
        let t = z.at;
        let step = self.dt * self.speed;
        z.at += step;

        let u = (t / FALL_SECS).min(1.0);
        #[allow(clippy::cast_precision_loss)]
        let x = u * FALL_STEPS as f32;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let k = (x as usize).min(FALL_STEPS - 1);
        #[allow(clippy::cast_precision_loss)]
        let hz = self.fall_hz[k] + (self.fall_hz[k + 1] - self.fall_hz[k]) * (x - k as f32);

        let inc = hz * step;
        z.phase += inc;
        z.phase -= z.phase.floor();
        let duty = 0.5 - NARROW * (1.0 - u);
        // A narrow pulse leans to one side; centred, it starts without a thump.
        let mut y = pulse(z.phase, inc, duty) - (2.0 * duty - 1.0);
        for r in &mut z.round {
            *r += (y - *r) * self.round_coeff;
            y = *r;
        }
        let level = (t / ATTACK_SECS).min(1.0)
            * (1.0 - DIES * u)
            * ((ZAP_SECS - t) / FADE_SECS).clamp(0.0, 1.0);
        soft_tanh(y * DRIVE) * level * VOLUME
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn render(v: &mut Laser, secs: f32) -> Vec<f32> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let mut out = vec![0.0_f32; (secs * SR) as usize * 2];
        for block in out.chunks_mut(256) {
            v.process_block(block, 2, 0);
        }
        out.chunks_exact(2).map(|f| f[0]).collect()
    }

    fn tap(speed: f32) -> Vec<f32> {
        let mut v = Laser::new(SR);
        v.set_speed(speed);
        v.press(214.0);
        v.let_go();
        render(&mut v, 1.0)
    }

    /// Pitch over `x[from..from + len]`, by its rising zero crossings.
    #[allow(clippy::cast_precision_loss)]
    fn pitch(x: &[f32], from: usize, len: usize) -> f32 {
        let up: Vec<usize> = (from..from + len)
            .filter(|&i| x[i] <= 0.0 && x[i + 1] > 0.0)
            .collect();
        (up.len() - 1) as f32 * SR / (up[up.len() - 1] - up[0]) as f32
    }

    #[allow(clippy::cast_precision_loss)]
    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
    }

    fn ends_at(x: &[f32]) -> usize {
        x.iter().rposition(|s| s.abs() > 1e-4).unwrap_or(0)
    }

    /// The one before it reached the bottom in a tenth of a second and
    /// buzzed there. This one falls and fades all the way.
    #[test]
    fn a_zap_falls_evenly_and_fades_to_its_end() {
        let x = tap(1.0);
        let at = |ms: usize| ms * 48;
        let path: Vec<f32> = [10, 60, 110, 160, 210]
            .iter()
            .map(|&ms| pitch(&x, at(ms), at(40)))
            .collect();
        for w in path.windows(2) {
            let octaves = (w[0] / w[1]).log2();
            assert!((0.45..0.95).contains(&octaves), "{octaves} in {path:?}");
        }
        let level: Vec<f32> = [10, 90, 170, 250]
            .iter()
            .map(|&ms| rms(&x[at(ms)..at(ms + 40)]))
            .collect();
        assert!(level.windows(2).all(|w| w[1] < w[0] * 0.95), "{level:?}");
    }

    #[test]
    fn a_tap_is_one_zap_and_a_held_key_keeps_firing() {
        let one = ends_at(&tap(1.0));
        assert!((13_000..=15_360).contains(&one), "a tap lasts {one}");

        let mut v = Laser::new(SR);
        v.press(214.0);
        let x = render(&mut v, 2.0);
        // Each strike is louder than the end of the one before it.
        for n in 0..9 {
            let from = n * 10_272;
            let loud = rms(&x[from + 240..from + 1_440]);
            let end = rms(&x[from + 8_000..from + 10_000]);
            assert!(loud > end * 1.4, "no strike at {n}: {loud} then {end}");
        }
        v.let_go();
        assert!(ends_at(&render(&mut v, 1.0)) < 15_400);
        assert!(!v.is_sounding());
    }

    #[test]
    fn slower_is_deeper_and_longer() {
        let (own, slow) = (tap(1.0), tap(0.65));
        assert!(pitch(&slow, 960, 1_920) < pitch(&own, 960, 1_920) * 0.8);
        assert!(ends_at(&slow) * 10 > ends_at(&own) * 14);
    }

    #[test]
    fn it_stays_bounded_at_its_busiest_and_at_every_rate() {
        for sr in [44_100.0, 48_000.0, 96_000.0] {
            let mut v = Laser::new(sr);
            v.set_speed(0.65);
            v.press(167.0);
            let x = render(&mut v, 2.0);
            let top = x.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
            assert!((0.1..0.7).contains(&top), "{top} at {sr}");
        }
    }

    #[test]
    fn idle_adds_nothing() {
        let mut v = Laser::new(SR);
        assert_eq!(v.state_code(), 0);
        let mut out = [0.25_f32; 512];
        v.process_block(&mut out, 2, 0);
        assert!(out.iter().all(|s| (*s - 0.25).abs() < f32::EPSILON));
    }

    #[test]
    fn it_is_alloc_free() {
        let mut v = Laser::new(SR);
        let mut out = [0.0_f32; 512];
        assert_no_alloc::assert_no_alloc(|| {
            for i in 0..200_u8 {
                v.set_speed(1.0 - f32::from(i) * 0.001_7);
                if i % 40 == 0 {
                    v.press(167.0);
                }
                v.process_block(&mut out, 2, 0);
            }
            v.let_go();
        });
    }
}
