//! The DDJ-FLX2. Every message here was read off a real one, control by
//! control: `docs/investigations/DDJ-FLX2.md`.
//!
//! Its parts are a [`Map`] like any controller's, and can be moved like any
//! controller's. What it has beyond a rig's parts (SEARCH and the way back to
//! the start with SHIFT, the master in the headphones, two levels) is only
//! its own and stays where it is.

use dub_engine::stand_in::{DeskMove, STEPS_PER_TURN};

use crate::map::{Control, Fine, Job, Kind, Map, Part, Turn, TurnCode, FAR_END, FINE};

/// Its name, as macOS has it for both its MIDI and its sound card.
pub const NAME: &str = "DDJ-FLX2";

/// The middle of the unit: crossfader, filters, master and phones.
const MIDDLE: u8 = 6;

const PLAY: u8 = 0x0B;
const CUE: u8 = 0x0C;
const TOUCH: u8 = 0x36;
const PHONES: u8 = 0x54;
const PHONES_MASTER: u8 = 0x63;
/// With SHIFT held it says other things: CUE, and a hand on the wheel.
const SHIFT_CUE: u8 = 0x48;
const SHIFT_TOUCH: u8 = 0x67;

const TEMPO: u8 = 0x00;
const HIGH: u8 = 0x07;
const MID: u8 = 0x0B;
const LOW: u8 = 0x0F;
const VOLUME: u8 = 0x13;
const RIM: u8 = 0x21;
const TOP: u8 = 0x22;
/// The top of the wheel with SHIFT held: SEARCH, as it is printed.
const SEARCH: u8 = 0x29;
const FILTER_A: u8 = 0x17;
const FILTER_B: u8 = 0x18;
const CROSSFADER: u8 = 0x1F;
/// The master's and the headphones' level. They work the sound card itself.
const LEVELS: [u8; 2] = [0x08, 0x0D];

/// Whether the device called `name` is one.
#[must_use]
pub fn is(name: &str) -> bool {
    name.contains(NAME)
}

/// Its parts, as they are printed on it.
#[must_use]
pub fn map() -> Map {
    let press = |channel, number| Job::Press {
        on: Control::note(channel, number),
        stays: false,
    };
    let slide = |channel, number| Job::Slide {
        on: Control::change(channel, number),
        fine: Fine::After,
        from: 0,
        to: FAR_END,
    };
    let mut map = Map::default();
    for (deck, channel, filter) in [(0, 0, FILTER_A), (1, 1, FILTER_B)] {
        let turn = |number| Turn {
            on: Control::change(channel, number),
            code: TurnCode::Middle,
            reversed: false,
        };
        let wheel = Job::Wheel {
            touch: Some(Control::note(channel, TOUCH)),
            top: Some(turn(TOP)),
            rim: Some(turn(RIM)),
            steps_per_turn: STEPS_PER_TURN,
        };
        for (kind, job) in [
            (Kind::Wheel, wheel),
            (Kind::Play, press(channel, PLAY)),
            (Kind::Cue, press(channel, CUE)),
            (Kind::Phones, press(channel, PHONES)),
            (Kind::Tempo, slide(channel, TEMPO)),
            (Kind::High, slide(channel, HIGH)),
            (Kind::Mid, slide(channel, MID)),
            (Kind::Low, slide(channel, LOW)),
            (Kind::Volume, slide(channel, VOLUME)),
            (Kind::Filter, slide(MIDDLE, filter)),
        ] {
            map.set(Part::on(deck, kind), job);
        }
    }
    map.set(Part::CROSSFADER, slide(MIDDLE, CROSSFADER));
    map
}

/// Whether a message is one of what only it has.
pub(crate) fn is_an_extra(message: [u8; 3]) -> bool {
    let [status, number, _] = message;
    match (status & 0xF0, status & 0x0F) {
        (0x80 | 0x90, 0 | 1) => [SHIFT_CUE, SHIFT_TOUCH].contains(&number),
        (0x80 | 0x90, MIDDLE) => number == PHONES_MASTER,
        (0xB0, 0 | 1) => number == SEARCH,
        (0xB0, MIDDLE) => LEVELS.contains(&(number % FINE)),
        _ => false,
    }
}

/// What such a message does. A hand on the wheel with SHIFT does nothing, and
/// neither do the levels.
pub(crate) fn extra(message: [u8; 3]) -> Option<DeskMove> {
    let [status, number, value] = message;
    if !is_an_extra(message) {
        return None;
    }
    let deck = usize::from(status & 0x0F);
    if status & 0xF0 == 0xB0 {
        return (number == SEARCH).then(|| DeskMove::Search {
            deck,
            steps: TurnCode::Middle.steps(value, None),
        });
    }
    match number {
        _ if !crate::unit::is_down(message) => None,
        SHIFT_CUE => Some(DeskMove::ToStart { deck }),
        PHONES_MASTER => Some(DeskMove::PhonesMaster),
        _ => None,
    }
}

/// The message for the light under its MASTER button.
pub(crate) fn master_light(on: bool) -> [u8; 3] {
    [0x90 | MIDDLE, PHONES_MASTER, u8::from(on) * 127]
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
pub(crate) mod tests {
    use dub_engine::stand_in::DeskLights;

    use super::*;
    use crate::Unit;

    /// Daniel's own FLX2, every control once, as it came over the wire on
    /// 2026-12-26: seconds, then the message.
    const WALK: &str = include_str!("../testdata/flx2-walk.txt");

    pub(crate) fn walk() -> Vec<(f64, [u8; 3])> {
        WALK.lines()
            .map(|line| {
                let mut words = line.split_whitespace();
                let at = words.next().unwrap().parse().unwrap();
                let byte = |w: &str| u8::from_str_radix(w, 16).unwrap();
                let m: Vec<u8> = words.map(byte).collect();
                (at, [m[0], m[1], m[2]])
            })
            .collect()
    }

    fn between(from: f64, to: f64) -> Vec<DeskMove> {
        let mut flx2 = Unit::new(NAME);
        walk()
            .into_iter()
            .filter(|(at, _)| (from..to).contains(at))
            .filter_map(|(at, m)| flx2.hear(m, at))
            .collect()
    }

    #[test]
    fn every_control_is_what_it_is() {
        assert_eq!(between(7.0, 8.0), [DeskMove::Play { deck: 0 }]);
        assert_eq!(
            between(11.0, 12.0),
            [
                DeskMove::Cue {
                    deck: 0,
                    down: true
                },
                DeskMove::Cue {
                    deck: 0,
                    down: false
                }
            ]
        );
        assert_eq!(between(25.0, 26.0), [DeskMove::Phones { deck: 0 }]);
        assert_eq!(between(156.0, 158.0), [DeskMove::Play { deck: 1 }]);
        assert_eq!(between(211.0, 212.0), [DeskMove::PhonesMaster]);
        // A full turn with the hand on top.
        let turn = between(101.15, 104.6);
        let steps: i32 = turn
            .iter()
            .map(|m| match m {
                DeskMove::Top { deck: 0, steps } => *steps,
                DeskMove::Touch { deck: 0, .. } => 0,
                other => panic!("{other:?} in a turn of the wheel"),
            })
            .sum();
        assert_eq!(steps, 408);
        assert!(between(112.0, 117.0)
            .iter()
            .all(|m| matches!(m, DeskMove::Rim { deck: 0, .. })));
    }

    #[test]
    fn a_knob_goes_from_one_end_to_the_other_without_a_step_back() {
        // The crossfader, right to left and back.
        let at: Vec<f32> = between(123.0, 125.0)
            .iter()
            .map(|m| match m {
                DeskMove::Crossfader { at } => *at,
                other => panic!("{other:?} on the crossfader"),
            })
            .collect();
        let low = at.iter().copied().fold(1.0, f32::min);
        assert_eq!(low, 0.0);
        assert!(at.last().unwrap() > &0.99);
        let turn = at.iter().position(|a| *a == low).unwrap();
        assert!(at[..turn].windows(2).all(|w| w[1] <= w[0]), "down");
        assert!(at[turn..].windows(2).all(|w| w[1] >= w[0]), "up");
    }

    #[test]
    fn what_is_the_rigs_and_what_is_the_djs() {
        let flx2 = Unit::new(NAME);
        let (mut rigs, mut djs) = (0, std::collections::BTreeSet::new());
        for (_, m) in walk() {
            if flx2.is_the_rigs(m) {
                rigs += 1;
            } else {
                djs.insert([m[0], m[1]]);
            }
        }
        // Sixteen pads, SHIFT and BEAT SYNC on each side, SMART FADER.
        assert_eq!(djs.len(), 16 + 4 + 1, "{djs:02X?}");
        assert!(rigs > 4_000);
    }

    #[test]
    fn shift_is_another_layer() {
        let mut flx2 = Unit::new(NAME);
        assert_eq!(
            flx2.hear([0xB1, 0x29, 62], 0.0),
            Some(DeskMove::Search { deck: 1, steps: -2 })
        );
        assert_eq!(
            flx2.hear([0x90, 0x48, 127], 0.0),
            Some(DeskMove::ToStart { deck: 0 })
        );
        assert_eq!(flx2.hear([0x90, 0x48, 0], 0.0), None);
        // A hand on the wheel does not stop the record while it searches,
        // and is nobody else's business either.
        assert_eq!(flx2.hear([0x90, 0x67, 127], 0.0), None);
        assert!(flx2.is_the_rigs([0x90, 0x67, 127]));
    }

    /// PLAY given to a pad leaves the button free for something else.
    #[test]
    fn a_part_can_move_to_another_control() {
        let mut flx2 = Unit::new(NAME);
        let mut map = flx2.map().clone();
        let pad = Control::note(7, 3);
        map.set(
            Part::on(0, Kind::Play),
            Job::Press {
                on: pad,
                stays: false,
            },
        );
        flx2.set_map(map);
        assert_eq!(
            flx2.hear([0x97, 3, 127], 0.0),
            Some(DeskMove::Play { deck: 0 })
        );
        assert!(!flx2.is_the_rigs([0x90, 0x0B, 127]));
        assert_eq!(flx2.hear([0x90, 0x0B, 127], 0.0), None);
    }

    #[test]
    fn its_lights_answer_to_their_own_notes() {
        let flx2 = Unit::new(NAME);
        let lights = flx2.light(DeskLights {
            play: [true, false],
            phones: [false, true],
            ..DeskLights::default()
        });
        assert_eq!(lights[0], [0x90, 0x0B, 127]);
        assert_eq!(lights[1], [0x91, 0x0B, 0]);
        assert_eq!(lights[5], [0x91, 0x54, 127]);
        for [status, number, _] in lights {
            assert!(flx2.is_the_rigs([status, number, 127]));
        }
    }
}
