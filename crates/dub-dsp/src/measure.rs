//! What the box tests measure with: tones in, levels out.

/// `frames` stereo frames of a sine at `hz`.
pub(crate) fn tone(hz: f32, sr: f32, frames: usize, level: f32) -> Vec<f32> {
    let step = std::f64::consts::TAU * f64::from(hz / sr);
    (0..frames)
        .flat_map(|i| {
            let s = (step * i as f64).sin() as f32 * level;
            [s, s]
        })
        .collect()
}

/// RMS of the left channel, in dB.
pub(crate) fn rms_db(x: &[f32]) -> f32 {
    let n = (x.len() / 2).max(1) as f32;
    let sum: f32 = x.chunks_exact(2).map(|f| f[0] * f[0]).sum();
    10.0 * (sum / n).max(1e-20).log10()
}

/// Gain of `process` on a quiet sine at `hz` once it has settled, in dB.
pub(crate) fn gain_db(hz: f32, sr: f32, mut process: impl FnMut(&mut [f32])) -> f32 {
    let frames = (sr * 0.4) as usize;
    let dry = tone(hz, sr, frames, 0.1);
    let mut wet = dry.clone();
    process(&mut wet);
    let from = frames; // the second half, both channels
    rms_db(&wet[from..]) - rms_db(&dry[from..])
}
