//! `dub deck-replay` — a recorded deck input through the real engine.
//!
//! What a timecode deck did with a take, block by block, with nobody at
//! the decks: one pair of a recording (a whole set, read as a stream) is
//! fed to an [`Engine`] set up as the app sets a deck up, and every block
//! writes one row — where the record was (the position code in the
//! vinyl, when the decoder holds it), where the playhead was, the rate
//! the decoder read, the rate the deck played, and the pitch the display
//! would have shown.
//!
//! `groove − playhead` is the sticker: it should not move, whatever the
//! hands do. The rows are for the scripts and tests that judge that
//! against a real set (`testdata/rig-takes/`), stretch by stretch.
//!
//! Stretches are fed in order with a needle-up gap between them; the
//! deck's track is silence, and the playhead is put back to its middle in
//! each gap so no stretch runs it off an end.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{anyhow, bail, Context, Result};
use dub_engine::{Engine, EngineHandle, RealtimeContext, TimecodeInputConfig};
use dub_io::Track;
use dub_timecode::Format;
use ringbuf::traits::{Producer as _, Split as _};
use ringbuf::HeapRb;

use crate::take_scan::{parse_pair, Frames};

const USAGE: &str = "usage: dub deck-replay <take.wav> --pair L,R (--stretch FROM,SECS)... \
     [--stretches FILE] [--out rows.tsv] [--format serato-cv02|traktor-mk1|traktor-mk2]";

/// The buffer the SL 3 runs at.
const BLOCK: usize = 512;

/// The silent track under the deck, and where the playhead is put
/// between stretches: far enough from both ends for any stretch.
const TRACK_SECS: usize = 20 * 60;
const TRACK_MIDDLE_SECS: f64 = 10.0 * 60.0;

/// Needle up between stretches.
const GAP_SECS: f64 = 0.75;

#[derive(Debug, Clone, PartialEq)]
struct Args {
    take: PathBuf,
    pair: (usize, usize),
    stretches: Vec<(f64, f64)>,
    out: Option<PathBuf>,
    format: Format,
}

fn parse_stretch(raw: &str) -> Result<(f64, f64)> {
    let mut it = raw
        .split([',', ' ', '\t'])
        .filter(|s| !s.is_empty())
        .map(str::parse::<f64>);
    match (it.next(), it.next(), it.next()) {
        (Some(Ok(from)), Some(Ok(secs)), None) if from >= 0.0 && secs > 0.0 => Ok((from, secs)),
        _ => bail!("a stretch is FROM,SECS in seconds (got '{raw}')"),
    }
}

fn parse_args(args: &[String]) -> Result<Args> {
    let mut take = None;
    let mut pair = None;
    let mut stretches = Vec::new();
    let mut out = None;
    let mut format = Format::SeratoCv02;
    let mut i = 0;
    while i < args.len() {
        let value = || {
            args.get(i + 1)
                .ok_or_else(|| anyhow!("{} needs a value\n{USAGE}", args[i]))
        };
        match args[i].as_str() {
            "--pair" => {
                pair = Some(parse_pair(value()?)?);
                i += 2;
            }
            "--stretch" => {
                stretches.push(parse_stretch(value()?)?);
                i += 2;
            }
            "--stretches" => {
                let path = value()?;
                let text =
                    std::fs::read_to_string(path).with_context(|| format!("reading {path}"))?;
                for line in text.lines().map(str::trim) {
                    if !line.is_empty() && !line.starts_with('#') {
                        stretches.push(parse_stretch(line)?);
                    }
                }
                i += 2;
            }
            "--out" => {
                out = Some(PathBuf::from(value()?));
                i += 2;
            }
            "--format" => {
                let v = value()?;
                format = Format::from_cli_arg(v)
                    .ok_or_else(|| anyhow!("unknown --format '{v}'\n{USAGE}"))?;
                i += 2;
            }
            s if s.starts_with('-') => bail!("unknown flag {s}\n{USAGE}"),
            s => {
                if take.replace(PathBuf::from(s)).is_some() {
                    bail!("one take\n{USAGE}");
                }
                i += 1;
            }
        }
    }
    if stretches.is_empty() {
        bail!("at least one --stretch\n{USAGE}");
    }
    Ok(Args {
        take: take.ok_or_else(|| anyhow!("{USAGE}"))?,
        pair: pair.ok_or_else(|| anyhow!("--pair is needed\n{USAGE}"))?,
        stretches,
        out,
        format,
    })
}

/// A deck on timecode as the app attaches one, over a silent track.
fn deck(
    format: Format,
    sample_rate: u32,
) -> Result<(Engine, EngineHandle, ringbuf::HeapProd<f32>)> {
    #[allow(clippy::cast_precision_loss)]
    let srf = sample_rate as f32;
    let (mut engine, handle) = Engine::new_with_handle(srf, BLOCK);
    let (tx, rx) = HeapRb::<f32>::new(sample_rate as usize * 2).split();
    let cfg = TimecodeInputConfig {
        format,
        detect_vinyl: true,
        input_sample_rate: srf,
        ..TimecodeInputConfig::default()
    };
    engine
        .attach_timecode_input(0, rx, cfg)
        .map_err(|e| anyhow!("attaching the timecode input: {e}"))?;
    let track = Track::from_interleaved(
        vec![0.0_f32; sample_rate as usize * 2 * TRACK_SECS],
        sample_rate,
        2,
    )
    .ok_or_else(|| anyhow!("the silent track"))?;
    engine.deck_mut(0).set_source(Arc::new(track));
    engine
        .deck_mut(0)
        .set_position_frames(f64::from(sample_rate) * TRACK_MIDDLE_SECS);
    Ok((engine, handle, tx))
}

/// # Errors
/// Bad arguments, or the take cannot be read.
pub fn run(args: &[String]) -> Result<()> {
    let args = parse_args(args)?;
    let mut w: Box<dyn Write> = match &args.out {
        Some(path) => Box::new(BufWriter::new(
            File::create(path).with_context(|| format!("creating {}", path.display()))?,
        )),
        None => Box::new(BufWriter::new(std::io::stdout().lock())),
    };
    writeln!(
        w,
        "# t_s\tstretch\traw_rate\tconfidence\tamplitude\tdeck_rate\tplaying\tplayhead_s\tgroove_s\
         \tdisplay_rate\tsticker_ms\tsettled\tlock"
    )?;

    let mut engine_and_tx: Option<(Engine, EngineHandle, ringbuf::HeapProd<f32>, u32)> = None;
    let mut rt = RealtimeContext::new();
    let mut out = vec![0.0_f32; BLOCK * 2];
    let mut buf = Vec::new();
    let mut stereo = Vec::with_capacity(BLOCK * 2);
    let silence = vec![0.0_f32; BLOCK * 2];
    let (l, r) = args.pair;

    for (n, &(from, secs)) in args.stretches.iter().enumerate() {
        let mut frames = Frames::open(&args.take, from, Some(secs))?;
        let layout = frames.layout();
        if l > layout.channels || r > layout.channels {
            bail!(
                "pair {l},{r} is outside the take's {} channels",
                layout.channels
            );
        }
        let sr = layout.sample_rate;
        let srf = f64::from(sr);
        if engine_and_tx.as_ref().is_some_and(|e| e.3 != sr) {
            bail!("the take changed sample rate");
        }
        if engine_and_tx.is_none() {
            let (engine, handle, tx) = deck(args.format, sr)?;
            engine_and_tx = Some((engine, handle, tx, sr));
        }
        let (engine, handle, tx, _) = engine_and_tx.as_mut().expect("just set");

        if n > 0 {
            // Needle up, the playhead back to the middle, needle down.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let gap_blocks = (GAP_SECS * srf) as usize / BLOCK;
            for _ in 0..gap_blocks {
                tx.push_slice(&silence);
                engine.render(&mut rt, &mut out);
            }
            engine
                .deck_mut(0)
                .set_position_frames(srf * TRACK_MIDDLE_SECS);
        }

        let mut block = 0_u64;
        while frames.next(BLOCK, &mut buf)? {
            if buf.len() < BLOCK * layout.channels {
                break;
            }
            stereo.clear();
            for frame in buf.chunks_exact(layout.channels) {
                stereo.push(frame[l - 1]);
                stereo.push(frame[r - 1]);
            }
            tx.push_slice(&stereo);
            engine.render(&mut rt, &mut out);
            block += 1;
            #[allow(clippy::cast_precision_loss)]
            let t = from + (block * BLOCK as u64) as f64 / srf;
            let decoded = engine.timecode_last_output(0);
            let deck = engine.deck(0);
            let tele = handle
                .deck_shared(0)
                .ok_or_else(|| anyhow!("no deck 0"))?
                .load_timecode_telemetry();
            let groove = decoded
                .and_then(|o| o.abs_position_frames)
                .map_or(f64::NAN, |f| f / srf);
            writeln!(
                w,
                "{t:.4}\t{n}\t{:.5}\t{:.3}\t{:.4}\t{:.5}\t{}\t{:.6}\t{groove:.6}\t{:.6}\t{:.3}\t{}\t{}",
                decoded.map_or(f64::NAN, |o| o.rate),
                decoded.map_or(0.0, |o| o.confidence),
                decoded.map_or(0.0, |o| o.amplitude),
                deck.rate(),
                u8::from(deck.is_playing()),
                deck.position_frames() / srf,
                tele.display_rate,
                tele.sticker_drift_ms,
                u8::from(tele.pitch_settled),
                tele.lock_state,
            )?;
        }
    }
    w.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dub_timecode::signal::Generator;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn args_are_read() {
        let a = parse_args(&s(&[
            "set.wav",
            "--pair",
            "5,6",
            "--stretch",
            "10,30",
            "--stretch",
            "100.5,20",
        ]))
        .unwrap();
        assert_eq!(a.pair, (5, 6));
        assert_eq!(a.stretches, vec![(10.0, 30.0), (100.5, 20.0)]);
        assert!(parse_args(&s(&["set.wav", "--pair", "5,6"])).is_err());
        assert!(parse_args(&s(&["set.wav", "--stretch", "1,2"])).is_err());
        assert!(parse_stretch("5").is_err());
        assert!(parse_stretch("5,0").is_err());
        assert_eq!(parse_stretch("12 3.5").unwrap(), (12.0, 3.5));
    }

    /// A generated record at unity through the replay: the deck plays,
    /// the playhead moves a second a second, and the sticker holds.
    #[test]
    fn a_steady_record_replays_as_a_playing_deck() {
        let dir = std::env::temp_dir().join(format!("dub-deck-replay-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let take = dir.join("take.wav");
        let rows = dir.join("rows.tsv");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(&take, spec).unwrap();
        let mut gen = Generator::new(Format::SeratoCv02, 48_000.0);
        gen.enable_absolute(Format::SeratoCv02, 0.15);
        let mut frame = [0.0_f32; 2];
        for _ in 0..20 * 48_000 {
            gen.render(&mut frame, 1.0, 0.35);
            w.write_sample(frame[0]).unwrap();
            w.write_sample(frame[1]).unwrap();
        }
        w.finalize().unwrap();

        run(&s(&[
            take.to_str().unwrap(),
            "--pair",
            "1,2",
            "--stretch",
            "0,20",
            "--out",
            rows.to_str().unwrap(),
        ]))
        .unwrap();

        let text = std::fs::read_to_string(&rows).unwrap();
        let data: Vec<Vec<f64>> = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                l.split('\t')
                    .map(|f| f.parse().unwrap_or(f64::NAN))
                    .collect()
            })
            .collect();
        let late: Vec<&Vec<f64>> = data.iter().filter(|r| r[0] > 15.0).collect();
        assert!(late.len() > 300, "{} rows after 15 s", late.len());
        assert!(late.iter().all(|r| r[6] == 1.0), "the deck plays");
        assert!(late.iter().all(|r| (r[5] - 1.0).abs() < 0.01), "at unity");
        let moved = late.last().unwrap()[7] - late[0][7];
        let took = late.last().unwrap()[0] - late[0][0];
        assert!(
            (moved - took).abs() < 0.01,
            "{moved} s of track in {took} s"
        );
        // The sticker: groove − playhead, wherever the code is held.
        let offsets: Vec<f64> = late
            .iter()
            .filter(|r| r[8].is_finite())
            .map(|r| r[8] - r[7])
            .collect();
        assert!(offsets.len() > 100, "the position code locked");
        let spread = offsets.iter().copied().fold(f64::MIN, f64::max)
            - offsets.iter().copied().fold(f64::MAX, f64::min);
        assert!(spread < 0.002, "the sticker moved {:.2} ms", spread * 1e3);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
