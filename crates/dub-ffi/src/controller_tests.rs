//! Dub played without anyone at the decks: what an FLX2 says goes in as the
//! bytes it sends, the app's calls come in between as the app makes them, and
//! what the room and the headphones get is measured. No sound card, so an
//! evening takes seconds.

use std::f64::consts::TAU;
use std::sync::Arc;
use std::time::{Duration, Instant};

use assert_no_alloc::{assert_no_alloc, AllocDisabler};
use dub_engine::realtime::RealtimeContext;

use super::*;
use crate::{
    lock_state, BeatGrid, ControlMode, EngineState, LibraryBeatGrid, LibraryTempoMap, RigBox,
    RigChange, RigMove, SamplerOutput,
};

#[global_allocator]
static A: AllocDisabler = AllocDisabler;

const SR: f64 = 48_000.0;
const BLOCK: usize = 256;
/// The FLX2's sound card.
const CHANNELS: usize = 4;

/// The app's level for the siren.
const SIREN: f32 = 0.5;

const PLAY: u8 = 0x0B;
const CUE: u8 = 0x0C;
const TOUCH: u8 = 0x36;
const PHONES: u8 = 0x54;

struct Evening {
    dub: Arc<DubEngine>,
    rt: RealtimeContext<'static>,
    records: tempfile::TempDir,
    /// What it is played on.
    device: &'static str,
    /// What the sound card asks for at a time.
    block: usize,
    frames: u64,
    /// Left side of the room and of the headphones, all evening.
    room: Vec<f32>,
    phones: Vec<f32>,
}

/// What `secs` of a record sound like, sample by sample from its start.
type Sound<'a> = &'a dyn Fn(f64) -> f64;

fn sine(hz: f64) -> impl Fn(f64) -> f64 {
    move |t| 0.4 * (TAU * hz * t).sin()
}

/// Something that is never the same twice, so a place in it is a place. Up
/// to 4 kHz: twenty millionths of a second off are 8 dB below it.
fn babble(t: f64) -> f64 {
    let f = 300.0 + 200.0 * (TAU * 0.037 * t).sin() + 90.0 * (TAU * 0.71 * t).sin();
    0.3 * (TAU * f * t).sin() + 0.1 * (TAU * 61.7 * t + 3.0 * (0.9 * t).sin()).sin()
}

fn even_grid(bpm: f64) -> LibraryBeatGrid {
    LibraryBeatGrid {
        source: "user_tap".into(),
        bpm,
        anchor_secs: 0.0,
        captured_at: 0,
        grid_locked: true,
        grid_drift_quality: None,
        waveform_sidecar_path: None,
        bar_phase: 0,
        grid_follow: None,
        tempo_map: None,
    }
}

impl Evening {
    fn begin() -> Self {
        Self::on_blocks_of(BLOCK)
    }

    fn on_blocks_of(block: usize) -> Self {
        let dub = DubEngine::new();
        let (engine, handle, live_taps, link) =
            build(DeskClock::Counted, &dub.deck_shared).unwrap();
        dub.install_session(|| Ok(session(handle, live_taps, None, Some(Box::new(engine)))))
            .unwrap();
        dub.controllers().link = Some(link);
        let mut evening = Self {
            dub,
            rt: RealtimeContext::new(),
            records: tempfile::tempdir().unwrap(),
            device: flx2::NAME,
            block,
            frames: 0,
            room: Vec::new(),
            phones: Vec::new(),
        };
        evening.go(0.05);
        evening
    }

    /// Two decks with a record each, at 120, the mixer open.
    fn with(a: Sound, b: Sound, secs: f64) -> Self {
        let mut evening = Self::begin();
        evening.put_on(0, a, secs, 120.0);
        evening.put_on(1, b, secs, 120.0);
        evening
    }

    fn record(&self, name: &str, sound: Sound, secs: f64) -> String {
        let path = self.records.path().join(format!("{name}.wav"));
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut wav = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..(secs * SR) as usize {
            let s = sound(i as f64 / SR) as f32;
            wav.write_sample(s).unwrap();
            wav.write_sample(s).unwrap();
        }
        wav.finalize().unwrap();
        path.to_string_lossy().into_owned()
    }

    /// Load a record and wait for its waveform and its grid.
    fn put_on(&mut self, deck: u64, sound: Sound, secs: f64, bpm: f64) {
        self.put_on_with(deck, sound, secs, even_grid(bpm));
    }

    fn put_on_with(&mut self, deck: u64, sound: Sound, secs: f64, grid: LibraryBeatGrid) {
        let path = self.record(&format!("{deck}-{}", self.frames), sound, secs);
        self.dub
            .load_track(deck, path, Some(grid), None, Some(1.0))
            .unwrap();
        let since = Instant::now();
        while Self::is_laying(&self.dub)
            || self.dub.beat_grid(deck).beats.is_empty()
            || self.dub.peaks_len(deck) == 0
        {
            assert!(since.elapsed() < Duration::from_secs(20), "never analysed");
            std::thread::sleep(Duration::from_millis(5));
        }
        self.go(0.02);
    }

    fn now(&self) -> f64 {
        self.frames as f64 / SR
    }

    fn says_at(&mut self, at: f64, message: [u8; 3]) {
        let at_ns = (at * 1e9) as u64;
        self.dub.controllers().hear(self.device, message, at_ns);
    }

    fn says(&mut self, message: [u8; 3]) -> &mut Self {
        self.says_at(self.now(), message);
        self
    }

    /// Press and let go.
    fn press(&mut self, deck: u8, note: u8) -> &mut Self {
        self.says([0x90 | deck, note, 127]);
        self.go(0.04);
        self.says([0x90 | deck, note, 0])
    }

    /// Put a knob or a fader somewhere, both halves of it.
    fn set(&mut self, channel: u8, control: u8, at: f64) -> &mut Self {
        let value = (at * 16_383.0).round() as u16;
        self.says([0xB0 | channel, control, (value >> 7) as u8]);
        self.says([0xB0 | channel, control + 32, (value & 127) as u8])
    }

    fn volume(&mut self, deck: u8, at: f64) -> &mut Self {
        self.set(deck, 0x13, at)
    }

    fn crossfader(&mut self, at: f64) -> &mut Self {
        self.set(6, 0x1F, at)
    }

    fn tempo(&mut self, deck: u8, at: f64) -> &mut Self {
        self.set(deck, 0x00, at)
    }

    /// Where the session keeps an engine that has no sound card.
    fn parked<T>(&self, then: impl FnOnce(&mut Option<Box<Engine>>) -> T) -> T {
        match &mut *lock_state(&self.dub.state) {
            EngineState::Running(running) => then(&mut running.parked_engine),
            EngineState::Stopped => panic!("the session is gone"),
        }
    }

    fn block(&mut self) {
        let mut engine = self.parked(Option::take).expect("an engine");
        let mut out = vec![0.0_f32; self.block * CHANNELS];
        let rt = &mut self.rt;
        let mut render = || engine.render_routed(rt, &mut out, CHANNELS, &[Some(0), Some(2)]);
        // The inputs arrive in boxes that the first block frees.
        if self.frames == 0 {
            render();
        } else {
            assert_no_alloc(render);
        }
        self.parked(|slot| *slot = Some(engine));
        for frame in out.chunks_exact(CHANNELS) {
            for s in frame {
                assert!(s.is_finite() && s.abs() <= 1.0, "{s} at {} s", self.now());
            }
            self.room.push(frame[0]);
            self.phones.push(frame[2]);
        }
        self.frames += self.block as u64;
    }

    fn go(&mut self, secs: f64) -> &mut Self {
        let end = self.now() + secs;
        while self.now() < end - 1e-9 {
            self.block();
        }
        self
    }

    /// The top of `deck`'s wheel under a hand that goes along `hand` (seconds
    /// of record, from 0) for `secs`. Looked at once a millisecond, as USB
    /// does, and a block hears what was said before it began: told of the
    /// hand while it renders, it had no gaps to guess in, and the crackle of
    /// 2026-12-26 passed every test.
    fn hand(&mut self, deck: u8, hand: impl Fn(f64) -> f64, secs: f64) -> &mut Self {
        const STEP: f64 = 1.8 / 415.0;
        /// From the wheel to the audio thread.
        const ON_ITS_WAY: f64 = 0.001;
        let (start, mut said, mut ms) = (self.now(), 0.0, 0);
        while f64::from(ms) * 0.001 <= secs {
            loop {
                let t = f64::from(ms) * 0.001;
                if t > secs || start + t + ON_ITS_WAY > self.now() {
                    break;
                }
                let x = (hand(t) / STEP + 0.4).floor();
                if x != said {
                    let value = 64.0 + (x - said).clamp(-60.0, 60.0);
                    self.says_at(start + t, [0xB0 | deck, 0x22, value as u8]);
                }
                said = x;
                ms += 1;
            }
            self.block();
        }
        self
    }

    fn place(&self, deck: u64) -> f64 {
        self.dub.deck_shared[deck as usize].load_position_secs()
    }

    fn last(&self, secs: f64) -> &[f32] {
        &self.room[self.room.len() - (secs * SR) as usize..]
    }

    fn last_phones(&self, secs: f64) -> &[f32] {
        &self.phones[self.phones.len() - (secs * SR) as usize..]
    }
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, s| m.max(s.abs()))
}

fn rms(x: &[f32]) -> f64 {
    (x.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
}

/// How much of `hz` is in `x`: the amplitude of that sine.
fn level(x: &[f32], hz: f64) -> f64 {
    let (mut re, mut im, mut w) = (0.0, 0.0, 0.0);
    for (i, s) in x.iter().enumerate() {
        let window = 0.5 - 0.5 * (TAU * i as f64 / x.len() as f64).cos();
        let at = TAU * hz * i as f64 / SR;
        re += f64::from(*s) * window * at.cos();
        im += f64::from(*s) * window * at.sin();
        w += window;
    }
    2.0 * re.hypot(im) / w
}

/// The frequency of the sine in `x`, near `hz`: how far its phase moves
/// from the first half to the second.
fn pitch(x: &[f32], hz: f64) -> f64 {
    let half = x.len() / 2;
    let phase = |part: &[f32]| {
        let (mut re, mut im) = (0.0, 0.0);
        for (i, s) in part.iter().enumerate() {
            let window = 0.5 - 0.5 * (TAU * i as f64 / part.len() as f64).cos();
            let at = TAU * hz * i as f64 / SR;
            re += f64::from(*s) * window * at.cos();
            im -= f64::from(*s) * window * at.sin();
        }
        im.atan2(re)
    };
    let moved = phase(&x[half..]) - phase(&x[..half]) - TAU * hz * half as f64 / SR;
    let moved = moved - TAU * (moved / TAU).round();
    hz + moved / TAU * SR / half as f64
}

/// The worst sample that is not what a sine of `hz` goes on with, as a part
/// of its level: a click, a gap, a jump.
fn worst_break(x: &[f32], hz: f64) -> f64 {
    let k = 2.0 * (TAU * hz / SR).cos();
    let top = f64::from(peak(x));
    x.windows(3)
        .map(|w| (f64::from(w[2]) - k * f64::from(w[1]) + f64::from(w[0])).abs() / top)
        .fold(0.0, f64::max)
}

/// What of `x` is above `hz`, in dB of all of it: 24 dB an octave.
fn above(x: &[f32], hz: f64) -> f64 {
    let mut y: Vec<f64> = x.iter().map(|s| f64::from(*s)).collect();
    for q in [0.541, 1.307] {
        let w = TAU * hz / SR;
        let (alpha, cos) = (w.sin() / (2.0 * q), w.cos());
        let (b, a0, a1, a2) = ((1.0 + cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha);
        let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
        for s in &mut y {
            let out = (b * (*s - 2.0 * x1 + x2) - a1 * y1 - a2 * y2) / a0;
            (x2, x1, y2, y1) = (x1, *s, y1, out);
            *s = out;
        }
    }
    let top = y.iter().map(|s| s * s).sum::<f64>() / y.len() as f64;
    20.0 * (top.sqrt() / rms(x)).log10()
}

/// How many samples later than `lag` the last half of `x` is itself again,
/// and how far off it is even so, in dB.
fn repeats(x: &[f32], lag: usize) -> (i64, f64) {
    let x = &x[x.len() - lag * 2 - 100..];
    let miss = |later: i64| {
        let from = lag as i64 + later;
        let off = (100 + lag..x.len()).map(|i| x[i] - x[(i as i64 - from) as usize]);
        rms(&off.collect::<Vec<_>>())
    };
    let later = (-50..=50)
        .min_by(|a, b| miss(*a).total_cmp(&miss(*b)))
        .unwrap();
    (later, 20.0 * (miss(later) / rms(x)).log10())
}

#[test]
fn a_mix_from_one_record_into_the_next() {
    let mut dub = Evening::with(&sine(220.0), &sine(330.0), 60.0);
    dub.volume(1, 0.0).press(0, PLAY).go(1.0);
    assert!((level(dub.last(0.5), 220.0) - 0.4).abs() < 0.004);
    // The next one, in the headphones only.
    dub.press(1, PHONES).press(1, PLAY).go(1.0);
    assert!(level(dub.last(0.5), 330.0) < 1e-4, "heard before its time");
    assert!((level(dub.last_phones(0.5), 330.0) - 0.4).abs() < 0.004);
    // In with it, then the first one out with the crossfader.
    for i in 0..=100 {
        dub.volume(1, f64::from(i) / 100.0).go(0.02);
    }
    dub.go(0.5);
    assert!((level(dub.last(0.4), 220.0) - 0.4).abs() < 0.01);
    assert!((level(dub.last(0.4), 330.0) - 0.4).abs() < 0.01);
    for i in 0..=100 {
        dub.crossfader(0.5 + f64::from(i) / 200.0).go(0.01);
    }
    dub.go(0.5);
    assert!(level(dub.last(0.4), 220.0) < 1e-4);
    assert!((level(dub.last(0.4), 330.0) - 0.4).abs() < 0.004);
}

/// A double made in the app runs on the controller's other deck at once, and
/// taking the fader from one to the other is not heard.
#[test]
fn an_instant_double_is_the_same_tune_twice() {
    let mut dub = Evening::with(&babble, &sine(330.0), 60.0);
    dub.tempo(0, 0.7).crossfader(0.0).press(0, PLAY).go(5.0);
    dub.dub.instant_double(0, 1).unwrap();
    dub.go(1.0);
    assert_eq!(
        dub.dub.controller_lights(flx2::NAME.into())[5],
        127,
        "its PLAY is dark"
    );
    let apart = dub.place(1) - dub.place(0);
    assert!(apart.abs() < 0.000_05, "{} ms apart", apart * 1e3);
    let one = rms(dub.last(0.5));
    dub.crossfader(1.0).go(1.0);
    let other = rms(dub.last(0.5));
    assert!((other / one - 1.0).abs() < 0.1, "{one} then {other}");
    // Stopped by its own PLAY, and the first one runs on.
    dub.press(1, PLAY).go(0.5);
    let at = dub.place(0);
    assert!(rms(dub.last(0.1)) < 1e-4);
    dub.go(0.5);
    assert!(dub.place(0) > at + 0.4);
}

/// Taken from one to the other, neither the loop nor the key is heard to
/// change.
#[test]
fn an_instant_double_is_in_the_loop_and_the_key_of_the_first() {
    // As in `a_loop_is_its_beats_long`: 200 Hz has no seam in a loop.
    let mut dub = Evening::with(&sine(200.0), &sine(330.0), 60.0);
    dub.dub.set_deck_key_lock(0, true).unwrap();
    dub.tempo(0, 0.9).crossfader(0.0).press(0, PLAY).go(6.0);
    dub.dub.set_reverse_loop(0, 2.0).unwrap();
    dub.go(0.5);
    dub.dub.instant_double(0, 1).unwrap();
    dub.crossfader(1.0).go(3.0);
    let hz = pitch(dub.last(0.5), 200.0);
    assert!(
        (hz - 200.0).abs() < 0.5,
        "the key moved to {hz} on the copy"
    );
    let (one, copy) = (dub.dub.position(0), dub.dub.position(1));
    assert!(one.loop_active && copy.loop_active, "the copy has no loop");
    assert_eq!(
        (copy.loop_in_secs, copy.loop_out_secs),
        (one.loop_in_secs, one.loop_out_secs)
    );
    let apart = dub.place(1) - dub.place(0);
    let long = one.loop_out_secs - one.loop_in_secs;
    let apart = (apart + long / 2.0).rem_euclid(long) - long / 2.0;
    assert!(apart.abs() < 0.000_1, "{} ms apart", apart * 1e3);
    // Let go on the copy, the first one stays in it.
    dub.dub.clear_loop(1).unwrap();
    dub.go(0.5);
    assert!(dub.dub.position(0).loop_active && !dub.dub.position(1).loop_active);
}

#[test]
fn a_loop_is_its_beats_long_and_has_no_seam() {
    // 200 Hz goes into a beat of 120 a whole number of times, so a loop that
    // is right to the sample has nothing to hear in it.
    let mut dub = Evening::with(&sine(200.0), &babble, 60.0);
    for deck in 0..2 {
        dub.press(deck, PLAY);
    }
    dub.go(9.0);
    for beats in [1.0, 2.0, 4.0, 8.0, 0.5, 0.25] {
        let lag = (beats * 0.5 * SR) as usize;
        for (deck, other) in [(0_u8, 1_u8), (1, 0)] {
            dub.volume(other, 0.0).volume(deck, 1.0).go(0.1);
            dub.dub.set_reverse_loop(u64::from(deck), beats).unwrap();
            dub.go(beats * 0.5 + 0.2);
            dub.go(beats + 0.2);
            let heard = dub.last(beats + 0.2);
            if deck == 0 {
                let seam = worst_break(heard, 200.0);
                assert!(seam < 0.004, "{beats} beats: a break of {seam}");
            } else {
                let (later, same) = repeats(heard, lag);
                println!("{beats} beats: {later} samples late, {same:.1} dB off");
                assert!(later.abs() <= 2, "{beats} beats: {later} samples late");
                assert!(same < -8.0, "{beats} beats: {same} dB");
            }
            dub.dub.clear_loop(u64::from(deck)).unwrap();
        }
    }
}

#[test]
fn a_loop_halved_and_doubled_while_it_runs() {
    let mut dub = Evening::with(&babble, &babble, 60.0);
    dub.volume(1, 0.0).press(0, PLAY).go(8.0);
    dub.dub.set_reverse_loop(0, 4.0).unwrap();
    dub.go(2.5);
    let start = (dub.place(0) / 2.0).floor() * 2.0;
    for beats in [2.0, 1.0, 0.5, 1.0, 2.0, 4.0, 8.0] {
        let len = beats * 0.5;
        dub.dub.set_manual_loop(0, start, start + len).unwrap();
        dub.go(len + 0.1);
        for _ in 0..40 {
            dub.go(len / 20.0);
            let at = dub.place(0);
            assert!((start..start + len + 0.001).contains(&at), "{beats}: {at}");
        }
        dub.go(len);
        let (later, same) = repeats(dub.last(len * 2.0 + 0.01), (len * SR) as usize);
        assert!(
            later.abs() <= 2 && same < -8.0,
            "{beats}: {later}, {same} dB"
        );
    }
    // Out of it, and on from there.
    dub.dub.clear_loop(0).unwrap();
    let from = dub.place(0);
    dub.go(10.0);
    assert!((dub.place(0) - from - 10.0).abs() < 0.003);
}

#[test]
fn a_hot_cue_is_where_it_was_set() {
    let mut dub = Evening::with(&babble, &babble, 120.0);
    for deck in 0..2 {
        dub.press(deck, PLAY);
    }
    dub.go(3.0);
    let mut worst = 0.0_f64;
    for i in 0..60_u32 {
        let deck = u64::from(i % 2);
        let cue = f64::from(i * 37 % 100) + 0.123;
        dub.dub.seek(deck, cue).unwrap();
        dub.go(0.5);
        worst = worst.max((dub.place(deck) - cue - 0.5).abs());
        // And stays: nothing pulls it back to where the record was.
        dub.go(1.0);
        worst = worst.max((dub.place(deck) - cue - 1.5).abs());
    }
    println!("worst cue {:.2} ms off", worst * 1e3);
    assert!(worst < 0.006, "{worst} s");
}

#[test]
fn echo_out_fifty_times_is_the_same_fifty_times() {
    let mut dub = Evening::with(&sine(440.0), &sine(110.0), 200.0);
    dub.volume(1, 0.0).press(0, PLAY).go(2.0);
    let mut tails = Vec::new();
    for _ in 0..50 {
        dub.dub
            .engage_echo_out(0, 1.0, 120.0, 0.7, 3_000.0)
            .unwrap();
        dub.go(1.25);
        let early = rms(dub.last(0.25));
        dub.go(0.75);
        let late = rms(dub.last(0.25));
        tails.push((early, late));
        dub.dub.release_echo_out(0).unwrap();
        dub.go(1.0);
        let back = level(dub.last(0.25), 440.0);
        assert!((back - 0.4).abs() < 0.08, "the record came back at {back}");
    }
    let (first_early, first_late) = tails[2];
    assert!(first_late < first_early * 0.8, "it does not die away");
    for (i, (early, late)) in tails.iter().enumerate().skip(2) {
        let off = 20.0 * (early / first_early).log10();
        assert!(off.abs() < 1.0, "throw {i}: {off} dB off the first");
        assert!((late / first_late - 1.0).abs() < 0.15, "throw {i}'s tail");
    }
}

/// The old tune echoed out and the next one dropped on a repeat, at another
/// tempo: the echo goes over to that tempo, on that tune's beat, and does
/// not click on the way. The app says so a quarter of a second after the
/// drop, once the deck counts as running.
#[test]
fn an_echo_takes_up_the_tempo_of_the_tune_dropped_over_it() {
    // A soft note on every beat.
    let notes = |bpm: f64| {
        move |t: f64| {
            let since = t % (60.0 / bpm);
            let shape = if since < 0.12 {
                0.5 - 0.5 * (TAU * since / 0.12).cos()
            } else {
                0.0
            };
            0.5 * shape * (TAU * 440.0 * t).sin()
        }
    };
    for (old, new) in [(90.0, 95.0), (140.0, 132.0), (90.0, 110.0)] {
        let mut dub = Evening::begin();
        dub.put_on(0, &notes(old), 40.0, old);
        dub.put_on(1, &notes(new), 40.0, new);
        dub.volume(1, 0.0).press(0, PLAY);
        while dub.place(0) < 4.0 * 60.0 / old {
            dub.block();
        }
        dub.dub.engage_echo_out(0, 1.0, old, 0.9, 8_000.0).unwrap();
        // The beat itself and two repeats of it; the third is the drop.
        let beat = 60.0 / old;
        dub.go(3.0 * beat);
        let drop = dub.now();
        dub.press(1, PLAY).go(0.25 - 0.03);
        dub.dub.echo_follow(0, None, new).unwrap();
        dub.go(7.0 * 60.0 / new);

        // Where the notes are, by the middle of their weight.
        let step = 60.0 / new;
        let middle = |around: f64| {
            let half = (0.5 * step.min(beat) * SR) as usize;
            let at = (around * SR) as usize;
            let (mut weight, mut sum) = (0.0, 0.0);
            for i in at.saturating_sub(half)..(at + half).min(dub.room.len()) {
                let w = f64::from(dub.room[i]).powi(2);
                weight += w;
                sum += w * i as f64;
            }
            sum / weight / SR
        };
        let first = middle(drop - beat + 0.06) + beat;
        let off: Vec<f64> = (1..7)
            .map(|n| 1e3 * (middle(first + f64::from(n) * step) - first - f64::from(n) * step))
            .collect();
        let clicks = above(dub.last(6.0 * step), 4_000.0);
        println!("{old} to {new}: {off:.1?} ms off, above 4 kHz {clicks:.0} dB");
        // A normal change is done by the first repeat, a big one by the
        // fifth, and its long bend has squeezed the note a little.
        let (there, within) = if (old - new).abs() < 10.0 {
            (0, 6.0)
        } else {
            (4, 10.0)
        };
        for miss in &off[there..] {
            assert!(miss.abs() < within, "{old} to {new}: {off:?}");
        }
        assert!((off[5] - off[4]).abs() < 0.5, "it drifts: {off:?}");
        assert!(clicks < -50.0, "{old} to {new}: {clicks} dB of clicks");
    }
}

#[test]
fn key_lock_holds_the_key_at_both_ends_of_the_fader() {
    let mut dub = Evening::with(&sine(440.0), &sine(110.0), 120.0);
    dub.volume(1, 0.0).press(0, PLAY).go(1.0);
    for on in [false, true] {
        dub.dub.set_deck_key_lock(0, on).unwrap();
        for (at, rate) in [(1.0, 1.08), (0.0, 0.92), (0.5, 1.0)] {
            dub.tempo(0, at).go(2.0);
            let from = dub.place(0);
            dub.go(4.0);
            let ran = (dub.place(0) - from) / 4.0;
            assert!((ran - rate).abs() < 3e-4, "runs at {ran}, not {rate}");
            let want = if on { 440.0 } else { 440.0 * rate };
            let heard = pitch(dub.last(0.2), want);
            println!("key lock {on}, tempo {rate}: {heard:.2} Hz");
            assert!((heard / want - 1.0).abs() < 1.5e-3, "{heard} for {want}");
        }
    }
}

#[test]
fn the_sirens_sound_and_stop() {
    let mut dub = Evening::with(&sine(220.0), &sine(330.0), 60.0);
    for deck in 0..2_u64 {
        for preset in 0..7 {
            for knob in 0..=5_u8 {
                dub.dub
                    .set_siren_dub_macro(deck, f32::from(knob) / 5.0, SIREN)
                    .unwrap();
                dub.dub.fire_siren_preset(deck, preset, 0.0, 120.0).unwrap();
                dub.go(0.6);
                let heard = peak(dub.last(0.5));
                assert!(heard > 0.05, "siren {preset} at {knob}: {heard}");
                dub.dub.let_go_siren(deck, preset).unwrap();
                dub.go(0.2);
            }
        }
        // Whatever still echoes at the top of the knob dies away.
        dub.dub.set_siren_dub_macro(deck, 0.0, SIREN).unwrap();
        dub.go(20.0);
        let rest = peak(dub.last(1.0));
        assert!(rest < 0.01, "still at {rest} after 20 s");
    }
}

#[test]
fn samples_come_out_where_they_are_sent() {
    let mut dub = Evening::with(&sine(220.0), &sine(330.0), 20.0);
    let hits = [700.0, 900.0, 1_100.0, 1_300.0];
    for (slot, hz) in hits.iter().enumerate() {
        let path = dub.record(&format!("hit{slot}"), &sine(*hz), 0.4);
        dub.dub.sampler_load(slot as u64, path).unwrap();
    }
    dub.go(0.1);
    dub.crossfader(0.0).go(0.1);
    for (slot, hz) in hits.iter().enumerate() {
        let slot = slot as u64;
        for (output, heard) in [
            (SamplerOutput::DeckA, true),
            (SamplerOutput::DeckB, false),
            (SamplerOutput::Both, true),
        ] {
            dub.dub.sampler_trigger(slot, output).unwrap();
            dub.go(0.3);
            let at = level(dub.last(0.2), *hz);
            assert_eq!(at > 0.05, heard, "slot {slot} on {output:?}: {at}");
            dub.go(0.4);
            assert!(peak(dub.last(0.1)) < 1e-4, "slot {slot} goes on");
        }
    }
    // Stopped by hand.
    dub.dub.sampler_trigger(0, SamplerOutput::Both).unwrap();
    dub.go(0.1);
    dub.dub.sampler_stop(0).unwrap();
    dub.go(0.1);
    assert!(peak(dub.last(0.05)) < 1e-3);
}

#[test]
fn quick_scratch_gives_the_tune_back_where_it_would_be() {
    let mut dub = Evening::with(&babble, &sine(330.0), 60.0);
    let path = dub.record("ahh", &sine(800.0), 3.0);
    dub.dub.sampler_load(0, path).unwrap();
    for deck in 0..2_u8 {
        let idx = u64::from(deck);
        dub.press(deck, PLAY).go(4.0);
        let (from, since) = (dub.place(idx), dub.now());
        dub.dub.quick_scratch_engage(idx, 0, false).unwrap();
        dub.says([0x90 | deck, TOUCH, 127]).go(0.1);
        let other = 1 - deck;
        dub.volume(other, 0.0).go(0.1);
        dub.hand(deck, |t| 0.15 * (TAU * 2.0 * t).sin().abs(), 3.0);
        assert!(peak(dub.last(2.0)) > 0.2, "nothing under the hand");
        // Off the platter, and once that is up to speed again the tune back.
        dub.says([0x90 | deck, TOUCH, 0]).go(0.4);
        dub.dub.quick_scratch_release(idx).unwrap();
        dub.volume(other, 1.0).go(1.0);
        let off = dub.place(idx) - from - (dub.now() - since);
        println!("deck {deck}: back {:+.1} ms off", off * 1e3);
        assert!(off.abs() < 0.03, "deck {deck}: {off} s off");
        dub.press(deck, PLAY).go(0.3);
    }
}

/// Deck A's tune under a scratch on it, heard from deck B alone.
fn tune_on_b(dub: &mut Evening) -> f64 {
    let path = dub.record("ahh", &sine(1_200.0), 0.3);
    dub.dub.sampler_load(0, path).unwrap();
    let to = dub.dub.quick_scratch_engage(0, 0, true).unwrap();
    dub.volume(0, 0.0).go(1.0);
    assert_eq!(to, Some(1), "the tune stayed where nobody hears it");
    rms(dub.last(0.5))
}

/// The hand is on the wheel already when the pad is pressed: PLAY is lit, so
/// the tune is one that plays, and goes on from where the hand stopped it.
#[test]
fn a_hand_on_the_wheel_does_not_keep_the_tune_from_going_over() {
    let mut dub = Evening::with(&babble, &sine(330.0), 60.0);
    dub.tempo(0, 0.7).press(0, PLAY).go(3.0);
    dub.says([0x90, TOUCH, 127]).go(0.4);
    let (from, since) = (dub.place(0), dub.now());
    assert!(tune_on_b(&mut dub) > 0.15, "deck B is silent");
    let speed = (dub.place(1) - from) / (dub.now() - since);
    let fader = 1.0 + dub.dub.deck_telemetry(0).pitch_percent / 100.0;
    assert!((speed - fader).abs() < 0.01, "{speed} against {fader}");
    // Off the wheel and back.
    dub.says([0x90, TOUCH, 0]).go(0.4);
    let at = dub.place(1);
    dub.dub.quick_scratch_release(0).unwrap();
    dub.volume(0, 1.0).go(0.5);
    assert!((dub.place(0) - at - 0.5 * fader).abs() < 0.03);
    assert!(rms(dub.last(0.2)) > 0.15);
}

/// A deck that stands gives a tune that stands, on the other deck's platter.
/// PLAY there starts it, and it does not stop for coming back.
#[test]
fn a_tune_that_stands_is_put_on_the_other_deck_standing() {
    let mut dub = Evening::with(&babble, &sine(330.0), 60.0);
    let path = dub.record("ahh", &sine(1_200.0), 0.3);
    dub.dub.sampler_load(0, path).unwrap();
    dub.tempo(0, 0.7).tempo(1, 0.2);
    dub.press(1, PLAY).go(1.0);
    dub.press(1, PLAY).press(0, PLAY).go(1.5);
    dub.press(0, PLAY).go(1.0);
    let (at, own) = (dub.place(0), dub.place(1));
    for round in 0..2 {
        dub.says([0x90, TOUCH, 127]).go(0.2);
        assert_eq!(dub.dub.quick_scratch_engage(0, 0, true).unwrap(), Some(1));
        dub.volume(0, 0.0).go(1.0);
        assert!(!dub.dub.controller_plays(1), "it started by itself");
        assert!(rms(dub.last(0.5)) < 1e-4);
        assert!((dub.place(1) - at).abs() < 0.001);
        if round == 0 {
            // Left alone it is where it was, and so is deck B's own.
            dub.says([0x90, TOUCH, 0]).go(0.2);
            dub.dub.quick_scratch_release(0).unwrap();
            dub.go(0.5);
            assert!((dub.place(0) - at).abs() < 0.001);
            assert!((dub.place(1) - own).abs() < 0.001);
            assert!(!dub.dub.controller_plays(0) && !dub.dub.controller_plays(1));
        }
    }
    dub.press(1, PLAY).go(2.0);
    assert!(rms(dub.last(0.5)) > 0.15, "deck B's PLAY does nothing");
    dub.says([0x90, TOUCH, 0]).volume(0, 1.0).go(0.2);
    let (from, since) = (dub.place(1), dub.now());
    dub.dub.quick_scratch_release(0).unwrap();
    dub.go(1.0);
    assert!(dub.dub.controller_plays(0) && !dub.dub.controller_plays(1));
    assert!((dub.place(1) - own).abs() < 0.001, "deck B's own is lost");
    let fader = 1.0 + dub.dub.deck_telemetry(0).pitch_percent / 100.0;
    let off = dub.place(0) - from - (dub.now() - since) * fader;
    assert!(off.abs() < 0.003, "back {} ms off", off * 1e3);
    let quiet = dub.last(1.0).chunks(4_800).map(rms).fold(1.0, f64::min);
    assert!(quiet > 0.1, "a gap at the way back, {quiet}");
}

/// The tune is on deck B as a double is: its own fader, PLAY and CUE have it,
/// and what deck B had before is as it was, cue point and tempo too.
#[test]
fn deck_b_has_the_tune_in_its_own_hands_and_its_own_back() {
    let mut dub = Evening::with(&babble, &sine(330.0), 60.0);
    // Deck B stands on a cue point two seconds in, slow.
    dub.tempo(1, 0.2).press(1, PLAY).go(2.0);
    dub.press(1, PLAY).go(1.0);
    dub.press(1, CUE).go(0.2);
    let own = dub.place(1);
    let slow = dub.dub.deck_telemetry(1).pitch_percent;
    dub.tempo(0, 0.7).press(0, PLAY).go(2.0);
    assert!(tune_on_b(&mut dub) > 0.15);
    let apart = |dub: &Evening| {
        dub.dub.deck_telemetry(1).pitch_percent - dub.dub.deck_telemetry(0).pitch_percent
    };
    assert!(apart(&dub).abs() < 0.01, "not at deck A's tempo");
    dub.press(1, PLAY).go(0.5);
    assert!(rms(dub.last(0.2)) < 1e-3, "PLAY does not stop it");
    dub.press(1, PLAY).go(0.5);
    assert!(rms(dub.last(0.2)) > 0.1);

    dub.dub.quick_scratch_release(0).unwrap();
    dub.go(0.5);
    assert!((dub.place(1) - own).abs() < 0.001);
    assert!((dub.dub.deck_telemetry(1).pitch_percent - slow).abs() < 0.01);
    // From a second further on, CUE goes back to its own point.
    dub.press(1, PLAY).go(1.0);
    dub.press(1, CUE).go(0.3);
    assert!((dub.place(1) - own).abs() < 0.001, "the cue point is lost");

    // A fader moved meanwhile is where the hand has left it.
    assert!(tune_on_b(&mut dub) > 0.15);
    dub.tempo(1, 0.5).go(0.3);
    dub.dub.quick_scratch_release(0).unwrap();
    dub.go(0.5);
    assert!(dub.dub.deck_telemetry(1).pitch_percent.abs() < 0.1);
}

/// The next record, cued while the other one plays, is where it was cued.
#[test]
fn a_cued_tune_is_left_alone_while_the_other_deck_plays() {
    let mut dub = Evening::with(&babble, &sine(330.0), 60.0);
    let path = dub.record("ahh", &sine(1_200.0), 0.3);
    dub.dub.sampler_load(0, path).unwrap();
    dub.press(1, PLAY).press(0, PLAY).go(1.0);
    dub.press(0, PLAY).go(1.0);
    let at = dub.place(0);
    assert_eq!(dub.dub.quick_scratch_engage(0, 0, true).unwrap(), None);
    dub.go(0.5);
    dub.dub.quick_scratch_release(0).unwrap();
    dub.go(0.1);
    assert!((dub.place(0) - at).abs() < 0.001);
    assert!(!dub.dub.controller_plays(0) && dub.dub.controller_plays(1));
}

/// Nothing is on deck B, and its PLAY is lit.
#[test]
fn an_empty_deck_that_turns_takes_the_tune() {
    let mut dub = Evening::begin();
    dub.put_on(0, &babble, 60.0, 120.0);
    dub.press(1, PLAY).press(0, PLAY).go(1.0);
    assert!(tune_on_b(&mut dub) > 0.15, "deck B is silent");
    dub.dub.quick_scratch_release(0).unwrap();
    dub.volume(0, 1.0).go(0.5);
    assert!(rms(dub.last(0.2)) > 0.15);
}

/// The last record has run out with its platter still turning. It makes no
/// sound, so its deck is free.
#[test]
fn a_deck_whose_track_has_run_out_takes_the_tune() {
    let mut dub = Evening::begin();
    dub.put_on(0, &babble, 60.0, 120.0);
    dub.put_on(1, &sine(330.0), 3.0, 120.0);
    dub.press(1, PLAY).go(4.0);
    dub.press(0, PLAY).go(1.0);
    assert!(tune_on_b(&mut dub) > 0.15, "deck B is silent");
}

/// The tune goes over as it is: its key held, and in its loop.
#[test]
fn key_lock_and_the_loop_go_over_with_the_tune_and_come_back() {
    // As in `a_loop_is_its_beats_long`: 200 Hz has no seam in a loop.
    let mut dub = Evening::with(&sine(200.0), &sine(330.0), 60.0);
    dub.dub.set_deck_key_lock(0, true).unwrap();
    dub.tempo(0, 0.9).press(0, PLAY).go(6.0);
    let hz = pitch(dub.last(0.5), 200.0);
    assert!((hz - 200.0).abs() < 0.5, "not held to begin with: {hz}");
    dub.dub.set_reverse_loop(0, 2.0).unwrap();
    dub.go(0.5);
    let on_a = dub.dub.position(0);
    assert!(on_a.loop_active);

    assert!(tune_on_b(&mut dub) > 0.2);
    let hz = pitch(dub.last(0.5), 200.0);
    assert!((hz - 200.0).abs() < 0.5, "the key moved to {hz} on deck B");
    let on_b = dub.dub.position(1);
    assert!(on_b.loop_active, "the loop is gone");
    assert_eq!(
        (on_b.loop_in_secs, on_b.loop_out_secs),
        (on_a.loop_in_secs, on_a.loop_out_secs)
    );
    dub.go(3.0);
    let at = dub.place(1);
    assert!((on_a.loop_in_secs..on_a.loop_out_secs).contains(&at));

    dub.dub.quick_scratch_release(0).unwrap();
    dub.volume(0, 1.0).go(1.0);
    let back = dub.dub.position(0);
    assert!(back.loop_active && !dub.dub.position(1).loop_active);
    assert_eq!(back.loop_out_secs, on_a.loop_out_secs);
    let hz = pitch(dub.last(0.5), 200.0);
    assert!((hz - 200.0).abs() < 0.5, "{hz} back on deck A");
    // Deck B's own key lock is off, as it was.
    dub.volume(0, 0.0).tempo(1, 0.9).press(1, PLAY).go(1.5);
    let moved = 1.0 + dub.dub.deck_telemetry(1).pitch_percent / 100.0;
    assert!(moved > 1.02);
    let (held, free) = (
        level(dub.last(0.5), 330.0),
        level(dub.last(0.5), 330.0 * moved),
    );
    assert!(
        free > 10.0 * held,
        "deck B has kept the other one's key lock: {held} held, {free} free"
    );
}

/// How many times a sound starts in `x` after a tenth of a second of rest.
fn starts(x: &[f32]) -> usize {
    let (mut found, mut rest) = (0, usize::MAX / 2);
    for s in x {
        if s.abs() > 0.05 {
            found += usize::from(rest > (0.1 * SR) as usize);
            rest = 0;
        } else {
            rest += 1;
        }
    }
    found
}

#[test]
fn a_pressed_sample_comes_back_with_the_platter() {
    let mut dub = Evening::with(&babble, &sine(330.0), 60.0);
    let word = dub.record("fresh", &sine(800.0), 0.3);
    let phrase = dub.record("phrase", &sine(800.0), 5.0);
    dub.dub.sampler_load(0, word).unwrap();
    dub.dub.sampler_load(1, phrase).unwrap();
    assert_eq!(dub.dub.sampler_press(2, None, 0).unwrap(), None);
    assert_eq!(dub.dub.quick_scratch_record(0), None);
    assert!(dub.dub.sampler_print(0).is_none());
    dub.volume(1, 0.0);

    let short = dub.dub.sampler_press(0, None, 0).unwrap().unwrap();
    let print = dub.dub.sampler_print(0).unwrap();
    assert_eq!(print.record, short);
    let columns = print.columns.len() as f64 / 12.0;
    assert!((columns * print.column_secs - 1.8).abs() < 0.01);
    assert!(!print.bands.is_empty() && print.colour_gain > 0.0);
    assert!(short.every_turn);
    assert_eq!((short.turns, short.turn_secs), (1, 1.8));
    assert!((short.sound_secs - 0.3).abs() < 1e-3);
    let long = dub.dub.sampler_press(1, None, 0).unwrap().unwrap();
    assert!(!long.every_turn, "a phrase plays once unless asked");

    // Pressed: with every turn, and its picture one turn long.
    let drawn = dub.dub.peaks_generation(0);
    dub.dub.quick_scratch_engage(0, 0, true).unwrap();
    assert_eq!(dub.dub.quick_scratch_record(0), Some(short));
    assert!((dub.dub.peaks_repeat_secs(0) - 1.8).abs() < 1e-3);
    assert_eq!(dub.dub.peaks_repeat_secs(1), 0.0);
    let drawn_print = dub.dub.quick_scratch_print(0).unwrap();
    assert_eq!(
        (drawn_print.record, &drawn_print.columns),
        (short, &print.columns)
    );
    assert!(dub.dub.quick_scratch_print(1).is_none());
    assert!(dub.dub.peaks_generation(0) > drawn);
    dub.press(0, PLAY).go(5.0);
    assert_eq!(starts(dub.last(4.95)), 3);

    // Deeper, while it is on: the same record goes on, longer drawn.
    let (at, drawn) = (dub.place(0), dub.dub.peaks_generation(0));
    let deep = dub.dub.sampler_press(0, None, -12).unwrap().unwrap();
    assert!((deep.sound_secs - 0.6).abs() < 1e-3);
    assert_eq!(dub.dub.quick_scratch_record(0), Some(deep));
    assert!(dub.dub.peaks_generation(0) > drawn);
    dub.go(1.8);
    assert!((dub.place(0) - at - 1.8).abs() < 0.02);
    assert!(level(dub.last(1.7), 400.0) > 0.05);
    assert!(level(dub.last(1.7), 800.0) < 0.01);

    // Once: what is past the word stays silent.
    let once = dub.dub.sampler_press(0, Some(false), 0).unwrap().unwrap();
    assert!(!once.every_turn);
    assert_eq!(dub.dub.peaks_repeat_secs(0), 0.0);
    dub.go(4.0);
    assert_eq!(starts(dub.last(2.0)), 0);
    dub.dub.quick_scratch_release(0).unwrap();
    assert_eq!(dub.dub.quick_scratch_record(0), None);

    // Without the record: the sample as it always was.
    dub.dub.quick_scratch_engage(0, 0, false).unwrap();
    assert_eq!(dub.dub.quick_scratch_record(0), None);
    assert!(dub.dub.quick_scratch_print(0).is_none());
    assert_eq!(dub.dub.peaks_repeat_secs(0), 0.0);
    // Pressing it now changes nothing under the needle.
    let drawn = dub.dub.peaks_generation(0);
    dub.dub.sampler_press(0, Some(true), 3).unwrap();
    assert_eq!(dub.dub.peaks_generation(0), drawn);
    dub.dub.quick_scratch_release(0).unwrap();
}

#[test]
fn dub_fx_on_one_deck_and_the_record_swap() {
    let mut dub = Evening::with(&sine(220.0), &sine(330.0), 120.0);
    dub.press(0, PLAY).go(1.0);
    dub.dub.set_deck_control_mode(1, ControlMode::Fx).unwrap();
    dub.dub.rig_move(1, RigMove::Beat { secs: 0.5 }).unwrap();
    dub.go(1.0);
    let clean = level(dub.last(0.5), 220.0);
    assert!(
        (clean - 0.4).abs() < 0.03,
        "deck A at {clean} with every box out"
    );
    let boxes = [
        RigBox::BassBin,
        RigBox::Seasick,
        RigBox::ThunderTank,
        RigBox::RoundTrip,
    ];
    for of in boxes {
        for on in [true, false] {
            dub.dub.rig_move(1, RigMove::Switch { of, on }).unwrap();
            dub.go(1.5);
            assert!(peak(dub.last(1.0)) > 0.02, "{of:?} {on}: silence");
        }
    }
    for step in 0..=10 {
        for tops_out in [false, true] {
            dub.dub
                .rig_move(1, RigMove::BassBin { step, tops_out })
                .unwrap();
            dub.go(0.1);
        }
    }
    dub.dub
        .rig_move(1, RigMove::HitTank { level: 1.0 })
        .unwrap();
    dub.go(1.0);
    // CHANGE: the echo holds the room, the next record goes on in the quiet,
    // and CHANGE drops it.
    dub.dub
        .rig_move(
            1,
            RigMove::Switch {
                of: RigBox::RoundTrip,
                on: true,
            },
        )
        .unwrap();
    dub.go(2.0);
    dub.dub.rig_change_record(1).unwrap();
    dub.go(3.0);
    let state = dub.dub.rig_state(1);
    assert!(
        state.held && matches!(state.change, RigChange::Holding | RigChange::Cueing),
        "{state:?}"
    );
    assert!(peak(dub.last(1.0)) > 0.02, "nothing holds the room");
    dub.press(0, PLAY).go(1.0);
    dub.put_on(0, &sine(550.0), 60.0, 120.0);
    dub.press(0, PLAY).go(3.0);
    dub.dub.rig_change_record(1).unwrap();
    dub.go(6.0);
    assert_eq!(dub.dub.rig_state(1).change, RigChange::Playing);
    assert!(
        level(dub.last(1.0), 550.0) > 0.3,
        "the next record is not on"
    );
}

#[test]
fn a_deck_through_all_its_modes_and_back() {
    let mut dub = Evening::with(&sine(220.0), &sine(330.0), 60.0);
    dub.press(0, PLAY).go(1.0);
    for round in 0..3 {
        for mode in [
            ControlMode::Fx,
            ControlMode::Thru,
            ControlMode::InternalPlay,
            ControlMode::Timecode,
        ] {
            dub.dub.set_deck_control_mode(1, mode).unwrap();
            dub.go(0.5);
            let at = level(dub.last(0.3), 220.0);
            assert!(
                (at - 0.4).abs() < 0.03,
                "round {round}, {mode:?}: A at {at}"
            );
        }
        dub.put_on(1, &sine(330.0), 20.0, 120.0);
        // INT starts the deck by itself, and PLAY is its own there.
        dub.dub
            .set_deck_control_mode(1, ControlMode::InternalPlay)
            .unwrap();
        dub.go(1.0);
        assert!(level(dub.last(0.5), 330.0) > 0.35, "INT plays");
        dub.press(1, PLAY).go(0.5);
        assert!(level(dub.last(0.3), 330.0) < 1e-3, "PLAY stops it");
        dub.press(1, PLAY).go(1.0);
        assert!(level(dub.last(0.5), 330.0) > 0.35, "and starts it");
        dub.dub
            .set_deck_control_mode(1, ControlMode::Timecode)
            .unwrap();
        dub.go(0.1).press(1, PLAY).go(1.0);
        assert!(level(dub.last(0.5), 330.0) > 0.35, "PLAY on TC");
        dub.press(1, PLAY).go(0.5);
    }
}

#[test]
fn loading_a_deck_leaves_the_other_one_alone() {
    let mut dub = Evening::with(&sine(220.0), &sine(330.0), 60.0);
    dub.volume(1, 0.0).press(0, PLAY).go(1.0);
    let from = dub.room.len();
    for _ in 0..4 {
        dub.put_on(1, &babble, 30.0, 120.0);
        dub.press(1, PLAY).go(0.5);
        // Onto a platter that runs: a second before the start, to leave the
        // hand time to get back to it.
        dub.put_on(1, &babble, 30.0, 120.0);
        dub.go(2.0);
        let at = dub.place(1);
        assert!((1.0..1.05).contains(&at), "on a running platter: {at}");
        dub.press(1, PLAY).go(0.5);
    }
    let worst = worst_break(&dub.room[from..], 220.0);
    println!("worst break on the deck that plays: {worst:.5}");
    assert!(worst < 0.004, "{worst}");
}

#[test]
fn the_cable_out_and_in_again() {
    let mut dub = Evening::with(&sine(220.0), &sine(330.0), 60.0);
    dub.press(0, PLAY).go(3.0);
    let at = dub.place(0);
    // It is not back yet: the engine has to come out of it whole.
    for _ in 0..3 {
        let gone = dub.dub.reconnect_with(|engine| {
            Err((
                EngineError::AudioStartFailed("not there".into()),
                Some(engine),
            ))
        });
        assert!(matches!(gone, Err(EngineError::AudioStartFailed(_))));
    }
    assert_eq!(dub.place(0), at);
    dub.go(1.0);
    assert!((dub.place(0) - at - 1.0).abs() < 0.005);
    assert!((level(dub.last(0.5), 220.0) - 0.4).abs() < 0.01);
}

#[test]
fn the_app_gets_what_is_its_own_and_only_that() {
    let dub = Evening::begin();
    let pad = [0x97, 0x00, 127];
    let shift = [0x90, 0x3F, 127];
    let said = [[0x90, PLAY, 127], pad, [0xB0, 0x22, 65], shift].concat();
    assert_eq!(
        dub.dub.controller_midi(flx2::NAME.into(), said, 0),
        [pad, shift].concat()
    );
    // Without a session the rig's messages still are not the app's.
    let idle = DubEngine::new();
    assert!(idle
        .controller_midi(flx2::NAME.into(), vec![0x90, PLAY, 127], 0)
        .is_empty());
    assert!(idle.controller_lights(flx2::NAME.into()).is_empty());
    assert!(idle.is_controller("DDJ-FLX2".into()));
    assert!(!idle.is_controller("SL 3".into()));
}

#[test]
fn the_lights_follow() {
    let mut dub = Evening::with(&sine(220.0), &sine(330.0), 20.0);
    let light = |dub: &Evening, message: [u8; 2]| {
        let lights = dub.dub.controller_lights(flx2::NAME.into());
        let one = lights.chunks_exact(3).find(|m| m[..2] == message);
        one.unwrap()[2] == 127
    };
    assert!(light(&dub, [0x90, CUE]) && !light(&dub, [0x90, PLAY]));
    dub.press(0, PLAY).press(1, PHONES).go(0.5);
    assert!(light(&dub, [0x90, PLAY]) && !light(&dub, [0x90, CUE]));
    assert!(light(&dub, [0x91, PHONES]) && !light(&dub, [0x91, PLAY]));
    dub.dub.stop_thru();
    assert!(dub.dub.controller_lights(flx2::NAME.into()).is_empty());
}

/// A minute of someone who presses everything, as fast as two hands can
/// (longer with `DUB_EVENING_SECS`).
/// Nothing is asked of the sound but that it stays in bounds, and of Dub that
/// it is still there afterwards: [`Evening::block`] sees to both.
fn everything_at_once(mut seed: u64) {
    let mut dub = Evening::with(&babble, &sine(110.0), 40.0);
    let hit = dub.record("hit", &sine(900.0), 0.5);
    let records = [
        dub.record("one", &babble, 20.0),
        dub.record("two", &sine(110.0), 9.0),
    ];
    for slot in 0..4 {
        dub.dub.sampler_load(slot, hit.clone()).unwrap();
    }
    let mut random = move |below: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed % below
    };
    let secs = std::env::var("DUB_EVENING_SECS").ok();
    let end = dub.now() + secs.and_then(|s| s.parse().ok()).unwrap_or(60.0);
    while dub.now() < end {
        let deck = random(2) as u8;
        let idx = u64::from(deck);
        let at = random(1_001) as f64 / 1_000.0;
        let on = random(2) == 1;
        match random(28) {
            0 | 1 => drop(dub.press(deck, PLAY)),
            2 => drop(dub.press(deck, CUE)),
            3 => drop(dub.says([0x90 | deck, CUE, if on { 127 } else { 0 }])),
            4 => drop(dub.press(deck, PHONES)),
            5 => drop(dub.says([0x90 | deck, TOUCH, if on { 127 } else { 0 }])),
            6 | 7 => {
                let (depth, hz) = (0.02 + at * 0.3, 0.5 + at * 5.0);
                dub.says([0x90 | deck, TOUCH, 127]);
                dub.hand(deck, |t| depth * (TAU * hz * t).sin(), 0.7);
                dub.says([0x90 | deck, TOUCH, 0]);
            }
            8 => drop(dub.says([0xB0 | deck, 0x21, 60 + random(9) as u8])),
            9 => drop(dub.tempo(deck, at)),
            10 => drop(dub.volume(deck, at.max(0.3))),
            11 => drop(dub.crossfader(at)),
            12 => drop(dub.set(deck, [0x07, 0x0B, 0x0F][random(3) as usize], at)),
            13 => drop(dub.set(6, 0x17 + deck, at)),
            14 => dub
                .dub
                .set_reverse_loop(idx, 0.25 * (1 << random(6)) as f64)
                .unwrap(),
            15 => dub.dub.clear_loop(idx).unwrap(),
            16 => dub.dub.seek(idx, at * 45.0 - 2.0).unwrap(),
            17 => dub
                .dub
                .engage_echo_out(idx, 0.75, 120.0, 0.8, 3_000.0)
                .unwrap(),
            18 => dub.dub.release_echo_out(idx).unwrap(),
            19 => dub.dub.set_deck_key_lock(idx, on).unwrap(),
            20 => {
                let preset = random(7) as u32;
                dub.dub.set_siren_dub_macro(idx, at as f32, SIREN).unwrap();
                dub.dub.fire_siren_preset(idx, preset, 0.0, 120.0).unwrap();
                dub.go(0.2);
                dub.dub.let_go_siren(idx, preset).unwrap();
            }
            21 => dub
                .dub
                .sampler_trigger(random(4), SamplerOutput::Both)
                .unwrap(),
            22 => drop(
                dub.dub
                    .quick_scratch_engage(idx, random(4), random(2) == 0)
                    .unwrap(),
            ),
            23 => drop(dub.dub.quick_scratch_release(idx).unwrap()),
            24 => {
                let mode = [
                    ControlMode::Fx,
                    ControlMode::Thru,
                    ControlMode::InternalPlay,
                    ControlMode::Timecode,
                    ControlMode::Timecode,
                    ControlMode::Timecode,
                ][random(6) as usize];
                dub.dub.set_deck_control_mode(idx, mode).unwrap();
            }
            25 => dub.dub.rig_change_record(idx).unwrap(),
            26 => dub.dub.instant_double(idx, 1 - idx).unwrap(),
            _ => {
                let path = records[random(2) as usize].clone();
                dub.dub.load_track(idx, path, None, None, None).unwrap();
            }
        }
        dub.go(random(40) as f64 / 100.0);
    }
    // And it still plays, once it is a turntable again.
    for deck in 0..2_u8 {
        let idx = u64::from(deck);
        dub.dub.quick_scratch_release(idx).unwrap();
        dub.dub.release_echo_out(idx).unwrap();
        dub.dub
            .set_deck_control_mode(idx, ControlMode::Timecode)
            .unwrap();
        dub.says([0x90 | deck, TOUCH, 0])
            .says([0x90 | deck, CUE, 0]);
        dub.tempo(deck, 0.5).volume(deck, 1.0).crossfader(0.5);
        for eq in [0x07, 0x0B, 0x0F] {
            dub.set(deck, eq, 0.5);
        }
        dub.set(6, 0x17 + deck, 0.5).go(3.0);
        dub.put_on(idx, &sine(440.0), 30.0, 120.0);
        if dub.dub.controller_lights(flx2::NAME.into())[usize::from(deck) * 3 + 2] == 0 {
            dub.press(deck, PLAY);
        }
        dub.go(3.0);
        let ran = dub.place(idx);
        dub.go(1.0);
        assert!((dub.place(idx) - ran - 1.0).abs() < 0.005, "deck {deck}");
        assert!(level(dub.last(0.5), 440.0) > 0.3, "deck {deck} is silent");
        dub.press(deck, PLAY);
    }
}

#[test]
fn everything_at_once_one() {
    everything_at_once(0x1234_5678_9ABC);
}

#[test]
fn everything_at_once_two() {
    everything_at_once(0xDEAD_BEEF_0001);
}

#[test]
fn everything_at_once_three() {
    everything_at_once(0x00F1_0F2A_4C21);
}

/// Daniel's own hands: the walk over every control of the unit, as recorded,
/// with two records on. Only the waits for the next question are shortened.
#[test]
fn the_walk_over_the_real_unit() {
    let mut dub = Evening::with(&babble, &sine(330.0), 120.0);
    let (mut start, mut last) = (dub.now(), 0.0);
    for line in include_str!("../../dub-controller/testdata/flx2-walk.txt").lines() {
        let mut words = line.split_whitespace();
        let at: f64 = words.next().unwrap().parse().unwrap();
        let m: Vec<u8> = words.map(|w| u8::from_str_radix(w, 16).unwrap()).collect();
        start -= (at - last - 0.25).max(0.0);
        last = at;
        while dub.now() < start + at {
            dub.block();
        }
        dub.says_at(start + at, [m[0], m[1], m[2]]);
    }
    dub.go(1.0);
}

/// ▶ on the screen is the controller's PLAY: the platter runs and stops, the
/// deck stays on it, and the button's own light says so.
#[test]
fn play_on_the_screen_is_play_on_the_controller() {
    let mut evening = Evening::with(&babble, &babble, 20.0);
    let light = |evening: &Evening| evening.dub.controller_lights(flx2::NAME.into())[2] > 0;
    let playing = |evening: &Evening| evening.dub.position_snapshot(0).is_playing;
    evening.dub.controller_play(0);
    evening.go(1.0);
    assert!(playing(&evening) && light(&evening));
    assert!(evening.dub.controller_plays(0) && !evening.dub.controller_plays(1));
    // The wheel still has the deck: PLAY on the unit stops what the screen began.
    evening.says([0x90, PLAY, 127]).go(1.0);
    assert!(!playing(&evening) && !light(&evening) && !evening.dub.controller_plays(0));
    // No such deck, and no controller.
    evening.dub.controller_play(7);
    assert!(!evening.dub.controller_plays(7));
    let bare = DubEngine::new();
    bare.controller_play(0);
    assert!(!bare.controller_plays(0));
}

/// There is no needle to measure: the deck has its tempo as soon as the
/// platter turns, and CALIBRATE changes nothing.
#[test]
fn nothing_is_measured_before_the_first_record() {
    let mut evening = Evening::with(&babble, &babble, 20.0);
    evening.tempo(0, 0.0).press(0, PLAY);
    let mut slow = 0.0;
    for tenth in 0..40 {
        evening.go(0.1);
        let deck = evening.dub.deck_telemetry(0);
        assert!(!deck.calibrating, "measuring at {tenth}");
        assert!(
            deck.calibrated && deck.pitch_settled,
            "not ready at {tenth}"
        );
        if tenth == 15 {
            slow = deck.pitch_percent;
        }
        if tenth == 20 {
            evening.dub.calibrate_deck(0).expect("a deck to calibrate");
        }
    }
    assert!(slow.abs() > 5.0, "the fader is at its end: {slow} %");
    let later = evening.dub.deck_telemetry(0).pitch_percent;
    assert!((slow - later).abs() < 0.05, "{slow} % became {later} %");
}

/// Its own sound card has the room and the headphones; any other gets the
/// room on its first pair.
#[test]
fn another_sound_card_gets_one_pair() {
    let own = ControllerOuts {
        room: 0,
        phones: Some(2),
    };
    let (options, routing) = way_out("DDJ-FLX2", Some("uid".into()), own);
    assert_eq!((options.channels, routing), (4, [Some(0), Some(2)]));
    assert_eq!(options.buffer_frames, Some(BLOCK as u32));
    let room = ControllerOuts {
        room: 0,
        phones: None,
    };
    let (options, routing) = way_out("MacBook Pro Speakers", Some("uid".into()), room);
    assert_eq!((options.channels, routing), (2, [Some(0), Some(0)]));
    assert_eq!(options.device_name.as_deref(), Some("MacBook Pro Speakers"));
    // Opened with every channel up to the last one it needs.
    let odd = ControllerOuts {
        room: 4,
        phones: Some(0),
    };
    assert_eq!(way_out("Big one", None, odd).0.channels, 6);
    // The Mac's own, whichever that is.
    let mac = way_out("", None, room).0;
    assert_eq!(
        (mac.channels, mac.device_name, mac.device_uid),
        (2, None, None)
    );
}

/// A controller nobody here has ever seen: both decks on one channel, faders
/// upside down, 14 bits the wrong way round, a wheel of 1,000 steps that
/// counts up and down from 0 and says the same by the top and by the edge.
mod a_stranger {
    use super::*;

    const NAME: &str = "Stranger 2";
    const PER_TURN: u32 = 1_000;

    struct Hands<'a> {
        evening: &'a mut Evening,
    }

    impl Hands<'_> {
        /// Said now, and 5 ms gone by.
        fn says(&mut self, message: [u8; 3]) {
            self.evening.says(message).go(0.005);
        }

        fn wheel(&mut self, deck: u8, steps: i32) {
            let word = u8::try_from(steps.rem_euclid(128)).unwrap();
            self.says([0xB9, 20 + deck, word]);
        }

        fn hand_on(&mut self, deck: u8, on: bool) {
            self.says([if on { 0x99 } else { 0x89 }, 70 + deck, 100]);
        }

        fn once_round(&mut self, deck: u8) {
            for _ in 0..PER_TURN / 4 {
                self.wheel(deck, 4);
            }
        }

        fn press(&mut self, number: u8) {
            self.says([0x99, number, 127]);
            self.says([0x99, number, 0]);
        }

        /// `at` as printed on it; it says the opposite.
        fn slide(&mut self, number: u8, at: f64) {
            self.says([0xB9, number, ((1.0 - at) * 127.0).round() as u8]);
        }

        fn crossfader(&mut self, at: f64) {
            let value = (at * 16_383.0).round() as u16;
            self.evening.says([0xB9, 5 + 32, (value & 127) as u8]);
            self.says([0xB9, 5, (value >> 7) as u8]);
        }

        fn learn(&mut self, part: &str, shown: impl Fn(&mut Self)) {
            assert!(self.evening.dub.controller_learn(NAME.into(), part.into()));
            shown(self);
            // `controller_lesson` goes by the Mac's clock, and this evening
            // by its own.
            for _ in 0..40 {
                self.evening.go(0.05);
                let at = self.evening.now();
                let mut controllers = self.evening.dub.controllers();
                controllers.learning.as_mut().unwrap().lesson.time_is(at);
                controllers.keep_what_was_learned((at * 1e9) as u64);
            }
            let lesson = self.evening.dub.controllers().learning.take().unwrap();
            assert!(lesson.kept, "{part}: {:?}", lesson.lesson);
        }

        fn learn_everything(&mut self) {
            for deck in 0..2_u8 {
                let id = |part: &str| format!("{}.{part}", ["a", "b"][usize::from(deck)]);
                self.learn(&id("wheel"), |hands| {
                    hands.hand_on(deck, true);
                    hands.hand_on(deck, false);
                    hands.hand_on(deck, true);
                    hands.once_round(deck);
                    hands.hand_on(deck, false);
                    hands.evening.go(1.1);
                    // The quiet is what ends the turn.
                    hands.wheel(deck, 1);
                    for _ in 0..5 {
                        hands.wheel(deck, 2);
                    }
                });
                for (n, part) in ["play", "cue", "phones"].into_iter().enumerate() {
                    let number = 10 * deck + n as u8;
                    self.learn(&id(part), |hands| hands.press(number));
                }
                for (n, part) in ["tempo", "volume", "high", "mid", "low", "filter"]
                    .into_iter()
                    .enumerate()
                {
                    let number = 70 + 10 * deck + n as u8;
                    self.learn(&id(part), |hands| {
                        let first = if part == "volume" { 1.0 } else { 0.0 };
                        for i in 0..=20 {
                            let on = f64::from(i) / 20.0;
                            hands.slide(number, 0.5 + (first - 0.5) * on);
                        }
                        for i in 0..=20 {
                            let on = f64::from(i) / 20.0;
                            hands.slide(number, first + (1.0 - 2.0 * first) * on);
                        }
                    });
                }
            }
            self.learn("crossfader", |hands| {
                for at in [0.5, 0.4, 0.3, 0.2, 0.1, 0.0, 0.2, 0.4, 0.6, 0.8, 1.0] {
                    hands.crossfader(at);
                }
            });
        }
    }

    fn evening() -> Evening {
        let mut evening = Evening::with(&babble, &sine(330.0), 60.0);
        evening.device = NAME;
        evening
    }

    #[test]
    fn is_learned_and_plays() {
        let mut evening = evening();
        let mut hands = Hands {
            evening: &mut evening,
        };
        hands.learn_everything();
        let dub = &hands.evening.dub;
        assert_eq!(dub.controller_parts(NAME.into()).len(), 21);
        assert!(dub.controller_has_a_deck(NAME.into()));

        // They stand where the lesson ended, in the picture and for the rig.
        for part in dub.controller_parts(NAME.into()) {
            let is_slid = !["wheel", "play", "cue", "phones"]
                .iter()
                .any(|kind| part.id.ends_with(kind));
            // A volume is asked for open first, then shut.
            let end = f32::from(u8::from(!part.id.ends_with("volume")));
            assert!(!is_slid || part.at == Some(end), "{part:?}");
        }

        // The faders as they are printed: everything in the middle or open.
        for deck in 0..2_u8 {
            for (n, at) in [0.5, 1.0, 0.5, 0.5, 0.5, 0.5].into_iter().enumerate() {
                hands.slide(70 + 10 * deck + n as u8, at);
            }
        }
        hands.crossfader(0.0);
        hands.press(0);
        hands.evening.go(1.0);
        let read = hands.evening.dub.deck_telemetry(0).pitch_percent;
        assert!(read.abs() < 0.1, "{read} % with the fader in the middle");
        assert!(rms(hands.evening.last(0.2)) > 0.1, "PLAY plays nothing");
        // What it says is the rig's now, and its lights answer.
        assert!(hands
            .evening
            .dub
            .controller_midi(NAME.into(), vec![0x99, 1, 0], 0)
            .is_empty());
        let lights = hands.evening.dub.controller_lights(NAME.into());
        assert_eq!(lights.chunks(3).next(), Some(&[0x99, 0, 127][..]));

        // Stopped, one turn by the top is one turn of the record.
        hands.press(0);
        hands.evening.go(0.5);
        let from = hands.evening.place(0);
        hands.hand_on(0, true);
        hands.once_round(0);
        hands.evening.go(0.3);
        let turned = hands.evening.place(0) - from;
        assert!((turned - 1.8).abs() < 0.006, "one turn is {turned} s");
        hands.hand_on(0, false);

        // And the crossfader is the right way round.
        hands.press(10);
        hands.evening.go(0.5);
        assert!(level(hands.evening.last(0.3), 330.0) < 1e-3);
        hands.crossfader(1.0);
        hands.evening.go(0.5);
        assert!((level(hands.evening.last(0.3), 330.0) - 0.4).abs() < 0.01);
        hands.slide(81, 0.0);
        hands.evening.go(0.3);
        assert!(level(hands.evening.last(0.2), 330.0) < 1e-3, "volume shut");
    }

    /// With an interface in its place it is a box of buttons like any other.
    #[test]
    fn is_the_apps_without_a_session() {
        let mut map = Map::default();
        let play = Job::Press {
            on: dub_controller::map::Control::note(0, 5),
            stays: false,
        };
        map.set(Part::on(0, Kind::Play), play);
        let dub = DubEngine::new();
        dub.set_controller_map(NAME.into(), map.to_text());
        assert_eq!(dub.controller_map(NAME.into()), map.to_text());
        let press = vec![0x90, 5, 127];
        assert_eq!(dub.controller_midi(NAME.into(), press.clone(), 0), press);
        // But not while it is asked for something.
        assert!(dub.controller_learn(NAME.into(), "a.cue".into()));
        assert!(dub
            .controller_midi(NAME.into(), press.clone(), 0)
            .is_empty());
        assert_eq!(
            dub.controller_midi("Another one".into(), press.clone(), 0),
            press
        );
        assert!(dub.controller_lesson().unwrap().held);
        assert!(dub
            .controller_midi(NAME.into(), vec![0x80, 5, 0], 0)
            .is_empty());
        let lesson = dub.controller_lesson().unwrap();
        assert!(lesson.learned && lesson.step == 1 && lesson.part == "a.cue");
        dub.end_controller_lesson();
        assert_eq!(dub.controller_lesson(), None);
        // The button is CUE now and no longer PLAY.
        let parts = dub.controller_parts(NAME.into());
        assert_eq!((parts.len(), parts[0].id.as_str()), (1, "a.cue"));
        dub.set_controller_map(NAME.into(), String::new());
        assert!(dub.controller_parts(NAME.into()).is_empty());
    }

    #[test]
    fn a_part_there_is_not_is_not_asked_for() {
        let dub = DubEngine::new();
        assert!(!dub.controller_learn(NAME.into(), "c.wheel".into()));
        assert_eq!(dub.controller_lesson(), None);
    }
}

/// The one that comes with a map has nothing to be kept until it is changed,
/// and gets its own back.
#[test]
fn a_known_controller_keeps_only_what_was_changed() {
    let dub = DubEngine::new();
    let own = || dub.controller_parts(flx2::NAME.into());
    assert_eq!(
        (own().len(), dub.controller_map(flx2::NAME.into())),
        (21, String::new())
    );
    dub.clear_controller_part(flx2::NAME.into(), "a.play".into());
    let changed = dub.controller_map(flx2::NAME.into());
    assert!(!changed.is_empty() && own().len() == 20);
    dub.set_controller_map(flx2::NAME.into(), String::new());
    assert_eq!(own().len(), 21);
    dub.set_controller_map(flx2::NAME.into(), changed);
    assert_eq!(own().len(), 20);
}

/// The tempo is the fader's: there within a hundredth of a second, on a deck
/// that stands too, and a hand on the wheel leaves it alone.
#[test]
fn the_tempo_is_where_the_fader_is() {
    let mut evening = Evening::with(&babble, &babble, 40.0);
    let read = |evening: &Evening| evening.dub.deck_telemetry(0).pitch_percent;
    evening.tempo(0, 1.0).go(0.01);
    assert!((read(&evening) - 8.0).abs() < 0.002, "{}", read(&evening));
    evening.press(0, PLAY).go(1.0);
    for at in [0.0, 0.25, 0.75, 0.5] {
        evening.tempo(0, at).go(0.01);
        let wanted = (at - 0.5) * 16.0;
        assert!(
            (read(&evening) - wanted).abs() < 0.002,
            "{wanted}: {}",
            read(&evening)
        );
        // What is heard gets there as fast as the motor does.
        evening.go(0.5);
        let from = (evening.now(), evening.place(0));
        evening.go(1.0);
        let real = (evening.place(0) - from.1) / (evening.now() - from.0);
        assert!(
            (real - 1.0 - wanted / 100.0).abs() < 1e-4,
            "{wanted}: {real}"
        );
    }
    evening.hand(0, |t| (t * 9.0).sin() * 0.3, 1.0);
    assert!(read(&evening).abs() < 0.002, "{}", read(&evening));
}

/// A hand on the wheel is heard as the record it moves, whatever block the
/// sound card asks for. The record is a 220 Hz sine, so under a hand it is
/// nowhere near 4 kHz, and what is there is crackle.
#[test]
fn the_wheel_does_not_crackle() {
    let hands: [(&str, &dyn Fn(f64) -> f64); 4] = [
        ("scratch", &|t| 0.26 * (1.0 - (TAU * 2.0 * t).cos())),
        ("baby scratch", &|t| 0.06 * (1.0 - (TAU * 5.0 * t).cos())),
        ("braking", &|t| t - 0.11 * t * t),
        ("wound on", &|t| 3.0 * t + 0.4 * (TAU * 1.5 * t).sin()),
    ];
    for block in [128, BLOCK, 512, 1024] {
        for (what, hand) in &hands {
            let mut evening = Evening::on_blocks_of(block);
            evening.put_on(0, &sine(220.0), 40.0, 120.0);
            evening.press(0, PLAY).go(1.0);
            evening.says([0x90, TOUCH, 127]).hand(0, hand, 4.0);
            let crackle = above(evening.last(3.5), 4_000.0);
            // Six times the speed is 1.3 kHz by itself.
            let clean = if *what == "wound on" { -38.0 } else { -48.0 };
            assert!(crackle < clean, "{block} frames, {what}: {crackle:.1} dB");
            // And the record went as fast as the hand.
            if *what == "wound on" {
                let top = above(evening.last(3.5), 1_500.0);
                assert!(
                    top > -12.0,
                    "{block} frames, {what}: left behind, {top:.1} dB"
                );
            }
        }
    }
}

/// The jumps of a search are places one after the other, not ticks.
#[test]
fn a_search_does_not_tick() {
    for key_lock in [false, true] {
        let low = |t: f64| 0.3 * (TAU * 110.0 * t).sin() + 0.1 * (TAU * 61.7 * t).sin();
        let mut evening = Evening::with(&low, &low, 200.0);
        evening.dub.set_deck_key_lock(0, key_lock).unwrap();
        evening.press(0, PLAY).go(1.0);
        for step in 0..300 {
            let way = if step < 200 { 66 } else { 62 };
            evening.says([0xB0, 0x29, way]).go(0.01);
        }
        let thump = above(evening.last(2.8), 500.0);
        assert!(thump < -42.0, "key lock {key_lock}: {thump:.1} dB");
    }
}

/// Seconds of a drummer who starts at 100 and ends at 105.
const BAND_SECS: f64 = 90.0;

fn band_beat(t: f64) -> f64 {
    (100.0 * t + 2.5 * t * t / BAND_SECS) / 60.0
}

/// Where the drummer's beat `n` is.
fn band_at(n: f64) -> f64 {
    let (mut lo, mut hi) = (0.0, BAND_SECS * 1.1);
    for _ in 0..60 {
        let mid = f64::midpoint(lo, hi);
        *(if band_beat(mid) < n { &mut lo } else { &mut hi }) = mid;
    }
    lo
}

fn drummer(t: f64) -> f64 {
    let since = t - band_at(band_beat(t).floor());
    0.8 * (-since * 80.0).exp()
}

/// An evening with the drummer on deck A and a grid that follows them.
fn with_a_band(tempo_map: Option<crate::LibraryTempoMap>) -> Evening {
    crate::FOLLOWING_GRID.store(true, std::sync::atomic::Ordering::Release);
    let mut evening = Evening::begin();
    let grid = LibraryBeatGrid {
        grid_locked: false,
        grid_follow: Some(true),
        tempo_map,
        ..even_grid(102.5)
    };
    evening.put_on_with(0, &drummer, BAND_SECS, grid);
    assert!(evening.dub.beat_grid(0).follows);
    evening
}

/// How far the nearest 1 on the deck is from `at`.
fn one_from(evening: &Evening, at: f64) -> f64 {
    let grid = evening.dub.beat_grid(0);
    let ones = grid.beats.iter().skip(grid.bar_phase as usize).step_by(4);
    ones.map(|one| (one - at).abs()).fold(f64::MAX, f64::min)
}

/// The 1 goes where it is tapped, wherever in the song, at once and for good
/// (Daniel, *Bam Bam*, 2026-12-26: it went there and came back).
#[test]
fn a_tap_on_a_band_sets_its_one_and_it_stays() {
    let evening = with_a_band(None);
    let before = evening.dub.beat_grid(0);
    for (n, tapped_early) in [(41.0, 0.06), (82.0, 0.02), (131.0, -0.05)] {
        let generation = evening.dub.beat_grid_generation(0);
        evening
            .dub
            .set_bar_phase(0, band_at(n) - tapped_early, true)
            .unwrap();
        assert!(one_from(&evening, band_at(n)) < 0.03, "beat {n}");
        let after = evening.dub.beat_grid(0);
        assert_eq!(after.beats, before.beats, "the band is where it was");
        assert!(after.follows);
        assert_eq!(
            evening.dub.beat_grid_generation(0),
            generation + 1,
            "one step"
        );
        // What the library keeps goes through the same beat.
        let period = 60.0 / after.bpm;
        let one = after.even_anchor_secs + f64::from(after.even_bar_phase) * period;
        let off = (band_at(n) - one).rem_euclid(4.0 * period);
        assert!(off.min(4.0 * period - off) < 0.03, "beat {n}: {off}");
    }
}

/// Tapped between the lines, they were on the off-beat.
#[test]
fn a_tap_between_the_lines_takes_them_over() {
    let evening = with_a_band(None);
    let over = band_at(60.5);
    evening.dub.set_bar_phase(0, over - 0.02, true).unwrap();
    assert!(one_from(&evening, over) < 0.06);
    assert!(evening.dub.beat_grid(0).follows);
    evening
        .dub
        .set_bar_phase(0, band_at(62.0) - 0.02, true)
        .unwrap();
    assert!(one_from(&evening, band_at(62.0)) < 0.03, "and back");
}

/// Three taps and more find the tempo again. The first is the 1.
#[test]
fn the_first_of_a_run_of_taps_on_a_band_is_the_one() {
    let evening = with_a_band(None);
    let generation = evening.dub.beat_grid_generation(0);
    let taps = (0..5)
        .map(|i| band_at(95.0 + f64::from(i)) - 0.03)
        .collect();
    evening.dub.install_beat_grid_from_taps(0, taps).unwrap();
    assert!(evening.dub.beat_grid(0).follows);
    assert!(one_from(&evening, band_at(95.0)) < 0.03);
    assert_eq!(
        evening.dub.beat_grid_generation(0),
        generation + 1,
        "one step"
    );
}

/// The next time the record goes on, the 1 is still the DJ's.
#[test]
fn a_tapped_one_is_there_the_next_time() {
    let evening = with_a_band(None);
    evening
        .dub
        .set_bar_phase(0, band_at(83.0) - 0.03, true)
        .unwrap();
    let tapped = evening.dub.beat_grid(0);
    let map = crate::LibraryTempoMap {
        beats: tapped.beats.clone(),
        bar_phase: tapped.bar_phase,
        base_source: "user_tap".into(),
        base_bpm: 102.5,
        base_anchor_secs: 0.0,
    };
    let again = with_a_band(Some(map.clone()));
    assert!(one_from(&again, band_at(83.0)) < 0.03);
    // Followed from some other grid, it is not theirs any more.
    let old = with_a_band(Some(crate::LibraryTempoMap {
        base_source: "auto".into(),
        bar_phase: (map.bar_phase + 1) % 4,
        ..map
    }));
    assert!(one_from(&old, band_at(84.0)) > 0.2);
}

/// A click on every beat of a band that speeds up from 100 to 105.
fn wandering(t: f64) -> f64 {
    // Beats so far, which is the tempo summed up.
    let beats = (100.0 * t + 2.5 * t * t / 90.0) / 60.0;
    let since = beats.fract() * 0.6;
    0.8 * (-since * 73.0).exp()
}

impl Evening {
    /// Load the band with `grid` and give back its lines at the moment the
    /// waveform is there.
    fn load_the_band(&mut self, path: &str, grid: LibraryBeatGrid) -> BeatGrid {
        self.dub
            .load_track(0, path.into(), Some(grid), None, Some(1.0))
            .unwrap();
        self.until("a waveform", |dub| dub.peaks_len(0) > 0);
        self.dub.beat_grid(0)
    }

    fn until(&self, what: &str, there: impl Fn(&DubEngine) -> bool) {
        let since = Instant::now();
        while !there(&self.dub) {
            assert!(since.elapsed() < Duration::from_secs(30), "never {what}");
            std::thread::sleep(Duration::from_micros(200));
        }
    }

    /// The worker of a load holds on to this until it has no more to say.
    fn is_laying(dub: &DubEngine) -> bool {
        Arc::strong_count(&dub.beat_grid_generation_seq) > 1
    }

    fn settled(&self) {
        self.until("done", |dub| !Self::is_laying(dub));
    }
}

fn band_grid(follow: Option<bool>) -> LibraryBeatGrid {
    LibraryBeatGrid {
        source: "traktor".into(),
        grid_locked: false,
        grid_follow: follow,
        ..even_grid(102.5)
    }
}

/// The library knows the grid: it is there with the waveform, not once the
/// whole song has been decoded and listened to for a band that wanders.
#[test]
fn the_lines_come_with_the_waveform() {
    let mut dub = Evening::begin();
    let path = dub.record("band", &wandering, 90.0);
    for (follows, word) in [(false, None), (true, Some(false)), (true, Some(true))] {
        dub.dub.set_following_grid(follows);
        let first = dub.load_the_band(&path, band_grid(word));
        assert!((first.bpm - 102.5).abs() < 1e-9, "{word:?}");
        assert!(first.beats.len() > 100, "{word:?}: no lines yet");
        dub.settled();
        let last = dub.dub.beat_grid(0);
        assert_eq!(last.follows, word == Some(true), "{word:?}");
        if !last.follows {
            assert_eq!(first.beats, last.beats);
        }
    }
}

/// Followed once and saved: the band's lines are there from the start, and
/// following it again moves nothing.
#[test]
fn a_band_followed_before_is_there_at_once() {
    let mut dub = Evening::begin();
    dub.dub.set_following_grid(true);
    let path = dub.record("band", &wandering, 90.0);
    dub.load_the_band(&path, band_grid(Some(true)));
    dub.settled();
    let followed = dub.dub.beat_grid(0);
    assert!(followed.follows);

    let mut grid = band_grid(Some(true));
    grid.tempo_map = Some(LibraryTempoMap {
        beats: followed.beats.clone(),
        bar_phase: followed.bar_phase,
        base_source: grid.source.clone(),
        base_bpm: grid.bpm,
        base_anchor_secs: grid.anchor_secs,
    });
    let first = dub.load_the_band(&path, grid.clone());
    let shown = dub.dub.beat_grid_generation(0);
    assert!(first.follows);
    assert_eq!(first.beats, followed.beats);
    assert_eq!(first.bar_phase, followed.bar_phase);
    dub.settled();
    assert_eq!(dub.dub.beat_grid(0).beats, followed.beats);
    assert_eq!(dub.dub.beat_grid_generation(0), shown, "nothing to redraw");

    // Followed from another grid than the track has now: not its lines.
    if let Some(map) = &mut grid.tempo_map {
        map.base_bpm = 98.0;
    }
    assert!(!dub.load_the_band(&path, grid).follows);
}

/// The lines are there to be moved while the band is still being listened
/// to: what the DJ did stands, and the band is followed from that.
#[test]
fn a_grid_moved_while_it_is_being_laid_stays_moved() {
    let mut dub = Evening::begin();
    dub.dub.set_following_grid(true);
    let path = dub.record("band", &wandering, 90.0);
    for word in [Some(true), None] {
        dub.load_the_band(&path, band_grid(word));
        dub.dub.install_beat_grid(0, 102.0, 0.25).unwrap();
        assert!(Evening::is_laying(&dub.dub), "too late to say anything");
        dub.settled();
        let last = dub.dub.beat_grid(0);
        assert!((last.even_anchor_secs - 0.25).abs() < 1e-9, "{word:?}");
        assert!((last.bpm - 102.0).abs() < 1e-9, "{word:?}");
        assert!(last.follows || word.is_none());
    }
}

/// A song whose file says it is two per cent longer than it is, as an MP3
/// does that has to guess, and what Dub saved of it when it was analysed.
fn a_file_with_the_wrong_length(dub: &mut Evening) -> (String, dub_peaks::OfflinePeaks) {
    let path = dub.record("guess", &wandering, 90.0);
    let whole = dub_io::Track::load_from_path(&path).unwrap();
    let peaks =
        dub_peaks::compute_offline_peaks(whole.samples(), whole.sample_rate(), whole.channels())
            .unwrap();
    let mut file = std::fs::read(&path).unwrap();
    let size = 4 + file.windows(4).position(|w| w == b"data").unwrap();
    let real = u32::from_le_bytes(file[size..size + 4].try_into().unwrap());
    let said = (real + real / 50) & !15;
    let riff = u32::from_le_bytes(file[4..8].try_into().unwrap()) + (said - real);
    file[4..8].copy_from_slice(&riff.to_le_bytes());
    file[size..size + 4].copy_from_slice(&said.to_le_bytes());
    std::fs::write(&path, file).unwrap();
    let said = dub_io::Track::begin_streaming(&path).unwrap().track();
    assert!(said.frames() > whole.frames() + 10_000);
    (path, peaks)
}

fn load_with(dub: &Evening, path: &str, saved: &dub_peaks::OfflinePeaks) {
    let file = dub.records.path().join("saved.wf");
    dub_peaks::write_sidecar(&file, saved).unwrap();
    let grid = LibraryBeatGrid {
        waveform_sidecar_path: Some(file.to_string_lossy().into_owned()),
        ..even_grid(120.0)
    };
    dub.dub
        .load_track(0, path.into(), Some(grid), None, Some(1.0))
        .unwrap();
    dub.until("a waveform", |dub| dub.peaks_len(0) > 0);
}

/// Such a file only guesses, so its saved waveform never fitted and was
/// drawn again at every load.
#[test]
fn a_saved_waveform_is_used_for_a_file_that_guesses_its_length() {
    let mut dub = Evening::begin();
    let (path, mut peaks) = a_file_with_the_wrong_length(&mut dub);
    let secs = (peaks.broadband.len() * peaks.samples_per_broadband_chunk) as f64
        / f64::from(peaks.sample_rate);
    // Something only the saved one has.
    peaks.broadband[7].max = 0.123;
    load_with(&dub, &path, &peaks);
    let lines = dub.dub.beat_grid(0).beats;
    dub.settled();
    let state = lock_state(&dub.dub.state);
    let EngineState::Running(running) = &*state else {
        panic!("not running")
    };
    let Some(crate::PeakSource::File(shown)) = &running.peaks[0] else {
        panic!("no waveform")
    };
    assert!((shown.broadband[7].max - 0.123).abs() < 1e-6, "drawn again");
    assert_eq!(shown.beat_grid.beats, lines);
    let end = *lines.last().unwrap();
    assert!(
        (secs - end) < 0.51 && end <= secs,
        "lines to {end} of {secs}"
    );
}

/// It is still only let in on trial: another song's goes once the length is
/// known, and the DJ's lines stay.
#[test]
fn a_saved_waveform_of_another_song_does_not_stay() {
    let mut dub = Evening::begin();
    let (path, peaks) = a_file_with_the_wrong_length(&mut dub);
    let mut other = peaks.clone();
    other.broadband.truncate(peaks.broadband.len() * 99 / 100);
    for moved in [false, true] {
        load_with(&dub, &path, &other);
        if moved {
            dub.dub.install_beat_grid(0, 90.0, 0.2).unwrap();
        }
        dub.settled();
        let shown = dub.dub.peaks_len(0) as usize;
        assert_eq!(shown, peaks.broadband.len());
        let bpm = if moved { 90.0 } else { 120.0 };
        assert!((dub.dub.beat_grid(0).bpm - bpm).abs() < 1e-9);
        assert_eq!(saved_chunks(&dub), peaks.broadband.len(), "for next time");
    }
}

fn saved_chunks(dub: &Evening) -> usize {
    let saved = dub_peaks::read_sidecar(&dub.records.path().join("saved.wf"));
    saved.unwrap().unwrap().broadband.len()
}

/// Nowhere near, so not even on trial. It used to stay in its place, and the
/// song was drawn again at every load.
#[test]
fn a_saved_waveform_that_does_not_fit_is_replaced() {
    let dub = Evening::begin();
    let path = dub.record("song", &wandering, 60.0);
    let song = dub_io::Track::load_from_path(&path).unwrap();
    let (rate, channels) = (song.sample_rate(), song.channels());
    let whole = song.samples();
    let part = &whole[..whole.len() / 8];
    let other = dub_peaks::compute_offline_peaks(part, rate, channels).unwrap();
    let right = dub_peaks::compute_offline_peaks(whole, rate, channels).unwrap();
    load_with(&dub, &path, &other);
    dub.settled();
    assert_eq!(dub.dub.peaks_len(0) as usize, right.broadband.len());
    assert_eq!(saved_chunks(&dub), right.broadband.len());
}
