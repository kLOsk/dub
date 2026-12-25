//! The DUB FX rig, played the way the app plays it: a record on one deck,
//! the rig on the other, both on their own pair of a four-channel output,
//! every move through the engine's command handle.
//!
//! What a hand and an ear would check is measured: where the sound comes
//! out, whether the record is left alone, when the swap catches the beat,
//! and that nothing clicks. A click is a corner sharper than the music has:
//! the largest second difference of the output.

use std::sync::Arc;

use dub_engine::{
    ControlMode, Engine, EngineHandle, RealtimeContext, RigBox, RigChange, RigMove, RigSource,
    TimecodeInputConfig,
};
use dub_io::Track;
use ringbuf::traits::{Consumer as _, Producer as _, Split as _};
use ringbuf::{HeapCons, HeapProd, HeapRb};

#[global_allocator]
static ALLOC: assert_no_alloc::AllocDisabler = assert_no_alloc::AllocDisabler;

const SR: f32 = 48_000.0;
const BLOCK: usize = 256;
/// 120 BPM.
const BEAT: usize = 24_000;

fn secs(s: f32) -> usize {
    (s * SR) as usize
}

/// A tune: a decaying low hit on every beat, a quiet high tone over it.
fn tune(i: usize) -> f32 {
    let t = (i % BEAT) as f32 / SR;
    let hit = 0.6 * (-t * 14.0).exp() * (std::f32::consts::TAU * 80.0 * t).sin();
    let top = 0.05 * (std::f64::consts::TAU * 2_000.0 * i as f64 / f64::from(SR)).sin() as f32;
    hit + top
}

struct Rig {
    engine: Engine,
    handle: EngineHandle,
    /// The rig's deck and the record's.
    fx: usize,
    strip: HeapCons<f32>,
    input: HeapProd<f32>,
    buf: Vec<f32>,
    /// What each channel pair's left side played, all of it.
    record: Vec<f32>,
    dub: Vec<f32>,
}

impl Rig {
    fn new() -> Self {
        Self::on(1, tune)
    }

    fn on(fx: usize, song: impl Fn(usize) -> f32) -> Self {
        let (mut engine, mut handle) = Engine::new_with_handle(SR, BLOCK);
        let samples: Vec<f32> = (0..secs(60.0)).flat_map(|i| [song(i); 2]).collect();
        let track = Arc::new(Track::from_interleaved(samples, 48_000, 2).unwrap());
        engine.deck_mut(1 - fx).set_source(track);
        engine.deck_mut(1 - fx).set_playing(true);

        let (input, rx) = HeapRb::<f32>::new(secs(2.0) * 2).split();
        let cfg = TimecodeInputConfig {
            input_sample_rate: SR,
            max_block_frames: BLOCK,
            ..TimecodeInputConfig::default()
        };
        engine.attach_timecode_input(fx, rx, cfg).unwrap();
        handle.deck(fx).set_control_mode(ControlMode::Fx).unwrap();
        let strip = handle.take_rig_strip(fx).unwrap();
        let mut rig = Self {
            engine,
            handle,
            fx,
            strip,
            input,
            buf: vec![0.0; BLOCK * 4],
            record: Vec::new(),
            dub: Vec::new(),
        };
        rig.hand(RigMove::Beat { secs: 0.5 });
        rig.echo([false, false, true], 0.0, 0.5);
        rig
    }

    fn hand(&mut self, m: RigMove) {
        self.handle.deck(self.fx).rig(m).unwrap();
    }

    fn switch(&mut self, of: RigBox, on: bool) {
        self.hand(RigMove::Switch { of, on });
    }

    fn echo(&mut self, heads: [bool; 3], time: f32, again: f32) {
        self.hand(RigMove::RoundTrip {
            heads,
            time,
            again,
            wet: 0.85,
            wobble: 0.0,
        });
    }

    fn change(&mut self) {
        self.hand(RigMove::Change {
            beat: 0.0,
            period: BEAT as f64,
        });
    }

    fn run(&mut self, frames: usize) {
        self.run_with(frames, |_| 0.0);
    }

    /// Render `frames` (whole blocks), the FX deck's own input playing
    /// `live` on its left side.
    fn run_with(&mut self, frames: usize, live: impl Fn(usize) -> f32) {
        let mut rt = RealtimeContext::new();
        let mut block = [0.0_f32; BLOCK * 2];
        for _ in 0..frames.div_ceil(BLOCK) {
            for (k, f) in block.chunks_exact_mut(2).enumerate() {
                f[0] = live(self.record.len() + k);
            }
            self.input.push_slice(&block);
            let (engine, buf) = (&mut self.engine, &mut self.buf);
            assert_no_alloc::assert_no_alloc(|| {
                engine.render_routed(&mut rt, buf, 4, &[Some(0), Some(2)]);
            });
            let (r, d) = (2 * (1 - self.fx), 2 * self.fx);
            self.record.extend(self.buf.chunks_exact(4).map(|f| f[r]));
            self.dub.extend(self.buf.chunks_exact(4).map(|f| f[d]));
        }
    }

    fn now(&self) -> usize {
        self.record.len()
    }
}

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len().max(1) as f32).sqrt()
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |p, s| p.max(s.abs()))
}

fn sharpest(x: &[f32]) -> f32 {
    x.windows(3)
        .map(|w| (w[0] - 2.0 * w[1] + w[2]).abs())
        .fold(0.0, f32::max)
}

/// How much of `x` is at `hz`.
fn at(x: &[f32], hz: f32) -> f32 {
    let step = std::f64::consts::TAU * f64::from(hz / SR);
    let (mut re, mut im) = (0.0, 0.0);
    for (i, &s) in x.iter().enumerate() {
        re += f64::from(s) * (step * i as f64).cos();
        im += f64::from(s) * (step * i as f64).sin();
    }
    (re.hypot(im) * 2.0 / x.len() as f64) as f32
}

#[test]
fn with_every_box_out_the_record_is_untouched_and_the_dub_is_silent() {
    for fx in [0, 1] {
        let mut rig = Rig::on(fx, tune);
        rig.run(secs(2.0));
        let clean: Vec<f32> = (0..rig.now()).map(tune).collect();
        let off = rig.record[BLOCK..]
            .iter()
            .zip(&clean[BLOCK..])
            .map(|(a, b)| (a - b).abs())
            .fold(0.0, f32::max);
        assert!(off < 1e-4, "rig on deck {fx}: the record is off by {off}");
        assert!(
            peak(&rig.dub) < 1e-6,
            "rig on deck {fx}: {}",
            peak(&rig.dub)
        );
    }
}

#[test]
fn the_bass_bin_takes_the_bass_out_of_the_record_itself() {
    let mut rig = Rig::new();
    rig.hand(RigMove::BassBin {
        step: 6,
        tops_out: false,
    });
    rig.run(BEAT * 4);
    rig.switch(RigBox::BassBin, true);
    rig.run(BEAT * 5);
    let (before, after) = (&rig.record[..BEAT * 4], &rig.record[BEAT * 5..BEAT * 9]);
    assert!(at(after, 80.0) < at(before, 80.0) * 0.02);
    assert!((at(after, 2_000.0) / at(before, 2_000.0) - 1.0).abs() < 0.05);
    assert!(peak(&rig.dub) < 1e-6, "and nothing on the dub channel");
}

#[test]
fn the_echo_comes_back_alone_and_the_record_does_not_hear_it() {
    let mut rig = Rig::new();
    rig.switch(RigBox::RoundTrip, true);
    rig.run(BEAT * 4);
    let clean: Vec<f32> = (0..rig.now()).map(tune).collect();
    let off = rig.record[BLOCK..]
        .iter()
        .zip(&clean[BLOCK..])
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(off < 1e-4, "the record is off by {off}");
    assert!(peak(&rig.dub[..BEAT - 100]) < 1e-3, "nothing before a beat");
    assert!(
        rms(&rig.dub[BEAT..BEAT * 2]) > 0.05,
        "then the first repeat"
    );
    // Off, what is on the tape rings on and nothing new goes in.
    rig.switch(RigBox::RoundTrip, false);
    rig.run(BEAT * 12);
    let ringing = rms(&rig.dub[BEAT * 4 + 500..BEAT * 5]);
    let later = rms(&rig.dub[BEAT * 14..BEAT * 15]);
    assert!(ringing > 0.05, "it was cut dead: {ringing}");
    assert!(later < ringing * 0.1, "still fed: {ringing} then {later}");
}

#[test]
fn change_catches_the_next_beat_holds_it_in_time_and_lets_the_next_tune_in() {
    // The echo is off and turned down; the swap must not depend on it.
    let mut rig = Rig::new();
    rig.run(BEAT * 4 + BEAT / 2);
    rig.change();
    rig.run(BLOCK);
    assert_eq!(rig.handle.rig(1).change, RigChange::Waiting);
    rig.run(BEAT * 20);
    assert_eq!(rig.handle.rig(1).change, RigChange::Holding);
    assert!(rig.handle.rig(1).held);

    let beat = BEAT * 5;
    assert!(
        rms(&rig.record[beat - 2_000..beat - 600]) > 0.01,
        "cut too soon"
    );
    assert!(
        peak(&rig.record[beat..]) < 1e-6,
        "the record is still there on the beat"
    );
    // Held, every beat of the room is the last beat of the tune, on time.
    let was = rms(&rig.record[beat - BEAT..beat]);
    for k in [0, 1, 9, 17] {
        let part = &rig.dub[beat + k * BEAT..beat + (k + 1) * BEAT];
        let level = rms(part) / was;
        assert!((0.75..1.2).contains(&level), "beat {k}: {level:.2}");
        // Where the beat sits: the shift that fits the tune's own best.
        let fits = |late: i64| -> f32 {
            let there = |i: usize| part[(i as i64 + late) as usize];
            let both: f32 = (1_000..9_000)
                .map(|i| rig.record[BEAT + i] * there(i))
                .sum();
            let own: f32 = (1_000..9_000).map(|i| there(i) * there(i)).sum();
            both / own.sqrt()
        };
        // Within half a cycle of the hit's 80 Hz: one more is a twin.
        let late = (-25..=25)
            .map(|s| s * 10)
            .max_by(|&a, &b| fits(a).total_cmp(&fits(b)))
            .unwrap_or(0);
        assert!(late.abs() < 100, "beat {k} is {late} frames off");
    }

    // Again: the record is in at once, the echo dies under it.
    let from = rig.now();
    rig.change();
    rig.run(BEAT * 12);
    assert_eq!(rig.handle.rig(1).change, RigChange::Playing);
    let clean = tune(from + 1_000);
    assert!((rig.record[from + 1_000] - clean).abs() < 1e-3);
    assert!(rms(&rig.dub[from + BEAT * 9..]) < 1e-3, "the echo stays");
}

/// A tune, the needle up for four beats with a little hum on the line, then
/// another record: a high tone nothing else has.
fn a_record_changed(i: usize) -> f32 {
    let wave = |hz: f64| (std::f64::consts::TAU * hz * i as f64 / f64::from(SR)).sin() as f32;
    match i / BEAT {
        0..=7 => tune(i),
        8..=11 => 0.001 * wave(50.0),
        _ => 0.2 * wave(3_000.0),
    }
}

#[test]
fn the_next_record_is_cued_on_its_own_channel_and_the_room_hears_only_the_loop() {
    let mut rig = Rig::on(1, a_record_changed);
    rig.switch(RigBox::RoundTrip, true);
    rig.switch(RigBox::ThunderTank, true);
    rig.run(BEAT * 4 + BEAT / 2);
    rig.change();
    rig.run(BEAT * 3);
    assert_eq!(rig.handle.rig(1).change, RigChange::Holding);
    rig.run(BEAT * 13);
    assert_eq!(rig.handle.rig(1).change, RigChange::Cueing);
    assert!(rig.handle.rig(1).held);

    assert!(peak(&rig.record[BEAT * 5..BEAT * 8]) < 1e-6, "the old tune");
    // From its first sample: it is what the hand listens for.
    let next = BEAT * 12;
    for i in [next + 5, next + 100, next + BEAT * 5] {
        let (is, should) = (rig.record[i], a_record_changed(i));
        assert!((is - should).abs() < 1e-3, "{i}: {is} for {should}");
    }
    let room = &rig.dub[next + BEAT..];
    assert!(rms(room) > 0.03, "the loop is gone");
    assert!(
        at(room, 3_000.0) < 1e-4,
        "the room hears the cueing: {}",
        at(room, 3_000.0)
    );

    // Let in, it goes on as it was, and into the springs again.
    let from = rig.now();
    rig.change();
    rig.run(BEAT * 4);
    assert_eq!(rig.handle.rig(1).change, RigChange::Playing);
    let off = (from..rig.now())
        .map(|i| (rig.record[i] - a_record_changed(i)).abs())
        .fold(0.0, f32::max);
    assert!(off < 1e-3, "it was touched: {off}");
    assert!(at(&rig.dub[from + BEAT * 2..], 3_000.0) > 1e-3);
}

#[test]
fn a_breakdown_or_a_quick_lift_does_not_let_the_old_tune_back_in() {
    let quiet = |i: usize| match i / BEAT {
        // 30 dB down for three seconds, then half a second of nothing.
        6..=11 => tune(i) * 0.03,
        14 => 0.0,
        _ => tune(i),
    };
    let mut rig = Rig::on(1, quiet);
    rig.run(BEAT * 4 + BEAT / 2);
    rig.change();
    rig.run(BEAT * 16);
    assert_eq!(rig.handle.rig(1).change, RigChange::Holding);
    assert!(peak(&rig.record[BEAT * 5..]) < 1e-6);
}

#[test]
fn a_track_loaded_while_the_echo_holds_is_heard_at_once() {
    let mut rig = Rig::new();
    rig.run(BEAT * 4 + BEAT / 2);
    rig.change();
    rig.run(BEAT * 3);
    let from = rig.now();
    assert!(peak(&rig.record[from - BEAT..]) < 1e-6);
    let next: Vec<f32> = (0..secs(20.0))
        .map(|i| 0.2 * (std::f32::consts::TAU * 0.0625 * (i / 2) as f32).sin())
        .collect();
    let next = Arc::new(Track::from_interleaved(next, 48_000, 2).unwrap());
    assert!(rig.handle.deck(0).load(next, 1.0).is_ok());
    rig.handle.deck(0).play().unwrap();
    rig.run(BEAT);
    assert_eq!(rig.handle.rig(1).change, RigChange::Cueing);
    assert!(rms(&rig.record[from + secs(0.05)..]) > 0.1);
}

#[test]
fn a_press_just_after_the_beat_means_that_beat() {
    let mut rig = Rig::new();
    rig.run(BEAT * 4 + secs(0.04));
    let pressed = rig.now();
    rig.change();
    rig.run(BEAT);
    assert!(peak(&rig.record[pressed + BLOCK + 300..]) < 1e-6);
}

#[test]
fn change_pressed_twice_before_the_beat_does_nothing() {
    let mut rig = Rig::new();
    rig.run(BEAT * 4 + BEAT / 3);
    rig.change();
    rig.run(BLOCK * 4);
    rig.change();
    rig.run(BEAT * 2);
    assert_eq!(rig.handle.rig(1).change, RigChange::Playing);
    assert!(rms(&rig.record[BEAT * 5..BEAT * 6]) > 0.05);
}

#[test]
fn leaving_dub_fx_in_the_middle_of_a_swap_brings_the_record_back() {
    let mut rig = Rig::new();
    rig.run(BEAT * 2);
    rig.change();
    rig.run(BEAT * 4);
    assert!(peak(&rig.record[BEAT * 5..]) < 1e-6);
    let left = rig.now();
    rig.handle
        .deck(1)
        .set_control_mode(ControlMode::Internal)
        .unwrap();
    rig.run(BEAT * 2);
    assert!((rig.record[left + 1_000] - tune(left + 1_000)).abs() < 1e-3);
    // And coming back, it does not start with the old loop.
    rig.handle
        .deck(1)
        .set_control_mode(ControlMode::Fx)
        .unwrap();
    let back = rig.now();
    rig.run(BEAT * 2);
    assert!(peak(&rig.dub[back..]) < 1e-3, "{}", peak(&rig.dub[back..]));
}

#[test]
fn a_send_is_not_played_back_at_the_mixer_and_a_mic_is() {
    let mut rig = Rig::new();
    let voice = |i: usize| {
        [0.02, 0.05, 0.11, 0.23]
            .iter()
            .map(|w| 0.15 * (i as f32 * w).sin())
            .sum()
    };
    rig.hand(RigMove::Source(RigSource::Send));
    rig.run_with(BEAT, voice);
    assert!(peak(&rig.dub) < 1e-6, "the send came straight back");
    rig.switch(RigBox::Seasick, true);
    rig.run_with(BEAT, voice);
    assert!(
        rms(&rig.dub[BEAT + 1_000..]) > 0.05,
        "the phaser cannot be heard"
    );
    rig.switch(RigBox::Seasick, false);
    rig.hand(RigMove::Source(RigSource::Mic));
    rig.run_with(BEAT * 2, voice);
    assert!(rms(&rig.dub[BEAT * 3..]) > 0.15, "the mic is silent");
    // The record keeps out of it.
    assert!((rig.record[BEAT * 3] - tune(BEAT * 3)).abs() < 1e-4);
}

#[test]
fn the_siren_goes_into_the_echo_and_stays_heard() {
    let mut rig = Rig::on(1, |_| 0.0);
    rig.switch(RigBox::RoundTrip, true);
    rig.handle
        .deck(1)
        .set_siren_controls(1.0, 200.0, 0.0, 0.0, 1.0, 0.5, false)
        .unwrap();
    rig.handle.deck(1).fire_siren_preset(5, 0).unwrap();
    rig.run(BEAT * 3);
    let (dry, repeat) = (rms(&rig.dub[..8_000]), rms(&rig.dub[BEAT..BEAT + 8_000]));
    assert!(dry > 0.02, "the snare itself: {dry}");
    assert!(repeat > dry * 0.3, "its echo: {repeat} of {dry}");
}

#[test]
fn hitting_the_tank_thunders_without_feeding_it_and_dies() {
    let mut rig = Rig::on(1, |_| 0.0);
    rig.hand(RigMove::Tank {
        long: 0.6,
        bright: 0.5,
        wet: 0.7,
    });
    rig.run(BEAT);
    assert!(peak(&rig.dub) < 1e-6);
    rig.hand(RigMove::HitTank { level: 1.0 });
    rig.run(secs(12.0));
    let boom = rms(&rig.dub[BEAT..BEAT + secs(0.5)]);
    let after = rms(&rig.dub[BEAT + secs(11.0)..]);
    assert!(boom > 0.01, "no thunder: {boom}");
    assert!(after < boom * 0.05, "{boom} then {after}");
}

#[test]
fn a_howling_echo_has_a_ceiling() {
    let mut rig = Rig::new();
    rig.switch(RigBox::RoundTrip, true);
    rig.switch(RigBox::ThunderTank, true);
    rig.hand(RigMove::Tank {
        long: 1.0,
        bright: 1.0,
        wet: 1.0,
    });
    rig.hand(RigMove::RoundTrip {
        heads: [true; 3],
        time: 0.0,
        again: 1.0,
        wet: 1.0,
        wobble: 1.0,
    });
    rig.run(secs(25.0));
    let tail = &rig.dub[secs(20.0)..];
    assert!(rms(tail) > 0.2, "it should howl: {}", rms(tail));
    assert!(peak(&rig.dub) <= 0.98, "{}", peak(&rig.dub));
    assert!((rig.record[secs(20.0)] - tune(secs(20.0))).abs() < 1e-3);
}

#[test]
fn nothing_clicks_when_a_switch_is_thrown_or_a_knob_is_dragged() {
    // A steady tone, so any corner is ours. Knobs arrive sixty times a
    // second, a step at a time, from end to end in a second.
    let tone =
        |i: usize| (0.25 * (std::f64::consts::TAU * 220.0 * i as f64 / 48_000.0).sin()) as f32;
    type Hand = fn(&mut Rig, f32);
    let hands: [(&str, Hand, f32); 9] = [
        (
            "bass bin switch",
            |r, t| r.switch(RigBox::BassBin, t > 0.5),
            4.0,
        ),
        (
            "seasick switch",
            |r, t| r.switch(RigBox::Seasick, t > 0.5),
            4.0,
        ),
        (
            "echo switch",
            |r, t| r.switch(RigBox::RoundTrip, t > 0.5),
            4.0,
        ),
        (
            "tank switch",
            |r, t| r.switch(RigBox::ThunderTank, t > 0.5),
            6.0,
        ),
        (
            "bass bin knob",
            |r, t| {
                r.switch(RigBox::BassBin, true);
                r.hand(RigMove::BassBin {
                    step: (t * 10.0) as u8,
                    tops_out: false,
                });
            },
            6.0,
        ),
        (
            "bass or tops",
            |r, t| {
                r.switch(RigBox::BassBin, true);
                r.hand(RigMove::BassBin {
                    step: 3,
                    tops_out: t > 0.5,
                });
            },
            6.0,
        ),
        (
            "seasick knobs",
            |r, t| {
                r.switch(RigBox::Seasick, true);
                r.hand(RigMove::Seasick {
                    speed_hz: 0.1 + t,
                    depth: t,
                    again: t,
                    mix: t,
                });
            },
            6.0,
        ),
        (
            "echo knobs",
            |r, t| {
                r.switch(RigBox::RoundTrip, true);
                r.hand(RigMove::RoundTrip {
                    heads: [true, t > 0.3, t > 0.6],
                    time: 0.0,
                    again: t * 0.7,
                    wet: t * 0.4,
                    wobble: t,
                });
            },
            8.0,
        ),
        (
            "hold",
            |r, t| {
                r.switch(RigBox::RoundTrip, true);
                r.hand(RigMove::Hold(t > 0.5));
            },
            4.0,
        ),
    ];
    let clean: Vec<f32> = (0..secs(1.0)).map(tone).collect();
    let steady = sharpest(&clean);
    for (what, hand, limit) in hands {
        let mut rig = Rig::on(1, tone);
        rig.hand(RigMove::BassBin {
            step: 4,
            tops_out: false,
        });
        rig.run(secs(1.0));
        for k in 0..60 {
            hand(&mut rig, k as f32 / 59.0);
            rig.run(secs(1.0) / 60);
        }
        rig.run(secs(1.0));
        let from = secs(0.5);
        let worst = sharpest(&rig.record[from..]).max(sharpest(&rig.dub[from..]));
        assert!(
            worst < steady * limit,
            "{what}: a corner of {worst:.5}, the tone's own is {steady:.5}"
        );
    }
}

#[test]
fn the_strip_draws_what_the_dub_channel_plays() {
    let mut rig = Rig::new();
    rig.switch(RigBox::RoundTrip, true);
    rig.run(secs(0.9));
    let mut strip = vec![0.0; rig.now()];
    let n = rig.strip.pop_slice(&mut strip);
    assert_eq!(n, rig.now());
    let off = strip
        .iter()
        .zip(&rig.dub)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(off < 1e-5, "{off}");
}
