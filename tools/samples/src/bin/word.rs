//! A word said by the breath the Ahh is said by, as short as the classic
//! one: noise, in the balance the score asks for, moving as the take does.
//! `word <take.wav> <score> <out.wav>`; the score is `samples::Score`, with
//! `you` (how much of the voice's own shape shapes the breath), `even` (its
//! loud and soft made level) and `drive`.
use samples::{between, fft, read_wav, save, Failed, Score, HOP, N, SR};
use std::f32::consts::TAU;

fn main() -> Result<(), Failed> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 4 {
        return Err("word <take.wav> <score> <out.wav>".into());
    }
    let v = read_wav(&a[1])?;
    let score = Score::read(&a[2])?;
    let (at, level) = (score.line("at", 0.0), score.line("level", 0.0));
    let (you, even) = (score.setting("you", 0.4), score.setting("even", 0.5));
    // Driven harder, the tops of the "sh" fold and it turns gritty.
    let drive = score.setting("drive", 0.5);
    let win: Vec<f32> = (0..N)
        .map(|i| (0.5 - 0.5 * (TAU * i as f32 / N as f32).cos()).sqrt())
        .collect();
    let bin = SR / N as f32;
    // The voice's shape at a moment of the take, smoothed over its overtones.
    let shape = |t: f32| -> Vec<f32> {
        let mut e = vec![0.0_f32; N / 2];
        for k in 0..=2 {
            let c = (t * SR) as isize + (k as isize - 1) * HOP as isize - N as isize / 2;
            let mut re: Vec<f32> = (0..N)
                .map(|i| {
                    usize::try_from(c + i as isize)
                        .ok()
                        .and_then(|j| v.get(j))
                        .copied()
                        .unwrap_or(0.0)
                        * win[i]
                })
                .collect();
            let mut im = vec![0.0; N];
            fft(&mut re, &mut im, false);
            let p: Vec<f32> = (0..N / 2).map(|b| re[b] * re[b] + im[b] * im[b]).collect();
            for (b, e) in e.iter_mut().enumerate() {
                let (l, h) = (b.saturating_sub(3), (b + 4).min(N / 2));
                *e += p[l..h].iter().sum::<f32>() / (h - l) as f32;
            }
        }
        e.iter().map(|x| (x / 3.0).sqrt() + 1e-7).collect()
    };
    let secs = at[at.len() - 1].0;
    let n = (secs * SR) as usize + 3 * N;
    let mut seed = 0x51C6_4E1D_u32;
    let throat: Vec<f32> = (0..n)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32 * 2.0 - 1.0
        })
        .collect();
    let frames = (n - N) / HOP;
    let shapes: Vec<Vec<f32>> = (0..frames)
        .map(|m| shape(between(&at, (m * HOP) as f32 / SR - N as f32 / 2.0 / SR)))
        .collect();
    let loud: Vec<f32> = shapes
        .iter()
        .map(|e| e.iter().skip(6).fold(0.0_f32, |a, b| a.max(*b)))
        .collect();
    let most = loud.iter().fold(0.0_f32, |a, b| a.max(*b));
    let mut y = vec![0.0_f32; n];
    for m in 0..frames {
        let t = (m * HOP) as f32 / SR - N as f32 / 2.0 / SR;
        let mut re: Vec<f32> = (0..N).map(|i| throat[m * HOP + i] * win[i]).collect();
        let mut im = vec![0.0; N];
        fft(&mut re, &mut im, false);
        let frame = (loud[m] / most).max(1e-3);
        let gain = 10f32.powf(between(&level, t) / 20.0) * frame.powf(1.0 - even);
        for b in 0..N {
            let i = if b < N / 2 { b } else { (N - b).min(N / 2 - 1) };
            let f = i as f32 * bin;
            let w = score.balance(t, f);
            let g = w * gain * (shapes[m][i] / loud[m]).max(1e-3).powf(you);
            re[b] *= g;
            im[b] *= g;
        }
        fft(&mut re, &mut im, true);
        for i in 0..N {
            y[m * HOP + i] += re[i] * win[i] * 0.5;
        }
    }
    // Ends where the score ends.
    let peak = y.iter().fold(0.0_f32, |a, x| a.max(x.abs()));
    for (i, s) in y.iter_mut().enumerate() {
        let t = (i as f32 - N as f32 / 2.0) / SR;
        *s = (*s / peak * drive).tanh()
            * ((t + 0.008) / 0.008).clamp(0.0, 1.0)
            * ((secs - t) / 0.05).clamp(0.0, 1.0);
    }
    save(&a[3], y.clone(), y)
}
