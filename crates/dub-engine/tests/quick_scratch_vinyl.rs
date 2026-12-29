//! Where the tune goes when a Quick Scratch comes on beside two turntables
//! (PRD §7.2): on to the other deck, playing if it plays and standing if it
//! stands. The deck has nothing to go by but the record, and a record that is
//! held for the scratch stands like one that was stopped.

#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::path::Path;
use std::sync::Arc;

use dub_engine::{ControlMode, Engine, EngineHandle, RealtimeContext, TimecodeInputConfig};
use dub_io::Track;
use dub_timecode::signal::Generator;
use dub_timecode::Format;
use ringbuf::traits::{Producer as _, Split as _};
use ringbuf::{HeapProd, HeapRb};

const SR: f64 = 48_000.0;
const BLOCK: usize = 256;

struct Rig {
    engine: Engine,
    handle: EngineHandle,
    needles: [HeapProd<f32>; 2],
    records: [Generator; 2],
    /// How fast each record turns.
    speeds: [f64; 2],
    noise: u32,
}

impl Rig {
    /// A tune on deck A, a minute in, and nothing on deck B. Both records
    /// stand.
    fn begin() -> Self {
        let (engine, mut handle) = Engine::new_with_handle(SR as f32, BLOCK);
        let needles = [0, 1].map(|deck| {
            let (needle, input) = HeapRb::<f32>::new(65_536).split();
            let config = TimecodeInputConfig {
                hold_until_calibrated: false,
                ..TimecodeInputConfig::default()
            };
            handle.attach_timecode_input(deck, input, config).unwrap();
            handle
                .deck(deck)
                .set_control_mode(ControlMode::Timecode)
                .unwrap();
            needle
        });
        let tune = Track::from_interleaved(vec![0.3; 48_000 * 2 * 180], 48_000, 2).unwrap();
        let word = Track::from_interleaved(vec![0.5; 9_600 * 2], 48_000, 2).unwrap();
        handle.deck(0).load(Arc::new(tune), 1.0).unwrap();
        handle.sampler_load(0, Arc::new(word)).unwrap();
        let mut rig = Self {
            engine,
            handle,
            needles,
            records: [0, 1].map(|_| Generator::new(Format::SeratoCv02, SR as f32)),
            speeds: [0.0; 2],
            noise: 1,
        };
        rig.go(0.1);
        rig.handle.deck(0).seek(SR * 60.0).unwrap();
        rig
    }

    /// One block, deck A's needle hearing `take` or the record of its own.
    fn block(&mut self, take: Option<&[f32]>) {
        for deck in 0..2 {
            let mut groove = vec![0.0_f32; BLOCK * 2];
            if let (0, Some(take)) = (deck, take) {
                groove.copy_from_slice(take);
            } else {
                let speed = self.speeds[deck];
                let level = (0.35 * speed.abs()).min(0.5) as f32;
                self.records[deck].render(&mut groove, speed, level);
                for sample in &mut groove {
                    self.noise ^= self.noise << 13;
                    self.noise ^= self.noise >> 17;
                    self.noise ^= self.noise << 5;
                    *sample += (f64::from(self.noise) / f64::from(u32::MAX) - 0.5) as f32 * 2e-3;
                }
            }
            assert_eq!(self.needles[deck].push_slice(&groove), groove.len());
        }
        let mut out = vec![0.0_f32; BLOCK * 4];
        self.engine.render_routed(
            &mut RealtimeContext::new(),
            &mut out,
            4,
            &[Some(0), Some(2)],
        );
    }

    fn go(&mut self, secs: f64) {
        for _ in 0..(secs * SR) as usize / BLOCK {
            self.block(None);
        }
    }

    fn turn(&mut self, deck: usize, speed: f64, secs: f64) {
        self.speeds[deck] = speed;
        self.go(secs);
    }

    /// The hand on deck A's record, back and forth.
    fn scratch(&mut self, secs: f64) {
        for i in 0..(secs * SR) as usize / BLOCK {
            let t = (i * BLOCK) as f64 / SR;
            self.speeds[0] = 1.2 * (std::f64::consts::TAU * 1.7 * t).sin();
            self.block(None);
        }
        self.speeds[0] = 0.0;
    }

    fn place(&self, deck: usize) -> f64 {
        self.engine.deck(deck).position_frames() / SR
    }

    /// Press the pad on deck A. Whether deck B plays the tune.
    fn press(&mut self) -> bool {
        assert!(self.handle.free_to_host(1));
        self.handle
            .quick_scratch_engage(0, 0, Some(1), None)
            .unwrap();
        self.go(0.1);
        assert!(self.engine.deck(1).has_track());
        self.engine.deck(1).is_playing()
    }
}

#[test]
fn a_record_held_for_the_scratch_leaves_the_tune_playing() {
    for hold in [0.0, 0.3, 1.0, 1.7] {
        let mut rig = Rig::begin();
        rig.turn(0, 1.03, 3.0);
        rig.turn(0, 0.0, hold);
        assert!(rig.press(), "held for {hold} s, it stopped");
        let from = rig.place(1);
        rig.go(2.0);
        let speed = (rig.place(1) - from) / 2.0;
        assert!((speed - 1.03).abs() < 0.004, "held for {hold} s: {speed}");
    }
    // Scratched for a good while first.
    let mut rig = Rig::begin();
    rig.turn(0, 1.0, 2.0);
    rig.scratch(6.0);
    assert!(rig.press(), "scratched, it stopped");
}

#[test]
fn a_stopped_record_hands_its_tune_over_standing() {
    let mut never = Rig::begin();
    never.go(1.0);
    let mut stopped = Rig::begin();
    stopped.turn(0, 1.0, 3.0);
    stopped.turn(0, 0.0, 3.0);
    let mut wound = Rig::begin();
    for speed in [0.9, -0.7, 0.6, -1.1, 0.3] {
        wound.turn(0, speed, 0.35);
    }
    wound.turn(0, 0.0, 0.3);
    for (how, mut rig) in [("never", never), ("stopped", stopped), ("wound", wound)] {
        let at = rig.place(0);
        assert!(!rig.press(), "{how}: it started by itself");
        // The sample is scratched, and the tune stays.
        rig.scratch(2.0);
        assert!((rig.place(1) - at).abs() < 1e-6, "{how}");
        // Deck B's own record is in charge of it.
        rig.turn(1, 1.0, 2.0);
        assert!(rig.engine.deck(1).is_playing(), "{how}: its record is dead");
        let went = rig.place(1) - at;
        assert!((1.7..=2.0).contains(&went), "{how}: {went} s in two");
        let there = rig.place(1);
        rig.turn(1, 0.0, 0.1);
        rig.handle.quick_scratch_release(0).unwrap();
        rig.go(0.3);
        assert!((rig.place(0) - there).abs() < 0.05, "{how}: back elsewhere");
        assert!(!rig.engine.deck(1).has_track());
    }
}

/// A real hand on a real record, eleven seconds into it.
#[test]
fn a_real_scratch_leaves_the_tune_playing() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../testdata/timecode/full/sl3-deckB-60s.flac");
    if !path.exists() {
        eprintln!("skipped: no {}", path.display());
        return;
    }
    let take = Track::load_from_path(&path).unwrap();
    assert_eq!(take.sample_rate(), 48_000);
    for until in [15.0, 21.0, 25.0, 30.0, 33.0] {
        let mut rig = Rig::begin();
        // From where the record already plays, eight per cent down.
        let samples = &take.samples()[(12.0 * SR) as usize * 2..(until * SR) as usize * 2];
        for groove in samples.chunks_exact(BLOCK * 2) {
            rig.block(Some(groove));
        }
        assert!(rig.press(), "{until} s in, it stopped");
    }
}
