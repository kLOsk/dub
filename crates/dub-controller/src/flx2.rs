//! The DDJ-FLX2. Every message here was read off a real one, control by
//! control: `docs/investigations/DDJ-FLX2.md`.

use dub_engine::stand_in::{DeskLights, DeskMove};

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

/// A knob's fine half comes on the control number this much higher.
const FINE: u8 = 32;
/// A wheel standing still would say this.
const NO_STEP: i32 = 64;

/// What one FLX2 has said that is not whole yet: the coarse half of a knob,
/// waiting for the fine one.
#[derive(Debug, Clone, Default)]
pub struct Flx2 {
    coarse: [[u8; 32]; 16],
}

impl Flx2 {
    /// Whether this message is the rig's (see [`Self::hear`]) and so never a
    /// control the DJ maps. True of each half of a knob, and of the levels.
    #[must_use]
    pub fn is_the_rigs(message: [u8; 3]) -> bool {
        let [status, number, _] = message;
        let channel = status & 0x0F;
        match status & 0xF0 {
            0x80 | 0x90 => match channel {
                0 | 1 => [PLAY, CUE, TOUCH, PHONES, SHIFT_CUE, SHIFT_TOUCH].contains(&number),
                MIDDLE => number == PHONES_MASTER,
                _ => false,
            },
            0xB0 => match channel {
                0 | 1 => {
                    [RIM, TOP, SEARCH].contains(&number)
                        || [TEMPO, HIGH, MID, LOW, VOLUME].contains(&(number % FINE))
                }
                MIDDLE => {
                    let knob = number % FINE;
                    [FILTER_A, FILTER_B, CROSSFADER].contains(&knob) || LEVELS.contains(&knob)
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// One MIDI message. What it does to the rig, if it is one of the rig's
    /// and whole.
    pub fn hear(&mut self, message: [u8; 3]) -> Option<DeskMove> {
        if !Self::is_the_rigs(message) {
            return None;
        }
        let [status, number, value] = message;
        let channel = status & 0x0F;
        let deck = usize::from(channel);
        if status & 0xF0 == 0xB0 {
            let steps = i32::from(value) - NO_STEP;
            match number {
                TOP if channel != MIDDLE => return Some(DeskMove::Top { deck, steps }),
                RIM if channel != MIDDLE => return Some(DeskMove::Rim { deck, steps }),
                SEARCH if channel != MIDDLE => return Some(DeskMove::Search { deck, steps }),
                _ => {}
            }
            return self.knob(channel, number, value);
        }
        let down = status & 0xF0 == 0x90 && value > 0;
        match number {
            CUE => Some(DeskMove::Cue { deck, down }),
            TOUCH => Some(DeskMove::Touch { deck, down }),
            SHIFT_TOUCH => None,
            _ if !down => None,
            SHIFT_CUE => Some(DeskMove::ToStart { deck }),
            PLAY => Some(DeskMove::Play { deck }),
            PHONES => Some(DeskMove::Phones { deck }),
            _ => Some(DeskMove::PhonesMaster),
        }
    }

    fn knob(&mut self, channel: u8, number: u8, value: u8) -> Option<DeskMove> {
        let knob = number % FINE;
        let coarse = &mut self.coarse[usize::from(channel)][usize::from(knob)];
        if number < FINE {
            *coarse = value;
            return None;
        }
        let at = (f32::from(*coarse) * 128.0 + f32::from(value)) / 16_383.0;
        let deck = usize::from(channel);
        Some(match (channel, knob) {
            (MIDDLE, FILTER_A) => DeskMove::Filter { deck: 0, at },
            (MIDDLE, FILTER_B) => DeskMove::Filter { deck: 1, at },
            (MIDDLE, CROSSFADER) => DeskMove::Crossfader { at },
            (MIDDLE, _) => return None,
            (_, TEMPO) => DeskMove::Tempo { deck, at },
            (_, HIGH) => DeskMove::High { deck, at },
            (_, MID) => DeskMove::Mid { deck, at },
            (_, LOW) => DeskMove::Low { deck, at },
            _ => DeskMove::Volume { deck, at },
        })
    }

    /// The messages that put `lights` on the unit, every one of them.
    #[must_use]
    pub fn light(lights: DeskLights) -> [[u8; 3]; 7] {
        let note = |channel: u8, number: u8, on: bool| [0x90 | channel, number, u8::from(on) * 127];
        [
            note(0, PLAY, lights.play[0]),
            note(1, PLAY, lights.play[1]),
            note(0, CUE, lights.cue[0]),
            note(1, CUE, lights.cue[1]),
            note(0, PHONES, lights.phones[0]),
            note(1, PHONES, lights.phones[1]),
            note(MIDDLE, PHONES_MASTER, lights.phones_master),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Daniel's own FLX2, every control once, as it came over the wire on
    /// 2026-12-26: seconds, then the message.
    const WALK: &str = include_str!("../testdata/flx2-walk.txt");

    fn walk() -> Vec<(f64, [u8; 3])> {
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
        let mut flx2 = Flx2::default();
        walk()
            .into_iter()
            .filter(|(at, _)| (from..to).contains(at))
            .filter_map(|(_, m)| flx2.hear(m))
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
        let (mut rigs, mut djs) = (0, std::collections::BTreeSet::new());
        for (_, m) in walk() {
            if Flx2::is_the_rigs(m) {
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
        let mut flx2 = Flx2::default();
        assert_eq!(
            flx2.hear([0xB1, 0x29, 62]),
            Some(DeskMove::Search { deck: 1, steps: -2 })
        );
        assert_eq!(
            flx2.hear([0x90, 0x48, 127]),
            Some(DeskMove::ToStart { deck: 0 })
        );
        assert_eq!(flx2.hear([0x90, 0x48, 0]), None);
        // A hand on the wheel does not stop the record while it searches,
        // and is nobody else's business either.
        assert_eq!(flx2.hear([0x90, 0x67, 127]), None);
        assert!(Flx2::is_the_rigs([0x90, 0x67, 127]));
    }

    #[test]
    fn nothing_it_could_say_is_too_much() {
        let mut flx2 = Flx2::default();
        for status in 0x80..=0xFF_u8 {
            for number in 0..=127 {
                for value in [0, 1, 64, 127] {
                    let _ = flx2.hear([status, number, value]);
                }
            }
        }
    }

    #[test]
    fn its_lights_answer_to_their_own_notes() {
        let lights = Flx2::light(DeskLights {
            play: [true, false],
            phones: [false, true],
            ..DeskLights::default()
        });
        assert_eq!(lights[0], [0x90, 0x0B, 127]);
        assert_eq!(lights[1], [0x91, 0x0B, 0]);
        assert_eq!(lights[5], [0x91, 0x54, 127]);
        for [status, number, _] in lights {
            assert!(Flx2::is_the_rigs([status, number, 127]));
        }
    }
}
