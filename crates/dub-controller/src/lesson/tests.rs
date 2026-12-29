use dub_engine::stand_in::{DeskMove, STEPS_PER_TURN};
use proptest::prelude::*;

use super::*;
use crate::flx2::{self, tests::walk};
use crate::{Map, Unit};

/// Play what was said to a lesson, and the quiet after each stretch.
struct Pupil {
    lesson: Lesson,
    at: f64,
}

impl Pupil {
    fn asked_for(part: Part) -> Self {
        Self {
            lesson: Lesson::new(part),
            at: 0.0,
        }
    }

    fn says(&mut self, message: [u8; 3]) -> &mut Self {
        self.lesson.hear(message, self.at);
        self
    }

    fn after(&mut self, secs: f64) -> &mut Self {
        let end = self.at + secs;
        while self.at < end {
            self.at += 0.01;
            self.lesson.time_is(self.at);
        }
        self
    }

    fn step(&self) -> usize {
        self.lesson.step()
    }

    fn learned(&self) -> Job {
        self.lesson.learned().expect("not over")
    }
}

fn hear_walk(lesson: &mut Lesson, from: f64, to: f64) {
    for (at, message) in walk() {
        if (from..to).contains(&at) {
            lesson.hear(message, at);
        }
    }
    let mut at = to;
    while at < to + 2.0 {
        lesson.time_is(at);
        at += 0.05;
    }
}

/// Daniel's FLX2 as if nobody knew it.
#[test]
fn a_real_wheel_is_learned_as_what_it_is() {
    let part = Part::on(0, Kind::Wheel);
    let mut lesson = Lesson::new(part);
    // A finger on top and off again.
    lesson.hear([0x90, 0x36, 127], 90.0);
    lesson.hear([0x90, 0x36, 0], 90.4);
    assert_eq!(lesson.step(), 1);
    hear_walk(&mut lesson, 101.11, 104.6);
    assert_eq!((lesson.step(), lesson.count()), (2, 408));
    hear_walk(&mut lesson, 112.0, 117.0);
    let Some(Job::Wheel {
        touch,
        top,
        rim,
        steps_per_turn,
    }) = lesson.learned()
    else {
        panic!("{lesson:?}");
    };
    let Some(Job::Wheel {
        touch: its_touch,
        top: its_top,
        rim: its_rim,
        ..
    }) = flx2::map().get(part)
    else {
        panic!("no wheel");
    };
    assert_eq!((touch, top, rim), (its_touch, its_top, its_rim));
    assert!(steps_per_turn.abs_diff(STEPS_PER_TURN) < 10);
}

#[test]
fn a_real_crossfader_is_learned_as_what_it_is() {
    // From the right to the left and back, so the left is the first end.
    let mut lesson = Lesson::new(Part::CROSSFADER);
    hear_walk(&mut lesson, 123.0, 125.0);
    assert_eq!(lesson.learned(), flx2::map().get(Part::CROSSFADER));
}

/// Pushed up a fader says more, on nearly all of them.
fn slide_to(pupil: &mut Pupil, control: u8, from: u8, to: u8) {
    let mut v = from;
    while v != to {
        v = if to > v { v + 1 } else { v - 1 };
        pupil.after(0.01).says([0xB2, control, v]);
    }
}

#[test]
fn a_volume_is_up_at_the_top() {
    let mut pupil = Pupil::asked_for(Part::on(1, Kind::Volume));
    slide_to(&mut pupil, 28, 90, 127);
    assert_eq!(pupil.step(), 1);
    slide_to(&mut pupil, 28, 127, 0);
    let on = Control::change(2, 28);
    assert_eq!(
        pupil.learned(),
        Job::Slide {
            on,
            fine: Fine::None,
            from: 0,
            to: FAR_END
        }
    );
}

#[test]
fn a_tempo_fader_is_slow_at_the_top_whatever_it_says_there() {
    for (top, bottom, from, to) in [(127, 0, FAR_END, 0), (0, 127, 0, FAR_END)] {
        let mut pupil = Pupil::asked_for(Part::on(0, Kind::Tempo));
        slide_to(&mut pupil, 9, 64, top);
        slide_to(&mut pupil, 9, top, bottom);
        let on = Control::change(2, 9);
        assert_eq!(
            pupil.learned(),
            Job::Slide {
                on,
                fine: Fine::None,
                from,
                to
            }
        );
    }
}

/// Asked for the top it is at already, a hand pulls it down and pushes it
/// back up.
#[test]
fn a_fader_that_is_there_already_is_moved_away_and_back() {
    let mut pupil = Pupil::asked_for(Part::on(0, Kind::Volume));
    slide_to(&mut pupil, 28, 127, 80);
    assert_eq!(pupil.step(), 0);
    slide_to(&mut pupil, 28, 80, 127);
    assert_eq!(pupil.step(), 1);
}

#[test]
fn a_worn_fader_has_its_own_ends() {
    let mut pupil = Pupil::asked_for(Part::on(0, Kind::Volume));
    slide_to(&mut pupil, 28, 60, 122);
    assert_eq!(pupil.step(), 0, "it may go on");
    pupil.after(0.5);
    assert_eq!(pupil.step(), 1);
    slide_to(&mut pupil, 28, 122, 4);
    pupil.after(0.5);
    let Job::Slide { from, to, .. } = pupil.learned() else {
        panic!("no fader");
    };
    assert_eq!((from >> 7, to >> 7), (4, 122));
}

#[test]
fn the_one_that_moves_is_meant_and_not_the_one_that_trembles() {
    let mut pupil = Pupil::asked_for(Part::on(0, Kind::High));
    let mut v = 64_u8;
    for n in 0..200_u8 {
        pupil.after(0.01).says([0xB0, 3, 80 + n % 2]);
        v = if n < 64 {
            v - 1
        } else {
            v.saturating_add(1).min(127)
        };
        pupil.says([0xB0, 4, v]);
        // A button in between is no knob.
        pupil.says([0xB0, 90, if n % 2 == 0 { 127 } else { 0 }]);
    }
    let Job::Slide { on, from, to, .. } = pupil.learned() else {
        panic!("no knob");
    };
    assert_eq!((on, from, to), (Control::change(0, 4), 0, FAR_END));
}

#[test]
fn a_button_is_learned_when_it_comes_up_again() {
    let mut pupil = Pupil::asked_for(Part::on(0, Kind::Play));
    pupil.says([0x90, 11, 0]).says([0x95, 12, 100]);
    assert!(pupil.lesson.is_held());
    pupil.after(1.0).says([0x90, 3, 0]);
    assert_eq!(pupil.lesson.learned(), None);
    pupil.says([0x85, 12, 0]);
    let on = Control::note(5, 12);
    assert_eq!(pupil.learned(), Job::Press { on, stays: false });
}

#[test]
fn a_button_that_does_not_come_up_stays_on() {
    let mut pupil = Pupil::asked_for(Part::on(0, Kind::Cue));
    pupil.says([0xB0, 12, 127]).after(4.1);
    let on = Control::change(0, 12);
    assert_eq!(pupil.learned(), Job::Press { on, stays: true });
}

#[test]
fn a_touch_without_a_turn_is_no_turn() {
    let mut pupil = Pupil::asked_for(Part::on(0, Kind::Wheel));
    pupil.says([0x90, 7, 127]).after(0.2).says([0x90, 7, 0]);
    pupil
        .says([0x90, 7, 127])
        .says([0xB0, 8, 65])
        .says([0x90, 7, 0]);
    pupil.after(1.5);
    assert_eq!((pupil.step(), pupil.lesson.count()), (1, 1));
}

/// What a wheel does that nobody here has ever seen.
#[derive(Debug, Clone)]
struct Made {
    touch: Option<u8>,
    top: u8,
    rim: u8,
    code: TurnCode,
    reversed: bool,
    per_turn: u32,
    /// Steps it says at a time, turned steadily.
    at_once: u8,
    /// How often the hand lets go to take hold again.
    holds: u32,
    stood_at: u8,
}

impl Made {
    fn word(&mut self, steps: i32) -> u8 {
        let steps = if self.reversed { -steps } else { steps };
        let byte = |v: i32| u8::try_from(v.rem_euclid(128)).unwrap();
        match self.code {
            TurnCode::Middle => byte(64 + steps),
            TurnCode::Twos | TurnCode::NearZero => byte(steps),
            TurnCode::Sign => byte(if steps < 0 { 64 - steps } else { steps }),
            TurnCode::Place => {
                self.stood_at = byte(i32::from(self.stood_at) + steps);
                self.stood_at
            }
        }
    }

    fn touches(&self, down: bool) -> Option<[u8; 3]> {
        self.touch.map(|n| [0x93, n, u8::from(down) * 127])
    }
}

fn made() -> impl Strategy<Value = Made> {
    let code = prop_oneof![
        Just(TurnCode::Middle),
        Just(TurnCode::Twos),
        Just(TurnCode::Sign),
        Just(TurnCode::Place),
    ];
    (
        proptest::option::of(0_u8..128),
        0_u8..60,
        0_u8..60,
        code,
        any::<bool>(),
        128_u32..4_096,
        1_u8..12,
        1_u32..4,
        0_u8..128,
    )
        .prop_map(
            |(touch, top, rim, code, reversed, per_turn, at_once, holds, stood_at)| Made {
                touch,
                top,
                rim,
                code,
                // A sign bit that counts backwards says what a wheel around
                // the middle says going on, and nobody makes one.
                reversed: reversed && code != TurnCode::Sign,
                per_turn,
                at_once,
                holds,
                stood_at,
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(400))]

    /// Whatever its numbers, one turn of the hand is one turn of the record.
    #[test]
    fn a_turn_of_any_wheel_is_one_turn(made in made()) {
        let mut made = made;
        let part = Part::on(1, Kind::Wheel);
        let mut pupil = Pupil::asked_for(part);
        if let (Some(down), Some(up)) = (made.touches(true), made.touches(false)) {
            pupil.says(down).after(0.2).says(up).after(0.3);
        } else {
            pupil.lesson.has_none();
        }
        // Once round, in a few holds.
        let mut left = made.per_turn;
        for hold in (1..=made.holds).rev() {
            if let Some(down) = made.touches(true) {
                pupil.says(down);
            }
            if made.code == TurnCode::Place {
                // The place it stood at is known from the first word on.
                let word = made.word(0);
                pupil.says([0xB3, made.top, word]);
            }
            let mut here = left / hold;
            left -= here;
            while here > 0 {
                let n = here.min(u32::from(made.at_once));
                here -= n;
                let word = made.word(i32::try_from(n).unwrap());
                pupil.after(0.004).says([0xB3, made.top, word]);
            }
            if let Some(up) = made.touches(false) {
                pupil.says(up);
            }
            pupil.after(0.4);
        }
        pupil.after(1.2);
        if made.touch.is_some() {
            prop_assert_eq!(pupil.step(), 2, "{:?}", pupil.lesson);
            for _ in 0..6 {
                let word = made.word(1);
                pupil.after(0.01).says([0xB3, made.rim, word]);
            }
            pupil.after(0.5);
        }
        let Job::Wheel { steps_per_turn, .. } = pupil.learned() else {
            panic!("no wheel");
        };
        prop_assert_eq!(steps_per_turn, made.per_turn);

        // And then it plays: forwards is forwards, back is back.
        let mut map = Map::default();
        map.set(part, pupil.learned());
        let mut unit = Unit::new("Some controller");
        unit.set_map(map);
        if let Some(down) = made.touches(true) {
            unit.hear(down, 0.0);
        }
        let word = made.word(0);
        unit.hear([0xB3, made.top, word], 0.0);
        for steps in [5, -3, 1, -1] {
            let word = made.word(steps);
            let heard = unit.hear([0xB3, made.top, word], 0.0);
            let is = match heard {
                Some(DeskMove::Top { deck: 1, steps } | DeskMove::Rim { deck: 1, steps }) => steps,
                other => panic!("{other:?}"),
            };
            prop_assert_eq!(is, steps);
        }
    }

    /// Any fader, in one half or two, either way up, from where it stood.
    #[test]
    fn any_fader_goes_from_end_to_end(
        number in 0_u8..32,
        fine in prop_oneof![Just(Fine::None), Just(Fine::After), Just(Fine::Before)],
        down_is_more in any::<bool>(),
        // One that is a hair off its end is pulled away first, by the app's
        // word for it.
        stood in 0.25_f64..0.75,
        speed in 0.01_f64..0.08,
    ) {
        let part = Part::on(0, Kind::Tempo);
        let mut pupil = Pupil::asked_for(part);
        // 0 at the top, 1 at the bottom, as the record's speed has it.
        let words = |place: f64| {
            let place = if down_is_more { place } else { 1.0 - place };
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let raw = (place * f64::from(FAR_END)).round() as u16;
            let half = |v: u16| u8::try_from(v & 127).unwrap();
            let coarse = [0xB0, number, half(raw >> 7)];
            let finer = [0xB0, number + 32, half(raw)];
            match fine {
                Fine::None => vec![coarse],
                Fine::After => vec![coarse, finer],
                Fine::Before => vec![finer, coarse],
            }
        };
        let mut place = stood;
        for end in [0.0, 1.0] {
            while place != end {
                place = if end > place { (place + speed).min(1.0) } else { (place - speed).max(0.0) };
                for word in words(place) {
                    pupil.says(word);
                }
                pupil.after(0.01);
            }
            pupil.after(0.6);
        }
        let mut map = Map::default();
        map.set(part, pupil.learned());
        let mut unit = Unit::new("Some controller");
        unit.set_map(map);
        for place in [0.0, 0.25, 0.8, 1.0] {
            let mut at = None;
            for word in words(place) {
                at = unit.hear(word, 0.0).or(at);
            }
            let Some(DeskMove::Tempo { deck: 0, at }) = at else {
                panic!("{at:?}");
            };
            prop_assert!((f64::from(at) - place).abs() < 0.01, "{} for {}", at, place);
        }
    }

    /// No controller and no hand can make it fall over.
    #[test]
    fn a_lesson_takes_anything(
        part in 0_usize..21,
        said in proptest::collection::vec((any::<[u8; 3]>(), 0.0_f64..0.7), 0..300),
    ) {
        let part = Part::all().nth(part).unwrap();
        let mut pupil = Pupil::asked_for(part);
        for (n, (message, wait)) in said.into_iter().enumerate() {
            pupil.says(message);
            pupil.lesson.time_is(pupil.at + wait);
            pupil.at += wait;
            if n % 50 == 49 {
                pupil.lesson.has_none();
            }
        }
        if let Some(job) = pupil.lesson.learned() {
            prop_assert!(job.suits(part.kind));
        }
    }
}
