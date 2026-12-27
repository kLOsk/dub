//! A word sung to another tune by the voice that said it: the take is cut
//! at its cycles and laid down again at the pitch the score asks for, then
//! given the score's vowels, between which breath can take over (an "s").
//! `shout <take.wav> <score> <out.wav>`; the score is `samples::Score`, with
//! `hz`, `breath`, `voice` and `you` (how much of its own vowels stay).
use samples::{between, fft, read_wav, save_fade, Failed, Score, HOP, N, SR};
use std::f32::consts::TAU;

/// The melody without corners: a voice glides through its notes.
fn tune(hz: &[(f32, f32)], t: f32) -> f32 {
    (-4..=4)
        .map(|k| between(hz, t + k as f32 * 0.006))
        .sum::<f32>()
        / 9.0
}
/// The take's own pitch at `t`: the lag it repeats at best.
fn period(v: &[f32], t: f32) -> f32 {
    let n = (0.022 * SR) as usize;
    let c = (t * SR) as usize;
    let a = &v[c - n / 2..c + n / 2];
    let ea: f32 = a.iter().map(|x| x * x).sum();
    let mut best = (0.0_f32, SR / 130.0);
    for lag in (SR / 260.0) as usize..(SR / 85.0) as usize {
        let b = &v[c - n / 2 + lag..c + n / 2 + lag];
        let eb: f32 = b.iter().map(|x| x * x).sum();
        let r = a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>() / (ea * eb + 1e-12).sqrt();
        if r > best.0 + 0.015 {
            best = (r, lag as f32);
        }
    }
    best.1
}

/// The cycle (its place, its length) closest to sample `want`.
fn nearest(marks: &[(f32, f32)], want: f32) -> (f32, f32) {
    let far = |m: &(f32, f32)| (m.0 - want).abs();
    marks
        .iter()
        .copied()
        .fold(marks[0], |a, b| if far(&b) < far(&a) { b } else { a })
}

fn main() -> Result<(), Failed> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        return Err("shout <take.wav> <score> <out.wav>".into());
    }
    let v = read_wav(&a[1])?;
    let score = Score::read(&a[2])?;
    let (at, hz, level) = (
        score.line("at", 0.0),
        score.line("hz", 150.0),
        score.line("level", 0.0),
    );
    let (breath, voiced) = (score.line("breath", 0.1), score.line("voice", 1.0));
    let you = score.setting("you", 0.1);
    // The periods of the take, each at its loudest point.
    let (from, to) = (at[0].1 - 0.02, at[at.len() - 1].1 + 0.02);
    let mut lp = v.clone();
    let mut z = 0.0;
    for x in &mut lp {
        z += (*x - z) * 0.1;
        *x = z;
    }
    let mut marks: Vec<(f32, f32)> = vec![];
    let mut t = from;
    while t < to {
        let p = period(&v, t);
        let c = if marks.is_empty() {
            t * SR
        } else {
            marks[marks.len() - 1].0 + p
        };
        let reach = if marks.is_empty() { 0.5 } else { 0.18 };
        let (l, h) = ((c - p * reach) as usize, (c + p * reach) as usize);
        let top = (l..h)
            .max_by(|i, j| lp[*i].total_cmp(&lp[*j]))
            .ok_or("the take ends before the score does")?;
        marks.push((top as f32, p));
        t = (top as f32 + p * 0.5) / SR + 0.0001;
        if marks.len() > 2 && marks[marks.len() - 1].0 <= marks[marks.len() - 2].0 {
            marks.pop();
            t += p / SR;
        }
    }
    let secs = at[at.len() - 1].0;
    let n = (secs * SR) as usize + 3 * N;
    let mut seed = 0x51C6_4E1D_u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let mut sung = vec![0.0_f32; n + N];
    let mut o = 48.0_f32;
    let mut wander = 0.0_f32;
    let mut last: Vec<f32> = vec![];
    // One cycle of the take around `t`, both sides of its mark.
    let cut = |t: f32, w: isize, shift: isize| -> Vec<f32> {
        let want = between(&at, t.clamp(0.0, secs)) * SR;
        let (c, _) = nearest(&marks, want);
        (-w..=w)
            .map(|i| v[(c as isize + i + shift) as usize])
            .collect()
    };
    let like = |a: &[f32], b: &[f32]| -> f32 {
        let (p, q): (f32, f32) = (a.iter().map(|x| x * x).sum(), b.iter().map(|x| x * x).sum());
        a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>() / (p * q + 1e-12).sqrt()
    };
    while o < (secs * SR) + N as f32 {
        let t = (o - N as f32 / 2.0) / SR;
        let want = between(&at, t.clamp(0.0, secs)) * SR;
        let (_, p) = nearest(&marks, want);
        // A voice drifts; it does not throw dice for every cycle.
        wander += (rnd() - wander) * 0.12;
        let next = SR / tune(&hz, t) * (1.0 + 0.02 * wander + 0.003 * rnd());
        let w = p.min(next * 1.6);
        let wi = w as isize;
        // Three moments of the take blended, each laid where it fits the
        // cycle before best: a cut from one to the next is a crackle.
        let mut grain = vec![0.0_f32; (2 * wi + 1) as usize];
        for (dt, share) in [(-0.016, 0.25), (0.0, 0.5), (0.016, 0.25)] {
            let reach = (p * 0.3) as isize;
            let mut best = (f32::MIN, 0);
            if !last.is_empty() {
                let m = wi.min(last.len() as isize / 2);
                let mid = last.len() as isize / 2;
                let before = &last[(mid - m) as usize..=(mid + m) as usize];
                for shift in (-reach..=reach).step_by(2) {
                    let r = like(before, &cut(t + dt, m, shift)) - 0.1 * (shift as f32 / p).abs();
                    if r > best.0 {
                        best = (r, shift);
                    }
                }
            }
            let g = cut(t + dt, wi, best.1);
            let e = (g.iter().map(|x| x * x).sum::<f32>() / g.len() as f32)
                .sqrt()
                .max(1e-6);
            for (a, b) in grain.iter_mut().zip(&g) {
                *a += b / e * share;
            }
        }
        let g = 1.0 + 0.02 * rnd();
        for (i, x) in (-wi..=wi).zip(&grain) {
            let k = o + i as f32;
            if k < 0.0 || k as usize + 1 >= sung.len() {
                continue;
            }
            let win = 0.5 + 0.5 * (std::f32::consts::PI * i as f32 / w).cos();
            let s = x * win * g * 0.1;
            let f = k.fract();
            sung[k as usize] += s * (1.0 - f);
            sung[k as usize + 1] += s * f;
        }
        last = grain;
        o += next;
    }
    let noise: Vec<f32> = (0..n).map(|_| rnd()).collect();
    let win: Vec<f32> = (0..N)
        .map(|i| (0.5 - 0.5 * (TAU * i as f32 / N as f32).cos()).sqrt())
        .collect();
    let bin = SR / N as f32;
    let mut y = vec![0.0_f32; n];
    for m in 0..(n - N) / HOP {
        let t = (m * HOP) as f32 / SR;
        let mut re: Vec<f32> = (0..N).map(|i| sung[m * HOP + i] * win[i]).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im, false);
        let mut nr: Vec<f32> = (0..N).map(|i| noise[m * HOP + i] * win[i]).collect();
        let mut ni = vec![0.0; N];
        fft(&mut nr, &mut ni, false);
        let p: Vec<f32> = (0..N / 2).map(|b| re[b] * re[b] + im[b] * im[b]).collect();
        // The voice's own vowel, wide enough to look over its overtones.
        let wide = (between(&hz, t) * 0.75 / bin).ceil() as usize;
        let own: Vec<f32> = (0..N / 2)
            .map(|b| {
                let (l, h) = (b.saturating_sub(wide), (b + wide + 1).min(N / 2));
                (p[l..h].iter().sum::<f32>() / (h - l) as f32).sqrt() + 1e-6
            })
            .collect();
        let top = own.iter().fold(0.0_f32, |a, b| a.max(*b));
        let (air, tone) = (between(&breath, t), between(&voiced, t));
        let mut e = 0.0;
        for b in 0..N {
            let i = if b < N / 2 { b } else { (N - b).min(N / 2 - 1) };
            let f = i as f32 * bin;
            let w = score.balance(t, f);
            let flat = 1.0 / own[i].max(top * 3e-4);
            let voice = w * tone * flat * (own[i] / top).max(1e-3).powf(you);
            // Breath sits in the top of a voice, not under its tone.
            let hiss = w * air * (f / 1800.0).clamp(0.25, 1.4) / (N as f32).sqrt() * 1.2;
            re[b] = re[b] * voice + nr[b] * hiss;
            im[b] = im[b] * voice + ni[b] * hiss;
            e += re[b] * re[b] + im[b] * im[b];
        }
        let g = 10f32.powf(between(&level, t) / 20.0) / (e / N as f32).sqrt().max(1e-6);
        for b in 0..N {
            re[b] *= g;
            im[b] *= g;
        }
        fft(&mut re, &mut im, true);
        for i in 0..N {
            y[m * HOP + i] += re[i] * win[i] * 0.5;
        }
    }
    let y: Vec<f32> = y[N / 2..].to_vec();
    let peak = y.iter().fold(0.0_f32, |a, x| a.max(x.abs()));
    let y: Vec<f32> = y
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let t = i as f32 / SR;
            (*s / peak * 2.2).tanh()
                * (t / 0.006).clamp(0.0, 1.0)
                * ((secs - t) / 0.02).clamp(0.0, 1.0)
        })
        .collect();
    save_fade(&a[3], y.clone(), y, 720)
}
