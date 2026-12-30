//! `dub stall-check` — keep the interface waiting on purpose, and open it
//! again.
//!
//! A Mac that is too busy leaves a hole in the music, and an SL 3 came out
//! of a large one out of step for good (2026-12-27). Dub opens it again by
//! itself. This measures the two halves of that on whatever interface is
//! plugged in: how much of a stall Dub counts, and how long after closing
//! the sound is back. With `--tone` the ear can say from which length on
//! the interface stays broken: the tone is clean, or it is not.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use dub_audio::{AudioInput, AudioOutput, InputOptions, OutputOptions};

const USAGE: &str = "usage: dub stall-check [--device NAME] [--rate HZ] [--stall-ms N] \
     [--stalls N] [--reopen N] [--closed-ms N] [--with-input] [--tone] \
     [--ladder]";

/// The stalls of 2026-12-27 came one round of the SL 3's buffer apart.
const BETWEEN_STALLS: Duration = Duration::from_millis(340);
const TONE_HZ: f32 = 440.0;
const TONE_LEVEL: f32 = 0.1;
/// How many stalls of how long, one step after the other: under Dub's 50 ms,
/// over it, well over it, and what broke the SL 3.
const LADDER: [(u32, u32); 4] = [(1, 40), (1, 70), (1, 150), (4, 70)];
/// Long enough for a voice to have named the step.
const STEP_NAMED: Duration = Duration::from_millis(2_500);

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Args {
    device: Option<String>,
    rate: f32,
    stall_ms: u32,
    stalls: u32,
    reopen: u32,
    closed_ms: u64,
    with_input: bool,
    tone: bool,
    /// All of [`LADDER`], reopened once each, in place of one length.
    ladder: bool,
}

pub(crate) fn parse(args: &[String]) -> Result<Args> {
    let mut parsed = Args {
        device: None,
        rate: 48_000.0,
        stall_ms: 70,
        stalls: 4,
        reopen: 3,
        closed_ms: 1_000,
        with_input: false,
        tone: false,
        ladder: false,
    };
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let mut value = || rest.next().ok_or_else(|| anyhow!("{flag} needs a value"));
        match flag.as_str() {
            "--device" => parsed.device = Some(value()?.clone()),
            "--rate" => parsed.rate = value()?.parse().context("--rate")?,
            "--stall-ms" => parsed.stall_ms = value()?.parse().context("--stall-ms")?,
            "--stalls" => parsed.stalls = value()?.parse().context("--stalls")?,
            "--reopen" => parsed.reopen = value()?.parse().context("--reopen")?,
            "--closed-ms" => parsed.closed_ms = value()?.parse().context("--closed-ms")?,
            "--with-input" => parsed.with_input = true,
            "--tone" => parsed.tone = true,
            "--ladder" => parsed.ladder = true,
            other => bail!("unknown argument {other}\n{USAGE}"),
        }
    }
    Ok(parsed)
}

/// What plays: a tone or nothing, and a sleep whenever one is asked for.
struct Source {
    /// Milliseconds to sleep in the next callback.
    sleep_ms: Arc<AtomicU32>,
    level: f32,
    phase: f32,
    step: f32,
}

impl Source {
    fn render(&mut self, out: &mut [f32], channels: usize) {
        let ms = self.sleep_ms.swap(0, Ordering::Relaxed);
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(u64::from(ms)));
        }
        for frame in out.chunks_exact_mut(channels) {
            frame.fill(self.level * (self.phase * std::f32::consts::TAU).sin());
            self.phase = (self.phase + self.step).fract();
        }
    }
}

struct Open {
    output: AudioOutput,
    input: Option<AudioInput>,
    sleep_ms: Arc<AtomicU32>,
}

impl Open {
    fn lost_ms(&self, rate: f32) -> f64 {
        self.output.lost_frames() as f64 / f64::from(rate) * 1e3
    }
}

/// Every output of an interface we know: the decks are not on its first pair
/// (an SL 3 has them on 3 to 6), and a tone on that one is heard by nobody.
fn output_channels(device: Option<&str>) -> u32 {
    device
        .and_then(crate::device_profiles::match_device)
        .map_or(OutputOptions::default().channels, |known| {
            known.output_channels
        })
}

/// Input first, as Dub does: the output runs on the clock it settled.
fn open(args: &Args) -> Result<Open> {
    let input = args
        .with_input
        .then(|| {
            AudioInput::start_with_options(&InputOptions {
                device_name: args.device.clone(),
                ..InputOptions::default()
            })
        })
        .transpose()
        .context("opening the input")?;
    let sleep_ms = Arc::new(AtomicU32::new(0));
    let mut source = Source {
        sleep_ms: Arc::clone(&sleep_ms),
        level: if args.tone { TONE_LEVEL } else { 0.0 },
        phase: 0.0,
        step: TONE_HZ / args.rate,
    };
    let output = AudioOutput::start_with_source(
        args.rate,
        &OutputOptions {
            device_name: args.device.clone(),
            channels: output_channels(args.device.as_deref()),
            at_most_frames: Some(512),
            ..OutputOptions::default()
        },
        move |out, channels| source.render(out, channels),
    )
    .context("opening the output")?;
    Ok(Open {
        output,
        input,
        sleep_ms,
    })
}

pub fn run(args: &[String]) -> Result<()> {
    let args = parse(args)?;
    if !args.ladder {
        return once(&args);
    }
    for (stalls, stall_ms) in LADDER {
        match stalls {
            1 => println!("Now {stall_ms} milliseconds."),
            _ => println!("Now {stalls} times {stall_ms} milliseconds."),
        }
        std::thread::sleep(STEP_NAMED);
        once(&Args {
            stalls,
            stall_ms,
            reopen: 1,
            ..args.clone()
        })?;
    }
    Ok(())
}

fn once(args: &Args) -> Result<()> {
    let mut now_open = open(args)?;
    println!(
        "{} at {} Hz, {} frames a buffer",
        now_open.output.device_name(),
        args.rate,
        now_open.output.buffer_frames()
    );
    std::thread::sleep(Duration::from_secs(1));
    println!(
        "a second undisturbed: {:.0} ms lost",
        now_open.lost_ms(args.rate)
    );

    let before = now_open.lost_ms(args.rate);
    for _ in 0..args.stalls {
        now_open.sleep_ms.store(args.stall_ms, Ordering::Relaxed);
        std::thread::sleep(BETWEEN_STALLS.max(Duration::from_millis(u64::from(args.stall_ms) * 2)));
    }
    let after = now_open.lost_ms(args.rate);
    println!(
        "{} stalls of {} ms: {:.0} ms lost",
        args.stalls,
        args.stall_ms,
        after - before
    );
    let listen = if args.tone { 6 } else { 1 };
    std::thread::sleep(Duration::from_secs(listen));
    println!(
        "{listen} s later: {:.0} ms more",
        now_open.lost_ms(args.rate) - after
    );

    for n in 1..=args.reopen {
        let closing = Instant::now();
        drop(now_open);
        std::thread::sleep(Duration::from_millis(args.closed_ms));
        let opening = Instant::now();
        now_open = open(args)?;
        while now_open.output.callback_count() == 0 && opening.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(2));
        }
        let (opened, silent) = (opening.elapsed(), closing.elapsed());
        std::thread::sleep(Duration::from_secs(if args.tone { 3 } else { 1 }));
        println!(
            "reopened {n}: {:.2} s without sound, {:.2} s of it to open ({}×), {:.0} ms lost since",
            silent.as_secs_f64(),
            opened.as_secs_f64(),
            now_open.input.as_ref().map_or(1, AudioInput::openings),
            now_open.lost_ms(args.rate)
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tone_reaches_the_decks_of_an_interface() {
        assert_eq!(output_channels(Some("SL 3")), 6);
        assert_eq!(output_channels(Some("MacBook Pro Speakers")), 2);
        assert_eq!(output_channels(None), 2);
    }

    #[test]
    fn the_defaults_are_the_stalls_that_broke_the_sl3() {
        let args = parse(&[]).unwrap();
        assert_eq!((args.stalls, args.stall_ms), (4, 70));
        assert!(!args.tone, "a check that nobody asked to hear");
        assert!(!args.ladder);
        assert_eq!(LADDER[3], (args.stalls, args.stall_ms));
    }

    #[test]
    fn what_it_does_not_know_is_an_error() {
        assert!(parse(&["--loud".into()]).is_err());
        assert!(parse(&["--stall-ms".into()]).is_err());
        let args = parse(&["--device".into(), "SL 3".into(), "--tone".into()]).unwrap();
        assert_eq!(args.device.as_deref(), Some("SL 3"));
        assert!(args.tone);
    }
}
