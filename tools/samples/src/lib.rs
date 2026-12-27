//! What the renderers share.

use std::f32::consts::TAU;

/// Everything is rendered at 48 kHz.
pub const SR: f32 = 48_000.0;

/// What a renderer can fail with.
pub type Failed = Box<dyn std::error::Error + Send + Sync>;

/// The frame the voice is looked at in.
pub const N: usize = 1024;
/// How far apart the frames are.
pub const HOP: usize = 256;
/// The plain radix-2 transform, in place.
pub fn fft(re: &mut [f32], im: &mut [f32], back: bool) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut b = n >> 1;
        while j & b != 0 {
            j ^= b;
            b >>= 1;
        }
        j |= b;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut l = 2;
    while l <= n {
        let a = if back { TAU } else { -TAU } / l as f32;
        for i in (0..n).step_by(l) {
            for k in 0..l / 2 {
                let (s, c) = (a * k as f32).sin_cos();
                let (p, q) = (i + k, i + k + l / 2);
                let (x, y) = (re[q] * c - im[q] * s, re[q] * s + im[q] * c);
                (re[q], im[q]) = (re[p] - x, im[p] - y);
                re[p] += x;
                im[p] += y;
            }
        }
        l *= 2;
    }
    if back {
        for x in re.iter_mut().chain(im.iter_mut()) {
            *x /= n as f32;
        }
    }
}
/// A balance over frequency, as points of (Hz, dB), read at `f`.
pub fn curve(c: &[(f32, f32)], f: f32) -> f32 {
    if f <= c[0].0 {
        return c[0].1;
    }
    for w in c.windows(2) {
        if f <= w[1].0 {
            return w[0].1 + (w[1].1 - w[0].1) * (f - w[0].0) / (w[1].0 - w[0].0);
        }
    }
    c[c.len() - 1].1 - 12.0
}
/// A line through points of (seconds, value), read at `t`.
pub fn between(points: &[(f32, f32)], t: f32) -> f32 {
    if t <= points[0].0 {
        return points[0].1;
    }
    for w in points.windows(2) {
        if t <= w[1].0 {
            return w[0].1 + (w[1].1 - w[0].1) * (t - w[0].0) / (w[1].0 - w[0].0).max(1e-6);
        }
    }
    points[points.len() - 1].1
}
/// A mono WAV, or the first channel of one.
pub fn read_wav(path: &str) -> Result<Vec<f32>, Failed> {
    let mut r = hound::WavReader::open(path)?;
    let full = (1_i64 << (r.spec().bits_per_sample - 1)) as f32;
    let ch = usize::from(r.spec().channels);
    let all: Vec<f32> = r
        .samples::<i32>()
        .map(|x| x.map(|x| x as f32 / full))
        .collect::<Result<_, _>>()?;
    Ok(all.into_iter().step_by(ch).collect())
}

/// How a word is to be said: a text file, a line for each point.
///
/// `at <out> <in>`: this second of the result is that second of the take.
/// `eq <out> <hz>:<db>...`: the balance there. Every other line is a name and
/// its numbers: two of them a point in time (`level`, `hz`, `breath`,
/// `voice`), one a setting (`you`, `even`, `drive`).
#[derive(Default)]
pub struct Score {
    /// Balances over time.
    pub eq: Vec<(f32, Vec<(f32, f32)>)>,
    lines: std::collections::HashMap<String, Vec<(f32, f32)>>,
    settings: std::collections::HashMap<String, f32>,
}

impl Score {
    /// Read one.
    pub fn read(path: &str) -> Result<Self, Failed> {
        let mut score = Self::default();
        for line in std::fs::read_to_string(path)?.lines() {
            let mut words = line.split_whitespace();
            let Some(name) = words.next().filter(|n| !n.starts_with('#')) else {
                continue;
            };
            let rest: Vec<&str> = words.collect();
            match (name, rest.as_slice()) {
                ("eq", [t, points @ ..]) => {
                    let mut balance = vec![];
                    for p in points {
                        let (hz, db) = p.split_once(':').ok_or("eq wants <hz>:<db>")?;
                        balance.push((hz.parse()?, db.parse()?));
                    }
                    score.eq.push((t.parse()?, balance));
                }
                (_, [value]) => {
                    score.settings.insert(name.into(), value.parse()?);
                }
                (_, [t, value]) => {
                    let point = (t.parse()?, value.parse()?);
                    score.lines.entry(name.into()).or_default().push(point);
                }
                _ => return Err(format!("not a line of a score: {line}").into()),
            }
        }
        if score.eq.is_empty() || !score.lines.contains_key("at") {
            return Err("a score needs `at` and `eq`".into());
        }
        Ok(score)
    }

    /// The points of a line, or one point holding `otherwise`.
    pub fn line(&self, name: &str, otherwise: f32) -> Vec<(f32, f32)> {
        self.lines
            .get(name)
            .cloned()
            .unwrap_or_else(|| vec![(0.0, otherwise)])
    }

    /// A setting, or `otherwise`.
    pub fn setting(&self, name: &str, otherwise: f32) -> f32 {
        self.settings.get(name).copied().unwrap_or(otherwise)
    }

    /// The balance at second `t` and frequency `f`, as a gain.
    pub fn balance(&self, t: f32, f: f32) -> f32 {
        let k = self
            .eq
            .iter()
            .position(|e| e.0 > t)
            .unwrap_or(self.eq.len());
        let (p, q) = (
            &self.eq[k.saturating_sub(1)],
            &self.eq[k.min(self.eq.len() - 1)],
        );
        let mix = if q.0 > p.0 {
            ((t - p.0) / (q.0 - p.0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        10f32.powf((curve(&p.1, f) * (1.0 - mix) + curve(&q.1, f) * mix) / 20.0)
    }
}

/// Trim the silence, fade the end, peak at -1 dB, write 24 bit.
pub fn save(path: &str, l: Vec<f32>, r: Vec<f32>) -> Result<(), Failed> {
    save_fade(path, l, r, 9600)
}

/// The same with a fade of `most_fade` samples at most.
pub fn save_fade(
    path: &str,
    mut l: Vec<f32>,
    mut r: Vec<f32>,
    most_fade: usize,
) -> Result<(), Failed> {
    let peak = l
        .iter()
        .chain(&r)
        .fold(0.0_f32, |a, x| a.max(x.abs()))
        .max(1e-9);
    let floor = peak * 0.0025;
    let end = (0..l.len())
        .rev()
        .find(|&i| l[i].abs().max(r[i].abs()) > floor)
        .unwrap_or(0)
        + 1;
    let start = (0..end)
        .find(|&i| l[i].abs().max(r[i].abs()) > floor)
        .unwrap_or(0)
        .saturating_sub(48);
    l = l[start..end].to_vec();
    r = r[start..end].to_vec();
    let n = l.len();
    let fade = (n / 4).min(most_fade).max(1);
    // As loud as its loudest 0.3 s allows, never over -1 dB.
    let w = (0.3 * SR) as usize;
    let mut sum = 0.0_f64;
    let mut most = 0.0_f64;
    for i in 0..n {
        sum += f64::from(l[i]).powi(2);
        if i >= w {
            sum -= f64::from(l[i - w]).powi(2);
        }
        most = most.max(sum);
    }
    let rms = (most / w as f64).sqrt() as f32;
    let g = (0.89 / peak).min(0.2 / rms);
    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: 48_000,
        bits_per_sample: 24,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec)?;
    for i in 0..n {
        let f = ((n - i) as f32 / fade as f32).min(1.0);
        for x in [l[i], r[i]] {
            w.write_sample((x * g * f * f * 8_388_607.0) as i32)?;
        }
    }
    w.finalize()?;
    println!(
        "{:5.2} s  peak {:5.1} dB  loudest {:5.1} dB  {}",
        n as f32 / SR,
        20.0 * (peak * g).log10(),
        20.0 * (rms * g).log10(),
        path.rsplit('/').next().unwrap_or(path)
    );
    Ok(())
}
