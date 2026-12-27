//! A voice saying "ahh", said again by breath alone: noise that moves as the
//! voice did, in a block between 750 and 1650 Hz whose bottom slides down,
//! with a low tone coming in after a third of a second. That is how the
//! classic one is built (measured, 2026-12-27); no sound of it is in here.
//! `breath <wav> <from> <to> <out.wav> key=value...`; Dub's own is `hold=0.47`.
use samples::{curve, fft, save, Failed, HOP, N, SR};
use std::collections::HashMap;
use std::f32::consts::TAU;
/// How the breath is balanced at the start of the word and at its end.
const EARLY: &[(f32, f32)] = &[
    (90., -40.),
    (300., -30.),
    (600., -22.),
    (720., -4.),
    (820., 0.),
    (1600., 0.),
    (1760., -16.),
    (2100., -18.),
    (2700., -13.),
    (3400., -10.),
    (4400., -12.),
    (5200., -15.),
    (6500., -20.),
    (8000., -30.),
];
const LATE: &[(f32, f32)] = &[
    (90., -38.),
    (190., -14.),
    (260., 2.),
    (330., 1.),
    (400., -15.),
    (470., -13.),
    (550., -3.),
    (820., 0.),
    (1560., -1.),
    (1720., -17.),
    (2200., -24.),
    (3000., -22.),
    (4500., -21.),
    (6500., -27.),
    (8000., -38.),
];
fn main() -> Result<(), Failed> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 5 {
        return Err("breath <wav> <from> <to> <out.wav> key=value...".into());
    }
    let mut k: HashMap<&str, f32> = HashMap::new();
    for (name, v) in a[5..].iter().filter_map(|s| s.split_once('=')) {
        k.insert(name, v.parse()?);
    }
    let get = |n: &str, d: f32| k.get(n).copied().unwrap_or(d);
    // you: how much of the voice's own colour stays. voice: how much of it
    // is heard under the breath. shape: the word's balance. hold: seconds
    // before it falls (0: the voice's own level). buzz: a machine's throat.
    let (you, voice, shape, hold, buzz) = (
        get("you", 0.0),
        get("voice", 0.0),
        get("shape", 1.0),
        get("hold", 0.0),
        get("buzz", 0.0),
    );
    let mut r = hound::WavReader::open(&a[1])?;
    let full = (1_i64 << (r.spec().bits_per_sample - 1)) as f32;
    let v: Vec<f32> = r
        .samples::<i32>()
        .map(|x| x.map(|x| x as f32 / full))
        .collect::<Result<_, _>>()?;
    let (from, to) = (
        (a[2].parse::<f32>()? * SR) as usize,
        (a[3].parse::<f32>()? * SR) as usize,
    );
    let mut x = vec![0.0; N];
    x.extend(&v[from..to.min(v.len())]);
    let word = x.len();
    x.extend(vec![0.0; N * 2]);
    let n = x.len();
    let win: Vec<f32> = (0..N)
        .map(|i| (0.5 - 0.5 * (TAU * i as f32 / N as f32).cos()).sqrt())
        .collect();
    let mut seed = 0x02F6_E2B1_u32;
    let mut ph = 0.0_f32;
    let throat: Vec<f32> = (0..n)
        .map(|i| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let t = i as f32 / n as f32;
            ph = (ph + (112.0 - 26.0 * t) / SR).fract();
            (seed as f32 / u32::MAX as f32 * 2.0 - 1.0) * (1.0 - buzz)
                + if ph < 0.012 { 9.0 * buzz } else { 0.0 }
        })
        .collect();
    let frames = (n - N) / HOP;
    let bin = SR / N as f32;
    // The voice's envelope: its spectrum smoothed over two of its own overtones.
    let mut env = vec![vec![0.0_f32; N / 2]; frames];
    let mut spec = vec![];
    for (m, e) in env.iter_mut().enumerate() {
        let mut re: Vec<f32> = (0..N).map(|i| x[m * HOP + i] * win[i]).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im, false);
        let p: Vec<f32> = (0..N / 2).map(|b| re[b] * re[b] + im[b] * im[b]).collect();
        for (b, e) in e.iter_mut().enumerate() {
            let (l, h) = (b.saturating_sub(3), (b + 4).min(N / 2));
            *e += (p[l..h].iter().sum::<f32>() / (h - l) as f32).sqrt() + 1e-6;
        }
        spec.push((re, im));
    }
    let mean: Vec<f32> = (0..N / 2)
        .map(|b| (env.iter().map(|e| e[b] * e[b]).sum::<f32>() / frames as f32).sqrt())
        .collect();
    let top = mean.iter().fold(0.0_f32, |a, b| a.max(*b));
    let (mut wet, mut own) = (vec![0.0; n], vec![0.0; n]);
    for m in 0..frames {
        let mut re: Vec<f32> = (0..N).map(|i| throat[m * HOP + i] * win[i]).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im, false);
        let t = (m * HOP) as f32 / SR - N as f32 / 2.0 / SR;
        let late = ((t - 0.10) / 0.32).clamp(0.0, 1.0);
        let (sr, si) = &mut spec[m];
        for b in 0..N {
            let q = if b < N / 2 { b } else { (N - b).min(N / 2 - 1) };
            let f = q as f32 * bin;
            let w =
                10f32.powf(shape * (curve(EARLY, f) * (1.0 - late) + curve(LATE, f) * late) / 20.0);
            let moves = (env[m][q] / mean[q]).min(4.0);
            let g = w * moves * (mean[q] / top).max(1e-4).powf(you.max(1.0 - shape));
            re[b] *= g;
            im[b] *= g;
            let vg = if f < 90.0 { 0.0 } else { w.powf(0.6) };
            sr[b] *= vg;
            si[b] *= vg;
        }
        fft(&mut re, &mut im, true);
        fft(sr, si, true);
        for i in 0..N {
            wet[m * HOP + i] += re[i] * win[i] * 0.5;
            own[m * HOP + i] += sr[i] * win[i] * 0.5;
        }
    }
    let rms = |v: &[f32]| {
        (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32)
            .sqrt()
            .max(1e-9)
    };
    let (rw, ro) = (rms(&wet), rms(&own));
    let mut y: Vec<f32> = wet
        .iter()
        .zip(&own)
        .map(|(w, o)| (w / rw * (1.0 - voice) + o / ro * voice) * 0.2)
        .collect();
    if hold > 0.0 {
        let c = 1.0 - (-1.0 / (0.04 * SR)).exp();
        let mut e = 0.0_f32;
        // Heard a little early, so a rise is held down and not chased.
        let look = (0.02 * SR) as usize;
        let src = y.clone();
        for i in 0..n {
            let s = src.get(i + look).copied().unwrap_or(0.0);
            e += (s * s - e) * c;
            let t = (i as f32 - N as f32) / SR;
            let end = (word - N) as f32 / SR;
            let fall = 10f32.powf(-26.0 * (t - hold).max(0.0) / 20.0);
            y[i] = src[i]
                * (0.2 / e.sqrt().max(0.03))
                * fall
                * (t / 0.02).clamp(0.0, 1.0)
                * ((end - t) / 0.06).clamp(0.0, 1.0);
        }
    } else {
        let mut e = 0.0_f32;
        let (u, d) = (
            1.0 - (-1.0 / (0.003 * SR)).exp(),
            1.0 - (-1.0 / (0.10 * SR)).exp(),
        );
        for s in &mut y {
            let q = s.abs();
            e += (q - e) * if q > e { u } else { d };
            *s *= (0.12 / e.max(0.03)).powf(0.55).min(1.6);
        }
    }
    for s in &mut y {
        *s = (*s * 1.6).tanh();
    }
    save(&a[4], y.clone(), y)
}
