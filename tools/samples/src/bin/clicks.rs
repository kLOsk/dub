//! Listens for crackle: places where a sound jumps in a way its own last
//! moments do not explain (a predictor's error, against the errors around
//! it), clipped tops and hard edges. `clicks <wav>...` fails when it finds one.
//!
//! A click put into the Ahh by hand reads 10.8; the cycles of a clean voice
//! reach 4.5, and every sound that ships is under 3.3 (2026-12-27).
//!
//! With `--every <seconds>` it is a tune with drums on that grid: a jump on
//! the grid is a hit, or its echo on the right side, and one between is a fault.
use samples::{Failed, SR};

const LIMIT: f64 = 6.0;
/// How long a hit's own attack may take.
const HIT: f64 = 0.004;
/// How much later Speaker Box's echo reaches the right side.
const RIGHT: f64 = 0.013;

fn main() -> Result<(), Failed> {
    let mut bad = vec![];
    let mut every: Option<f64> = None;
    let mut args = std::env::args().skip(1);
    while let Some(path) = args.next() {
        if path == "--every" {
            every = Some(args.next().ok_or("--every <seconds>")?.parse()?);
            continue;
        }
        let on_a_hit = |at: f64| {
            let near = |at: f64, e: f64| (at / e - (at / e).round()).abs() * e < HIT;
            every.is_some_and(|e| near(at, e) || near(at - RIGHT, e))
        };
        let mut r = hound::WavReader::open(&path)?;
        let ch = r.spec().channels as usize;
        let full = (1_i64 << (r.spec().bits_per_sample - 1)) as f64;
        let all: Vec<f64> = r
            .samples::<i32>()
            .map(|x| x.map(|x| x as f64 / full))
            .collect::<Result<_, _>>()?;
        let mut worst: Vec<(f64, f64)> = vec![];
        for c in 0..ch {
            let x: Vec<f64> = all.iter().skip(c).step_by(ch).copied().collect();
            const P: usize = 24;
            const F: usize = 1440;
            let mut e = vec![0.0_f64; x.len()];
            let mut k = 0;
            while k < x.len() {
                let (a, b) = (k.saturating_sub(F / 2), (k + F + F / 2).min(x.len()));
                let s = &x[a..b];
                let mut ac: Vec<f64> = (0..=P)
                    .map(|l| s.iter().zip(&s[l.min(s.len())..]).map(|(p, q)| p * q).sum())
                    .collect();
                ac[0] = ac[0] * 1.000001 + 1e-9;
                let mut w = [0.0_f64; P + 1];
                let mut err = ac[0];
                for i in 1..=P {
                    let mut q = ac[i];
                    for j in 1..i {
                        q -= w[j] * ac[i - j];
                    }
                    let g = q / err;
                    let old = w;
                    w[i] = g;
                    for j in 1..i {
                        w[j] = old[j] - g * old[i - j];
                    }
                    err *= 1.0 - g * g;
                }
                for i in k..(k + F).min(x.len()) {
                    let guess: f64 = (1..=P).filter(|j| *j <= i).map(|j| w[j] * x[i - j]).sum();
                    e[i] = x[i] - guess;
                }
                k += F;
            }
            let h = 480;
            for i in 0..x.len() {
                if e[i].abs() < 0.002 {
                    continue;
                }
                if (i.saturating_sub(40)..(i + 41).min(x.len())).any(|j| e[j].abs() > e[i].abs()) {
                    continue;
                }
                let (a, b) = (i.saturating_sub(h), (i + h).min(x.len()));
                let mut near: Vec<f64> = (a..b)
                    .filter(|j| j.abs_diff(i) > 24)
                    .map(|j| e[j].abs())
                    .collect();
                near.sort_by(f64::total_cmp);
                // Against the biggest errors nearby: a voice's own pulses are regular.
                let top = near[near.len() * 995 / 1000].max(2e-4);
                let at = i as f64 / f64::from(SR);
                if !on_a_hit(at) {
                    worst.push((e[i].abs() / top, at));
                }
            }
        }
        worst.sort_by(|p, q| q.0.total_cmp(&p.0));
        let peak = all.iter().fold(0.0_f64, |a, x| a.max(x.abs()));
        let flat = all
            .windows(ch * 3)
            .filter(|w| w[0].abs() > 0.5 && w[0] == w[ch] && w[ch] == w[2 * ch])
            .count();
        let edge = all[..ch]
            .iter()
            .chain(&all[all.len() - ch..])
            .fold(0.0_f64, |a, x| a.max(x.abs()));
        let name = path.rsplit('/').next().unwrap_or(&path);
        let (most, at) = worst.first().map_or((0.0, 0.0), |w| (w.0, w.1));
        println!("{name:26} jump {most:4.1} at {at:.2} s, peak {:5.1} dB, clipped {flat}, edge {edge:.4}", 20.0 * peak.log10());
        if most > LIMIT || flat > 0 || edge > 0.01 {
            bad.push(name.to_owned());
        }
    }
    if bad.is_empty() {
        Ok(())
    } else {
        Err(format!("crackle in {}", bad.join(", ")).into())
    }
}
