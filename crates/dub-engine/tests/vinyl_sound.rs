//! What a deck sounds like under a real control record.
//!
//! The takes are ten seconds each of Daniel's own turntables
//! (`testdata/timecode/`, not in the repository: without them the test says so
//! and passes). They drive a deck that plays a low sine, and what comes out up
//! where a sine has nothing is the deck's own noise. Until 2026-12-26 each
//! block ended a little way from where the next began, a click at every edge:
//! −50 dB under a steady record, −45 under a scratch.

use std::f64::consts::TAU;
use std::sync::Arc;

use dub_engine::realtime::RealtimeContext;
use dub_engine::timecode::TimecodeInputConfig;
use dub_engine::Engine;
use dub_io::Track;
use ringbuf::traits::{Producer, Split};
use ringbuf::HeapRb;

const TAKES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/timecode");
const CHANNELS: usize = 4;

fn sine(hz: f64, secs: f64) -> Arc<Track> {
    let sound = (0..(secs * 48_000.0) as usize).flat_map(|i| {
        let s = (0.4 * (TAU * hz * i as f64 / 48_000.0).sin()) as f32;
        [s, s]
    });
    Arc::new(Track::from_interleaved(sound.collect(), 48_000, 2).unwrap())
}

/// How much of `x` is above `hz`, in dB of all of it, from `skip` samples on.
/// The filter runs from the first sample: started in the middle of a tone it
/// clicks louder than the deck does.
fn above(x: &[f32], rate: f64, hz: f64, skip: usize) -> f64 {
    let mut y: Vec<f64> = x.iter().map(|s| f64::from(*s)).collect();
    for q in [0.541, 1.307] {
        let w = TAU * hz / rate;
        let (alpha, cos) = (w.sin() / (2.0 * q), w.cos());
        let (b, a0, a1, a2) = (
            f64::midpoint(1.0, cos),
            1.0 + alpha,
            -2.0 * cos,
            1.0 - alpha,
        );
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for s in &mut y {
            let out = (b * (*s - 2.0 * x1 + x2) - a1 * y1 - a2 * y2) / a0;
            (x2, x1, y2, y1) = (x1, *s, y1, out);
            *s = out;
        }
    }
    let top: f64 = y[skip..].iter().map(|s| s * s).sum();
    let all: f64 = x[skip..].iter().map(|s| f64::from(*s).powi(2)).sum();
    10.0 * (top / all).log10()
}

/// How much the pitch of a `hz` tone trembles most of the time, in percent:
/// the speed of its phase from one five milliseconds to the next, less the slow
/// part, which is the turntable's own wow and the hand on it. The median, so a
/// pop in the record does not count for the note around it.
fn flutter(x: &[f32], rate: f64, hz: f64, skip: usize) -> f64 {
    const HOP: usize = 256;
    let phases: Vec<f64> = (0..(x.len() - skip) / HOP - 1)
        .map(|n| {
            let from = skip + n * HOP;
            let (mut re, mut im) = (0.0, 0.0);
            for (k, s) in x[from..from + 2 * HOP].iter().enumerate() {
                let window = 0.5 - 0.5 * (TAU * k as f64 / (2 * HOP) as f64).cos();
                let (sin, cos) = (TAU * hz * (from + k) as f64 / rate).sin_cos();
                re += f64::from(*s) * window * cos;
                im -= f64::from(*s) * window * sin;
            }
            im.atan2(re)
        })
        .collect();
    let speeds: Vec<f64> = phases
        .windows(2)
        .map(|p| {
            let turned = (p[1] - p[0] + TAU / 2.0).rem_euclid(TAU) - TAU / 2.0;
            100.0 * turned / (TAU * hz * HOP as f64 / rate)
        })
        .collect();
    let around = (rate / HOP as f64 / 16.0) as usize;
    let mut quick: Vec<f64> = (around..speeds.len() - around)
        .map(|i| {
            let near = &speeds[i - around..=i + around];
            (speeds[i] - near.iter().sum::<f64>() / near.len() as f64).abs()
        })
        .collect();
    quick.sort_by(f64::total_cmp);
    quick[quick.len() / 2]
}

/// What comes out of a deck that plays a tone under this record.
fn played_under(take: &Track, block: usize, hz: f64) -> Vec<f32> {
    let rate = f64::from(take.sample_rate());
    let (mut engine, mut handle) = Engine::new_with_handle(rate as f32, block);
    let (mut needle, input) = HeapRb::<f32>::new(65_536).split();
    let config = TimecodeInputConfig {
        hold_until_calibrated: false,
        input_sample_rate: rate as f32,
        ..TimecodeInputConfig::default()
    };
    handle.attach_timecode_input(0, input, config).unwrap();
    handle.deck(0).load(sine(hz, 120.0), 1.0).unwrap();
    handle.deck(0).seek(48_000.0 * 30.0).unwrap();
    let mut rt = RealtimeContext::new();
    let mut room = Vec::new();
    for groove in take.samples().chunks_exact(block * 2) {
        needle.push_slice(groove);
        let mut out = vec![0.0f32; block * CHANNELS];
        engine.render_routed(&mut rt, &mut out, CHANNELS, &[Some(0), Some(2)]);
        room.extend(out.chunks_exact(CHANNELS).map(|f| f[0]));
    }
    room
}

fn noise_under(take: &Track, block: usize) -> f64 {
    let rate = f64::from(take.sample_rate());
    // The needle finding the groove is not what is asked about.
    let skip = 2 * rate as usize;
    above(&played_under(take, block, 220.0), rate, 4_000.0, skip)
}

/// The needle's noise puts every reading of the position off by a hair, and
/// the deck used to play each of them: a held note carried 0.1 % of flutter
/// under a platter that turned evenly.
#[test]
fn a_held_note_does_not_flutter() {
    let bare = sine(1_000.0, 10.0);
    let bare: Vec<f32> = bare.samples().chunks_exact(2).map(|f| f[0]).collect();
    assert!(flutter(&bare, 48_000.0, 1_000.0, 0) < 0.002);

    for name in ["steady-nominal", "pitch-minus8"] {
        let path = format!("{TAKES}/serato-cv02-{name}.flac");
        if !std::path::Path::new(&path).exists() {
            eprintln!("skip: no {path}");
            continue;
        }
        let take = Track::load_from_path(&path).unwrap();
        let rate = f64::from(take.sample_rate());
        for block in [128, 256, 512] {
            let room = played_under(&take, block, 1_000.0);
            let trembles = flutter(&room, rate, 1_000.0, 4 * rate as usize);
            println!("{name}, {block} frames: {trembles:.3} %");
            assert!(trembles < 0.03, "{name}, {block} frames: {trembles:.3} %");
        }
    }
}

#[test]
fn a_real_record_does_not_crackle() {
    for (name, clean) in [
        ("steady-nominal", -80.0),
        ("pitch-minus8", -80.0),
        ("scratch", -62.0),
    ] {
        let path = format!("{TAKES}/serato-cv02-{name}.flac");
        if !std::path::Path::new(&path).exists() {
            eprintln!("skip: no {path}");
            continue;
        }
        let take = Track::load_from_path(&path).unwrap();
        for block in [128, 256, 512] {
            let noise = noise_under(&take, block);
            println!("{name}, {block} frames: {noise:.1} dB");
            assert!(noise < clean, "{name}, {block} frames: {noise:.1} dB");
        }
    }
}
