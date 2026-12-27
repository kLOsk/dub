//! Musical-key detection.
//!
//! Per PRD §8.3.2. Given mono / stereo audio, returns a [`KeyEstimate`]
//! carrying the detected tonic + mode in canonical Camelot notation.
//!
//! ## How it listens (2026-12-26)
//!
//! 1. **Mono, at about 11 kHz.** The notes that say what key a song is in
//!    are all below 2.6 kHz.
//! 2. **Fine frequency, not fine time**: windows of three quarters of a
//!    second, 1.4 Hz a bin, so that two notes a semitone apart in the bass
//!    are two peaks and not one.
//! 3. **Peaks only**, each placed between the bins by the parabola through
//!    its neighbours, and weighed by how far it stands over what is around
//!    it: a note stands out, a drum doesn't.
//! 4. **Every window counts the same.** Weighed by energy, a track was
//!    whatever its loudest kick drum was tuned to.
//! 5. **The record's own tuning**: of three positions a third of a semitone
//!    apart the one where most lands on a note.
//! 6. **Three registers**, the bass, the middle and the top, twelve notes
//!    each: a bassline says more about the tonic than about major or minor.
//! 7. **24 keys scored** with two tables ([`MAJOR`], [`MINOR`]), turned to
//!    each tonic.
//!
//! The tables were learnt from 1,083 songs of a DJ's library and the keys
//! Traktor had given them, with a book's chord progressions beside them. On
//! the other half of the library the result is Traktor's key for 57 % and
//! one that mixes with it for 76 %, and 89 % and 96 % in the fifth it is
//! surest of; the detector this replaced (energy-weighted chroma
//! against the Krumhansl-Kessler profiles) had 17 % and 35 %, and called a
//! third of all songs D minor.
//!
//! ## Honesty contract
//!
//! Identical to `dub-bpm`'s. An audio buffer without a key in it (silence,
//! under 5 s of audio) returns `Ok(KeyEstimate::none())` — i.e. confidence 0 — rather than an
//! arbitrary guess. The caller treats confidence-0 as "no key
//! detected" and stamps the analysis as complete-but-empty.

// Counts of samples, bins and notes, all far below where a cast loses any.
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use realfft::RealFftPlanner;
use thiserror::Error;

/// Reference frequency for A4 — the equal-temperament anchor.
pub const A4_HZ: f32 = 440.0;

/// Lower edge of the tonal band, in Hz: E1, the low string of a bass.
pub const MIN_KEY_HZ: f32 = 40.0;

/// Upper edge of the tonal band, in Hz: six octaves up, and above it are
/// overtones and cymbals.
pub const MAX_KEY_HZ: f32 = 2_570.0;

/// Minimum analysis window, in seconds. Shorter buffers don't hold enough
/// notes to tell a key by.
pub const MIN_ANALYSIS_SECS: f64 = 5.0;

/// The rate the song is brought down to, or a little over.
const LOW_RATE: f64 = 11_000.0;
const FRAME: usize = 8_192;
const HOP: usize = 2_048;

/// The lowest note counted, as a MIDI number (E1), and how many.
const LOWEST: usize = 28;
const SEMITONES: usize = 72;
/// Where a note is, to a third of a semitone.
const THIRDS: usize = SEMITONES * 3;
/// The bass, the middle and the top, two octaves each: a register of any
/// other width would count some notes more often than others.
const REGISTERS: usize = 3;
const REGISTER: usize = SEMITONES / REGISTERS;

/// Windows this far under the loud ones are intros, gaps and run-outs.
const QUIET: f32 = 0.03;
/// A peak 60 dB under the strongest of its window is dirt.
const DIRT: f32 = 1e-3;
/// How far a peak has to stand over its surroundings to be a note.
const STANDS_OUT: f32 = 1.5;

/// What each note says for a key, by its distance from the tonic in
/// semitones: bass, middle and top.
type Table = [[f32; 12]; REGISTERS];

const MAJOR: Table = [
    [
        1.60, -1.31, 0.14, -0.79, 0.25, 0.48, -0.79, 1.13, -0.76, 0.26, -0.45, 0.22,
    ],
    [
        2.30, -1.48, -0.02, -0.48, 1.97, -0.20, -1.91, 1.90, -1.48, 0.01, -1.16, 0.56,
    ],
    [
        2.04, -0.97, 0.88, -1.17, 1.25, -0.50, -0.32, 1.71, -1.33, -0.36, -1.09, -0.14,
    ],
];

const MINOR: Table = [
    [
        1.49, -0.71, 0.23, 0.06, -0.51, -0.03, -0.34, 0.86, -0.31, -0.29, -0.01, -0.45,
    ],
    [
        2.04, -0.98, -0.08, 1.19, -0.64, -0.44, -0.85, 2.01, -0.61, -1.46, 0.42, -0.61,
    ],
    [
        1.12, -0.88, 0.27, 0.44, -0.39, -0.09, -0.68, 1.13, 0.03, -0.50, 0.23, -0.69,
    ],
];

/// Most dance music is in minor, and so were five in six of the songs learnt
/// from. Those in major counted double there, or the detector would have
/// learnt to say minor and be right. Added once for each register that has
/// notes, or a song with few of them would be minor whatever they are.
const MINOR_LEAD: f32 = 0.837;

/// Pitch class → Camelot major position. `PC 0` (C major) → `"8B"`;
/// the Camelot wheel walks fifths clockwise (8B → 9B → 10B → … →
/// 12B → 1B → … → 7B → 8B). Used in [`KeyEstimate::camelot`].
const CAMELOT_MAJOR: [&str; 12] = [
    "8B",  // C major
    "3B",  // C# / D♭ major
    "10B", // D major
    "5B",  // D# / E♭ major
    "12B", // E major
    "7B",  // F major
    "2B",  // F# / G♭ major
    "9B",  // G major
    "4B",  // G# / A♭ major
    "11B", // A major
    "6B",  // A# / B♭ major
    "1B",  // B major
];

/// Pitch class → Camelot minor position. The relative-minor of any
/// Camelot major position shares its number (so C major = 8B and
/// A minor = 8A). Both arrays computed independently so a typo in
/// one doesn't silently corrupt the other.
const CAMELOT_MINOR: [&str; 12] = [
    "5A",  // C minor
    "12A", // C# / D♭ minor
    "7A",  // D minor
    "2A",  // D# / E♭ minor
    "9A",  // E minor
    "4A",  // F minor
    "11A", // F# / G♭ minor
    "6A",  // G minor
    "1A",  // G# / A♭ minor
    "8A",  // A minor
    "3A",  // A# / B♭ minor
    "10A", // B minor
];

/// Pitch-class names for the musical-notation rendering path.
/// `♯` (U+266F) rather than ASCII `#` so the browser's typography
/// renders correctly without per-line escaping.
const PC_NAMES: [&str; 12] = [
    "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "B",
];

/// All failures `analyze_key` can surface to its caller. Same
/// shape as `dub-bpm::AnalysisError` so the library-side
/// `analyze_track` pipeline can map both into one decode-failure
/// variant without per-DSP-crate plumbing.
#[derive(Debug, Error, PartialEq)]
pub enum KeyAnalysisError {
    /// Caller passed `sample_rate = 0`. Always a programmer error.
    #[error("sample rate must be > 0")]
    ZeroSampleRate,
    /// Caller passed a channel count we don't support. v1 ships
    /// mono + stereo only (matches `dub-bpm`).
    #[error("channels must be 1 (mono) or 2 (stereo); got {0}")]
    InvalidChannels(u8),
    /// `samples.len()` is not divisible by `channels`. The caller
    /// has a non-interleaved buffer; if we trust the channel count
    /// and divide blindly, we silently drop the trailing partial
    /// frame and the estimate disagrees with every other tool that
    /// reads the same file. Refuse and surface the mismatch.
    #[error("non-interleaved buffer: {sample_count} samples / {channels} channels has remainder")]
    NonInterleavedFrames {
        /// Total length of the supplied buffer.
        sample_count: usize,
        /// Channel count the caller declared.
        channels: u8,
    },
    /// Audio buffer is shorter than `MIN_ANALYSIS_SECS`. Reported
    /// as an error rather than a zero-confidence estimate because
    /// the input simply can't support the algorithm.
    #[error(
        "audio too short for key analysis: got {got_frames} frames at {sample_rate} Hz, \
         need at least {need_frames} ({need_secs:.1} s)"
    )]
    TooShort {
        /// Actual frame count.
        got_frames: usize,
        /// Frame floor at the supplied sample rate.
        need_frames: usize,
        /// Frame floor in seconds.
        need_secs: f64,
        /// Sample rate the floor was computed for.
        sample_rate: u32,
    },
}

/// A single key estimate. `confidence == 0.0` means "no key detected"
/// — `tonic_pc` / `is_major` are then arbitrary; callers must check
/// the confidence before using either.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyEstimate {
    /// Tonic as a chromatic pitch class. `0 = C`, `1 = C♯`, …,
    /// `11 = B`. Meaningful iff `confidence > 0.0`.
    pub tonic_pc: u8,
    /// `true` for a major key, `false` for minor. Meaningful iff
    /// `confidence > 0.0`.
    pub is_major: bool,
    /// Algorithm confidence in `[0.0, 1.0]`: the share of belief this key
    /// gets among the 24. `0.0` = no key found.
    pub confidence: f32,
}

impl KeyEstimate {
    /// A null estimate. Returned when the analyser can't separate
    /// major from minor, when the chroma profile is degenerate
    /// (silence, single tone), or — per [`analyze_key`]'s honesty
    /// contract — when the input is non-musical.
    #[must_use]
    pub const fn none() -> Self {
        Self {
            tonic_pc: 0,
            is_major: true,
            confidence: 0.0,
        }
    }

    /// Canonical Camelot notation for this key, e.g. `"8B"` for
    /// `C major`. Result is `""` for [`KeyEstimate::none`]; callers
    /// should not call this on a zero-confidence estimate.
    #[must_use]
    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub fn camelot(&self) -> &'static str {
        if self.confidence <= 0.0 {
            return "";
        }
        camelot_notation(self.tonic_pc, self.is_major)
    }

    /// Musical-notation rendering, e.g. `"C major"` / `"A minor"`.
    /// Returned as an owned `String` because we concatenate the
    /// pitch-class name with the mode suffix. Empty string for
    /// the zero-confidence case.
    #[must_use]
    #[allow(clippy::trivially_copy_pass_by_ref)]
    pub fn musical(&self) -> String {
        if self.confidence <= 0.0 {
            return String::new();
        }
        let pc = (self.tonic_pc % 12) as usize;
        let mode = if self.is_major { "major" } else { "minor" };
        format!("{} {}", PC_NAMES[pc], mode)
    }
}

/// Canonical Camelot for a pitch class (`0 = C` … `11 = B`, taken
/// modulo 12) and mode — the same wheel [`KeyEstimate::camelot`]
/// reads, exposed so `dub-library` can convert the musical notation
/// in imported tags without a second copy of the tables.
#[must_use]
pub fn camelot_notation(tonic_pc: u8, is_major: bool) -> &'static str {
    let pc = (tonic_pc % 12) as usize;
    if is_major {
        CAMELOT_MAJOR[pc]
    } else {
        CAMELOT_MINOR[pc]
    }
}

/// Parse a Camelot string (e.g. `"8B"`, `"12a"`) into `(number,
/// is_major)`. Case-insensitive on the letter. Returns `None` for
/// any malformed input (empty, missing letter, out-of-range number,
/// non-`A|B` mode letter). Lives here so the `dub-library` cross-
/// validation logic can call it without duplicating the parse.
#[must_use]
pub fn parse_camelot(s: &str) -> Option<(u8, bool)> {
    let s = s.trim();
    if s.len() < 2 || s.len() > 3 {
        return None;
    }
    let last = s.as_bytes()[s.len() - 1];
    let is_major = match last {
        b'B' | b'b' => true,
        b'A' | b'a' => false,
        _ => return None,
    };
    let num_part = &s[..s.len() - 1];
    let num: u8 = num_part.parse().ok()?;
    if !(1..=12).contains(&num) {
        return None;
    }
    Some((num, is_major))
}

/// PRD §8.3.2 relative-major-aware key-disagreement predicate. Two
/// Camelot keys are considered to disagree iff they have different
/// numbers, regardless of the A/B suffix. Relative-major pairs (C
/// major = 8B vs A minor = 8A) share the number and are tolerated:
/// they're a legitimate Krumhansl-Kessler template ambiguity and
/// firing the ⚠ indicator on them would be noise. Parallel pairs
/// (C major = 8B vs C minor = 5A) have different numbers and
/// surface.
///
/// `None` for either side (or a malformed Camelot string) returns
/// `false` — we don't flag a disagreement we can't confirm.
#[must_use]
pub fn camelot_keys_disagree(a: &str, b: &str) -> bool {
    let (Some((na, _)), Some((nb, _))) = (parse_camelot(a), parse_camelot(b)) else {
        return false;
    };
    na != nb
}

/// Analyse a buffer and return its musical key.
///
/// `samples` is interleaved (`L R L R …` for stereo). Stereo is
/// downmixed to mono internally.
///
/// # Errors
///
/// See [`KeyAnalysisError`]. A successfully analysed but non-
/// musical input returns `Ok(KeyEstimate::none())`, not an error.
#[allow(clippy::too_many_lines)]
pub fn analyze_key(
    samples: &[f32],
    sample_rate: u32,
    channels: u8,
) -> Result<KeyEstimate, KeyAnalysisError> {
    if sample_rate == 0 {
        return Err(KeyAnalysisError::ZeroSampleRate);
    }
    if !(1..=2).contains(&channels) {
        return Err(KeyAnalysisError::InvalidChannels(channels));
    }
    if !samples.len().is_multiple_of(usize::from(channels)) {
        return Err(KeyAnalysisError::NonInterleavedFrames {
            sample_count: samples.len(),
            channels,
        });
    }

    let frames = samples.len() / usize::from(channels);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let need_frames = (MIN_ANALYSIS_SECS * f64::from(sample_rate)).ceil() as usize;
    if frames < need_frames {
        return Ok(KeyEstimate::none());
    }

    let mono: Vec<f32> = if channels == 1 {
        samples.to_vec()
    } else {
        samples
            .chunks_exact(2)
            .map(|c| f32::midpoint(c[0], c[1]))
            .collect()
    };
    let Some(thirds) = notes(&mono, f64::from(sample_rate)) else {
        return Ok(KeyEstimate::none());
    };
    Ok(best_key(&registers(&tuned(&thirds)).map(normalised)))
}

/// The song at about 11 kHz, and that rate.
fn brought_down(mono: &[f32], sample_rate: f64) -> (Vec<f32>, f64) {
    let every = (sample_rate / LOW_RATE).floor().max(1.0);
    let step = every as usize;
    let taps = 16 * step + 1;
    let cut = 3_300.0 / sample_rate;
    let middle = (taps / 2) as f64;
    let filter: Vec<f32> = (0..taps)
        .map(|i| {
            let x = i as f64 - middle;
            let sinc = if x == 0.0 {
                2.0 * cut
            } else {
                (std::f64::consts::TAU * cut * x).sin() / (std::f64::consts::PI * x)
            };
            let hamming =
                0.54 - 0.46 * (std::f64::consts::TAU * i as f64 / (taps - 1) as f64).cos();
            (sinc * hamming) as f32
        })
        .collect();
    let low = mono
        .windows(taps)
        .step_by(step)
        .map(|w| w.iter().zip(&filter).map(|(a, b)| a * b).sum())
        .collect();
    (low, sample_rate / every)
}

/// How much of the song each note takes, to a third of a semitone. `None`
/// where nothing stands out: silence.
fn notes(mono: &[f32], sample_rate: f64) -> Option<[f32; THIRDS]> {
    let (low, rate) = brought_down(mono, sample_rate);
    let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FRAME);
    let window: Vec<f32> = (0..FRAME)
        .map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / FRAME as f32).cos())
        .collect();
    let mut wave = fft.make_input_vec();
    let mut spectrum = fft.make_output_vec();
    let bin_of = |hz: f32| (f64::from(hz) / rate * FRAME as f64) as usize;
    let bins = bin_of(MIN_KEY_HZ).max(2)..bin_of(MAX_KEY_HZ).min(FRAME / 2 - 2);

    let mut heard: Vec<(f32, [f32; THIRDS])> = Vec::new();
    for frame in low.windows(FRAME).step_by(HOP) {
        for ((w, x), y) in wave.iter_mut().zip(frame).zip(&window) {
            *w = x * y;
        }
        if fft.process(&mut wave, &mut spectrum).is_err() {
            return None;
        }
        let level: Vec<f32> = spectrum[..bins.end + 2].iter().map(|c| c.norm()).collect();
        let energy = level[bins.clone()]
            .iter()
            .map(|x| x * x)
            .sum::<f32>()
            .sqrt();
        heard.push((energy, notes_in(&level, bins.clone(), rate / FRAME as f64)));
    }

    let mut energies: Vec<f32> = heard.iter().map(|(e, _)| *e).collect();
    energies.sort_by(f32::total_cmp);
    let gate = energies.get(energies.len() * 9 / 10)? * QUIET;
    let mut all = [0.0_f32; THIRDS];
    for (energy, found) in &heard {
        let sum: f32 = found.iter().sum();
        if *energy <= gate || sum <= 0.0 {
            continue;
        }
        for (a, f) in all.iter_mut().zip(found) {
            *a += f / sum;
        }
    }
    all.iter().any(|x| *x > 0.0).then_some(all)
}

/// The notes of one window.
fn notes_in(level: &[f32], bins: std::ops::Range<usize>, bin_hz: f64) -> [f32; THIRDS] {
    let mut up_to = Vec::with_capacity(level.len() + 1);
    let mut sum = 0.0_f32;
    up_to.push(sum);
    for x in level {
        sum += x;
        up_to.push(sum);
    }
    let strongest = level[bins.clone()].iter().fold(0.0_f32, |m, x| m.max(*x));
    let mut out = [0.0_f32; THIRDS];
    for i in bins {
        let (left, here, right) = (level[i - 1], level[i], level[i + 1]);
        if here <= left || here < right || here < strongest * DIRT {
            continue;
        }
        // Against the third of an octave on either side of it.
        let from = (i as f64 / 1.26) as usize;
        let to = ((i as f64 * 1.26) as usize + 2).min(level.len());
        let around = (up_to[to] - up_to[from]) / (to - from) as f32;
        let over = here / around.max(1e-9) - STANDS_OUT;
        if over <= 0.0 {
            continue;
        }
        let [l, c, r] = [left, here, right].map(|x| x.max(1e-12).ln());
        let between = f64::from(0.5 * (l - r) / (l - 2.0 * c + r));
        let hz = (i as f64 + between) * bin_hz;
        let midi = 69.0 + 12.0 * (hz / f64::from(A4_HZ)).log2();
        let at = (midi - LOWEST as f64 + 0.5) * 3.0 - 0.5;
        if at < 0.0 || at >= (THIRDS - 1) as f64 {
            continue;
        }
        let weight = over.ln_1p() * here.powf(0.25);
        let (slot, part) = (at as usize, at.fract() as f32);
        out[slot] += weight * (1.0 - part);
        out[slot + 1] += weight * part;
    }
    out
}

/// To semitones, at the tuning where most lands on a note.
fn tuned(thirds: &[f32; THIRDS]) -> [f32; SEMITONES] {
    let fits =
        |offset: usize| -> f32 { thirds.iter().skip(offset).step_by(3).map(|x| x * x).sum() };
    let offset = (0..3)
        .max_by(|a, b| fits(*a).total_cmp(&fits(*b)))
        .unwrap_or(1);
    std::array::from_fn(|s| {
        let at = s * 3 + offset;
        let beside = |i: Option<usize>| i.and_then(|i| thirds.get(i)).copied().unwrap_or(0.0);
        beside(Some(at)) + 0.5 * (beside(at.checked_sub(1)) + beside(Some(at + 1)))
    })
}

/// The twelve notes, in each register.
fn registers(semitones: &[f32; SEMITONES]) -> Table {
    let mut out = [[0.0_f32; 12]; REGISTERS];
    for (s, x) in semitones.iter().enumerate() {
        out[s / REGISTER][(s + LOWEST) % 12] += x;
    }
    out
}

/// Around zero and of length one, so that a loud register counts no more
/// than a quiet one.
fn normalised(notes: [f32; 12]) -> [f32; 12] {
    let mean = notes.iter().sum::<f32>() / 12.0;
    let length = notes
        .iter()
        .map(|x| (x - mean).powi(2))
        .sum::<f32>()
        .sqrt()
        .max(1e-9);
    notes.map(|x| (x - mean) / length)
}

/// The key the notes speak for, and how clearly.
fn best_key(registers: &Table) -> KeyEstimate {
    let score = |table: &Table, tonic: usize| -> f32 {
        table
            .iter()
            .zip(registers)
            .map(|(weights, notes)| {
                weights
                    .iter()
                    .enumerate()
                    .map(|(i, w)| w * notes[(i + tonic) % 12])
                    .sum::<f32>()
            })
            .sum()
    };
    let heard = registers
        .iter()
        .filter(|notes| notes.iter().any(|n| *n != 0.0))
        .fold(0.0, |n, _| n + 1.0);
    let mut best = (f32::NEG_INFINITY, 0, true);
    let mut scores = [0.0_f32; 24];
    for tonic in 0..12_u8 {
        for is_major in [true, false] {
            let s = if is_major {
                score(&MAJOR, usize::from(tonic))
            } else {
                score(&MINOR, usize::from(tonic)) + MINOR_LEAD * heard
            };
            scores[usize::from(tonic) + if is_major { 0 } else { 12 }] = s;
            if s > best.0 {
                best = (s, tonic, is_major);
            }
        }
    }
    let all: f32 = scores.iter().map(|s| (s - best.0).exp()).sum();
    KeyEstimate {
        tonic_pc: best.1,
        is_major: best.2,
        confidence: 1.0 / all,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::TAU;

    /// Synthesise a sustained sine wave at `freq_hz` for `secs`.
    /// Pure tone → its chroma profile is dominated by the one
    /// pitch class the tone falls into.
    fn sine(freq_hz: f32, secs: f32, sample_rate: u32) -> Vec<f32> {
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_sign_loss,
            clippy::cast_possible_truncation
        )]
        let n = (secs * sample_rate as f32) as usize;
        #[allow(clippy::cast_precision_loss)]
        let dt = 1.0 / sample_rate as f32;
        (0..n)
            .map(|i| {
                #[allow(clippy::cast_precision_loss)]
                let t = i as f32 * dt;
                (TAU * freq_hz * t).sin() * 0.5
            })
            .collect()
    }

    /// Synthesise a chord triad (root + third + fifth) for `secs`
    /// at `sample_rate`. `third_semitones` distinguishes major
    /// (4 semitones) from minor (3 semitones).
    fn triad(root_hz: f32, third_semitones: f32, secs: f32, sample_rate: u32) -> Vec<f32> {
        let s1 = sine(root_hz, secs, sample_rate);
        let s2 = sine(
            root_hz * 2.0_f32.powf(third_semitones / 12.0),
            secs,
            sample_rate,
        );
        let s3 = sine(root_hz * 2.0_f32.powf(7.0 / 12.0), secs, sample_rate);
        s1.iter()
            .zip(s2.iter())
            .zip(s3.iter())
            .map(|((&a, &b), &c)| (a + b + c) / 3.0)
            .collect()
    }

    /// I-IV-V-I major-key chord progression in `root_hz`'s key.
    /// Total length `secs`; each chord one quarter. Sweeps the
    /// full diatonic set of the key — what Krumhansl-Kessler
    /// templates need to disambiguate the key from its relative
    /// minor. A pure-triad fixture cannot do this (its pitch-
    /// class set is shared with the relative minor up to template
    /// weighting), so unit tests targeting "this key" use this
    /// helper.
    fn major_i_iv_v_i(root_hz: f32, secs: f32, sample_rate: u32) -> Vec<f32> {
        let quarter = secs / 4.0;
        let i = triad(root_hz, 4.0, quarter, sample_rate);
        let iv = triad(
            root_hz * 2.0_f32.powf(5.0 / 12.0),
            4.0,
            quarter,
            sample_rate,
        );
        let v = triad(
            root_hz * 2.0_f32.powf(7.0 / 12.0),
            4.0,
            quarter,
            sample_rate,
        );
        let mut out = Vec::with_capacity(i.len() * 4);
        out.extend_from_slice(&i);
        out.extend_from_slice(&iv);
        out.extend_from_slice(&v);
        out.extend_from_slice(&i);
        out
    }

    #[test]
    fn zero_sample_rate_rejected() {
        assert_eq!(
            analyze_key(&[0.0; 1000], 0, 1),
            Err(KeyAnalysisError::ZeroSampleRate)
        );
    }

    #[test]
    fn invalid_channels_rejected() {
        assert_eq!(
            analyze_key(&[0.0; 1000], 48_000, 0),
            Err(KeyAnalysisError::InvalidChannels(0))
        );
        assert_eq!(
            analyze_key(&[0.0; 1000], 48_000, 3),
            Err(KeyAnalysisError::InvalidChannels(3))
        );
    }

    #[test]
    fn non_interleaved_stereo_rejected() {
        // 1001 samples / 2 channels = 500 remainder 1 → reject.
        assert!(matches!(
            analyze_key(&[0.0; 1001], 48_000, 2),
            Err(KeyAnalysisError::NonInterleavedFrames { .. })
        ));
    }

    #[test]
    fn too_short_returns_zero_confidence() {
        // 1 second of audio at 48 kHz is well under the 5 s floor;
        // analyse but report `none()`.
        let est = analyze_key(&sine(440.0, 1.0, 48_000), 48_000, 1).unwrap();
        assert!(est.confidence == 0.0, "got confidence {}", est.confidence);
    }

    #[test]
    fn silence_returns_zero_confidence() {
        let buf = vec![0.0_f32; 48_000 * 6];
        let est = analyze_key(&buf, 48_000, 1).unwrap();
        assert!(est.confidence == 0.0, "got confidence {}", est.confidence);
    }

    #[test]
    fn pure_c_major_triad_classifies_into_a_diatonic_family() {
        // Pure-triad inputs are an algorithmically unsolvable
        // case for Krumhansl-Kessler: the C-E-G chroma set is
        // consistent with C major (8B), its relative A minor (8A)
        // — the documented relative-key ambiguity PRD §8.3.2
        // exempts — and also with E minor (9A) which shares the
        // same set up to template weighting. Real-world music
        // carries passing tones and IV / V chords that break the
        // ambiguity; this unit-level case verifies only that the
        // analyser lands on a *diatonically related* key, not a
        // wildly distant one. The progression-based tests below
        // exercise the tonic-correct path.
        let sr = 48_000;
        let audio = triad(261.63, 4.0, 8.0, sr);
        let est = analyze_key(&audio, sr, 1).unwrap();
        assert!(est.confidence > 0.0);
        let (num, _) = parse_camelot(est.camelot()).expect("valid camelot for confident estimate");
        assert!(
            num == 8 || num == 9,
            "C-E-G triad must land in Camelot family 8 (C maj / A min) \
             or family 9 (G maj / E min); got {}",
            est.camelot()
        );
    }

    #[test]
    fn c_major_progression_recovers_camelot_8b() {
        // I-IV-V-I in C major sweeps the entire C-major
        // diatonic set (C-D-E-F-G-A-B). With every note of the
        // scale represented and the C tonic doubled by the I and
        // IV chords, Krumhansl-Kessler resolves cleanly to C
        // major. This is the bar a real-world key analyser must
        // clear, and the fixture is the minimum-viable musical
        // material that can support that bar.
        let sr = 48_000;
        let audio = major_i_iv_v_i(261.63, 12.0, sr);
        let est = analyze_key(&audio, sr, 1).unwrap();
        assert!(
            est.confidence > 0.0,
            "C major progression must yield confident estimate"
        );
        assert_eq!(
            est.tonic_pc,
            0,
            "tonic must be C (got PC {}, Camelot {})",
            est.tonic_pc,
            est.camelot()
        );
        assert!(
            est.is_major,
            "must classify as major (got Camelot {})",
            est.camelot()
        );
        assert_eq!(est.camelot(), "8B");
    }

    #[test]
    fn g_major_progression_recovers_camelot_9b() {
        // G major I-IV-V-I (G-C-D-G). Different tonic, different
        // diatonic set — proves the algorithm tracks the actual
        // key rather than always landing on C. Camelot 9B = G
        // major.
        let sr = 48_000;
        let audio = major_i_iv_v_i(392.0, 12.0, sr);
        let est = analyze_key(&audio, sr, 1).unwrap();
        assert!(est.confidence > 0.0);
        assert_eq!(
            est.camelot(),
            "9B",
            "G major progression must classify as 9B (got {})",
            est.camelot()
        );
    }

    /// Uneven enough to be nobody's idea of a tone.
    fn noise(len: usize) -> Vec<f32> {
        let mut x = 0x2545_F491_u32;
        std::iter::repeat_with(|| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (f64::from(x) / f64::from(u32::MAX) - 0.5) as f32
        })
        .take(len)
        .collect()
    }

    #[test]
    fn noise_is_not_called_with_confidence() {
        let est = analyze_key(&noise(44_100 * 60), 44_100, 1).unwrap();
        assert!(
            est.confidence < 0.4,
            "called {} at {}",
            est.camelot(),
            est.confidence
        );
    }

    /// The detector before this one took a bassline for the key: 24 of 36
    /// such songs wrong.
    #[test]
    fn a_loud_bassline_and_a_kick_do_not_hide_the_key() {
        let sr = 44_100;
        let hits = noise(sr as usize / 20);
        let (mut tonics, mut right) = (0, 0);
        for semitone in 0..12_u8 {
            let root = 130.81 * 2.0_f32.powf(f32::from(semitone) / 12.0);
            let mut song = major_i_iv_v_i(root * 2.0, 16.0, sr);
            let quarter = song.len() / 4;
            for (i, up) in [0.0_f32, 5.0, 7.0, 0.0].into_iter().enumerate() {
                let bass = sine(root / 2.0 * 2.0_f32.powf(up / 12.0), 4.0, sr);
                for (s, b) in song[i * quarter..].iter_mut().zip(&bass) {
                    *s = 0.3 * *s + 1.5 * b;
                }
            }
            for beat in song.chunks_mut(sr as usize / 2) {
                for (t, (s, n)) in beat.iter_mut().zip(&hits).enumerate() {
                    *s += (TAU * 55.0 * t as f32 / sr as f32).sin() + 0.5 * n;
                }
            }
            let est = analyze_key(&song, sr, 1).unwrap();
            tonics += u8::from(est.tonic_pc == semitone);
            right += u8::from(est.tonic_pc == semitone && est.is_major);
        }
        assert!(tonics == 12, "the tonic of {tonics} in 12");
        // The kick is an A whatever the song is in, and turns some to minor.
        assert!(right >= 10, "{right} of 12");
    }

    #[test]
    fn the_rate_of_the_file_does_not_change_the_key() {
        for sr in [22_050, 32_000, 44_100, 96_000, 192_000] {
            let est = analyze_key(&major_i_iv_v_i(261.63, 12.0, sr), sr, 1).unwrap();
            assert_eq!(est.camelot(), "8B", "at {sr} Hz");
        }
    }

    #[test]
    fn stereo_input_is_downmixed() {
        // Stereo of the C major progression must produce the same
        // estimate as mono (down to floating-point noise) — the
        // downmix is a noiseless `(L + R) / 2`.
        let sr = 48_000;
        let mono = major_i_iv_v_i(261.63, 12.0, sr);
        let stereo: Vec<f32> = mono.iter().flat_map(|&s| [s, s]).collect();
        let est_mono = analyze_key(&mono, sr, 1).unwrap();
        let est_stereo = analyze_key(&stereo, sr, 2).unwrap();
        assert_eq!(est_mono.tonic_pc, est_stereo.tonic_pc);
        assert_eq!(est_mono.is_major, est_stereo.is_major);
    }

    #[test]
    fn camelot_round_trip_through_parse_camelot() {
        for pc in 0u8..12 {
            for is_major in [true, false] {
                let est = KeyEstimate {
                    tonic_pc: pc,
                    is_major,
                    confidence: 0.5,
                };
                let camelot = est.camelot();
                let (num, mode) = parse_camelot(camelot).expect("valid camelot");
                assert!(
                    (1..=12).contains(&num),
                    "Camelot number out of range: {num}"
                );
                assert_eq!(mode, is_major, "mode round-trip mismatch on {camelot}");
            }
        }
    }

    #[test]
    fn camelot_keys_disagree_tolerates_relative_pair() {
        // C major (8B) vs A minor (8A) share the wheel number — the
        // K-K templates can't disambiguate them reliably, and DJs
        // mix between them as if they're the same key.
        assert!(!camelot_keys_disagree("8B", "8A"));
        assert!(!camelot_keys_disagree("12A", "12B"));
    }

    #[test]
    fn camelot_keys_disagree_flags_parallel_pair() {
        // C major (8B) vs C minor (5A) share the tonic pitch class
        // but live in different wheel families. This is a real
        // disagreement worth surfacing.
        assert!(camelot_keys_disagree("8B", "5A"));
        // Different wheel halves entirely.
        assert!(camelot_keys_disagree("1A", "7B"));
    }

    #[test]
    fn camelot_keys_disagree_returns_false_for_malformed_input() {
        // We don't want a typo'd Camelot string to fire the ⚠
        // indicator; better to under-flag than over-flag.
        assert!(!camelot_keys_disagree("", "8B"));
        assert!(!camelot_keys_disagree("8B", "C major"));
        assert!(!camelot_keys_disagree("13B", "8B"));
        assert!(!camelot_keys_disagree("8X", "8B"));
    }

    #[test]
    fn parse_camelot_accepts_both_cases() {
        assert_eq!(parse_camelot("8b"), Some((8, true)));
        assert_eq!(parse_camelot("12a"), Some((12, false)));
        assert_eq!(parse_camelot("  3B  "), Some((3, true)));
    }

    #[test]
    fn camelot_arrays_form_a_consistent_wheel() {
        // Sanity check: every pitch class must produce a unique
        // Camelot major position 1..12 (and same for minor). A
        // typo'd array entry would let two pitch classes land on
        // the same wheel slot — the test asserts a permutation.
        let mut majors: Vec<&str> = CAMELOT_MAJOR.to_vec();
        majors.sort_unstable();
        majors.dedup();
        assert_eq!(
            majors.len(),
            12,
            "Camelot major positions must be 12 distinct slots"
        );

        let mut minors: Vec<&str> = CAMELOT_MINOR.to_vec();
        minors.sort_unstable();
        minors.dedup();
        assert_eq!(
            minors.len(),
            12,
            "Camelot minor positions must be 12 distinct slots"
        );

        // Relative-key pairing: position 8 must be C major + A minor.
        assert_eq!(CAMELOT_MAJOR[0], "8B");
        assert_eq!(CAMELOT_MINOR[9], "8A");
    }
}
