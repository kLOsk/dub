//! One controller, plugged in: what it says, as moves of the rig.

use std::collections::BTreeMap;

use dub_engine::stand_in::{DeskLights, DeskMove, STEPS_PER_TURN};

use crate::flx2;
use crate::map::{seven_bits, Control, Fine, Job, Kind, Map, Part, Turn, Voice, FAR_END, FINE};

/// A wheel let go turns on by itself, and is the record as long as it does.
/// Longer than this without a step and it stands.
const SPINS_ON_SECS: f64 = 0.06;

/// A part as it stands, for a picture of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stand {
    /// 0 to 1: a fader's place, a button held, turns of a wheel.
    pub at: f32,
    /// When it last said something, on the caller's clock.
    pub since: f64,
}

/// A deck's wheel, between two messages.
#[derive(Debug, Clone, Copy, Default)]
struct Hand {
    on_top: bool,
    /// When it last turned while the record was its.
    turned_at: f64,
}

/// See the module.
#[derive(Debug, Clone)]
pub struct Unit {
    map: Map,
    is_flx2: bool,
    /// Whose control is whose.
    owners: BTreeMap<Control, Part>,
    /// The last thing each control said: a coarse half waits here for its
    /// fine one, a wheel's place for the next.
    said: BTreeMap<Control, u8>,
    hands: [Hand; 2],
    stands: BTreeMap<Part, Stand>,
}

impl Unit {
    /// The controller called `name`, with the map it comes with.
    #[must_use]
    pub fn new(name: &str) -> Self {
        let is_flx2 = flx2::is(name);
        let mut unit = Self {
            map: Map::default(),
            is_flx2,
            owners: BTreeMap::new(),
            said: BTreeMap::new(),
            hands: Default::default(),
            stands: BTreeMap::new(),
        };
        unit.set_map(if is_flx2 { flx2::map() } else { Map::default() });
        unit
    }

    /// Its map.
    #[must_use]
    pub fn map(&self) -> &Map {
        &self.map
    }

    /// Another map.
    pub fn set_map(&mut self, map: Map) {
        self.owners = map
            .iter()
            .flat_map(|(part, job)| job.controls().map(move |c| (c, part)))
            .collect();
        self.stands.retain(|part, _| map.get(*part).is_some());
        self.map = map;
        self.hands = Default::default();
    }

    /// `job` was learned as `part`, at `at` seconds, and the lesson left a
    /// knob or fader at `place`. Gives back what that does to the rig: the
    /// picture and the sound would wait for its next move otherwise.
    pub fn learned(
        &mut self,
        part: Part,
        job: Job,
        place: Option<f32>,
        at: f64,
    ) -> Option<DeskMove> {
        let mut map = self.map.clone();
        map.set(part, job);
        self.set_map(map);
        let place = place?;
        self.stands.insert(
            part,
            Stand {
                at: place,
                since: at,
            },
        );
        slid(part, place)
    }

    /// Whether it takes the rig's place whatever is plugged in: it does
    /// nothing else with those controls.
    #[must_use]
    pub fn is_a_rig_by_itself(&self) -> bool {
        self.is_flx2
    }

    /// Whether a message is a part's, and never a control with a job in the
    /// app.
    #[must_use]
    pub fn is_the_rigs(&self, message: [u8; 3]) -> bool {
        Control::of(message).is_some_and(|c| self.owners.contains_key(&c))
            || (self.is_flx2 && flx2::is_an_extra(message))
    }

    /// Steps in one turn of a deck's wheel.
    #[must_use]
    pub fn steps_per_turn(&self, deck: usize) -> u32 {
        match self.map.get(Part::on(deck, Kind::Wheel)) {
            Some(Job::Wheel { steps_per_turn, .. }) if steps_per_turn > 0 => steps_per_turn,
            _ => STEPS_PER_TURN,
        }
    }

    /// Where a part stands, if it has said so.
    #[must_use]
    pub fn stand(&self, part: Part) -> Option<Stand> {
        self.stands.get(&part).copied()
    }

    /// One MIDI message, at `at` seconds. What it does to the rig, if it is
    /// one of a part's and whole.
    pub fn hear(&mut self, message: [u8; 3], at: f64) -> Option<DeskMove> {
        let message = seven_bits(message);
        let control = Control::of(message)?;
        let Some(part) = self.owners.get(&control).copied() else {
            return if self.is_flx2 {
                flx2::extra(message)
            } else {
                None
            };
        };
        let before = self.said.insert(control, message[2]);
        match self.map.get(part)? {
            Job::Press { stays, .. } => self.pressed(part, stays, is_down(message), at),
            Job::Slide { on, fine, from, to } => {
                let raw = self.whole(message, control, on, fine)?;
                let place = place_between(raw, from, to);
                self.stands.insert(
                    part,
                    Stand {
                        at: place,
                        since: at,
                    },
                );
                slid(part, place)
            }
            Job::Wheel {
                touch, top, rim, ..
            } => {
                if touch == Some(control) {
                    return self.touched(part, is_down(message), at);
                }
                let steps =
                    |t: Turn| t.code.steps(message[2], before) * if t.reversed { -1 } else { 1 };
                let top = top.filter(|t| t.on == control);
                let rim = rim.filter(|t| t.on == control);
                self.turned(part, top.map(steps), rim.map(steps), at)
            }
        }
    }

    fn pressed(&mut self, part: Part, stays: bool, down: bool, at: f64) -> Option<DeskMove> {
        let held = Stand {
            at: f32::from(u8::from(down)),
            since: at,
        };
        self.stands.insert(part, held);
        let deck = part.deck;
        match part.kind {
            Kind::Cue => Some(DeskMove::Cue { deck, down }),
            _ if !down && !stays => None,
            Kind::Play => Some(DeskMove::Play { deck }),
            Kind::Phones => Some(DeskMove::Phones { deck }),
            _ => None,
        }
    }

    /// The value a knob is at, once both its halves have said so.
    fn whole(&self, message: [u8; 3], heard: Control, on: Control, fine: Fine) -> Option<u16> {
        let [_, low, high] = message;
        let two = |coarse: u8, fine: u8| u16::from(coarse) << 7 | u16::from(fine);
        if on.voice == Voice::Bend {
            return Some(two(high, low));
        }
        let is_fine = heard != on;
        let half = Control {
            number: on.number.wrapping_add(FINE),
            ..on
        };
        match (fine, is_fine) {
            (Fine::None, _) => Some(two(high, high)),
            (Fine::After, true) => Some(two(self.said.get(&on).copied()?, high)),
            (Fine::Before, false) => Some(two(high, self.said.get(&half).copied().unwrap_or(0))),
            _ => None,
        }
    }

    fn touched(&mut self, part: Part, down: bool, at: f64) -> Option<DeskMove> {
        let hand = self.hands.get_mut(part.deck)?;
        hand.on_top = down;
        hand.turned_at = at;
        self.stands
            .entry(part)
            .or_insert(Stand { at: 0.0, since: at })
            .since = at;
        Some(DeskMove::Touch {
            deck: part.deck,
            down,
        })
    }

    /// `top` and `rim` are the steps if this control is the wheel's top and if
    /// it is its rim. Some wheels have one for both, and the touch tells.
    fn turned(
        &mut self,
        part: Part,
        top: Option<i32>,
        rim: Option<i32>,
        at: f64,
    ) -> Option<DeskMove> {
        let deck = part.deck;
        let per_turn = self.steps_per_turn(deck);
        let hand = self.hands.get_mut(deck)?;
        let by_the_top = rim.is_none() || hand.on_top || at - hand.turned_at < SPINS_ON_SECS;
        let (steps, what) = match (top, rim) {
            (Some(steps), _) if by_the_top => {
                hand.turned_at = at;
                (steps, DeskMove::Top { deck, steps })
            }
            (_, Some(steps)) => (steps, DeskMove::Rim { deck, steps }),
            _ => return None,
        };
        let stand = self
            .stands
            .entry(part)
            .or_insert(Stand { at: 0.0, since: at });
        stand.since = at;
        #[allow(clippy::cast_precision_loss)] // A few steps, and a few thousand.
        let turned = steps as f32 / per_turn as f32;
        stand.at = (stand.at + turned).rem_euclid(1.0);
        Some(what)
    }

    /// The messages that put `lights` on the buttons it has, every one of
    /// them, always the same ones in the same order.
    #[must_use]
    pub fn light(&self, lights: DeskLights) -> Vec<[u8; 3]> {
        let mut all = Vec::new();
        for (kind, on) in [
            (Kind::Play, lights.play),
            (Kind::Cue, lights.cue),
            (Kind::Phones, lights.phones),
        ] {
            for (deck, on) in on.into_iter().enumerate() {
                if let Some(Job::Press { on: control, .. }) = self.map.get(Part::on(deck, kind)) {
                    let status = match control.voice {
                        Voice::Note => 0x90,
                        Voice::Change => 0xB0,
                        Voice::Bend => continue,
                    };
                    let value = u8::from(on) * 127;
                    all.push([status | control.channel, control.number, value]);
                }
            }
        }
        if self.is_flx2 {
            all.push(flx2::master_light(lights.phones_master));
        }
        all
    }
}

/// A button's word for down: a note on, a change to anything but 0.
pub(crate) fn is_down(message: [u8; 3]) -> bool {
    matches!(message[0] & 0xF0, 0x90 | 0xB0) && message[2] > 0
}

fn place_between(raw: u16, from: u16, to: u16) -> f32 {
    let (raw, from, to) = (f32::from(raw), f32::from(from), f32::from(to));
    if (to - from).abs() < 1.0 {
        return (raw / f32::from(FAR_END)).clamp(0.0, 1.0);
    }
    ((raw - from) / (to - from)).clamp(0.0, 1.0)
}

fn slid(part: Part, at: f32) -> Option<DeskMove> {
    let deck = part.deck;
    Some(match part.kind {
        Kind::Tempo => DeskMove::Tempo { deck, at },
        Kind::Volume => DeskMove::Volume { deck, at },
        Kind::High => DeskMove::High { deck, at },
        Kind::Mid => DeskMove::Mid { deck, at },
        Kind::Low => DeskMove::Low { deck, at },
        Kind::Filter => DeskMove::Filter { deck, at },
        Kind::Crossfader => DeskMove::Crossfader { at },
        _ => return None,
    })
}

#[cfg(test)]
#[allow(clippy::float_cmp)]
mod tests {
    use super::*;
    use crate::map::TurnCode;

    fn with(part: Part, job: Job) -> Unit {
        let mut unit = Unit::new("Some controller");
        let mut map = Map::default();
        map.set(part, job);
        unit.set_map(map);
        unit
    }

    const WHEEL: Part = Part::on(1, Kind::Wheel);

    /// Many wheels say the same thing by the top and by the edge, and only
    /// the touch tells which it was.
    fn one_for_both() -> Unit {
        let turn = Turn {
            on: Control::change(2, 9),
            code: TurnCode::NearZero,
            reversed: false,
        };
        with(
            WHEEL,
            Job::Wheel {
                touch: Some(Control::note(2, 7)),
                top: Some(turn),
                rim: Some(turn),
                steps_per_turn: 600,
            },
        )
    }

    #[test]
    fn a_touch_tells_the_top_from_the_edge() {
        let mut unit = one_for_both();
        let turn = [0xB2, 9, 3];
        assert_eq!(
            unit.hear(turn, 1.0),
            Some(DeskMove::Rim { deck: 1, steps: 3 })
        );
        assert_eq!(
            unit.hear([0x92, 7, 127], 1.5),
            Some(DeskMove::Touch {
                deck: 1,
                down: true
            })
        );
        assert_eq!(
            unit.hear(turn, 1.9),
            Some(DeskMove::Top { deck: 1, steps: 3 })
        );
        assert_eq!(unit.steps_per_turn(1), 600);
        assert_eq!(unit.steps_per_turn(0), STEPS_PER_TURN);
    }

    /// Let go in a backspin it is still the record that turns.
    #[test]
    fn a_wheel_let_go_spins_on_as_the_record() {
        let mut unit = one_for_both();
        unit.hear([0x92, 7, 127], 1.0);
        unit.hear([0xB2, 9, 120], 1.1);
        unit.hear([0x82, 7, 0], 1.11);
        for n in 0..50 {
            let at = 1.12 + f64::from(n) * 0.02;
            assert_eq!(
                unit.hear([0xB2, 9, 120], at),
                Some(DeskMove::Top { deck: 1, steps: -8 })
            );
        }
        assert_eq!(
            unit.hear([0xB2, 9, 120], 3.0),
            Some(DeskMove::Rim { deck: 1, steps: -8 })
        );
    }

    #[test]
    fn a_fader_upside_down_is_the_right_way_up() {
        let mut unit = with(
            Part::on(0, Kind::Volume),
            Job::Slide {
                on: Control::change(0, 28),
                fine: Fine::None,
                from: FAR_END,
                to: 0,
            },
        );
        let at = |m: Option<DeskMove>| match m {
            Some(DeskMove::Volume { deck: 0, at }) => at,
            other => panic!("{other:?}"),
        };
        assert_eq!(at(unit.hear([0xB0, 28, 127], 0.0)), 0.0);
        assert_eq!(at(unit.hear([0xB0, 28, 0], 0.0)), 1.0);
        assert_eq!(unit.stand(Part::on(0, Kind::Volume)).unwrap().at, 1.0);
    }

    #[test]
    fn the_finer_half_may_come_first() {
        let mut unit = with(
            Part::CROSSFADER,
            Job::Slide {
                on: Control::change(4, 8),
                fine: Fine::Before,
                from: 0,
                to: FAR_END,
            },
        );
        assert_eq!(unit.hear([0xB4, 40, 127], 0.0), None);
        assert_eq!(
            unit.hear([0xB4, 8, 127], 0.0),
            Some(DeskMove::Crossfader { at: 1.0 })
        );
    }

    #[test]
    fn a_bend_is_a_fader_too() {
        let mut unit = with(
            Part::on(1, Kind::Tempo),
            Job::Slide {
                on: Control {
                    voice: Voice::Bend,
                    channel: 1,
                    number: 0,
                },
                fine: Fine::None,
                from: 0,
                to: FAR_END,
            },
        );
        assert_eq!(
            unit.hear([0xE1, 127, 127], 0.0),
            Some(DeskMove::Tempo { deck: 1, at: 1.0 })
        );
    }

    #[test]
    fn a_button_that_stays_is_pressed_either_way() {
        let play = Part::on(0, Kind::Play);
        let on = Control::change(0, 50);
        let (down, up) = ([0xB0, 50, 127], [0xB0, 50, 0]);
        let mut unit = with(play, Job::Press { on, stays: true });
        assert_eq!(unit.hear(down, 0.0), Some(DeskMove::Play { deck: 0 }));
        assert_eq!(unit.hear(up, 0.0), Some(DeskMove::Play { deck: 0 }));
        let mut unit = with(play, Job::Press { on, stays: false });
        assert_eq!(unit.hear(down, 0.0), Some(DeskMove::Play { deck: 0 }));
        assert_eq!(unit.hear(up, 0.0), None);
    }

    #[test]
    fn a_fader_just_learned_stands_where_the_hand_left_it() {
        let mut unit = Unit::new("Some controller");
        let fader = Job::Slide {
            on: Control::change(0, 7),
            fine: Fine::None,
            from: FAR_END,
            to: 0,
        };
        let volume = Part::on(1, Kind::Volume);
        assert_eq!(
            unit.learned(volume, fader, Some(0.0), 2.0),
            Some(DeskMove::Volume { deck: 1, at: 0.0 })
        );
        assert_eq!(
            unit.stand(volume),
            Some(Stand {
                at: 0.0,
                since: 2.0
            })
        );
        assert_eq!(unit.map().get(volume), Some(fader));
        let play = Job::Press {
            on: Control::note(0, 5),
            stays: false,
        };
        assert_eq!(unit.learned(Part::on(1, Kind::Play), play, None, 3.0), None);
    }

    #[test]
    fn it_lights_the_buttons_it_has() {
        let mut unit = Unit::new("Some controller");
        assert!(unit.light(DeskLights::default()).is_empty());
        let mut map = Map::default();
        map.set(
            Part::on(1, Kind::Play),
            Job::Press {
                on: Control::change(3, 50),
                stays: false,
            },
        );
        unit.set_map(map);
        let lights = DeskLights {
            play: [false, true],
            ..DeskLights::default()
        };
        assert_eq!(unit.light(lights), [[0xB3, 50, 127]]);
    }

    #[test]
    fn nothing_it_could_say_is_too_much() {
        for mut unit in [Unit::new("DDJ-FLX2"), one_for_both(), Unit::new("")] {
            for status in 0..=0xFF_u8 {
                for number in 0..=127 {
                    for value in [0, 1, 64, 127] {
                        let _ = unit.hear([status, number, value], 0.0);
                    }
                }
            }
        }
    }
}
