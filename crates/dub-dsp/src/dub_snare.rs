//! The **dub snare**: one big snare hit thrown into a dark room, the way a dub
//! desk threw them, with the weight a sound system or a dubstep tune wants
//! under it.
//!
//! ## Model
//!
//! A drum and a room:
//!
//! - **Body**: two shell modes, sines that start sharp and drop to pitch in a
//!   few milliseconds. This is the weight; without it a snare is tin.
//! - **Wires**: band-limited noise, a short rattle and a longer one.
//! - **Clap**: three bursts of the same noise a few milliseconds apart, for
//!   the patches that want a crowd in the hit.
//! - **Squash**: the hit holds its level for a moment and goes through a soft
//!   drive. Dub's snares were compressed hard; it is what makes one hit fill
//!   the room.
//! - **Room**: noise that swells in behind the hit and dies away, its top
//!   first, with a low rumble under it as the knob comes up. No delay line in
//!   it, so no note for it to ring at.
//! - **Spring**: [`crate::SpringReverb`], for the drip that says Tubby. Silent
//!   with the knob at 0; it gets the hit without its lows, and near the top
//!   the tank is struck too, as Tubby did. (The first cut went down the old
//!   tank, and every hit sounded of metal: Daniel, 2026-12-23.)
//!
//! One knob, [`DubSnare::set_dub`]: the drum goes deeper and longer, the room
//! and the spring louder, longer and lower. It moves a hit that is ringing.
//!
//! ## Real-time safety
//!
//! The tank is allocated in [`DubSnare::new`]. `hit`, `set_dub` and
//! `process_block` are bounded float math over it and inline state: no
//! allocation, lock, syscall or transcendental. Verified under
//! `assert_no_alloc`.

use crate::echo::one_pole_coeff;
use crate::spring::SpringReverb;

/// A snare: the numbers of one drum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SnarePatch {
    /// Name on the key.
    pub name: &'static str,
    /// The shell's two modes, Hz, with the knob at 0.
    pub body_hz: [f32; 2],
    /// How long the body takes to die away (time constant, ms).
    pub body_ms: f32,
    /// Body level.
    pub body: f32,
    /// How far above its pitch the body starts (1 = an octave).
    pub drop: f32,
    /// The wires' band, Hz.
    pub wires_hz: [f32; 2],
    /// The longer rattle's time constant, ms.
    pub wires_ms: f32,
    /// Wire level.
    pub wires: f32,
    /// Clap level.
    pub clap: f32,
    /// How long the hit holds before it dies away, ms.
    pub hold_ms: f32,
    /// Drive of the shell, before the squash.
    pub drive: f32,
    /// How big the room behind it is.
    pub room: f32,
    /// How much of the hit goes down the spring.
    pub spring: f32,
    /// Output level.
    pub volume: f32,
}

/// The snares.
pub const SNARE_PATCHES: [SnarePatch; 3] = [
    // A tight, high roots snare; most of it is the room.
    SnarePatch {
        name: "Roots",
        body_hz: [214.0, 337.0],
        body_ms: 34.0,
        body: 0.62,
        drop: 0.7,
        wires_hz: [330.0, 3_600.0],
        wires_ms: 62.0,
        wires: 1.75,
        clap: 0.0,
        hold_ms: 6.0,
        drive: 1.6,
        room: 1.0,
        spring: 2.6,
        volume: 0.52,
    },
    // The big one: a deep drum, held and squashed.
    SnarePatch {
        name: "Fat",
        body_hz: [186.0, 296.0],
        body_ms: 48.0,
        body: 0.80,
        drop: 0.9,
        wires_hz: [210.0, 3_000.0],
        wires_ms: 92.0,
        wires: 2.3,
        clap: 0.0,
        hold_ms: 14.0,
        drive: 2.2,
        room: 1.0,
        spring: 1.8,
        volume: 0.44,
    },
    // Half-time weight: the deep drum with a clap on it and a long rattle.
    SnarePatch {
        name: "Heavy",
        body_hz: [196.0, 392.0],
        body_ms: 62.0,
        body: 0.76,
        drop: 1.1,
        wires_hz: [280.0, 4_400.0],
        wires_ms: 135.0,
        wires: 1.7,
        clap: 2.0,
        hold_ms: 12.0,
        drive: 2.2,
        room: 0.9,
        spring: 1.3,
        volume: 0.39,
    },
];

/// Number of snares.
pub const SNARE_PATCH_COUNT: usize = SNARE_PATCHES.len();

/// The clap's bursts, ms after the stick lands.
const CLAP_MS: [f32; 3] = [0.0, 10.0, 21.0];
const CLAP_BURST_MS: f32 = 5.0;
/// The short rattle, and the drop's time constant.
const RATTLE_MS: f32 = 13.0;
const DROP_MS: f32 = 9.0;
const ATTACK_MS: f32 = 0.35;
/// Drive of the squash the whole hit goes through.
const SQUASH: f32 = 1.5;
/// The jump a new hit makes out of a ringing one is faded over this.
const DECLICK_MS: f32 = 1.2;
/// The room swells in over this, so the stick stays in front of it.
const SWELL_MS: f32 = 9.0;
/// The room's top, loud and dying: walls eat the highs first.
const ROOM_OPEN_HZ: f32 = 3_600.0;
const ROOM_DARK_HZ: f32 = 750.0;
/// The room's floor, and the ceiling of the rumble under it.
const ROOM_HP_HZ: f32 = 240.0;
const RUMBLE_HZ: f32 = 170.0;
/// Nothing under this goes down the spring: the body's weight smeared is mud.
const SPRING_HP_HZ: f32 = 380.0;
/// A hit is over once it has been below −80 dB this long.
const FLOOR: f32 = 1.0e-4;
const QUIET_MS: f32 = 250.0;
/// How quickly a hit told to stop does (time constant).
const RELEASE_MS: f32 = 12.0;

/// One dub-snare voice. Additive: [`DubSnare::process_block`] sums into the
/// deck's output pair.
#[derive(Debug)]
pub struct DubSnare {
    dt_ms: f32,
    patch: SnarePatch,

    /// The knob's settings: the drum's pitch and length, the room's level and
    /// length (time constant, ms), and the rumble's level.
    tune: f32,
    length: f32,
    room: f32,
    room_ms: f32,
    rumble: f32,
    kick: f32,

    playing: bool,
    /// Samples since the stick landed.
    age: u32,
    phase: [f32; 2],
    drop: f32,
    body: f32,
    rattle: f32,
    wires: f32,
    clap: f32,
    noise: u32,
    wire_lp: [f32; 2],
    wire_hp: f32,
    wire_coeff: [[f32; 2]; SNARE_PATCH_COUNT],
    /// This hit's own of those.
    wire_band: [f32; 2],
    jump: f32,
    last: f32,

    /// The room: how much of it has swelled in, how much is left, its filters.
    swell: f32,
    ring: f32,
    air: [f32; 2],
    air_hp: f32,
    low: [f32; 2],
    open_coeff: f32,
    dark_coeff: f32,
    air_hp_coeff: f32,
    low_coeff: f32,

    spring: SpringReverb,
    spring_hp: [f32; 2],
    spring_hp_coeff: f32,
    quiet_ms: f32,
    /// Told to stop, and how much of it is left.
    fading: bool,
    fade: f32,
}

impl DubSnare {
    /// A silent voice. Allocates the tank — not for the audio thread.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let mut wire_coeff = [[0.0; 2]; SNARE_PATCH_COUNT];
        for (c, p) in wire_coeff.iter_mut().zip(&SNARE_PATCHES) {
            *c = p.wires_hz.map(|hz| one_pole_coeff(hz, sample_rate));
        }
        let mut snare = Self {
            dt_ms: 1_000.0 / sample_rate,
            patch: SNARE_PATCHES[0],
            tune: 1.0,
            length: 1.0,
            room: 0.0,
            room_ms: 1.0,
            rumble: 0.0,
            kick: 0.0,
            playing: false,
            age: 0,
            phase: [0.0; 2],
            drop: 0.0,
            body: 0.0,
            rattle: 0.0,
            wires: 0.0,
            clap: 0.0,
            noise: 0x2f6e_2b1d,
            wire_lp: [0.0; 2],
            wire_hp: 0.0,
            wire_coeff,
            wire_band: wire_coeff[0],
            jump: 0.0,
            last: 0.0,
            swell: 0.0,
            ring: 0.0,
            air: [0.0; 2],
            air_hp: 0.0,
            low: [0.0; 2],
            open_coeff: one_pole_coeff(ROOM_OPEN_HZ, sample_rate),
            dark_coeff: one_pole_coeff(ROOM_DARK_HZ, sample_rate),
            air_hp_coeff: one_pole_coeff(ROOM_HP_HZ, sample_rate),
            low_coeff: one_pole_coeff(RUMBLE_HZ, sample_rate),
            spring: SpringReverb::new(sample_rate),
            spring_hp: [0.0; 2],
            spring_hp_coeff: one_pole_coeff(SPRING_HP_HZ, sample_rate),
            quiet_ms: 0.0,
            fading: false,
            fade: 1.0,
        };
        snare.set_dub(0.0);
        snare
    }

    /// The DUB knob, 0..1. RT-safe; a ringing hit follows it.
    pub fn set_dub(&mut self, m: f32) {
        let m = m.clamp(0.0, 1.0);
        self.tune = 1.0 - 0.22 * m;
        self.length = 1.0 + 0.45 * m;
        self.room = 0.14 + 0.38 * m;
        self.room_ms = 95.0 + m * (250.0 + 235.0 * m);
        // The thunder comes in over the top half.
        self.rumble = 1.6 * m * m;
        self.kick = 0.6 * m * m;
        self.spring.set_wet(0.95 * m);
        self.spring.set_decay(0.55 + 0.36 * m);
        self.spring.set_tone(0.85 - 0.25 * m);
    }

    /// Hit snare `id`. RT-safe; past the end it does nothing.
    pub fn hit(&mut self, id: usize) {
        let Some(patch) = SNARE_PATCHES.get(id) else {
            return;
        };
        self.patch = *patch;
        self.wire_band = self.wire_coeff[id];
        (self.fading, self.fade) = (false, 1.0);
        // A new hit takes over from one still ringing without a step.
        self.jump = self.last;
        self.playing = true;
        self.age = 0;
        self.phase = [0.0; 2];
        (self.drop, self.body, self.rattle, self.wires) = (1.0, 1.0, 1.0, 1.0);
        self.clap = 0.0;
        (self.swell, self.ring, self.quiet_ms) = (0.0, 1.0, 0.0);
        self.spring.kick(self.kick * patch.spring * 0.5);
    }

    /// Fade out, room and spring with it. RT-safe.
    pub fn release(&mut self) {
        self.fading = self.playing;
    }

    /// Silence, at once. RT-safe.
    fn stop(&mut self) {
        self.playing = false;
        self.spring.reset();
        self.spring_hp = [0.0; 2];
        (self.body, self.rattle, self.wires, self.clap) = (0.0, 0.0, 0.0, 0.0);
        (self.jump, self.last, self.ring) = (0.0, 0.0, 0.0);
    }

    /// Whether the drum itself is sounding (the room may ring on).
    #[must_use]
    pub fn is_sounding(&self) -> bool {
        self.playing && self.body.max(self.wires) > 0.02
    }

    /// `0` idle, `1` sounding: the other voices' wire values.
    #[must_use]
    pub fn state_code(&self) -> u8 {
        u8::from(self.is_sounding())
    }

    /// Sum the voice into `out[f·stride + offset ..][..2]`. RT-safe.
    pub fn process_block(&mut self, out: &mut [f32], stride: usize, offset: usize) {
        debug_assert!(stride >= 2 && offset + 2 <= stride);
        if !self.playing {
            return;
        }
        for frame in out.chunks_exact_mut(stride) {
            let s = self.tick();
            frame[offset] += s;
            frame[offset + 1] += s;
            self.quiet_ms = if s.abs() < FLOOR {
                self.quiet_ms + self.dt_ms
            } else {
                0.0
            };
        }
        if self.quiet_ms > QUIET_MS {
            self.stop();
        }
    }

    #[inline]
    fn tick(&mut self) -> f32 {
        let p = self.patch;
        #[allow(clippy::cast_precision_loss)]
        let t = self.age as f32 * self.dt_ms;
        self.age = self.age.saturating_add(1);
        let dry = if t > 60.0 && self.body.max(self.wires) < FLOOR {
            0.0
        } else {
            self.drum(&p, t)
        };

        self.jump -= self.jump * (self.dt_ms / DECLICK_MS * 3.0).min(1.0);
        let hit = dry * p.volume + self.jump;
        let mut send = hit;
        for low in &mut self.spring_hp {
            *low += (send - *low) * self.spring_hp_coeff;
            send -= *low;
        }
        let near = hit + self.room() * p.room * p.volume;
        // The tank's own amplifier gives way before a roll can pile up in it.
        let far = soft_tanh(self.spring.tick(send * p.spring) * 1.6) / 1.6;
        if self.fading {
            self.fade -= self.fade * self.dt_ms / RELEASE_MS;
        }
        self.last = near * self.fade;
        self.last + far * self.fade
    }

    /// White noise, never the same hit twice (xorshift).
    #[inline]
    fn white(&mut self) -> f32 {
        self.noise ^= self.noise << 13;
        self.noise ^= self.noise >> 17;
        self.noise ^= self.noise << 5;
        #[allow(clippy::cast_precision_loss)]
        let x = self.noise as f32 / u32::MAX as f32;
        x * 2.0 - 1.0
    }

    /// The room behind the hit.
    #[inline]
    fn room(&mut self) -> f32 {
        let dt = self.dt_ms;
        self.swell += (1.0 - self.swell) * dt / SWELL_MS;
        self.ring -= self.ring * dt / self.room_ms;
        let white = self.white();
        let top = self.dark_coeff + (self.open_coeff - self.dark_coeff) * self.ring;
        self.air[0] += (white - self.air[0]) * top;
        self.air[1] += (self.air[0] - self.air[1]) * top;
        self.air_hp += (self.air[1] - self.air_hp) * self.air_hp_coeff;
        self.low[0] += (white - self.low[0]) * self.low_coeff;
        self.low[1] += (self.low[0] - self.low[1]) * self.low_coeff;
        let air = (self.air[1] - self.air_hp) * 3.0;
        (air + self.low[1] * self.rumble * 3.0) * self.room * self.swell * self.ring
    }

    /// The drum at `t` ms.
    #[inline]
    fn drum(&mut self, p: &SnarePatch, t: f32) -> f32 {
        let dt = self.dt_ms;
        self.drop -= self.drop * dt / DROP_MS;
        if t > p.hold_ms {
            self.body -= self.body * dt / (p.body_ms * self.length);
            self.wires -= self.wires * dt / (p.wires_ms * self.length);
        }
        self.rattle -= self.rattle * dt / RATTLE_MS;

        let mut body = 0.0;
        for (i, (phase, hz)) in self.phase.iter_mut().zip(p.body_hz).enumerate() {
            let f = hz * self.tune * (1.0 + p.drop * self.drop);
            *phase += f * dt * 0.001;
            *phase -= phase.floor();
            // The upper mode is a knock and no more: held, the two of them
            // are a chord no drum is tuned to, and it clangs.
            let level = if i == 0 { 1.0 } else { 0.7 * self.rattle };
            body += sine(*phase) * level;
        }

        let white = self.white();
        let [low, high] = self.wire_band;
        self.wire_lp[0] += (white - self.wire_lp[0]) * high;
        self.wire_lp[1] += (self.wire_lp[0] - self.wire_lp[1]) * high;
        self.wire_hp += (self.wire_lp[1] - self.wire_hp) * low;
        let wires = (self.wire_lp[1] - self.wire_hp) * 2.2;

        for at in CLAP_MS {
            if t >= at && t < at + dt {
                self.clap = 1.0;
            }
        }
        self.clap -= self.clap * dt / CLAP_BURST_MS;

        let noise =
            wires * (p.wires * (0.9 * self.rattle + 0.55 * self.wires) + p.clap * self.clap * 0.9);
        let attack = (t / ATTACK_MS).min(1.0);
        // The shell is driven on its own: through one drive with the wires, the
        // low note holds it open and shut and the rattle goes missing.
        let shell = soft_tanh(body * self.body * p.drive) * p.body;
        soft_tanh((shell + noise) * attack * SQUASH)
    }
}

/// `sin(2π·phase)` for `phase` in 0..1: a parabola, corrected once (within
/// 0.1 %).
#[inline]
fn sine(phase: f32) -> f32 {
    let x = if phase > 0.5 { phase - 1.0 } else { phase };
    let y = 8.0 * x - 16.0 * x * x.abs();
    0.225 * (y * y.abs() - y) + y
}

/// `tanh`, bounded and without the call.
#[inline]
pub(crate) fn soft_tanh(x: f32) -> f32 {
    let x = x.clamp(-3.0, 3.0);
    x * (27.0 + x * x) / (27.0 + 9.0 * x * x)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn render(v: &mut DubSnare, secs: f32) -> Vec<f32> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let mut out = vec![0.0_f32; (secs * SR) as usize * 2];
        for block in out.chunks_mut(256) {
            v.process_block(block, 2, 0);
        }
        out.chunks_exact(2).map(|f| f[0]).collect()
    }

    fn hit(id: usize, dub: f32, secs: f32) -> Vec<f32> {
        let mut v = DubSnare::new(SR);
        v.set_dub(dub);
        v.hit(id);
        render(&mut v, secs)
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn db(x: &[f32], from_ms: f32, ms: f32) -> f32 {
        let at = |t: f32| (t * SR / 1_000.0) as usize;
        let w = &x[at(from_ms)..at(from_ms + ms)];
        #[allow(clippy::cast_precision_loss)]
        let mean = w.iter().map(|s| s * s).sum::<f32>() / w.len() as f32;
        10.0 * mean.max(1.0e-12).log10()
    }

    /// Share of `x`'s energy between `lo` and `hi`, by a plain transform.
    fn share(x: &[f32], lo: f32, hi: f32) -> f32 {
        let (mut inside, mut all) = (0.0, 0.0);
        let mut f = 40.0;
        while f < 16_000.0 {
            let step = std::f32::consts::TAU * f / SR;
            let (mut re, mut im) = (0.0, 0.0);
            for (i, s) in x.iter().enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let (sn, cs) = (step * i as f32).sin_cos();
                re += s * cs;
                im += s * sn;
            }
            let e = re * re + im * im;
            all += e;
            if (lo..hi).contains(&f) {
                inside += e;
            }
            f += 10.0;
        }
        inside / all
    }

    /// The rifle it stands in for was tinny ("blechern"): nothing under
    /// 250 Hz and one flat level. Weight below, wires above, and it dies away.
    #[test]
    fn a_snare_has_weight_and_wires_and_dies_away() {
        for (id, p) in SNARE_PATCHES.iter().enumerate() {
            let x = hit(id, 0.0, 0.6);
            let first = &x[..7_200];
            let (low, high) = (share(first, 100.0, 330.0), share(first, 900.0, 8_000.0));
            assert!(low > 0.25, "{}: {low} of it is weight", p.name);
            assert!(high > 0.2, "{}: {high} of it is wires", p.name);
            assert!(db(&x, 0.0, 10.0) > -14.0, "{} is late", p.name);
            let fall = db(&x, 0.0, 10.0) - db(&x, 200.0, 20.0);
            assert!(fall > 10.0, "{} falls {fall} dB in 200 ms", p.name);
        }
    }

    #[test]
    fn the_knob_opens_the_room() {
        for id in 0..SNARE_PATCH_COUNT {
            let tail = |dub| db(&hit(id, dub, 1.0), 600.0, 200.0);
            let (dry, mid, full) = (tail(0.0), tail(0.55), tail(1.0));
            assert!(mid > dry + 10.0 && full > mid + 4.0, "{dry} {mid} {full}");
        }
    }

    /// The first cut went down the old spring, whose fixed resonances made
    /// every hit sound of metal: 13 to 19 dB out of the tail, averaged over
    /// hits. An ideal room's own unevenness measures up to 11.
    #[test]
    fn nothing_in_the_tail_rings() {
        const N: usize = 12_000;
        for (id, p) in SNARE_PATCHES.iter().enumerate() {
            let mut v = DubSnare::new(SR);
            v.set_dub(1.0);
            let hits: Vec<Vec<f32>> = (0..24)
                .map(|_| {
                    v.hit(id);
                    render(&mut v, 0.6)[14_400..14_400 + N].to_vec()
                })
                .collect();
            let power: Vec<f32> = (0..180_u8)
                .map(|k| {
                    let f = 300.0 * 1.012_f32.powi(i32::from(k));
                    let step = std::f32::consts::TAU * f / SR;
                    let sum: f32 = hits
                        .iter()
                        .map(|h| {
                            let (mut re, mut im) = (0.0, 0.0);
                            for (i, s) in h.iter().enumerate() {
                                #[allow(clippy::cast_precision_loss)]
                                let i = i as f32;
                                #[allow(clippy::cast_precision_loss)]
                                let win = (std::f32::consts::PI * i / N as f32).sin();
                                let (sn, cs) = (step * i).sin_cos();
                                re += s * win * cs;
                                im += s * win * sn;
                            }
                            re * re + im * im
                        })
                        .sum();
                    10.0 * sum.max(1.0e-20).log10()
                })
                .collect();
            for (k, w) in power.windows(21).enumerate() {
                #[allow(clippy::cast_precision_loss)]
                let near = w.iter().sum::<f32>() / w.len() as f32;
                let out = w[10] - near;
                assert!(out < 11.0, "{} rings {out} dB out at step {k}", p.name);
            }
        }
    }

    #[test]
    fn the_knob_moves_a_hit_that_is_ringing() {
        let mut v = DubSnare::new(SR);
        v.hit(1);
        render(&mut v, 0.05);
        v.set_dub(1.0);
        let turned = render(&mut v, 0.6);
        let left = &hit(1, 0.0, 0.65)[2_400..];
        assert!(db(&turned, 300.0, 200.0) > db(left, 300.0, 200.0) + 10.0);
    }

    #[test]
    fn every_stop_stays_bounded_and_ends() {
        for (id, p) in SNARE_PATCHES.iter().enumerate() {
            let mut v = DubSnare::new(SR);
            v.set_dub(1.0);
            // A roll into the biggest room, then left alone.
            for _ in 0..16 {
                v.hit(id);
                assert!(render(&mut v, 0.1).iter().all(|s| s.abs() < 1.6));
            }
            render(&mut v, 20.0);
            assert!(!v.playing, "{} never ends", p.name);
        }
    }

    /// A hit over a ringing one starts from where that one was.
    #[test]
    fn hitting_again_does_not_step() {
        let mut v = DubSnare::new(SR);
        v.hit(1);
        let before = render(&mut v, 0.03);
        v.hit(1);
        let after = render(&mut v, 0.002);
        let step = (after[0] - before[before.len() - 1]).abs();
        assert!(step < 0.15, "a step of {step}");
    }

    #[test]
    fn released_it_fades_without_a_step_and_the_next_hit_is_whole() {
        let mut v = DubSnare::new(SR);
        v.set_dub(1.0);
        v.hit(1);
        let before = render(&mut v, 0.1);
        v.release();
        let after = render(&mut v, 0.5);
        assert!((after[0] - before[before.len() - 1]).abs() < 0.15);
        assert!(db(&after, 150.0, 100.0) < -80.0 && !v.playing);
        v.hit(1);
        assert!((db(&render(&mut v, 0.1), 0.0, 50.0) - db(&before, 0.0, 50.0)).abs() < 1.5);
    }

    #[test]
    fn idle_adds_nothing_and_a_key_past_the_end_is_ignored() {
        let mut v = DubSnare::new(SR);
        v.hit(SNARE_PATCH_COUNT);
        assert_eq!(v.state_code(), 0);
        let mut out = [0.25_f32; 512];
        v.process_block(&mut out, 2, 0);
        assert!(out.iter().all(|s| (*s - 0.25).abs() < f32::EPSILON));
    }

    #[test]
    fn it_is_alloc_free() {
        let mut v = DubSnare::new(SR);
        let mut out = [0.0_f32; 512];
        assert_no_alloc::assert_no_alloc(|| {
            for i in 0..200_u8 {
                v.set_dub(f32::from(i) / 200.0);
                if i % 20 == 0 {
                    v.hit(usize::from(i / 20) % SNARE_PATCH_COUNT);
                }
                v.process_block(&mut out, 2, 0);
            }
            v.release();
            v.process_block(&mut out, 2, 0);
        });
    }
}
