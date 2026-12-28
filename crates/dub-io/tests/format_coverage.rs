//! Verifies dub-io can decode every M3 target format.
//!
//! Each fixture under `tests/fixtures/` is the same source signal — a
//! 0.5-second 440 Hz stereo tone at 44.1 kHz, amplitude 0.3 — re-encoded
//! into the listed format with `ffmpeg` (see `tests/fixtures/README.md`).
//!
//! What we assert per format:
//!
//! 1. Load succeeds (the format is recognized and decoded).
//! 2. Sample rate is preserved.
//! 3. Channel count is preserved.
//! 4. Frame count is *approximately* the source length (lossy codecs
//!    insert priming/padding samples, so we allow a generous margin).
//! 5. Peak amplitude is plausibly the source's amplitude (lossy codecs
//!    can attenuate or pre-ring slightly; tolerance widens accordingly).
//! 6. RMS energy is non-trivial (rules out "decoded to silence" failures
//!    that wouldn't trip lazy assertions).
//!
//! These are not bit-exact tests — that's the wrong bar for lossy codecs.
//! The bar is "this format opens, decodes to plausible audio, and the
//! engine can play it." Fingerprint/identity testing happens elsewhere.

use std::path::{Path, PathBuf};

use dub_io::Track;

const SOURCE_SR: u32 = 44_100;
const SOURCE_CH: u8 = 2;
const SOURCE_FRAMES: usize = 22_050;
const SOURCE_PEAK: f32 = 0.3;

fn fixture(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    dir.join("tests").join("fixtures").join(name)
}

fn track_peak(track: &Track) -> f32 {
    track
        .samples()
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0f32, f32::max)
}

fn track_rms(track: &Track) -> f32 {
    let n = track.samples().len();
    if n == 0 {
        return 0.0;
    }
    let acc: f64 = track
        .samples()
        .iter()
        .map(|&s| f64::from(s) * f64::from(s))
        .sum();
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    {
        (acc / n as f64).sqrt() as f32
    }
}

/// Tolerance bands for one format. Lossless = tight, lossy = relaxed.
struct Bounds {
    /// Max difference in frame count from the source length.
    frame_slack: usize,
    /// Acceptable peak range (lossy can attenuate or pre-ring slightly).
    peak_min: f32,
    peak_max: f32,
    /// Minimum RMS — guards against "decodes to silence" regressions.
    rms_min: f32,
}

impl Bounds {
    /// Lossless reconstruction: frame-count exact, peak ≈ source.
    fn lossless() -> Self {
        Self {
            frame_slack: 0,
            peak_min: SOURCE_PEAK - 0.001,
            peak_max: SOURCE_PEAK + 0.001,
            rms_min: 0.20,
        }
    }

    /// Lossy reconstruction: priming/padding allowed, peak softer.
    fn lossy() -> Self {
        Self {
            // MP3/AAC may add up to ~2 frames of priming + arbitrary
            // tail padding. 4096 samples is plenty.
            frame_slack: 4_096,
            peak_min: 0.20,
            peak_max: 0.45,
            rms_min: 0.15,
        }
    }
}

fn assert_format(name: &str, bounds: &Bounds) {
    let path = fixture(name);
    let track =
        Track::load_from_path(&path).unwrap_or_else(|e| panic!("load {name} failed: {e:?}"));

    assert_eq!(
        track.sample_rate(),
        SOURCE_SR,
        "{name}: sample rate mismatch"
    );
    assert_eq!(track.channels(), SOURCE_CH, "{name}: channel mismatch");

    let dframe = track.frames().abs_diff(SOURCE_FRAMES);
    assert!(
        dframe <= bounds.frame_slack,
        "{name}: frame count {} too far from {} (allow ±{})",
        track.frames(),
        SOURCE_FRAMES,
        bounds.frame_slack,
    );

    let peak = track_peak(&track);
    assert!(
        peak >= bounds.peak_min && peak <= bounds.peak_max,
        "{name}: peak {peak} outside [{}, {}]",
        bounds.peak_min,
        bounds.peak_max,
    );

    let rms = track_rms(&track);
    assert!(
        rms >= bounds.rms_min,
        "{name}: rms {rms} below {}",
        bounds.rms_min,
    );
}

#[test]
fn wav_loads() {
    assert_format("tone.wav", &Bounds::lossless());
}

#[test]
fn aiff_loads() {
    assert_format("tone.aiff", &Bounds::lossless());
}

#[test]
fn flac_loads() {
    assert_format("tone.flac", &Bounds::lossless());
}

#[test]
fn mp3_loads() {
    assert_format("tone.mp3", &Bounds::lossy());
}

#[test]
fn aac_in_m4a_loads() {
    assert_format("tone-aac.m4a", &Bounds::lossy());
}

#[test]
fn alac_in_m4a_loads() {
    // ALAC is lossless but in an MP4 container that may report the
    // padded length. The codec itself produces bit-exact samples once
    // priming is consumed, but symphonia returns the full encoded
    // stream including priming, so we use lossy frame slack.
    assert_format(
        "tone-alac.m4a",
        &Bounds {
            frame_slack: 4_096,
            peak_min: SOURCE_PEAK - 0.001,
            peak_max: SOURCE_PEAK + 0.001,
            rms_min: 0.20,
        },
    );
}

/// Write an MP3, open it for a deck, and see that all of it gets there.
/// Gives back how long the deck took it to be at first.
fn plays_to_its_end(name: &str, mp3: &[u8]) -> (usize, usize) {
    let path = std::env::temp_dir().join(format!("dub-{}-{name}.mp3", std::process::id()));
    std::fs::write(&path, mp3).expect("writes");
    let whole = Track::load_from_path(&path).expect("decodes").frames();
    let load = Track::begin_streaming(&path).expect("opens");
    std::fs::remove_file(&path).ok();
    let track = load.track();
    let declared = track.frames();
    load.finish().expect("decodes");
    assert_eq!(track.frames(), whole, "{name}: declared {declared}");
    assert_eq!(track.decoded_frames(), whole);
    assert!(track.is_fully_decoded());
    (declared, whole)
}

/// Without a header its length is worked out from the bitrate of its loud
/// start. A deck load stopped soon after there: this one lost a third.
#[test]
fn an_mp3_that_declares_no_length_plays_to_its_end() {
    let once = std::fs::read(fixture("noise-then-tone-no-header.mp3")).expect("reads");
    let (declared, whole) = plays_to_its_end("no-header", &once.repeat(10));
    assert!(
        declared.abs_diff(whole) <= 3 * 1_152,
        "{declared} of {whole}"
    );
}

/// Nor is a header to be believed once the file has grown. The size in it
/// gives it away.
#[test]
fn an_mp3_with_an_old_header_plays_to_its_end() {
    let tone = std::fs::read(fixture("tone.mp3")).expect("reads");
    let (declared, whole) = plays_to_its_end("old-header", &[&tone[..], &tone.repeat(40)].concat());
    assert!(
        declared.abs_diff(whole) <= 60 * 1_152,
        "{declared} of {whole}"
    );
}

/// Where the size does agree there is still room for what it leaves out.
#[test]
fn a_song_longer_than_declared_is_not_done_until_it_is() {
    let mut file = std::fs::read(fixture("tone.mp3")).expect("reads");
    let header = file
        .windows(4)
        .position(|w| w == b"Xing" || w == b"Info")
        .expect("has a header");
    // Its name, four bytes of flags, how many frames: 10 of 21.
    file[header + 8..header + 12].copy_from_slice(&10u32.to_be_bytes());
    let (declared, whole) = plays_to_its_end("short-header", &file);
    assert_eq!(declared, 10 * 1_152);

    let path = std::env::temp_dir().join(format!("dub-{}-part.mp3", std::process::id()));
    std::fs::write(&path, &file).expect("writes");
    let mut load = Track::begin_streaming(&path).expect("opens");
    std::fs::remove_file(&path).ok();
    let track = load.track();
    load.decode_until_secs((declared + 1_152) as f64 / f64::from(SOURCE_SR))
        .expect("decodes");
    assert!(track.decoded_frames() > declared && track.decoded_frames() < whole);
    assert!(!track.is_fully_decoded(), "there is more to come");
}
