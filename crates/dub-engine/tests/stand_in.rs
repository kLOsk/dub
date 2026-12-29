//! A controller in the rig's place, from what the hands do to what the room
//! hears: the wheel turns a control record that is not there, the deck
//! decodes it, the mixer mixes it. Everything renders under the allocator
//! that forbids allocating.

use std::sync::Arc;

use assert_no_alloc::{assert_no_alloc, AllocDisabler};
use dub_engine::realtime::RealtimeContext;
use dub_engine::stand_in::{
    DeskClock, DeskEvent, DeskLights, DeskMove, DeskOuts, DeskShared, StandIn,
};
use dub_engine::timecode::TimecodeInputConfig;
use dub_engine::{Engine, EngineHandle};
use dub_io::Track;
use ringbuf::traits::Producer;
use ringbuf::HeapProd;

#[global_allocator]
static A: AllocDisabler = AllocDisabler;

const SR: u32 = 48_000;
const BLOCK: usize = 128;

struct Rig {
    engine: Engine,
    handle: EngineHandle,
    moves: HeapProd<DeskEvent>,
    shared: Arc<DeskShared>,
    rt: RealtimeContext<'static>,
    frames: u64,
    /// Channels of the sound card.
    card: usize,
    /// The room and the headphones, left side of each.
    room: Vec<f32>,
    phones: Vec<f32>,
    /// The loudest on each channel since [`Self::peaks_now`] was asked.
    peaks: [f32; 8],
}

/// `secs` of a sine, so a level is a level.
fn tone(hz: f32, secs: f32, level: f32) -> Arc<Track> {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let frames = (secs * SR as f32) as usize;
    let samples = (0..frames)
        .flat_map(|i| {
            let s = (std::f64::consts::TAU * f64::from(hz) * i as f64 / f64::from(SR)).sin();
            [s as f32 * level; 2]
        })
        .collect();
    Arc::new(Track::from_interleaved(samples, SR, 2).unwrap())
}

impl Rig {
    /// With both needles `into` seconds into their records.
    fn new(into: f64) -> Self {
        let (mut engine, mut handle) = Engine::new_with_handle(SR as f32, BLOCK);
        let (stand_in, link) = StandIn::new(SR as f32, DeskClock::Counted);
        engine.attach_stand_in(stand_in.with_needles_at(into));
        let config = TimecodeInputConfig {
            hold_until_calibrated: false,
            made_here: true,
            input_sample_rate: SR as f32,
            ..TimecodeInputConfig::default()
        };
        for (deck, rx) in link.signals.into_iter().enumerate() {
            handle.attach_timecode_input(deck, rx, config).unwrap();
        }
        Self {
            engine,
            handle,
            moves: link.moves,
            shared: link.shared,
            rt: RealtimeContext::new(),
            frames: 0,
            card: 4,
            room: Vec::with_capacity(SR as usize * 60),
            phones: Vec::with_capacity(SR as usize * 60),
            peaks: [0.0; 8],
        }
    }

    /// How loud each channel of the sound card is.
    fn peaks_now(&mut self) -> [f32; 8] {
        self.go(0.1);
        self.peaks = [0.0; 8];
        self.go(0.2);
        self.peaks
    }

    fn with(track: &Arc<Track>) -> Self {
        Self::with_needles_at(0.0, track)
    }

    fn with_needles_at(into: f64, track: &Arc<Track>) -> Self {
        let mut rig = Self::new(into);
        for deck in 0..2 {
            rig.handle.deck(deck).load(track.clone(), 1.0).unwrap();
        }
        rig.go(0.05);
        rig
    }

    fn now(&self) -> f64 {
        self.frames as f64 / f64::from(SR)
    }

    /// Do it now, or `at` (seconds on the rig's clock).
    fn at(&mut self, at: f64, what: DeskMove) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let at_ns = (at * 1e9) as u64;
        self.moves.try_push(DeskEvent { at_ns, what }).unwrap();
    }

    fn does(&mut self, what: DeskMove) -> &mut Self {
        self.at(self.now(), what);
        self
    }

    fn block(&mut self) {
        let mut out = [0.0_f32; BLOCK * 8];
        let card = self.card;
        let out = &mut out[..BLOCK * card];
        let routing = [Some(0), Some(if card < 4 { 0 } else { 2 })];
        let (engine, rt) = (&mut self.engine, &mut self.rt);
        let mut render = || engine.render_routed(rt, out, card, &routing);
        // Taking its inputs over is the engine's first job and frees the
        // boxes they came in.
        if self.frames == 0 {
            render();
        } else {
            assert_no_alloc(render);
        }
        for (n, peak) in self.peaks.iter_mut().enumerate().take(card) {
            let now = out.iter().skip(n).step_by(card);
            *peak = now.fold(*peak, |p, s| p.max(s.abs()));
        }
        self.room.extend(out.chunks_exact(card).map(|f| f[0]));
        if card > 2 {
            self.phones.extend(out.chunks_exact(card).map(|f| f[2]));
        }
        self.frames += BLOCK as u64;
    }

    fn go(&mut self, secs: f64) -> &mut Self {
        let end = self.now() + secs;
        while self.now() < end - 1e-9 {
            self.block();
        }
        self
    }

    /// The top of deck `deck`'s wheel under a hand that goes along `hand`
    /// (seconds of record) for `secs`.
    fn hand(&mut self, deck: usize, hand: impl Fn(f64) -> f64, secs: f64) -> &mut Self {
        const STEP: f64 = 1.8 / 415.0;
        // Off the line it would stop on, which is a step more or less.
        let hand = |t: f64| hand(t) + 0.4 * STEP;
        let (start, mut said) = (self.now(), (hand(0.0) / STEP).floor());
        // Looked at once a millisecond, as USB does. A block hears what was
        // said before it began and nothing of what is done while it renders.
        let mut ms = 0;
        while f64::from(ms) * 0.001 <= secs {
            loop {
                let t = f64::from(ms) * 0.001;
                if t > secs || start + t + 0.001 > self.now() {
                    break;
                }
                let x = (hand(t) / STEP).floor();
                #[allow(clippy::cast_possible_truncation)]
                let steps = (x - said) as i32;
                if steps != 0 {
                    self.at(start + t, DeskMove::Top { deck, steps });
                }
                said = x;
                ms += 1;
            }
            self.block();
        }
        self
    }

    fn place(&self, deck: usize) -> f64 {
        self.engine.deck(deck).position_secs()
    }

    fn lights(&self) -> DeskLights {
        self.shared.lights()
    }

    /// The loudest of the room and of the phones over the last `secs`.
    fn heard(&self, secs: f64) -> (f32, f32) {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let from = self.room.len() - (secs * f64::from(SR)) as usize;
        let top = |x: &[f32]| x[from..].iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        (top(&self.room), top(&self.phones))
    }
}

#[test]
fn play_starts_the_deck_from_the_top_and_stops_it() {
    let mut rig = Rig::with(&tone(220.0, 60.0, 0.5));
    assert_eq!(rig.place(0), 0.0);
    rig.does(DeskMove::Play { deck: 0 });
    let pressed = rig.room.len();
    rig.go(2.0);
    let first = rig.room[pressed..]
        .iter()
        .position(|s| s.abs() > 0.05)
        .unwrap();
    println!(
        "heard after {:.1} ms, {:.1} ms in after 2 s",
        first as f64 / 48.0,
        rig.place(0) * 1e3
    );
    assert!(first < 48 * 45, "heard after {} ms", first / 48);
    assert!((rig.place(0) - 2.0).abs() < 0.03, "at {} s", rig.place(0));
    assert!(rig.lights().play[0] && !rig.lights().play[1]);
    assert_eq!(rig.place(1), 0.0, "deck B ran along");
    rig.does(DeskMove::Play { deck: 0 }).go(0.2);
    let at = rig.place(0);
    rig.go(0.5);
    assert_eq!(rig.place(0), at, "creeps");
    assert!(!rig.lights().play[0]);
}

#[test]
fn cue_goes_back_to_the_cue_point_to_the_sample() {
    let mut rig = Rig::with(&tone(220.0, 60.0, 0.5));
    // From playing: back to the start, standing.
    rig.does(DeskMove::Play { deck: 0 }).go(3.0);
    rig.does(DeskMove::Cue {
        deck: 0,
        down: true,
    })
    .go(0.3);
    rig.does(DeskMove::Cue {
        deck: 0,
        down: false,
    })
    .go(0.3);
    assert_eq!(rig.place(0), 0.0);
    assert!(rig.lights().cue[0] && !rig.lights().play[0]);
    // Held there it plays, let go it is back.
    for _ in 0..4 {
        rig.does(DeskMove::Cue {
            deck: 0,
            down: true,
        })
        .go(0.4);
        assert!((0.3..0.45).contains(&rig.place(0)), "at {}", rig.place(0));
        rig.does(DeskMove::Cue {
            deck: 0,
            down: false,
        })
        .go(0.1);
        assert_eq!(rig.place(0), 0.0);
    }
    // PLAY while it is held: it goes on.
    rig.does(DeskMove::Cue {
        deck: 0,
        down: true,
    })
    .go(0.2);
    rig.does(DeskMove::Play { deck: 0 }).go(0.1);
    rig.does(DeskMove::Cue {
        deck: 0,
        down: false,
    })
    .go(1.0);
    assert!(rig.place(0) > 1.2 && rig.lights().play[0]);
    // Stopped somewhere else, CUE makes that the point.
    rig.does(DeskMove::Play { deck: 0 }).go(0.3);
    let here = rig.place(0);
    rig.does(DeskMove::Cue {
        deck: 0,
        down: true,
    })
    .go(0.05);
    rig.does(DeskMove::Cue {
        deck: 0,
        down: false,
    })
    .go(0.05);
    rig.does(DeskMove::Play { deck: 0 }).go(1.0);
    rig.does(DeskMove::Cue {
        deck: 0,
        down: true,
    })
    .go(0.2);
    assert!(
        (rig.place(0) - here).abs() < 1e-9,
        "{} for {here}",
        rig.place(0)
    );
}

#[test]
fn shift_goes_through_the_track_and_back_to_its_start() {
    let mut rig = Rig::with(&tone(220.0, 100.0, 0.5));
    rig.does(DeskMove::Play { deck: 0 }).go(2.0);
    // Two turns in two seconds, and it plays on from there.
    for _ in 0..200 {
        rig.does(DeskMove::Search { deck: 0, steps: 4 }).go(0.01);
    }
    rig.go(0.1);
    let want = 2.0 + rig.now() - 2.05 + 800.0 / 415.0 * 30.0;
    assert!((rig.place(0) - want).abs() < 0.2, "{} {want}", rig.place(0));
    // Never past either end.
    for (steps, end) in [(400, 100.0), (-400, 0.0)] {
        for _ in 0..20 {
            rig.does(DeskMove::Search { deck: 0, steps }).go(0.07);
            assert!((-0.1..=100.2).contains(&rig.place(0)));
        }
        assert!((rig.place(0) - end).abs() < 0.2, "{}", rig.place(0));
    }
    rig.go(1.0);
    rig.does(DeskMove::ToStart { deck: 0 }).go(0.5);
    assert_eq!(rig.place(0), 0.0);
    assert!(rig.lights().cue[0] && !rig.lights().play[0]);
}

/// How far deck B is from deck A, in seconds of track.
fn apart(rig: &Rig) -> f64 {
    rig.place(1) - rig.place(0)
}

/// Daniel, 2026-12-28: a double onto the controller's other deck stood there
/// until PLAY was pressed, and by then it was late. It runs from the block it
/// is made in, as fast as the deck it came from, whatever its own fader says.
#[test]
fn an_instant_double_runs_at_once_and_in_time() {
    let tune = tone(220.0, 60.0, 0.4);
    for tempo in [0.5, 0.8, 0.15] {
        let mut rig = Rig::with(&tune);
        rig.does(DeskMove::Tempo { deck: 0, at: tempo });
        rig.does(DeskMove::Play { deck: 0 }).go(3.0);
        rig.handle.instant_double(0, 1).unwrap();
        rig.block();
        assert!(rig.engine.deck(1).is_playing());
        let mut most = 0.0_f64;
        while rig.now() < 8.0 {
            rig.block();
            most = most.max(apart(&rig).abs());
        }
        println!("fader at {tempo}: at most {:.3} ms apart", most * 1e3);
        assert!(most < 0.000_3, "{} ms apart", most * 1e3);
        assert!(rig.lights().play[1], "its PLAY is lit");
        // Two of the same, in phase: twice as loud, not half gone.
        let both = rig.heard(0.5).0;
        assert!(both > 0.7, "{both}");
        // PLAY stops it, as if it had been started with it.
        rig.does(DeskMove::Play { deck: 1 }).go(0.3);
        assert!(!rig.engine.deck(1).is_playing() && rig.engine.deck(0).is_playing());
    }
}

/// Onto a deck that is playing something else it does the same.
#[test]
fn a_double_onto_a_running_deck_is_in_time_too() {
    let mut rig = Rig::with(&tone(220.0, 60.0, 0.4));
    rig.does(DeskMove::Tempo { deck: 1, at: 0.9 });
    rig.does(DeskMove::Play { deck: 0 });
    rig.does(DeskMove::Play { deck: 1 }).go(4.0);
    assert!(apart(&rig) > 0.05);
    rig.handle.instant_double(0, 1).unwrap();
    rig.go(4.0);
    assert!(apart(&rig).abs() < 0.000_3, "{} s apart", apart(&rig));
}

/// A deck that stands gives a double that stands, on the same place and with
/// the same cue point.
#[test]
fn a_double_of_a_standing_deck_stands_and_keeps_the_cue_point() {
    let cue = |deck, down| DeskMove::Cue { deck, down };
    let mut rig = Rig::with(&tone(220.0, 60.0, 0.4));
    rig.does(DeskMove::Play { deck: 0 }).go(2.0);
    rig.does(DeskMove::Play { deck: 0 }).go(0.5);
    rig.does(cue(0, true)).does(cue(0, false)).go(0.1);
    let point = rig.place(0);
    rig.does(DeskMove::Play { deck: 0 }).go(1.0);
    rig.does(DeskMove::Play { deck: 0 }).go(0.5);
    // The other one runs, and is stood still by it.
    rig.does(DeskMove::Play { deck: 1 }).go(0.5);
    rig.handle.instant_double(0, 1).unwrap();
    rig.go(0.5);
    assert!(!rig.engine.deck(1).is_playing() && !rig.lights().play[1]);
    assert!(apart(&rig).abs() < 1e-6, "{} s apart", apart(&rig));
    rig.does(DeskMove::Play { deck: 1 }).go(1.0);
    rig.does(cue(1, true)).does(cue(1, false)).go(0.1);
    assert!(
        (rig.place(1) - point).abs() < 1e-6,
        "back to the cue point it came with"
    );
}

/// The double runs at the other deck's tempo until its own fader is touched,
/// and then at once where the fader is. A hand on its wheel has it at once.
#[test]
fn a_double_is_in_the_hands_of_its_own_controls() {
    let mut rig = Rig::with(&tone(220.0, 60.0, 0.4));
    rig.does(DeskMove::Play { deck: 0 }).go(2.0);
    rig.handle.instant_double(0, 1).unwrap();
    rig.go(1.0);
    rig.does(DeskMove::Tempo { deck: 1, at: 1.0 }).go(1.0);
    let from = apart(&rig);
    rig.go(2.0);
    let gained = (apart(&rig) - from) / 2.0;
    assert!((gained - 0.08).abs() < 0.003, "{gained} faster");

    rig.handle.instant_double(0, 1).unwrap();
    rig.block();
    rig.does(DeskMove::Touch {
        deck: 1,
        down: true,
    })
    .go(0.5);
    let held = rig.place(1);
    rig.go(0.5);
    assert!(
        (rig.place(1) - held).abs() < 0.002,
        "it slips under the hand"
    );
    rig.does(DeskMove::Touch {
        deck: 1,
        down: false,
    })
    .go(1.0);
    assert!(rig.engine.deck(1).is_playing());
}

#[test]
fn a_scratch_leaves_the_sticker_where_it_was() {
    let mut rig = Rig::with(&tone(220.0, 60.0, 0.5));
    rig.does(DeskMove::Play { deck: 0 }).go(5.0);
    rig.does(DeskMove::Touch {
        deck: 0,
        down: true,
    })
    .go(0.15);
    let from = rig.place(0);
    let needle = |rig: &Rig| rig.engine.stand_in().unwrap().needle_secs(0);
    let on_needle = needle(&rig);
    for (depth, hz) in [(0.10, 3.0), (0.20, 1.5), (0.06, 6.0)] {
        let hand = |t: f64| depth * (std::f64::consts::TAU * hz * t).sin();
        rig.hand(0, hand, 10.0).go(0.15);
        let off = rig.place(0) - from;
        let record = needle(&rig) - on_needle;
        println!(
            "±{depth} s at {hz} Hz for 10 s: record {:+.1} ms, deck {:+.1} ms off",
            record * 1e3,
            off * 1e3
        );
        assert!(record.abs() < 0.006, "the record slipped {record} s");
        assert!(off.abs() < 0.025, "{off} s off after {} strokes", hz * 20.0);
    }
    rig.does(DeskMove::Touch {
        deck: 0,
        down: false,
    })
    .go(6.0);
    assert!((rig.engine.deck(0).rate() - 1.0).abs() < 0.002);
    // Playing, what the decoder missed under the hand is made good.
    let off = (rig.place(0) - from) - (needle(&rig) - on_needle);
    println!("6 s on: {:+.1} ms off", off * 1e3);
    assert!(off.abs() < 0.003, "{off} s off and not made good");
}

#[test]
fn the_tempo_fader_is_the_pitch_the_deck_reads() {
    let mut rig = Rig::with(&tone(220.0, 60.0, 0.5));
    rig.does(DeskMove::Play { deck: 1 }).go(1.0);
    for (at, rate) in [(1.0, 1.08), (0.0, 0.92), (0.5, 1.0)] {
        rig.does(DeskMove::Tempo { deck: 1, at }).go(2.0);
        let from = rig.place(1);
        rig.go(4.0);
        let ran = (rig.place(1) - from) / 4.0;
        assert!((ran - rate).abs() < 2e-4, "{rate}: {ran}");
    }
}

#[test]
fn the_mixer_mixes() {
    let mut rig = Rig::with(&tone(220.0, 60.0, 0.4));
    for deck in 0..2 {
        rig.does(DeskMove::Play { deck });
    }
    rig.does(DeskMove::Volume { deck: 1, at: 0.0 }).go(1.0);
    let (room, phones) = rig.heard(0.5);
    assert!(
        (room - 0.4).abs() < 0.01 && phones == 0.0,
        "{room} {phones}"
    );
    // Deck B alone, in the headphones only.
    rig.does(DeskMove::Phones { deck: 1 });
    rig.does(DeskMove::Volume { deck: 0, at: 0.0 }).go(0.5);
    let (room, phones) = rig.heard(0.2);
    assert!(
        room < 1e-3 && (phones - 0.4).abs() < 0.01,
        "{room} {phones}"
    );
    // Across: A shut, B open.
    rig.does(DeskMove::Volume { deck: 0, at: 1.0 });
    rig.does(DeskMove::Volume { deck: 1, at: 1.0 });
    rig.does(DeskMove::Crossfader { at: 1.0 });
    rig.does(DeskMove::Low { deck: 1, at: 0.0 });
    rig.does(DeskMove::Mid { deck: 1, at: 0.0 }).go(0.5);
    assert!(
        rig.heard(0.2).0 < 0.02,
        "220 Hz with LOW and MID out: {}",
        rig.heard(0.2).0
    );
    rig.does(DeskMove::Crossfader { at: 0.0 }).go(0.5);
    assert!((rig.heard(0.2).0 - 0.4).abs() < 0.01);
}

/// Deck B plays 5 kHz with the crossfader over on deck A; then it goes as
/// `moves` say (seconds from now, where to). When B was heard, in seconds from
/// now: each time from half as loud to half as loud, and how long the way up
/// from a tenth to nine tenths took.
fn cuts(rig: &mut Rig, moves: &[(f64, f32)]) -> Vec<(f64, f64, f64)> {
    let (start, first) = (rig.now(), rig.room.len());
    let mut left = moves;
    while rig.now() < start + moves.last().unwrap().0 + 0.05 {
        // A block hears what was done before it began.
        while let Some(((at, to), rest)) = left.split_first() {
            if start + at > rig.now() {
                break;
            }
            rig.at(start + at, DeskMove::Crossfader { at: *to });
            left = rest;
        }
        rig.block();
    }
    // The loudest over one swing of the tone.
    let loud: Vec<f32> = rig.room[first..]
        .windows(10)
        .map(|w| w.iter().fold(0.0, |m: f32, x| m.max(x.abs())) / 0.4)
        .collect();
    let secs = |n: usize| n as f64 / f64::from(SR);
    let (mut heard, mut n) = (Vec::new(), 0);
    while let Some(up) = loud[n..].iter().position(|l| *l > 0.5).map(|i| n + i) {
        let down = loud[up..].iter().position(|l| *l < 0.5);
        let down = down.map_or(loud.len(), |i| up + i);
        let low = loud[..up].iter().rposition(|l| *l < 0.1).unwrap_or(0);
        let high = loud[up..down].iter().position(|l| *l > 0.9);
        let high = high.map_or(f64::INFINITY, |i| secs(up + i - low));
        heard.push((secs(up), secs(down), high));
        n = down;
    }
    heard
}

fn ready_to_cut() -> Rig {
    let mut rig = Rig::with(&tone(5_000.0, 60.0, 0.4));
    rig.does(DeskMove::Play { deck: 1 });
    rig.does(DeskMove::Crossfader { at: 0.0 }).go(1.0);
    assert!(rig.heard(0.2).0 < 1e-3, "deck B is shut");
    rig
}

/// Daniel's own hand on their own FLX2, off the end and not fast
/// (`dub-controller/testdata/flx2-walk.txt`, 124.268 s). It took 23 ms to be
/// all there while there was a ramp.
#[test]
fn the_crossfader_cuts_in_however_slowly_it_is_moved() {
    let mut rig = ready_to_cut();
    #[rustfmt::skip]
    let hand = [
        (0.000, 0.0004), (0.002, 0.0035), (0.004, 0.0067), (0.005, 0.0098), (0.007, 0.0129),
        (0.009, 0.0161), (0.011, 0.0192), (0.012, 0.0223), (0.014, 0.0255), (0.017, 0.0317),
        (0.020, 0.0391), (0.023, 0.0464), (0.027, 0.0558), (0.031, 0.0683), (0.060, 0.2),
    ];
    let heard = cuts(&mut rig, &hand);
    println!("quick: {heard:?}");
    assert_eq!(heard.len(), 1);
    assert!(heard[0].2 < 0.003, "{} s to come up", heard[0].2);
    // Ten times as slow is as sharp.
    let mut rig = ready_to_cut();
    let slow = hand.map(|(at, to)| (at * 10.0, to));
    let heard = cuts(&mut rig, &slow);
    println!("slow: {heard:?}");
    assert_eq!(heard.len(), 1);
    assert!(heard[0].2 < 0.003, "{} s to come up", heard[0].2);
}

/// Open and shut again, wherever in a block it falls: the same distance from
/// the hand each time, and not swallowed when both fall into one.
#[test]
fn every_cut_is_heard_when_it_was_made() {
    for long in [0.0025, 0.012, 0.05] {
        let mut late = Vec::new();
        for i in 0..12 {
            let mut rig = ready_to_cut();
            let at = 0.01 + f64::from(i) * 0.000_31;
            let heard = cuts(&mut rig, &[(at, 0.5), (at + long, 0.0)]);
            assert_eq!(heard.len(), 1, "{long} s open, {at} s in");
            let (up, down, _) = heard[0];
            assert!(
                (down - up - long).abs() < 0.0008,
                "{} for {long}",
                down - up
            );
            late.push(up - at);
        }
        let (first, last) = late
            .iter()
            .fold((f64::MAX, 0.0_f64), |(a, b), l| (a.min(*l), b.max(*l)));
        println!(
            "{long} s open: {:.2} to {:.2} ms after the hand",
            first * 1e3,
            last * 1e3
        );
        assert!(last - first < 0.0004, "{first} to {last}");
        assert!(last < 0.012);
    }
}

/// The Mac's own speakers have one pair: the room's, mixed as ever. The
/// headphones have nowhere to go and are not heard in it.
#[test]
fn a_sound_card_with_one_pair_gets_the_room() {
    let evening = |card: usize| {
        let mut rig = Rig::with(&tone(220.0, 60.0, 0.5));
        rig.card = card;
        rig.does(DeskMove::Phones { deck: 1 });
        rig.does(DeskMove::Play { deck: 0 });
        rig.does(DeskMove::Play { deck: 1 }).go(1.0);
        rig.does(DeskMove::Volume { deck: 0, at: 0.5 }).go(0.5);
        rig.does(DeskMove::Low { deck: 1, at: 0.0 }).go(0.5);
        rig.does(DeskMove::Crossfader { at: 0.0 }).go(0.5);
        rig
    };
    let (own, macs) = (evening(4), evening(2));
    assert!(own.room.iter().any(|x| x.abs() > 0.1));
    assert!(own.phones.iter().any(|x| x.abs() > 0.1));
    assert_eq!(own.room, macs.room);
}

/// Room and headphones on whichever pairs of a bigger card they are wanted.
#[test]
fn the_mixer_goes_to_the_outputs_it_is_given() {
    let mut rig = Rig::with(&tone(440.0, 20.0, 0.4));
    rig.card = 6;
    rig.engine.set_stand_in_outs(DeskOuts {
        room: 4,
        phones: Some(0),
    });
    rig.does(DeskMove::Play { deck: 0 })
        .does(DeskMove::Volume { deck: 0, at: 1.0 })
        .go(1.0);
    let [phones, _, nothing, _, room, ..] = rig.peaks_now();
    assert!(phones < 1e-4, "{phones} in the headphones, nothing chosen");
    assert!(nothing == 0.0, "{nothing} on the pair in between");
    assert!((room - 0.4).abs() < 0.02, "{room} in the room");
    rig.does(DeskMove::Phones { deck: 0 }).go(0.5);
    let phones = rig.peaks_now()[0];
    assert!((phones - 0.4).abs() < 0.02, "{phones} in the headphones");
    // A pair the card has not got is no reason to go quiet.
    rig.engine.set_stand_in_outs(DeskOuts {
        room: 0,
        phones: Some(12),
    });
    let room = rig.peaks_now()[0];
    assert!((room - 0.4).abs() < 0.02, "{room} in the room");
}

/// Another wheel with its own steps: one turn is one turn.
#[test]
fn a_wheel_with_other_steps_turns_as_far() {
    for steps_per_turn in [300_u32, 2_880] {
        let mut rig = Rig::with(&tone(440.0, 20.0, 0.4));
        rig.does(DeskMove::Wheel {
            deck: 0,
            steps_per_turn,
        })
        .does(DeskMove::Touch {
            deck: 0,
            down: true,
        })
        .go(0.05);
        let from = rig.place(0);
        let blocks = 600;
        let mut said = 0;
        for block in 1..=blocks {
            let stands = steps_per_turn * block / blocks;
            #[allow(clippy::cast_possible_wrap)]
            let steps = (stands - said) as i32;
            said = stands;
            if steps > 0 {
                rig.does(DeskMove::Top { deck: 0, steps });
            }
            rig.block();
        }
        let turned = rig.go(0.3).place(0) - from;
        assert!(
            (turned - 1.8).abs() < 0.007,
            "{steps_per_turn} steps are {turned} s"
        );
    }
}

#[test]
fn thru_is_silent_and_not_the_control_signal() {
    use dub_engine::ControlMode;
    let mut rig = Rig::with(&tone(220.0, 10.0, 0.5));
    for deck in 0..2 {
        rig.does(DeskMove::Play { deck });
    }
    rig.handle
        .deck(0)
        .set_control_mode(ControlMode::Thru)
        .unwrap();
    rig.does(DeskMove::Volume { deck: 1, at: 0.0 }).go(1.0);
    assert!(rig.heard(0.5).0 < 1e-6, "{}", rig.heard(0.5).0);
}

/// The control record that is not there has an end like any other. The tune
/// must not notice: not where its position code runs out, nor where the code
/// comes round again.
fn plays_across(into: f64) {
    let mut rig = Rig::with_needles_at(into, &tone(55.0, 60.0, 0.3));
    rig.does(DeskMove::Play { deck: 0 }).go(1.0);
    let (mut last, mut worst) = (rig.place(0), 0.0_f64);
    for _ in 0..40 {
        rig.go(1.0);
        worst = worst.max((rig.place(0) - last - 1.0).abs());
        last = rig.place(0);
    }
    println!("from {into} s: worst second off by {:.2} ms", worst * 1e3);
    assert!(worst < 0.001, "{worst} s in one second");
}

#[test]
fn the_position_code_may_run_out() {
    // CV02's ends 712 s in; the needle goes down at 120.
    plays_across(572.0);
}

#[test]
fn the_position_code_may_come_round() {
    // 2^20 cycles of it: 1,048 s.
    plays_across(908.0);
}
