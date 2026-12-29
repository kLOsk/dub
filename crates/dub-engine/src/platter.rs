//! A turntable that is not there: a jog wheel, a PLAY button and a tempo
//! fader turn it, and what comes out is the signal of a control record.
//!
//! The deck under it decodes that signal as it would a cartridge's, so a
//! controller plays Dub through the same path a record does, and a test
//! that drives one tests the other.
//!
//! What moves the record, in order: a hand on top of the wheel; a wheel let
//! go spinning, for as long as it spins (a backspin); the motor, which takes
//! it back the way a slipmat does. The rim leans on the motor, as a finger
//! on the side of a platter.
//!
//! Real-time safe: nothing here allocates.

use dub_timecode::signal::Generator;
use dub_timecode::Format;

use crate::jog::{Jog, MOST_LINES, STEPS_PER_TURN};

/// Seconds of record in one turn, of the wheel as of the record.
const TURN_SECS: f64 = 1.8;

/// The tempo fader's reach, a Technics'.
pub(crate) const TEMPO_REACH: f64 = 0.08;

/// How fast the motor changes the record's speed, per second: coming up on
/// PLAY, stopping on it, and catching a record that was let go. A real
/// slipmat is two or three times slower to catch it; at that a controller
/// feels like a record on ice.
const START: f64 = 50.0;
const STOP: f64 = 25.0;
const CATCH: f64 = 16.0;

/// How fast a hand coming down takes the record over, as a time constant.
const GRAB_SECS: f64 = 0.006;

/// A wheel let go keeps the record as long as it spins this fast, and this
/// far from what the motor wants.
const SPINNING: f64 = 0.6;

/// How much of the rim's turn reaches the record: with the motor on, a
/// quarter turn is 45 ms, a nudge; with it off, a fine way to a beat.
const RIM_RUNNING: f64 = 0.1;
const RIM_STOPPED: f64 = 0.25;

/// The signal is worked out this many frames at a time, the decoder's own.
const CHUNK: usize = 64;

/// The needle's level, and the speed from which it has all of it. A real
/// cartridge fades with the speed; this one keeps a slow drag readable.
const LEVEL: f64 = 0.35;
const FULL_LEVEL_SPEED: f64 = 0.12;
/// How deep the record's position code is cut.
const CODE_DEPTH: f32 = 0.15;
/// Where the needle goes down, in cycles of the 1 kHz carrier: two minutes
/// in, so there is record on both sides of it.
const NEEDLE_DOWN: i64 = 120_000;
/// Slower than this is standing still.
const STILL: f64 = 1e-4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Moved {
    Motor,
    Hand,
    /// By its own weight, after the hand.
    LetGo,
}

/// How far the wheels have been heard, on the caller's clock, and how far
/// back they are read for it ([`crate::jog::look_back`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Heard {
    pub(crate) until: f64,
    pub(crate) back: f64,
}

/// A wheel and how far of its way the record has been given.
struct Wheel {
    jog: Jog,
    given: f64,
    /// Steps from one line the [`Jog`] knows to the next, and seconds of
    /// record.
    per_line: i32,
    line_secs: f64,
    /// How many steps past the last line the wheel stands.
    past: i32,
}

impl Wheel {
    fn new(steps_per_turn: u32) -> Self {
        let per_line = steps_per_turn.div_ceil(MOST_LINES).max(1);
        let line_secs = TURN_SECS * f64::from(per_line) / f64::from(steps_per_turn.max(1));
        let jog = Jog::new(steps_per_turn / per_line);
        Self {
            given: jog.place(0.0, 0.0, 0.0) * line_secs,
            jog,
            #[allow(clippy::cast_possible_wrap)] // A turn is not two billion steps.
            per_line: per_line as i32,
            line_secs,
            past: 0,
        }
    }

    /// A line is a place on the wheel, so going back over it is going over
    /// the same one: what is counted is where the wheel stands, not how many
    /// steps have come in since.
    fn turned(&mut self, at: f64, steps: i32) {
        let stands = self.past.saturating_add(steps);
        self.past = stands.rem_euclid(self.per_line);
        let lines = stands.div_euclid(self.per_line);
        if lines != 0 {
            self.jog.turned(at, lines);
        }
    }

    /// The speed that brings the record to where the wheel is at `t`. From
    /// where it was brought, not from where the wheel is now seen to have
    /// been: that changes with every step, and left out it added up to 2 ms
    /// a stroke.
    fn speed_to(&mut self, t: f64, dt: f64, heard: Heard) -> f64 {
        let place = self.jog.place(t, heard.until, heard.back) * self.line_secs;
        let speed = (place - self.given) / dt;
        self.given = place;
        speed
    }
}

pub(crate) struct Platter {
    top: Wheel,
    rim: Wheel,
    steps_per_turn: u32,
    touched: bool,
    by: Moved,
    motor_on: bool,
    /// The speed the tempo fader asks for.
    tempo: f64,
    /// How fast the motor may change the speed now.
    pull: f64,
    /// The record's speed without the rim, and with it, as it was put out.
    speed: f64,
    out: f64,
    /// What is left of the speed the record had when the hand came down.
    carry: f64,
    signal: Generator,
}

impl Platter {
    /// Allocates; build it before the audio thread has it.
    pub(crate) fn new(sample_rate: f32) -> Self {
        let mut signal = Generator::new(Format::SeratoCv02, sample_rate);
        signal.enable_absolute(Format::SeratoCv02, CODE_DEPTH);
        signal.skip_cycles(NEEDLE_DOWN);
        Self {
            top: Wheel::new(STEPS_PER_TURN),
            rim: Wheel::new(STEPS_PER_TURN),
            steps_per_turn: STEPS_PER_TURN,
            touched: false,
            by: Moved::Motor,
            motor_on: false,
            tempo: 1.0,
            pull: CATCH,
            speed: 0.0,
            out: 0.0,
            carry: 0.0,
            signal,
        }
    }

    /// Put the needle down `secs` further into the record.
    pub(crate) fn skip(&mut self, secs: f64) {
        #[allow(clippy::cast_possible_truncation)]
        let cycles = (secs * f64::from(Format::SeratoCv02.carrier_hz())) as i64;
        self.signal.skip_cycles(cycles);
    }

    /// Where the needle is, in seconds of record since it went down.
    pub(crate) fn needle_secs(&self) -> f64 {
        #[allow(clippy::cast_precision_loss)]
        let cycles = (self.signal.absolute_position().unwrap_or(0) - NEEDLE_DOWN) as f64;
        (cycles + self.signal.phase() / std::f64::consts::TAU)
            / f64::from(Format::SeratoCv02.carrier_hz())
    }

    pub(crate) fn is_running(&self) -> bool {
        self.motor_on
    }

    pub(crate) fn run(&mut self, on: bool) {
        if self.motor_on != on {
            self.pull = if on { START } else { STOP };
        }
        self.motor_on = on;
    }

    /// Stop dead, needle and all: the deck is about to jump.
    pub(crate) fn halt(&mut self) {
        self.motor_on = false;
        self.speed = 0.0;
        self.out = 0.0;
        self.carry = 0.0;
        if self.by == Moved::LetGo {
            self.by = Moved::Motor;
        }
    }

    /// Another record on it, `tempo` fast and turning already if it is `on`:
    /// a motor would take a moment that the copy of a running deck has not
    /// got. The fader has the tempo back with its next move.
    pub(crate) fn go_like(&mut self, on: bool, tempo: f64) {
        self.halt();
        self.tempo = tempo;
        self.motor_on = on;
        if on && self.by == Moved::Motor {
            self.speed = tempo;
            self.out = tempo;
            self.pull = CATCH;
        }
    }

    pub(crate) fn is_held(&self) -> bool {
        self.touched
    }

    /// `at` is 0 with the fader at the top, which is slow, to 1.
    pub(crate) fn set_tempo(&mut self, at: f64) {
        // The middle has to be the middle: a hair to either side is none.
        let off = (at.clamp(0.0, 1.0) - 0.5) * 2.0;
        let off = if off.abs() < 0.008 { 0.0 } else { off };
        self.tempo = 1.0 + off * TEMPO_REACH;
    }

    /// The speed the fader asks for, whether the motor runs or not.
    pub(crate) fn tempo(&self) -> f64 {
        self.tempo
    }

    pub(crate) fn touch(&mut self, on: bool) {
        self.touched = on;
    }

    /// Another wheel turns it, with this many steps to a turn.
    pub(crate) fn set_steps_per_turn(&mut self, steps: u32) {
        if steps == 0 || steps == self.steps_per_turn {
            return;
        }
        self.steps_per_turn = steps;
        self.top = Wheel::new(steps);
        self.rim = Wheel::new(steps);
    }

    /// `steps` as a part of a whole turn.
    pub(crate) fn turns(&self, steps: i32) -> f64 {
        f64::from(steps) / f64::from(self.steps_per_turn)
    }

    /// How much further back than a wheel looked at every millisecond this
    /// one has to be read ([`Jog::late`]).
    pub(crate) fn late(&self) -> f64 {
        self.top.jog.late().max(self.rim.jog.late())
    }

    pub(crate) fn turn_top(&mut self, at: f64, steps: i32) {
        self.top.turned(at, steps);
    }

    pub(crate) fn turn_rim(&mut self, at: f64, steps: i32) {
        self.rim.turned(at, steps);
    }

    /// The record's signal for the next `into.len() / 2` frames, from
    /// `from` on.
    pub(crate) fn render(&mut self, from: f64, heard: Heard, sample_rate: f64, into: &mut [f32]) {
        let mut t = from;
        for chunk in into.chunks_mut(CHUNK * 2) {
            #[allow(clippy::cast_precision_loss)]
            let frames = (chunk.len() / 2) as f64;
            let dt = frames / sample_rate;
            let from = self.out;
            self.out = self.step(t, dt, heard);
            self.put_out(from, chunk, frames);
            t += dt;
        }
    }

    /// The record's speed over the next `dt`.
    fn step(&mut self, t: f64, dt: f64, heard: Heard) -> f64 {
        let wheel = self.top.speed_to(t + dt, dt, heard);
        let rim = self.rim.speed_to(t + dt, dt, heard);
        let motor = if self.motor_on { self.tempo } else { 0.0 };

        if self.touched {
            if self.by != Moved::Hand {
                self.carry = self.speed - wheel;
                self.by = Moved::Hand;
            }
        } else if self.by != Moved::Motor {
            self.by = Moved::LetGo;
            if wheel.abs() < SPINNING || (wheel - motor).abs() < SPINNING {
                self.by = Moved::Motor;
                self.pull = CATCH;
            }
        }

        if self.by == Moved::Motor {
            let most = self.pull * dt;
            self.speed += (motor - self.speed).clamp(-most, most);
            if (motor - self.speed).abs() < 1e-9 {
                self.pull = CATCH;
            }
            let lean = if self.motor_on {
                RIM_RUNNING
            } else {
                RIM_STOPPED
            };
            return self.speed + lean * rim;
        }
        // Under the hand the record is the wheel, place for place, once the
        // speed it came with is gone.
        self.carry *= (-dt / GRAB_SECS).exp();
        self.speed = wheel + self.carry;
        self.speed
    }

    /// `chunk` of the record passing at `from`, changing to the speed now.
    fn put_out(&mut self, from: f64, chunk: &mut [f32], frames: f64) {
        if from.abs() < STILL && self.out.abs() < STILL {
            chunk.fill(0.0);
            return;
        }
        let step = (self.out - from) / frames;
        let mut speed = from;
        for frame in chunk.chunks_exact_mut(2) {
            speed += step;
            #[allow(clippy::cast_possible_truncation)]
            let level = (LEVEL * (speed.abs() / FULL_LEVEL_SPEED).min(1.0)) as f32;
            self.signal.render(frame, speed, level);
        }
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::float_cmp
)]
mod tests {
    use super::*;
    use crate::jog::tests::steps_of;

    const SR: f64 = 48_000.0;
    const BLOCK: usize = 128;

    /// Runs a platter and keeps the record's place, block by block.
    struct Run {
        platter: Platter,
        t: f64,
        place: f64,
        path: Vec<(f64, f64, f64)>,
        /// Read a wheel further back that is looked at rarely, as the
        /// stand-in does.
        back_off: bool,
    }

    impl Run {
        #[allow(clippy::cast_possible_truncation)]
        fn new() -> Self {
            Self {
                platter: Platter::new(SR as f32),
                t: 0.0,
                place: 0.0,
                path: Vec::new(),
                back_off: false,
            }
        }

        /// `secs` on, with the top or the rim turned as `said` has it.
        fn on(&mut self, secs: f64, said: &[(f64, i32)], rim: bool) -> &mut Self {
            let (start, mut buf) = (self.t, [0.0_f32; BLOCK * 2]);
            let mut said = said.iter().peekable();
            while self.t < start + secs {
                while let Some(&&(at, n)) = said.peek() {
                    if start + at > self.t {
                        break;
                    }
                    if rim {
                        self.platter.turn_rim(start + at, n);
                    } else {
                        self.platter.turn_top(start + at, n);
                    }
                    said.next();
                }
                let from = self.platter.signal.absolute_position().unwrap();
                let phase = self.platter.signal.phase();
                let heard = Heard {
                    until: self.t,
                    back: crate::jog::LOOK_BACK_SECS
                        + if self.back_off {
                            self.platter.late()
                        } else {
                            0.0
                        },
                };
                self.platter.render(self.t, heard, SR, &mut buf);
                let cycles = (self.platter.signal.absolute_position().unwrap() - from) as f64
                    + (self.platter.signal.phase() - phase) / std::f64::consts::TAU;
                let dt = BLOCK as f64 / SR;
                self.t += dt;
                self.place += cycles / 1000.0;
                self.path.push((self.t, self.place, cycles / 1000.0 / dt));
            }
            self
        }

        fn speed(&self) -> f64 {
            self.path.last().unwrap().2
        }
    }

    #[test]
    fn play_brings_it_up_and_stops_it() {
        let mut run = Run::new();
        run.on(0.1, &[], false);
        assert_eq!(run.place, 0.0, "turned by itself");
        run.platter.run(true);
        run.on(1.0, &[], false);
        assert!((run.speed() - 1.0).abs() < 1e-3, "at {}", run.speed());
        assert!(
            (run.place - 0.99).abs() < 0.005,
            "came up late: {}",
            run.place
        );
        run.platter.run(false);
        run.on(0.1, &[], false);
        assert_eq!(run.speed(), 0.0);
        assert!((run.place - 1.01).abs() < 0.01, "ran on to {}", run.place);
    }

    #[test]
    fn the_fader_is_a_technics() {
        for (at, speed) in [
            (0.0, 0.92),
            (0.5, 1.0),
            (0.503, 1.0),
            (1.0, 1.08),
            (0.75, 1.04),
        ] {
            let mut run = Run::new();
            run.platter.set_tempo(at);
            run.platter.run(true);
            run.on(0.5, &[], false);
            assert!((run.speed() - speed).abs() < 1e-3, "{at}: {}", run.speed());
        }
    }

    #[test]
    fn a_hand_on_top_holds_the_record_and_lets_it_go() {
        let mut run = Run::new();
        run.platter.run(true);
        run.on(1.0, &[], false);
        run.platter.touch(true);
        let from = run.place;
        run.on(0.5, &[], false);
        assert!(run.speed().abs() < 1e-3, "slipped at {}", run.speed());
        assert!(run.place - from < 0.010, "slid {} s on", run.place - from);
        run.platter.touch(false);
        run.on(0.2, &[], false);
        assert!((run.speed() - 1.0).abs() < 1e-3, "not picked up");
    }

    #[test]
    fn under_the_hand_the_record_is_the_wheel() {
        let mut run = Run::new();
        run.platter.touch(true);
        run.on(0.1, &[], false);
        let from = run.place;
        let hand = |t: f64| 0.3 * (1.0 - (std::f64::consts::TAU * 1.5 * t).cos());
        run.on(40.0, &steps_of(hand, 40.0), false);
        run.on(0.2, &[], false);
        let off = run.place - from - (hand(40.0) - hand(0.0));
        assert!(off.abs() < 0.006, "{off} s off after sixty strokes");
        let most = run.path.iter().map(|p| p.2.abs()).fold(0.0, f64::max);
        assert!(
            (2.7..3.0).contains(&most),
            "peak speed {most}, the hand's is 2.83"
        );
    }

    #[test]
    fn a_backspin_lasts_as_long_as_the_wheel_spins() {
        let mut run = Run::new();
        run.platter.run(true);
        run.on(1.0, &[], false);
        run.platter.touch(true);
        // Thrown back at four times the speed, and slowing down by itself.
        let spin = |t: f64| 20.0 - 4.0 * 0.35 * (1.0 - (-t / 0.35).exp());
        let said = steps_of(spin, 1.5);
        let (hand, own): (Vec<_>, Vec<_>) = said.into_iter().partition(|s| s.0 < 0.08);
        run.on(0.08, &hand, false);
        run.platter.touch(false);
        let own: Vec<_> = own.iter().map(|s| (s.0 - 0.08, s.1)).collect();
        run.on(0.3, &own, false);
        assert!(run.speed() < -0.9, "caught too soon: {}", run.speed());
        run.on(1.2, &[], false);
        assert!((run.speed() - 1.0).abs() < 1e-3, "never caught");
    }

    /// What a wheel with `per_turn` steps says while a hand moves a record
    /// along `hand`, looked at every `ms` milliseconds.
    fn said_by(per_turn: u32, ms: u32, hand: impl Fn(f64) -> f64, secs: f64) -> Vec<(f64, i32)> {
        let step = TURN_SECS / f64::from(per_turn);
        let mut stood = (hand(0.0) / step).floor();
        let mut said = Vec::new();
        for look in 0..=(secs * 1000.0) as u32 / ms {
            let t = f64::from(look * ms) / 1000.0;
            let stands = (hand(t) / step).floor();
            if stands != stood {
                said.push((t, (stands - stood) as i32));
            }
            stood = stands;
        }
        said
    }

    /// From a wheel that says "a bit" to one that says it four thousand times
    /// a turn, and one that is looked at a hundred times a second.
    #[test]
    fn a_turn_of_any_wheel_is_a_turn_of_the_record() {
        let hand = |t: f64| 0.3 * (1.0 - (std::f64::consts::TAU * 1.5 * t).cos()) + 0.2 * t;
        for (per_turn, ms) in [
            (128, 1),
            (415, 1),
            (720, 4),
            (720, 10),
            (2_048, 2),
            (4_096, 10),
        ] {
            // Closer than one of its steps no wheel knows.
            let most_off = f64::max(0.006, TURN_SECS / f64::from(per_turn));
            let mut run = Run::new();
            run.platter.set_steps_per_turn(per_turn);
            run.platter.touch(true);
            run.on(0.1, &[], false);
            let from = run.place;
            run.back_off = true;
            run.on(20.2, &said_by(per_turn, ms, hand, 20.0), false);
            let off = run.place - from - (hand(20.0) - hand(0.0));
            assert!(
                off.abs() < most_off,
                "{per_turn} steps, every {ms} ms: {off} s off"
            );
            let most = run.path.iter().map(|p| p.2.abs()).fold(0.0, f64::max);
            println!("{per_turn} steps, every {ms} ms: {off:.4} s off, peak {most:.2}");
            // The hand's is 3.03, and the wheel is read over some
            // milliseconds with a step too many at each end. Between two
            // looks its place is a guess, the longer the rougher.
            let reach = (0.009 * 415.0 / f64::from(per_turn)).clamp(0.009, 0.024);
            let coarse = 2.0 * TURN_SECS / f64::from(per_turn) / reach + 0.02 * f64::from(ms);
            assert!(
                (2.8..3.1 + coarse).contains(&most),
                "{per_turn} steps, every {ms} ms: peak speed {most}"
            );
        }
    }

    #[test]
    fn a_line_is_the_same_one_going_back_over_it() {
        let mut wheel = Wheel::new(4_096);
        assert_eq!(wheel.per_line, 6);
        // Trembling on one line for a while moves nothing.
        for n in 0..200 {
            wheel.turned(1.0 + f64::from(n) * 0.002, if n % 2 == 0 { 1 } else { -1 });
        }
        assert_eq!(wheel.past, 0);
        assert!(wheel.jog.place(2.0, 2.0, 0.009).abs() < 1.0);
    }

    #[test]
    fn the_rim_nudges_and_lets_the_tempo_be() {
        let mut run = Run::new();
        run.platter.run(true);
        run.on(1.0, &[], false);
        let from = run.place;
        let quarter = steps_of(|t| 0.45 * (t / 0.5).min(1.0), 0.6);
        run.on(1.0, &quarter, true);
        let gained = run.place - from - 1.0;
        assert!(
            (0.040..0.050).contains(&gained),
            "a quarter turn is {gained} s"
        );
        assert!((run.speed() - 1.0).abs() < 1e-3);
    }

    #[test]
    fn halted_is_silent_at_once() {
        let mut run = Run::new();
        run.platter.run(true);
        run.on(0.5, &[], false);
        run.platter.halt();
        let at = run.place;
        run.on(0.1, &[], false);
        assert_eq!(run.place, at);
    }
}
