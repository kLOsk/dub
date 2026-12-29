//! Which control of a controller is which part of a rig.
//!
//! A [`Map`] is that for one controller: the DDJ-FLX2 comes with its own
//! ([`crate::flx2::map`]), any other gets one a [`Lesson`](crate::Lesson) at a
//! time. It is kept as text ([`Map::to_text`]), which nobody else reads.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// A part of a deck, or of the mixer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[allow(missing_docs)] // They are what they are called.
pub enum Kind {
    Wheel,
    Play,
    Cue,
    Tempo,
    Volume,
    High,
    Mid,
    Low,
    Filter,
    Phones,
    Crossfader,
}

impl Kind {
    /// Those a deck has.
    pub const OF_A_DECK: [Self; 10] = [
        Self::Wheel,
        Self::Play,
        Self::Cue,
        Self::Tempo,
        Self::Volume,
        Self::High,
        Self::Mid,
        Self::Low,
        Self::Filter,
        Self::Phones,
    ];

    fn word(self) -> &'static str {
        match self {
            Self::Wheel => "wheel",
            Self::Play => "play",
            Self::Cue => "cue",
            Self::Tempo => "tempo",
            Self::Volume => "volume",
            Self::High => "high",
            Self::Mid => "mid",
            Self::Low => "low",
            Self::Filter => "filter",
            Self::Phones => "phones",
            Self::Crossfader => "crossfader",
        }
    }

    /// Pressed, and not moved.
    #[must_use]
    pub fn is_a_button(self) -> bool {
        matches!(self, Self::Play | Self::Cue | Self::Phones)
    }
}

/// One part: which, and on which deck. The crossfader is on none, and says 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(into = "String", try_from = "String")]
pub struct Part {
    /// 0 for deck A, 1 for deck B.
    pub deck: usize,
    /// What it is there.
    pub kind: Kind,
}

impl Part {
    /// The crossfader.
    pub const CROSSFADER: Self = Self {
        deck: 0,
        kind: Kind::Crossfader,
    };

    /// A deck's.
    #[must_use]
    pub const fn on(deck: usize, kind: Kind) -> Self {
        Self { deck, kind }
    }

    /// Every part there is.
    pub fn all() -> impl Iterator<Item = Self> {
        let of = |deck| Kind::OF_A_DECK.into_iter().map(move |k| Self::on(deck, k));
        of(0).chain(of(1)).chain([Self::CROSSFADER])
    }

    /// Its name: `a.wheel`, `b.high`, `crossfader`.
    #[must_use]
    pub fn id(self) -> String {
        let word = self.kind.word();
        match self {
            Self::CROSSFADER => word.to_owned(),
            Self { deck: 0, .. } => format!("a.{word}"),
            Self { .. } => format!("b.{word}"),
        }
    }

    /// The part with this name.
    #[must_use]
    pub fn named(id: &str) -> Option<Self> {
        Self::all().find(|part| part.id() == id)
    }
}

impl From<Part> for String {
    fn from(part: Part) -> Self {
        part.id()
    }
}

impl TryFrom<String> for Part {
    type Error = String;

    fn try_from(id: String) -> Result<Self, Self::Error> {
        Self::named(&id).ok_or(id)
    }
}

/// The three ways a control speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Voice {
    /// Note on and note off.
    Note,
    /// Control change.
    Change,
    /// Pitch bend, which has no number.
    Bend,
}

/// One control, as its messages name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Control {
    /// How it speaks.
    pub voice: Voice,
    /// On which channel, from 0.
    pub channel: u8,
    /// Its note or control number, 0 for a pitch bend.
    pub number: u8,
}

impl Control {
    /// A button.
    #[must_use]
    pub const fn note(channel: u8, number: u8) -> Self {
        Self {
            voice: Voice::Note,
            channel,
            number,
        }
    }

    /// A knob, a fader, a wheel.
    #[must_use]
    pub const fn change(channel: u8, number: u8) -> Self {
        Self {
            voice: Voice::Change,
            channel,
            number,
        }
    }

    /// Whose message this is.
    #[must_use]
    pub fn of(message: [u8; 3]) -> Option<Self> {
        let [status, number, _] = message;
        let channel = status & 0x0F;
        match status & 0xF0 {
            0x80 | 0x90 => Some(Self::note(channel, number)),
            0xB0 => Some(Self::change(channel, number)),
            0xE0 => Some(Self {
                voice: Voice::Bend,
                channel,
                number: 0,
            }),
            _ => None,
        }
    }

    /// Short enough to print beside it: `N12`, `CC22`, `PB`.
    #[must_use]
    pub fn label(self) -> String {
        match self.voice {
            Voice::Note => format!("N{}", self.number),
            Voice::Change => format!("CC{}", self.number),
            Voice::Bend => "PB".to_owned(),
        }
    }
}

/// What a message says has seven bits. A cable gone mad may have eight.
pub(crate) fn seven_bits([status, number, value]: [u8; 3]) -> [u8; 3] {
    [status, number & 0x7F, value & 0x7F]
}

/// The furthest a knob goes: two halves of seven bits.
pub const FAR_END: u16 = 16_383;

/// A knob's finer half, if it has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Fine {
    /// It has not.
    None,
    /// On the control number 32 higher, after the coarse half.
    After,
    /// There too, and before it.
    Before,
}

/// How much higher a finer half's number is.
pub const FINE: u8 = 32;

/// How a wheel says how far it was turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnCode {
    /// 64 is not at all, 65 a step on, 63 a step back.
    Middle,
    /// 1 is a step on, 127 a step back.
    Twos,
    /// 1 is a step on, 65 a step back.
    Sign,
    /// One of those two: it has not been turned back yet. Read as the nearer
    /// one, which is right up to 31 steps at a time.
    NearZero,
    /// Where it stands, 0 to 127 and round again.
    Place,
}

impl TurnCode {
    /// The steps in `value`; `before` is the value before it.
    #[must_use]
    pub fn steps(self, value: u8, before: Option<u8>) -> i32 {
        let v = i32::from(value);
        match self {
            Self::Middle => v - 64,
            Self::Twos => v - if v < 64 { 0 } else { 128 },
            Self::Sign if v < 64 => v,
            Self::Sign => 64 - v,
            Self::NearZero if v < 96 => Self::Sign.steps(value, before),
            Self::NearZero => v - 128,
            Self::Place => before.map_or(0, |b| (v - i32::from(b) + 64).rem_euclid(128) - 64),
        }
    }
}

/// One way of turning a wheel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    /// Where it is heard.
    pub on: Control,
    /// How it counts.
    pub code: TurnCode,
    /// Its steps count up when it is turned back.
    #[serde(default)]
    pub reversed: bool,
}

/// What a part of the rig listens to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Job {
    /// A button.
    Press {
        /// Which.
        on: Control,
        /// It stays on until it is pressed again, so off is a press too.
        #[serde(default)]
        stays: bool,
    },
    /// A knob or a fader, from one end to the other.
    Slide {
        /// Which: its coarse half, if it has two.
        on: Control,
        /// The other half.
        fine: Fine,
        /// What it says where the part is at 0: a record slowest, a volume
        /// shut, a knob left, the crossfader at A.
        from: u16,
        /// And at 1.
        to: u16,
    },
    /// A wheel.
    Wheel {
        /// A hand on top. A wheel that cannot tell only nudges.
        touch: Option<Control>,
        /// Turned with a hand on top.
        top: Option<Turn>,
        /// Turned by the edge.
        rim: Option<Turn>,
        /// Steps in one turn.
        steps_per_turn: u32,
    },
}

impl Job {
    /// The controls it takes.
    pub fn controls(self) -> impl Iterator<Item = Control> {
        let all = match self {
            Self::Press { on, .. } => [Some(on), None, None],
            Self::Slide { on, fine, .. } => {
                let half = Control {
                    number: on.number.wrapping_add(FINE),
                    ..on
                };
                [Some(on), (fine != Fine::None).then_some(half), None]
            }
            Self::Wheel {
                touch, top, rim, ..
            } => [touch, top.map(|t| t.on), rim.map(|t| t.on)],
        };
        all.into_iter().flatten()
    }

    /// The one to call it by.
    #[must_use]
    pub fn label(self) -> String {
        let one = match self {
            Self::Press { on, .. } | Self::Slide { on, .. } => Some(on),
            Self::Wheel { top, rim, .. } => top.or(rim).map(|t| t.on),
        };
        one.map(Control::label).unwrap_or_default()
    }

    /// Whether this can be the job of that part.
    #[must_use]
    pub fn suits(self, kind: Kind) -> bool {
        match self {
            Self::Press { .. } => kind.is_a_button(),
            Self::Wheel { .. } => kind == Kind::Wheel,
            Self::Slide { .. } => !kind.is_a_button() && kind != Kind::Wheel,
        }
    }
}

/// One controller's parts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Map {
    parts: BTreeMap<Part, Job>,
}

impl Map {
    /// What a part listens to.
    #[must_use]
    pub fn get(&self, part: Part) -> Option<Job> {
        self.parts.get(&part).copied()
    }

    /// Give a part a job. A control has one: whichever part had it before is
    /// free again.
    pub fn set(&mut self, part: Part, job: Job) {
        if !job.suits(part.kind) {
            return;
        }
        self.parts
            .retain(|_, had| !had.controls().any(|c| job.controls().any(|new| new == c)));
        self.parts.insert(part, job);
    }

    /// Take a part's job away.
    pub fn clear(&mut self, part: Part) {
        self.parts.remove(&part);
    }

    /// The parts that have one.
    pub fn iter(&self) -> impl Iterator<Item = (Part, Job)> + '_ {
        self.parts.iter().map(|(part, job)| (*part, *job))
    }

    /// Whether it can turn a record: without a PLAY or a wheel it is a box of
    /// knobs and in nobody's place.
    #[must_use]
    pub fn has_a_deck(&self) -> bool {
        self.parts
            .keys()
            .any(|part| matches!(part.kind, Kind::Play | Kind::Wheel))
    }

    /// As text, to be kept.
    #[must_use]
    pub fn to_text(&self) -> String {
        serde_json::to_string(&self.parts).unwrap_or_default()
    }

    /// From that text. What cannot be read is left out, a part or all of it.
    #[must_use]
    pub fn from_text(text: &str) -> Self {
        let read: BTreeMap<String, serde_json::Value> =
            serde_json::from_str(text).unwrap_or_default();
        let mut map = Self::default();
        for (id, job) in read {
            if let (Some(part), Ok(job)) = (Part::named(&id), serde_json::from_value(job)) {
                map.set(part, job);
            }
        }
        map
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(number: u8) -> Job {
        Job::Press {
            on: Control::note(0, number),
            stays: false,
        }
    }

    #[test]
    fn every_part_has_a_name_of_its_own() {
        let ids: std::collections::BTreeSet<_> = Part::all().map(Part::id).collect();
        assert_eq!(ids.len(), 21);
        for part in Part::all() {
            assert_eq!(Part::named(&part.id()), Some(part));
        }
        assert_eq!(Part::named("c.wheel"), None);
    }

    #[test]
    fn a_control_has_one_part() {
        let mut map = Map::default();
        map.set(Part::on(0, Kind::Play), press(11));
        map.set(Part::on(1, Kind::Play), press(11));
        assert_eq!(map.get(Part::on(0, Kind::Play)), None);
        assert_eq!(map.get(Part::on(1, Kind::Play)), Some(press(11)));
    }

    #[test]
    fn a_fader_is_no_button() {
        let mut map = Map::default();
        map.set(Part::on(0, Kind::Volume), press(3));
        assert_eq!(map, Map::default());
    }

    #[test]
    fn a_map_comes_back_as_it_was_kept() {
        let mut map = crate::flx2::map();
        map.set(Part::on(0, Kind::Play), press(99));
        assert_eq!(Map::from_text(&map.to_text()), map);
    }

    #[test]
    fn text_that_is_no_map_is_an_empty_one() {
        for text in ["", "{", "[]", "{\"a.wheel\": 3}", "{\"z\": null}"] {
            assert_eq!(Map::from_text(text), Map::default(), "{text}");
        }
        let half =
            r#"{"a.play":{"Press":{"on":{"voice":"Note","channel":0,"number":9}}},"b.play":7}"#;
        assert_eq!(
            Map::from_text(half).get(Part::on(0, Kind::Play)),
            Some(press(9))
        );
    }

    #[test]
    fn the_ways_a_wheel_counts() {
        use TurnCode::{Middle, NearZero, Place, Sign, Twos};
        for (code, value, steps) in [
            (Middle, 64, 0),
            (Middle, 65, 1),
            (Middle, 60, -4),
            (Twos, 3, 3),
            (Twos, 127, -1),
            (Sign, 3, 3),
            (Sign, 65, -1),
            (NearZero, 2, 2),
            (NearZero, 126, -2),
            (NearZero, 66, -2),
        ] {
            assert_eq!(code.steps(value, None), steps, "{code:?} {value}");
        }
        assert_eq!(Place.steps(5, None), 0);
        assert_eq!(Place.steps(5, Some(1)), 4);
        assert_eq!(Place.steps(2, Some(126)), 4);
        assert_eq!(Place.steps(126, Some(2)), -4);
    }
}
