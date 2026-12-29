//! Learning a part off a hand: "push it all the way up", and it is known
//! which fader that was, how fine it is and which way round.
//!
//! Every part is asked for in one to three steps ([`Lesson::asks`]). The words
//! for them are the app's; when one is done is decided here, so nobody has to
//! press "next" with a hand on the controller.
//!
//! A wheel is the one that takes three. Each make has its own number of steps
//! to a turn and its own way of counting them, and without the number a
//! scratch is longer or shorter than the hand.

use std::collections::BTreeMap;

use crate::map::{
    seven_bits, Control, Fine, Job, Kind, Part, Turn, TurnCode, Voice, FAR_END, FINE,
};
use crate::unit::is_down;

/// What the hand has to do next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ask {
    /// Press it once.
    Press,
    /// Move it all the way to where the part is at 1 (`true`) or at 0.
    AllTheWay(bool),
    /// Lay a hand on top of the wheel, and lift it.
    Touch,
    /// Turn the wheel once round, forwards.
    Round,
    /// Push it by the edge.
    Nudge,
}

/// How long a button is held before it is taken for one that stays on.
const STAYS_SECS: f64 = 4.0;

/// The least way of a fader that is a hand and not a loose contact, and the
/// fewest places it is seen at. A button that says 127 and 0 jumps, and that
/// is no way of a fader.
const LEAST_WAY: u16 = FAR_END / 50;
const LEAST_PLACES: u32 = 3;
const A_JUMP: u16 = FAR_END / 3;
/// Close enough to an end to be it, once it stands still.
const NEAR_AN_END: u16 = FAR_END / 16;
const STILL_SECS: f64 = 0.4;
/// A fader that came this far and stands still for so long goes no further.
const LONG_WAY: u16 = FAR_END / 4;
const ENOUGH_SECS: f64 = 1.2;
/// The two halves of one place come this close together.
const PAIR_SECS: f64 = 0.002;

/// A hand turning a wheel round lets go to take hold again. This much later
/// it has let go for good.
const LET_GO_SECS: f64 = 1.0;
/// Fewer steps than this are no turn.
const LEAST_TURN: u32 = 24;
/// Messages that make a nudge, and the quiet that ends it.
const LEAST_NUDGE: u32 = 3;
const NUDGED_SECS: f64 = 0.3;

/// See the module.
#[derive(Debug, Clone)]
pub struct Lesson {
    part: Part,
    asks: Vec<Ask>,
    step: usize,
    count: u32,
    now: f64,
    course: Course,
    learned: Option<Job>,
}

#[derive(Debug, Clone)]
enum Course {
    Press(Option<(Control, f64)>),
    Slide(Slides),
    Wheel(Wheels),
}

impl Lesson {
    /// Ask for a part.
    #[must_use]
    pub fn new(part: Part) -> Self {
        let (asks, course) = match part.kind {
            Kind::Wheel => (
                vec![Ask::Touch, Ask::Round, Ask::Nudge],
                Course::Wheel(Wheels::default()),
            ),
            kind if kind.is_a_button() => (vec![Ask::Press], Course::Press(None)),
            // Up is what a hand does first with a fader, and there a record
            // is slowest and a volume open.
            Kind::Volume => (
                vec![Ask::AllTheWay(true), Ask::AllTheWay(false)],
                Course::Slide(Slides::default()),
            ),
            _ => (
                vec![Ask::AllTheWay(false), Ask::AllTheWay(true)],
                Course::Slide(Slides::default()),
            ),
        };
        Self {
            part,
            asks,
            step: 0,
            count: 0,
            now: f64::NEG_INFINITY,
            course,
            learned: None,
        }
    }

    /// The part being asked for.
    #[must_use]
    pub fn part(&self) -> Part {
        self.part
    }

    /// Everything the hand is asked for, in order.
    #[must_use]
    pub fn asks(&self) -> &[Ask] {
        &self.asks
    }

    /// Where a knob or fader stands once it is over: at the end asked for
    /// last.
    #[must_use]
    pub fn ends_at(&self) -> Option<f32> {
        match self.asks.last() {
            Some(Ask::AllTheWay(one)) => Some(f32::from(u8::from(*one))),
            _ => None,
        }
    }

    /// Which of them is next; as many as there are once it is over.
    #[must_use]
    pub fn step(&self) -> usize {
        self.step
    }

    /// Steps of the wheel counted in this turn.
    #[must_use]
    pub fn count(&self) -> u32 {
        self.count
    }

    /// A button is down and has to come up again.
    #[must_use]
    pub fn is_held(&self) -> bool {
        matches!(self.course, Course::Press(Some(_)))
    }

    /// What was learned, once it is over.
    #[must_use]
    pub fn learned(&self) -> Option<Job> {
        self.learned
    }

    /// The wheel has not got what is asked for: no touch, or no edge. Nothing
    /// for any other part.
    pub fn has_none(&mut self) {
        let Course::Wheel(wheels) = &mut self.course else {
            return;
        };
        match self.asks.get(self.step) {
            Some(Ask::Touch) => {
                self.asks = vec![Ask::Round];
                *wheels = Wheels::default();
                self.count = 0;
            }
            Some(Ask::Nudge) => {
                wheels.rim = None;
                self.over(self.wheel());
            }
            _ => {}
        }
    }

    /// One MIDI message, at `at` seconds.
    pub fn hear(&mut self, message: [u8; 3], at: f64) {
        self.time_is(at);
        if self.learned.is_some() {
            return;
        }
        let message = seven_bits(message);
        let Some(control) = Control::of(message) else {
            return;
        };
        let ask = self.asks[self.step];
        match &mut self.course {
            Course::Press(held) => match *held {
                None if control.voice != Voice::Bend && is_down(message) => {
                    *held = Some((control, at));
                }
                Some((on, _)) if on == control && !is_down(message) => {
                    self.over(Some(Job::Press { on, stays: false }));
                }
                _ => {}
            },
            Course::Slide(slides) => slides.hear(message, control, at),
            Course::Wheel(wheels) => {
                wheels.hear(message, control, ask, at);
                if ask == Ask::Round {
                    self.count = wheels.count();
                }
            }
        }
        self.time_is(at);
    }

    /// It is `at` now. What waits for quiet is over once it was quiet: call
    /// it while nothing is heard.
    pub fn time_is(&mut self, at: f64) {
        self.now = self.now.max(at);
        let (now, ask) = (self.now, self.asks.get(self.step).copied());
        let Some(ask) = ask else { return };
        match &mut self.course {
            Course::Press(held) => {
                if let Some((on, since)) = *held {
                    if now - since > STAYS_SECS {
                        self.over(Some(Job::Press { on, stays: true }));
                    }
                }
            }
            Course::Slide(slides) => {
                if slides.arrived(now) {
                    self.step += 1;
                }
                if let Some(ends) = slides.ends() {
                    let Ask::AllTheWay(first) = self.asks[0] else {
                        return;
                    };
                    let (from, to) = if first {
                        (ends.1, ends.0)
                    } else {
                        (ends.0, ends.1)
                    };
                    let job = slides.job(from, to);
                    self.over(job);
                }
            }
            Course::Wheel(wheels) => {
                let touches = self.asks.len() > 1;
                if !wheels.is_done(ask, touches, now) {
                    return;
                }
                self.step += 1;
                if self.step == self.asks.len() {
                    self.over(self.wheel());
                }
            }
        }
    }

    fn wheel(&self) -> Option<Job> {
        let Course::Wheel(wheels) = &self.course else {
            return None;
        };
        let turn = wheels.turn?;
        let steps_per_turn = wheels.steps_per_turn;
        Some(if wheels.touch.is_some() {
            Job::Wheel {
                touch: wheels.touch,
                top: Some(turn),
                rim: wheels.rim.map(|on| Turn { on, ..turn }),
                steps_per_turn,
            }
        } else {
            Job::Wheel {
                touch: None,
                top: None,
                rim: Some(turn),
                steps_per_turn,
            }
        })
    }

    fn over(&mut self, learned: Option<Job>) {
        self.learned = learned;
        self.step = self.asks.len();
    }
}

/// Everything that slides while one of them is asked for. The one that goes
/// furthest is meant; others tremble.
#[derive(Debug, Clone, Default)]
struct Slides {
    all: BTreeMap<Control, Slide>,
    /// Which one it was, and where it was the first time it stood at an end.
    first: Option<(Control, u16)>,
    second: Option<u16>,
}

#[derive(Debug, Clone, Default)]
struct Slide {
    /// The last value of each seven bits, and when.
    coarse: u8,
    fine: Option<u8>,
    coarse_at: f64,
    fine_at: f64,
    /// How often the halves came right after one another, each way round.
    after: u32,
    before: u32,
    is_known: bool,
    at: u16,
    low: u16,
    high: u16,
    places: u32,
    moved_at: f64,
}

impl Slide {
    fn put(&mut self, raw: u16, at: f64) {
        if !self.is_known {
            self.is_known = true;
            (self.at, self.low, self.high) = (raw, raw, raw);
            self.moved_at = at;
        }
        if raw != self.at {
            self.moved_at = at;
            self.places += u32::from(raw.abs_diff(self.at) < A_JUMP);
        }
        self.at = raw;
        self.low = self.low.min(raw);
        self.high = self.high.max(raw);
    }

    fn way(&self) -> u16 {
        self.high - self.low
    }

    fn is_a_hand(&self) -> bool {
        self.way() >= LEAST_WAY && self.places >= LEAST_PLACES
    }
}

impl Slides {
    fn hear(&mut self, message: [u8; 3], control: Control, at: f64) {
        let [_, low, value] = message;
        match control.voice {
            Voice::Note => {}
            Voice::Bend => {
                let slide = self.all.entry(control).or_default();
                slide.put(u16::from(value) << 7 | u16::from(low), at);
            }
            Voice::Change => {
                // The finer half belongs to the control it is a half of, once
                // that one has been heard beside it.
                let coarse = Control {
                    number: control.number.wrapping_sub(FINE),
                    ..control
                };
                let slide = if (FINE..2 * FINE).contains(&control.number) {
                    self.all.get_mut(&coarse)
                } else {
                    None
                };
                if let Some(slide) =
                    slide.filter(|s| s.fine.is_some() || at - s.coarse_at <= PAIR_SECS)
                {
                    if at - slide.coarse_at <= PAIR_SECS {
                        slide.after += 1;
                    }
                    slide.fine = Some(value);
                    slide.fine_at = at;
                    slide.put(u16::from(slide.coarse) << 7 | u16::from(value), at);
                    return;
                }
                let half = Control {
                    number: control.number.wrapping_add(FINE),
                    ..control
                };
                // Heard before it, it was taken for one of its own.
                let early = (control.number < FINE)
                    .then(|| self.all.get(&half))
                    .flatten()
                    .filter(|h| at - h.coarse_at <= PAIR_SECS)
                    .map(|h| h.coarse);
                if early.is_some() {
                    self.all.remove(&half);
                }
                let slide = self.all.entry(control).or_default();
                if let Some(fine) = early {
                    slide.fine = Some(fine);
                    slide.fine_at = at;
                }
                if slide.fine.is_some() && at - slide.fine_at <= PAIR_SECS {
                    slide.before += 1;
                }
                slide.coarse = value;
                slide.coarse_at = at;
                match slide.fine {
                    // Whole only with the half that is still to come.
                    Some(_) if slide.after >= slide.before => {}
                    Some(fine) => slide.put(u16::from(value) << 7 | u16::from(fine), at),
                    None => slide.put(u16::from(value) << 7 | u16::from(value), at),
                }
            }
        }
    }

    /// Whether the hand is at the end it was asked for by now.
    fn arrived(&mut self, now: f64) -> bool {
        if self.second.is_some() {
            return false;
        }
        let one = match self.first {
            Some((on, _)) => self.all.get_key_value(&on),
            None => self
                .all
                .iter()
                .filter(|(_, s)| s.is_a_hand())
                .max_by_key(|(_, s)| s.way()),
        };
        let Some((&on, slide)) = one else {
            return false;
        };
        let raw = slide.at;
        let still = now - slide.moved_at;
        let to_an_end = raw.min(FAR_END - raw);
        // The other end is the one it is not at.
        let (came, beside_the_first) = match self.first {
            None => (true, false),
            Some((_, first)) => (
                raw.abs_diff(first) >= LONG_WAY,
                raw.abs_diff(first) < FAR_END / 2,
            ),
        };
        let there = (to_an_end == 0 && !beside_the_first)
            || (to_an_end <= NEAR_AN_END && still > STILL_SECS && !beside_the_first)
            || (still > ENOUGH_SECS && slide.way() >= LONG_WAY);
        if !(came && there) {
            return false;
        }
        match self.first {
            None => self.first = Some((on, raw)),
            Some(_) => self.second = Some(raw),
        }
        true
    }

    fn ends(&self) -> Option<(u16, u16)> {
        Some((self.first?.1, self.second?))
    }

    fn job(&self, from: u16, to: u16) -> Option<Job> {
        let (on, _) = self.first?;
        let slide = self.all.get(&on)?;
        let fine = match slide.fine {
            Some(_) if slide.after >= slide.before => Fine::After,
            Some(_) => Fine::Before,
            None => Fine::None,
        };
        // The ends as far as it ever went: it may have bounced back a hair.
        let (from, to) = if from < to {
            (slide.low, slide.high)
        } else {
            (slide.high, slide.low)
        };
        Some(Job::Slide { on, fine, from, to })
    }
}

/// Everything that turns while a wheel is asked for.
#[derive(Debug, Clone, Default)]
struct Wheels {
    /// What went down under the hand, until it comes up again.
    down: Option<Control>,
    touch: Option<Control>,
    on_top: bool,
    let_go_at: f64,
    turned_at: f64,
    /// What each control said in the turn.
    said: BTreeMap<Control, Vec<u8>>,
    turn: Option<Turn>,
    steps_per_turn: u32,
    nudges: BTreeMap<Control, u32>,
    rim: Option<Control>,
}

impl Wheels {
    fn hear(&mut self, message: [u8; 3], control: Control, ask: Ask, at: f64) {
        if self.touch == Some(control) {
            let down = is_down(message);
            if self.on_top && !down {
                self.let_go_at = at;
            }
            self.on_top = down;
            return;
        }
        match ask {
            Ask::Touch => {
                // A button, whichever way it says it: a wheel under a hand
                // that trembles says neither 127 nor 0.
                let says_so = control.voice == Voice::Note
                    || (control.voice == Voice::Change && matches!(message[2], 0 | 127));
                if says_so && is_down(message) {
                    self.down.get_or_insert(control);
                } else if says_so && self.down == Some(control) {
                    self.touch = Some(control);
                    self.let_go_at = at;
                }
            }
            Ask::Round => {
                if control.voice == Voice::Change && (self.on_top || self.touch.is_none()) {
                    self.turned_at = at;
                    self.said.entry(control).or_default().push(message[2]);
                }
            }
            _ => {
                if control.voice == Voice::Change && !self.on_top {
                    self.turned_at = at;
                    *self.nudges.entry(control).or_default() += 1;
                }
            }
        }
    }

    /// The control that turned most, how it counts and how far it came.
    fn turned(&self) -> Option<(Control, TurnCode, i32)> {
        let (on, said) = self.said.iter().max_by_key(|(_, said)| said.len())?;
        let code = code_of(said);
        let steps = said
            .iter()
            .scan(None, |before, &v| Some(code.steps(v, before.replace(v))))
            .sum();
        Some((*on, code, steps))
    }

    fn count(&self) -> u32 {
        self.turned()
            .map_or(0, |(_, _, steps)| steps.unsigned_abs())
    }

    fn is_done(&mut self, ask: Ask, touches: bool, now: f64) -> bool {
        match ask {
            Ask::Touch => self.touch.is_some(),
            Ask::Round => {
                let since = if touches {
                    self.let_go_at
                } else {
                    self.turned_at
                };
                if self.on_top || self.said.is_empty() || now - since < LET_GO_SECS {
                    return false;
                }
                let Some((on, code, steps)) = self.turned() else {
                    return false;
                };
                if steps.unsigned_abs() < LEAST_TURN {
                    // A touch and no turn. Again.
                    self.said.clear();
                    return false;
                }
                self.turn = Some(Turn {
                    on,
                    code,
                    reversed: steps < 0,
                });
                self.steps_per_turn = steps.unsigned_abs();
                true
            }
            _ => {
                let most = self.nudges.iter().max_by_key(|(_, n)| **n);
                let Some((&on, &n)) = most else { return false };
                if n < LEAST_NUDGE || self.on_top || now - self.turned_at < NUDGED_SECS {
                    return false;
                }
                self.rim = Some(on);
                true
            }
        }
    }
}

/// How a wheel counts, from what it said in one turn.
fn code_of(said: &[u8]) -> TurnCode {
    let share = |range: std::ops::RangeInclusive<u8>| {
        said.iter().filter(|v| range.contains(v)).count() * 10 / said.len().max(1)
    };
    // Up to 31 steps a message on, or back; and around the middle.
    let (low, middle, high) = (share(0..=31), share(32..=95), share(96..=127));
    if low > 0 && middle > 0 && high > 0 {
        return TurnCode::Place;
    }
    if middle > low.max(high) {
        // Nothing but 65 and up is a wheel around the middle, or a sign bit
        // turned back. With a 1 or a 2 among them it is the sign bit.
        let on = said.iter().any(|v| (1..=31).contains(v));
        return if on { TurnCode::Sign } else { TurnCode::Middle };
    }
    if high > 0 || said.iter().any(|v| *v >= 120) {
        TurnCode::Twos
    } else if said.iter().any(|v| (65..=80).contains(v)) {
        TurnCode::Sign
    } else {
        TurnCode::NearZero
    }
}

#[cfg(test)]
mod tests;
