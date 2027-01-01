//! An original dub riddim in A minor, 70 BPM, for the record on the launch page.
//! Echo and spring are Dub's own (dub-dsp). Writes riddim.wav
//! and riddim.peaks to the current folder:
//! `cargo run --release --example riddim`, then
//! `ffmpeg -stream_loop 1 -i riddim.wav -t 55.1 -c:a aac -b:a 112k -movflags +faststart ../riddim.m4a`.
//! With `-- version` it writes the flip side, `version.m4a` and `version.peaks`:
//! the bass from the first bar, the chop and the melodica left in the echo.
use dub_dsp::{Pt2399, SpringReverb};
use std::f32::consts::TAU;
const SR: f32 = 48_000.0;
const BEAT: f32 = 60.0 / 70.0;
const BARS: usize = 16;
struct Rng(u32);
impl Rng {
    fn n(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}
struct Svf {
    a: f32,
    b: f32,
}
impl Svf {
    fn new() -> Self {
        Svf { a: 0.0, b: 0.0 }
    }
    // returns (low, band, high)
    fn run(&mut self, x: f32, hz: f32, q: f32) -> (f32, f32, f32) {
        let g = (std::f32::consts::PI * hz / SR).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let v3 = x - self.b;
        let v1 = a1 * self.a + a2 * v3;
        let v2 = self.b + a2 * self.a + g * a2 * v3;
        self.a = 2.0 * v1 - self.a;
        self.b = 2.0 * v2 - self.b;
        (v2, v1, x - k * v1 - v2)
    }
}
fn hz(m: f32) -> f32 {
    440.0 * 2f32.powf((m - 69.0) / 12.0)
}
fn blep(p: f32, dt: f32) -> f32 {
    if p < dt {
        let t = p / dt;
        t + t - t * t - 1.0
    } else if p > 1.0 - dt {
        let t = (p - 1.0) / dt;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}
fn main() {
    let version = std::env::args().nth(1).as_deref() == Some("version");
    let n = (BARS as f32 * 4.0 * BEAT * SR).round() as usize;
    let mut r = Rng(0x5eed_1973);
    let at = |bar: usize, beat: f32| ((bar as f32 * 4.0 + beat) * BEAT * SR).round() as usize;
    let (mut dr, mut bs, mut mu, mut ec, mut sp) = (
        vec![0f32; n],
        vec![0f32; n],
        vec![0f32; n],
        vec![0f32; n],
        vec![0f32; n],
    );
    let kick = |b: &mut [f32], s: usize, v: f32| {
        let mut p = 0.0;
        for i in 0..(0.34 * SR) as usize {
            if s + i >= b.len() {
                break;
            }
            let t = i as f32 / SR;
            let f = 47.0 + 95.0 * (-t * 34.0).exp();
            p += f / SR;
            let e = (-t * 9.5).exp() * (1.0 - (-t * 1800.0).exp());
            b[s + i] += (p * TAU).sin() * e * v
                + if i < 90 {
                    (1.0 - i as f32 / 90.0) * 0.16 * v
                } else {
                    0.0
                }
        }
    };
    // rim: two short knocks of wood
    let rim = |b: &mut [f32], s: usize, v: f32| {
        for i in 0..(0.07 * SR) as usize {
            if s + i >= b.len() {
                break;
            }
            let t = i as f32 / SR;
            b[s + i] +=
                ((t * 1720.0 * TAU).sin() * 0.6 + (t * 815.0 * TAU).sin()) * (-t * 95.0).exp() * v
        }
    };
    let mut snare = |b: &mut [f32], s: usize, v: f32| {
        let mut f = Svf::new();
        for i in 0..(0.24 * SR) as usize {
            if s + i >= b.len() {
                break;
            }
            let t = i as f32 / SR;
            let (_, bp, hp) = f.run(r.n(), 1900.0, 0.8);
            b[s + i] +=
                ((t * 192.0 * TAU + 1.2 * (-t * 60.0).exp()).sin() * (-t * 26.0).exp() * 0.75
                    + (bp * 0.8 + hp * 0.35) * (-t * 19.0).exp() * 0.62)
                    * v
        }
    };
    let mut r2 = Rng(0x1234_5677);
    let mut hat = |b: &mut [f32], s: usize, v: f32, d: f32| {
        let mut f = Svf::new();
        for i in 0..(0.16 * SR) as usize {
            if s + i >= b.len() {
                break;
            }
            let t = i as f32 / SR;
            let (_, _, h) = f.run(r2.n(), 7600.0, 0.9);
            b[s + i] += h * (-t * d).exp() * v
        }
    };
    // one organ/guitar stab: detuned saws through a moving band-pass
    let stab = |b: &mut [f32], s: usize, notes: &[f32], v: f32, d: f32| {
        let mut f = Svf::new();
        let mut h = Svf::new();
        let mut ph = [0.13f32, 0.41, 0.77, 0.05, 0.6, 0.29];
        for i in 0..(0.5 * SR) as usize {
            if s + i >= b.len() {
                break;
            }
            let t = i as f32 / SR;
            let mut x = 0.0;
            for (k, m) in notes.iter().enumerate() {
                for (j, det) in [0.9975f32, 1.0028].iter().enumerate() {
                    let dt = hz(*m) * det / SR;
                    let q = &mut ph[k * 2 + j];
                    *q = (*q + dt).fract();
                    x += 2.0 * *q - 1.0 - blep(*q, dt)
                }
            }
            let (_, bp, _) = f.run(x * 0.17, 900.0 + 1500.0 * (-t * 22.0).exp(), 0.9);
            let (_, _, y) = h.run(bp, 330.0, 0.7);
            b[s + i] += y * (-t * d).exp() * (1.0 - (-t * 900.0).exp()) * v
        }
    };
    // melodica: reedy pulse, slow vibrato, breath in the attack
    let mut r3 = Rng(0x0bad_cafe);
    let mut reed = |b: &mut [f32], s: usize, m: f32, len: f32, v: f32| {
        let mut p = 0f32;
        let mut f = Svf::new();
        for i in 0..((len + 0.09) * SR) as usize {
            if s + i >= b.len() {
                break;
            }
            let t = i as f32 / SR;
            let dt = hz(m)
                * (1.0 + 0.0052 * (t * 5.3 * TAU).sin() * (t * 4.0).min(1.0)
                    - 0.012 * (-t * 38.0).exp())
                / SR;
            p = (p + dt).fract();
            let w = 0.31;
            let q = (p + 1.0 - w).fract();
            let x = (2.0 * p - 1.0 - blep(p, dt)) - (2.0 * q - 1.0 - blep(q, dt));
            let (lo, bp, _) = f.run(x * 0.5 + r3.n() * 0.035, 1500.0, 0.8);
            let e = (1.0 - (-t * 70.0).exp())
                * if t > len {
                    (-(t - len) * 55.0).exp()
                } else {
                    1.0
                };
            b[s + i] += (lo * 0.7 + bp * 0.5) * e * v
        }
    };
    // bass: two bars, A minor, plays round the one; semitone, start in beats, length in beats
    let line: [(f32, f32, f32); 11] = [
        (33.0, 0.0, 0.42),
        (33.0, 0.5, 0.2),
        (36.0, 0.75, 0.22),
        (33.0, 1.5, 0.42),
        (31.0, 2.5, 0.2),
        (28.0, 2.75, 0.46),
        (31.0, 3.5, 0.4),
        (33.0, 4.0, 0.62),
        (40.0, 5.0, 0.2),
        (38.0, 5.25, 0.2),
        (36.0, 5.5, 0.4),
    ];
    let tail: [(f32, f32, f32); 3] = [(31.0, 6.5, 0.4), (28.0, 7.0, 0.4), (31.0, 7.5, 0.42)];
    let (am, g) = ([57.0, 60.0, 64.0], [55.0, 59.0, 62.0]);
    for bar in 0..BARS {
        let intro = bar < 2 && !version;
        let drop = bar == 8 || bar == 9;
        let last = bar == 7 || bar == 15;
        for q in 0..8 {
            let b = q as f32 * 0.5;
            if !(last && q >= 6) && !(drop && (version || q % 4 != 0)) {
                kick(&mut dr, at(bar, b), if q % 2 == 0 { 0.92 } else { 0.74 })
            }
        }
        for b in [1.0, 3.0] {
            let s = at(bar, b);
            if intro {
                rim(&mut dr, s, 0.5);
                rim(&mut ec, s, 0.32)
            } else if !drop {
                snare(&mut dr, s, 0.62);
                if b > 2.0 && (bar % 4 == 3 || version && bar % 2 == 1) {
                    snare(&mut sp, s, 0.5)
                }
                if version && b > 2.0 && bar >= 10 {
                    snare(&mut ec, s, 0.42)
                }
            } else {
                rim(&mut dr, s, 0.45);
                rim(&mut ec, s, 0.5)
            }
        }
        for e in 0..16 {
            let b = e as f32 * 0.25;
            if drop && e % 2 == 0 {
                continue;
            }
            let (v, d) = match e % 4 {
                0 => (0.10, 80.0),
                2 => (0.23, 30.0),
                _ => (0.065, 95.0),
            };
            hat(&mut dr, at(bar, b), v, d)
        }
        if last {
            for (k, b) in [3.0f32, 3.25, 3.375, 3.5, 3.75].iter().enumerate() {
                let s = at(bar, *b);
                snare(&mut dr, s, 0.4 + 0.07 * k as f32);
                if k == 4 {
                    snare(&mut ec, s, 0.55);
                    snare(&mut sp, s, 0.6)
                }
            }
        }
        // off-beat chop, G on the turn
        if version && matches!(bar, 4..=7 | 12 | 13) {
            stab(&mut ec, at(bar, 0.5), &am, 1.1, 10.0);
            if bar % 2 == 1 {
                stab(&mut ec, at(bar, 2.5), &g, 0.9, 12.0)
            }
        }
        if bar >= 4 && !drop && !version {
            for q in 0..4 {
                let b = q as f32 + 0.5;
                let c = if bar % 2 == 1 && q >= 2 { &g } else { &am };
                stab(&mut mu, at(bar, b), c, 0.62, 17.0);
                if (bar % 4 == 1 && q == 3) || (bar % 4 == 3 && q == 1) {
                    stab(&mut ec, at(bar, b), c, 0.9, 12.0)
                }
            }
        }
        if drop {
            stab(
                &mut ec,
                at(bar, if bar == 8 { 0.5 } else { 2.5 }),
                &am,
                1.25,
                9.0,
            )
        }
    }
    for two in 0..BARS / 2 {
        if two == 0 && !version {
            continue;
        }
        for (m, s, l) in line.iter().chain(tail.iter()) {
            let st = at(two * 2, *s);
            let len = (l * BEAT * SR) as usize;
            let mut p = 0f32;
            let mut f = Svf::new();
            for i in 0..len + 1400 {
                if st + i >= n {
                    break;
                }
                let t = i as f32 / SR;
                p = (p + hz(*m) / SR).fract();
                let tri = 1.0 - 4.0 * (p - 0.5).abs();
                let x = (p * TAU).sin() * 0.9 + tri * 0.45;
                let (lo, _, _) = f.run((x * 1.7).tanh(), 240.0 + 420.0 * (-t * 26.0).exp(), 0.75);
                let e = (1.0 - (-t * 420.0).exp())
                    * if i > len {
                        1.0 - (i - len) as f32 / 1400.0
                    } else {
                        1.0
                    };
                bs[st + i] += lo * e * 0.62
            }
        }
    }
    // the melodica answers twice
    let tune: [(f32, f32, f32); 7] = [
        (76.0, 0.5, 0.42),
        (74.0, 1.0, 0.2),
        (72.0, 1.25, 0.2),
        (74.0, 1.5, 0.75),
        (69.0, 2.75, 0.9),
        (67.0, 4.5, 0.4),
        (69.0, 5.0, 1.3),
    ];
    for start in [4usize, 6, 12, 14] {
        for (k, (m, s, l)) in tune.iter().enumerate() {
            if start % 4 == 2 && k > 3 && !version {
                break;
            }
            let st = at(start, *s);
            if version && start != 14 {
                break;
            }
            if !version {
                reed(&mut mu, st, *m, l * BEAT, 0.2);
            }
            if version || k == 3 || k == 6 || k == 1 {
                reed(&mut ec, st, *m, l * BEAT, 0.3)
            }
        }
    }
    // sends: the PT2399 on three-quarters of a beat at 140, and the spring; the ring carries over the loop
    let st = |m: &[f32]| m.iter().flat_map(|x| [*x, *x]).collect::<Vec<f32>>();
    let mut echo = Pt2399::new(SR);
    echo.set_delay_ms(BEAT * 0.75 * 1000.0 * 0.5);
    echo.snap_delay();
    echo.set_feedback(0.66);
    echo.set_mix(1.0);
    echo.set_filter(0.4);
    let mut wet = st(&ec);
    let dry = wet.clone();
    for _ in 0..2 {
        wet.copy_from_slice(&dry);
        echo.process_block(&mut wet, 2, 0)
    }
    let mut spring = SpringReverb::new(SR);
    spring.set_params(0.72, 3800.0, 1.0, SR);
    let mut ring = vec![0f32; n];
    for _ in 0..2 {
        let dry: Vec<f32> = (0..n).map(|i| sp[i] + 0.12 * ec[i]).collect();
        let mut both = st(&dry);
        spring.process_block(&mut both, 2, 0);
        for i in 0..n {
            ring[i] = both[i * 2] - dry[i];
        }
    }
    let mut out = vec![0f32; n * 2];
    let mut pk = 0f32;
    // the kick ducks the bass a little so the low end stays clear
    let mut duck = 0f32;
    let w = (0.013 * SR) as usize;
    for i in 0..n {
        duck = (duck * 0.9994).max(dr[i].abs().min(1.0));
        let c = dr[i] * 0.95 + bs[i] * (1.0 - 0.3 * duck) * 0.82 + mu[i] * 1.7;
        let e = wet[i * 2] * 0.95;
        let e2 = wet[((i + n - w) % n) * 2] * 0.95;
        let s = ring[i] * 0.55;
        for (ch, v) in [(0, c + e + s), (1, c + e2 - s * 0.6)] {
            let y = (v * 0.98).tanh();
            out[i * 2 + ch] = y;
            pk = pk.max(y.abs())
        }
    }
    let g = 0.89 / pk;
    for x in &mut out {
        *x *= g
    }
    let mut wv = Vec::with_capacity(n * 4 + 44);
    let len = (n * 4) as u32;
    wv.extend(b"RIFF");
    wv.extend((36 + len).to_le_bytes());
    wv.extend(b"WAVEfmt ");
    wv.extend(16u32.to_le_bytes());
    wv.extend(1u16.to_le_bytes());
    wv.extend(2u16.to_le_bytes());
    wv.extend(48000u32.to_le_bytes());
    wv.extend(192000u32.to_le_bytes());
    wv.extend(4u16.to_le_bytes());
    wv.extend(16u16.to_le_bytes());
    wv.extend(b"data");
    wv.extend(len.to_le_bytes());
    for x in &out {
        wv.extend(((x * 32767.0) as i16).to_le_bytes())
    }
    let name = if version { "version" } else { "riddim" };
    std::fs::write(format!("{name}.wav"), wv).unwrap();
    // peaks: 150 columns a beat; the highest sample and how much of it is low, middle and high
    let cols = BARS * 4 * 150;
    let (mut l, mut h) = (Svf::new(), Svf::new());
    let mut p = vec![[0f32; 4]; cols];
    let mono: Vec<f32> = (0..n)
        .map(|i| 0.5 * (out[i * 2] + out[i * 2 + 1]))
        .collect();
    for i in 0..n {
        let c = (i * cols / n).min(cols - 1);
        let (lo, _, r) = l.run(mono[i], 180.0, 0.7);
        let (mi, _, hi) = h.run(r, 2600.0, 0.7);
        for (k, v) in [mono[i], lo, mi, hi].iter().enumerate() {
            p[c][k] = p[c][k].max(v.abs())
        }
    }
    std::fs::write(
        format!("{name}.peaks"),
        p.iter()
            .flat_map(|c| c.map(|v| (v.min(1.0) * 255.0) as u8))
            .collect::<Vec<u8>>(),
    )
    .unwrap();
    println!(
        "{:.3} s, {} columns, peak before {:.2}",
        n as f32 / SR,
        cols,
        pk
    );
}
