//! `dub rig-walk` — the timecode release test, spoken, with no keyboard.
//!
//! The rig checklist's needle-on-record items as one short talk. A voice names
//! a step, the records themselves say when it is done ([`Platter`]), and the
//! question after it is answered on the platter: hold the record still for
//! yes, pull it back for no. A record that simply plays on is no answer, or a
//! step nobody looked at would pass by itself.
//!
//! The answers go into the same run file as `dub rig-coach` writes, on the
//! checklist's own items, so `make rig` afterwards reads out only what is
//! left. The whole walk is one recording of both decks, with a log beside it
//! of what was asked and heard when.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use dub_audio::{AudioInput, InputOptions};

use crate::rig_coach::{
    self, command_line, new_header, parse_checklist, recording_device, render_run, run_file_name,
    stall_dir, stall_dumps, Answer, Item, Verdict, Voice,
};
use crate::rig_listen::{Platter, Reading, BLOCK};

const USAGE: &str =
    "usage: dub rig-walk [--open] [--device NAME] [--from STEP] [--list] [--mute]\n\
     --open              only what the first walk left open\n\
     [--take FILE.wav]   run it on a recording of both decks instead of the interface";

const CHECKLIST: &str = "docs/RIG-CHECKLIST.md";
const RUNS: &str = "docs/rig-runs";
const TAKES: &str = "testdata/rig-takes";

/// What has to be heard before a step is done.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Goal {
    /// Nothing the record could tell: the question comes with the step.
    Asked,
    /// The same, answered on this record only: the other is being worked on,
    /// or it is a real one that says nothing.
    AskedOf(Deck),
    /// The record plays this long without a break.
    Plays(f64),
    /// It falls silent, a lift or a hand, and plays on.
    Breaks,
    /// The hand turns it round this many times, then lets it play.
    Turns(u32),
    /// Pulled back, once: what "no" sounds like.
    PulledBack,
    /// Held still, once: what "yes" sounds like.
    HeldStill,
    /// The fader to one end, the other, and the middle again.
    Rides,
    /// The fader left this far up for this long.
    Stays(f64, f64),
    /// The interface goes and comes back.
    Replugged,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Deck {
    Left,
    Right,
    Both,
}

impl Deck {
    /// Whether the left (0) or right (1) turntable is meant.
    fn is(self, deck: usize) -> bool {
        match self {
            Self::Left => deck == 0,
            Self::Right => deck == 1,
            Self::Both => true,
        }
    }
}

struct Step {
    name: &'static str,
    deck: Deck,
    goal: Goal,
    says: &'static str,
    /// `None` when hearing it is all there is to know.
    asks: Option<&'static str>,
    /// The checklist items it answers, each by words only that item has.
    covers: &'static [&'static str],
}

const fn step(
    name: &'static str,
    deck: Deck,
    goal: Goal,
    says: &'static str,
    asks: Option<&'static str>,
    covers: &'static [&'static str],
) -> Step {
    Step {
        name,
        deck,
        goal,
        says,
        asks,
        covers,
    }
}

/// One talk from hello to thank you.
struct Round {
    hello: &'static str,
    steps: &'static [Step],
    /// Seconds before a step is said again, and at last left out.
    patience: f64,
}

static WHOLE: Round = Round {
    hello: HELLO,
    steps: STEPS,
    patience: 50.0,
};

/// What the first walk left open (2026-12-28), needle on record. The rest of
/// the short list has Dub closed, the Mac asleep or a side being ripped, and
/// stays with `make rig-short`.
static OPEN: Round = Round {
    hello: "The tests that are still open. Both decks on T C, a track with a steady beat on each. \
         Hold the record still for yes, pull it back for no.",
    steps: OPEN_STEPS,
    patience: 90.0,
};

const HELLO: &str = "Dub timecode test. About fifteen minutes, and you only need the records. \
     Both decks on T C, key lock on, and a track with a steady beat on each.";

const STEPS: &[Step] = &[
    step(
        "needle down",
        Deck::Left,
        Goal::Plays(4.0),
        "Put the needle on the left record, and let it play.",
        None,
        &[],
    ),
    step(
        "how yes sounds",
        Deck::Left,
        Goal::HeldStill,
        "I will ask you things. For yes, hold the record still for a moment, and let go. Try it.",
        None,
        &[],
    ),
    step(
        "how no sounds",
        Deck::Left,
        Goal::PulledBack,
        "For no, pull it back, and let go. Try that.",
        None,
        &[],
    ),
    step(
        "left locks",
        Deck::Left,
        Goal::Plays(5.0),
        "Now listen to the left deck.",
        Some("Do you hear the left track, and is it clean?"),
        &["both decks on TC → both lock from the records"],
    ),
    step(
        "right locks",
        Deck::Right,
        Goal::Plays(6.0),
        "Needle on the right record, and let it play.",
        Some("Do you hear the right track, and is it clean?"),
        &["both decks on TC → both lock from the records"],
    ),
    step(
        "left lift",
        Deck::Left,
        Goal::Breaks,
        "Left deck. Lift the needle, and put it down somewhere else.",
        Some("Did the track carry on, without a click?"),
        &["Lift the needle mid-play"],
    ),
    step(
        "right lift",
        Deck::Right,
        Goal::Breaks,
        "The same on the right. Lift it, and put it down somewhere else.",
        Some("Did the track carry on, without a click?"),
        &["Lift the needle mid-play"],
    ),
    step(
        "hand stop",
        Deck::Left,
        Goal::Breaks,
        "Left deck. Look at the waveform. Stop the record with your hand, and let it go again.",
        Some("Did the waveform keep its size all the way?"),
        &["Stop the platter by hand"],
    ),
    step(
        "fader ride",
        Deck::Left,
        Goal::Rides,
        "Left pitch fader. Slowly all the way to one end, then to the other end, then back to the middle.",
        Some("Did the tempo and the waveform follow, without a jump?"),
        &["Ride the pitch fader"],
    ),
    step(
        "key lock",
        Deck::Left,
        Goal::Stays(0.035, 10.0),
        "Left pitch fader to about plus six, and leave it there. Listen to the music.",
        Some("Is it still in its own key, with no warble?"),
        &["Key lock at a pitched platter, on music"],
    ),
    step(
        "left scratch",
        Deck::Left,
        Goal::Turns(16),
        "Fader back to the middle. Now scratch the left record, hard. Then let it play.",
        Some("Did sound and picture stay with your hand?"),
        &["Scratch hard"],
    ),
    step(
        "right scratch",
        Deck::Right,
        Goal::Turns(16),
        "Now the right record. Scratch it hard, then let it play.",
        Some("Did sound and picture stay with your hand?"),
        &["Scratch hard"],
    ),
    step(
        "mix",
        Deck::Both,
        Goal::Plays(20.0),
        "Now mix the two. Match them, and let both play.",
        Some("Do both waveforms run side by side with no jump, and does the phase meter show what you hear?"),
        &["Two decks beatmatched", "Waveforms never jump left/right"],
    ),
    step(
        "loop and lift",
        Deck::Left,
        Goal::Breaks,
        "Left deck. Switch a loop on. Then lift the needle, and put it back.",
        Some("Is the loop still running, and in time?"),
        &["Lift the needle mid-loop"],
    ),
    step(
        "keys",
        Deck::Both,
        Goal::Asked,
        "Loop off. On each deck, hit a hot cue and a loop, by the key printed on the pad.",
        Some("Did you find everything, without searching?"),
        &["Mid-mix, from the decks"],
    ),
    step(
        "echo out",
        Deck::Left,
        Goal::Asked,
        "Press echo out on the left deck, on the beat. Let it ring, then press it again.",
        Some("Did the echo sit on the beat, and did the tune come back clean?"),
        &["Echo Out over a tune"],
    ),
    step(
        "siren on the beat",
        Deck::Left,
        Goal::Asked,
        "Siren. Hold each tone over the tune, pressed on the beat, and turn the dub knob.",
        Some("Do the tones and the echo move with the beat?"),
        &["Siren, by ear over a tune"],
    ),
    step(
        "siren let go",
        Deck::Left,
        Goal::Asked,
        "Each tone once more, short, with the dub knob all the way up.",
        Some("Does every tone end when you let go, with a long tail and no howl?"),
        &["Siren: hold each tone", "Siren, by ear over a tune"],
    ),
    step(
        "quick scratch",
        Deck::Left,
        Goal::Turns(20),
        "Press a quick scratch pad on the left deck. Scratch it, then let it play.",
        Some("Does it feel right under your hand?"),
        &["Quick Scratch with a record"],
    ),
    step(
        "quick scratch turns",
        Deck::Left,
        Goal::Plays(12.0),
        "Let the record carry it round, a few turns. Watch the orange marker.",
        Some("Is the sound at the same place on the record every turn, and is the marker with it?"),
        &["Quick Scratch a short word"],
    ),
    step(
        "every turn and tone",
        Deck::Left,
        Goal::Turns(24),
        "Keep scratching. Switch every turn off and on, and the tone down and up. Then let it play.",
        Some("Was that without a click and without a jump?"),
        &["EVERY TURN off and on"],
    ),
    step(
        "prep and back",
        Deck::Both,
        Goal::Asked,
        "Both records playing. Press prep, then perf. Do that five times.",
        Some("Was the sound back within three seconds, every time?"),
        &["then PREP and straight back to PERF"],
    ),
    step(
        "cable",
        Deck::Both,
        Goal::Replugged,
        "Last one. Pull the U S B cable of the interface, and plug it straight back in.",
        Some("Did the music come back by itself, in a few seconds?"),
        &["with a quick slip"],
    ),
];

const OPEN_STEPS: &[Step] = &[
    step(
        "needle down",
        Deck::Left,
        Goal::Plays(4.0),
        "Put the needle on the left record, and let it play. The right record stands still.",
        None,
        &[],
    ),
    step(
        "quick scratch, tune playing",
        Deck::Left,
        Goal::Turns(8),
        "Left deck playing, right one standing. Press a quick scratch pad on the left deck, and scratch it. Then let it play.",
        Some("Did the song play on from the right deck, by itself, on INT?"),
        &["A Quick Scratch pad on a playing deck"],
    ),
    step(
        "quick scratch off",
        Deck::Left,
        Goal::AskedOf(Deck::Left),
        "Press the same pad again.",
        Some("Is the song back on the left deck, and the right deck as it was before?"),
        &["A Quick Scratch pad on a playing deck"],
    ),
    step(
        "quick scratch, tune stopped",
        Deck::Left,
        Goal::Breaks,
        "Now hold the left record still for three seconds. Press the pad while it stands. Look at the right deck, then let go.",
        Some("Did the song go over standing still, with the right deck still on T C?"),
        &["a deck that has stood for three seconds"],
    ),
    step(
        "the other record starts it",
        Deck::Right,
        Goal::Plays(4.0),
        "Needle on the right record, and let it play.",
        Some("Did the song start with the record?"),
        &["a deck that has stood for three seconds"],
    ),
    step(
        "instant double",
        Deck::Both,
        Goal::AskedOf(Deck::Left),
        "Quick scratch off. On the left deck, switch a loop and key lock on. Then make an instant double on the right.",
        Some("Do both decks play the same, in the same loop, with key lock on both? Answer on the left record."),
        &["Instant double with a loop and key lock on"],
    ),
    step(
        "master stays",
        Deck::Right,
        Goal::Turns(8),
        "Loops off. The left tune plays. Start another one on the right, in the headphones. Push it, brake it and scratch it. Then let it play.",
        Some("Did master stay on the left deck?"),
        &["One tune plays, start the next in the headphones"],
    ),
    step(
        "master moves",
        Deck::Left,
        Goal::Breaks,
        "Hold the left record for three seconds, and let go.",
        Some("Did master move to the right deck?"),
        &["One tune plays, start the next in the headphones"],
    ),
    step(
        "siren and another app",
        Deck::Left,
        Goal::Asked,
        "Hold a siren key, and switch to another app with command tab while you hold it. Then come back to Dub.",
        Some("Did the siren stop when you switched?"),
        &["Hold a siren key and switch to another app"],
    ),
    step(
        "snares",
        Deck::Left,
        Goal::Asked,
        "Preferences, F X. Try each of the three snares over the tune, with the dub knob from dry to full.",
        Some("Are they fat, with no metal in the tail, and not too loud against the tune?"),
        &["Snare over a tune"],
    ),
    step(
        "laser",
        Deck::Left,
        Goal::Asked,
        "Hold the laser over the tune.",
        Some("Does it fire on the beat until you let go?"),
        &["Snare over a tune"],
    ),
    step(
        "plugs swapped",
        Deck::Left,
        Goal::AskedOf(Deck::Right),
        "Left channel down on the mixer. Swap the two phono plugs of the left turntable, left for right. Play it, and press calibrate. The right record plays too, it takes your answer.",
        Some("Does the left deck play forward, and does the signal panel say in amber that the plugs are swapped? Answer on the right record."),
        &["Swap the left and right phono plugs"],
    ),
    step(
        "plugs back",
        Deck::Left,
        Goal::AskedOf(Deck::Right),
        "Put the two plugs back, play it, and press calibrate again.",
        Some("Is the amber line gone? Answer on the right record."),
        &["Swap the left and right phono plugs"],
    ),
    step(
        "cable, and wait",
        Deck::Both,
        Goal::Replugged,
        "Left deck on T C, right deck on INT, both playing. Pull the U S B cable of the interface. Wait until Dub says it is gone. Then plug it back in.",
        Some("Did a message say so, and did both decks keep their track and play on by themselves?"),
        &["One deck on INT, one on TC, both playing"],
    ),
    step(
        "cable, another port",
        Deck::Both,
        Goal::Replugged,
        "Pull it again while both play, and plug it into another U S B port.",
        Some("Did both decks play on by themselves again?"),
        &["plug it back into another"],
    ),
    step(
        "real record",
        Deck::Right,
        Goal::AskedOf(Deck::Left),
        "Last two. Put a real record on the right deck, set it to through, and drop the needle. The left record plays on, it takes your answer.",
        Some("Is the sound there with the needle, with no delay? Answer on the left record."),
        &["Drop a real record"],
    ),
    step(
        "lines on a real record",
        Deck::Right,
        Goal::AskedOf(Deck::Left),
        "Let it play until the tempo is solid. Then watch its beat lines for a while.",
        Some("Do the lines sit on the kicks and hold still, and does the tempo lamp flash on the beat? Answer on the left record."),
        &["Once the BPM is solid"],
    ),
];

/// What the records did since the step came up.
#[derive(Debug, Clone, Copy, Default)]
struct Hands {
    /// Forward near its own speed, without a break.
    steady: f64,
    /// Standing still or lifted, without a break.
    silent: f64,
    broke: bool,
    turns: u32,
    /// Which way the hand last went.
    ahead: Option<bool>,
    /// The speed over the last second of steady play, against the record's.
    pitch: f64,
    up: bool,
    down: bool,
    stayed: f64,
}

impl Hands {
    fn feel(&mut self, reading: Reading, goal: Goal) {
        let Reading { secs, rate, .. } = reading;
        if rate.abs() < 0.08 {
            self.silent += secs;
            self.broke |= self.silent >= 0.4;
        } else {
            self.silent = 0.0;
        }
        if rate.abs() > 0.25 {
            let ahead = rate > 0.0;
            if self.ahead.is_some_and(|was| was != ahead) {
                self.turns += 1;
            }
            self.ahead = Some(ahead);
        }
        if (0.8..1.2).contains(&rate) {
            if self.steady == 0.0 {
                self.pitch = rate - 1.0;
            }
            self.steady += secs;
            self.pitch += (rate - 1.0 - self.pitch) * (secs / 0.4).min(1.0);
        } else {
            self.steady = 0.0;
            self.stayed = 0.0;
        }
        if self.steady > 1.0 {
            self.up |= self.pitch > 0.045;
            self.down |= self.pitch < -0.045;
        }
        if let Goal::Stays(least, _) = goal {
            if self.steady > 1.0 && self.pitch >= least {
                self.stayed += secs;
            } else {
                self.stayed = 0.0;
            }
        }
    }

    fn did(&self, goal: Goal) -> bool {
        match goal {
            Goal::Asked | Goal::AskedOf(_) => true,
            Goal::Plays(secs) => self.steady >= secs,
            Goal::Breaks => self.broke && self.steady >= 2.0,
            Goal::Turns(times) => self.turns >= times && self.steady >= 2.0,
            Goal::Rides => self.up && self.down && self.steady >= 2.0 && self.pitch.abs() < 0.012,
            Goal::Stays(_, secs) => self.stayed >= secs,
            Goal::HeldStill | Goal::PulledBack | Goal::Replugged => false,
        }
    }
}

/// An answer on the platter: which way it was meant shows once the record is
/// let go, because a hand that pulls back stops it first.
#[derive(Debug, Clone, Copy, Default)]
struct Sign {
    held: f64,
    back: f64,
    on: f64,
    /// Times it was pulled back: more than once is a scratch, not an answer.
    pulls: u32,
    pulling: bool,
    /// Where the record was before the hand came.
    from: Option<f64>,
}

/// A record let go is where it was. One that comes back further off than this
/// had its needle lifted, which is silent like a held one but no answer.
const ELSEWHERE: f64 = 2.5;
/// How long a let-go record may take to say where it is.
const FINDS_ITSELF: f64 = 1.2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Said {
    Yes,
    No,
    Unclear,
}

impl Sign {
    fn feel(&mut self, reading: Reading) -> Option<Said> {
        let Reading { secs, rate, place } = reading;
        if self.back + self.held < 0.05 {
            self.from = place.or(self.from);
        }
        if rate < -0.25 && !self.pulling {
            self.pulling = true;
            self.pulls += 1;
        } else if rate > 0.25 {
            self.pulling = false;
        }
        if rate < -0.1 {
            self.back += -rate * secs;
            self.on = 0.0;
        } else if rate.abs() < 0.08 {
            self.held += secs;
            self.on = 0.0;
        } else if rate > 0.6 {
            self.on += secs;
        }
        if self.on < 0.4 {
            return None;
        }
        if self.from.is_some() && place.is_none() && self.on < FINDS_ITSELF {
            return None;
        }
        let sign = std::mem::replace(
            self,
            Self {
                from: place,
                ..Self::default()
            },
        );
        let moved = place
            .zip(sign.from)
            .map_or(0.0, |(to, from)| (to - from).abs());
        if moved > ELSEWHERE + sign.back || sign.pulls > 1 {
            None
        } else if sign.back >= 0.25 {
            Some(Said::No)
        } else if sign.back < 0.12 && sign.held >= 0.2 {
            // On the SL 3 a quick stop is a third of a second (2026-12-28).
            Some(Said::Yes)
        } else if sign.back >= 0.12 {
            Some(Said::Unclear)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Doing,
    Asking,
}

/// One line of the log, and what the voice says about it.
#[derive(Debug, Clone, PartialEq)]
struct Line {
    says: String,
    log: String,
}

/// The walk itself: no device, no voice, no clock of its own.
struct Walk {
    round: &'static Round,
    at: usize,
    stage: Stage,
    begun: bool,
    /// When the voice last stopped, on the caller's clock.
    waiting_since: Option<f64>,
    reminded: u32,
    hands: [Hands; 2],
    signs: [Sign; 2],
    said: Option<Said>,
    was_gone: bool,
    answers: Vec<(usize, Verdict)>,
}

/// The first step waits for someone to walk over to the decks.
const PATIENCE_AT_FIRST: f64 = 120.0;
const REMINDERS: u32 = 3;

impl Walk {
    fn new(round: &'static Round, from: usize) -> Self {
        Self {
            round,
            at: from,
            stage: Stage::Doing,
            begun: false,
            waiting_since: None,
            reminded: 0,
            hands: Default::default(),
            signs: Default::default(),
            said: None,
            was_gone: false,
            answers: Vec::new(),
        }
    }

    fn step(&self) -> Option<&'static Step> {
        self.round.steps.get(self.at)
    }

    /// One reading of the left (0) or right (1) record.
    fn hear(&mut self, deck: usize, reading: Reading) {
        let Some(step) = self.step() else { return };
        self.hands[deck].feel(reading, step.goal);
        let listens = match (self.stage, step.goal) {
            (_, Goal::AskedOf(own)) => own.is(deck),
            (_, Goal::HeldStill | Goal::PulledBack) | (Stage::Asking, _) => true,
            _ => false,
        };
        if self.begun && listens {
            if let Some(said) = self.signs[deck].feel(reading) {
                self.said = Some(said);
            }
        }
    }

    fn done(&self, step: &Step) -> bool {
        match step.goal {
            Goal::HeldStill => self.said == Some(Said::Yes),
            Goal::PulledBack => self.said == Some(Said::No),
            goal => match step.deck {
                Deck::Left => self.hands[0].did(goal),
                Deck::Right => self.hands[1].did(goal),
                Deck::Both => self.hands.iter().all(|h| h.did(goal)),
            },
        }
    }

    /// What to say now, if anything. `speaking`: the voice is not done with
    /// the last line. `plugged`: the interface is there.
    fn tick(&mut self, now: f64, speaking: bool, plugged: bool) -> Option<Line> {
        let step = self.step()?;
        if !self.begun {
            self.begun = true;
            let hello = if self.at == 0 { self.round.hello } else { "" };
            return Some(self.come_up(hello));
        }
        self.was_gone |= !plugged;
        if self.stage == Stage::Asking {
            // An answer may cut the question short.
            match self.said.take() {
                Some(Said::Yes) => return Some(self.answer(Verdict::Pass, "Good.")),
                Some(Said::No) => return Some(self.answer(Verdict::Fail, "Noted.")),
                Some(Said::Unclear) => {
                    return Some(self.again(
                        "I could not tell. Hold it still for yes, or pull it back for no.",
                    ));
                }
                None => {}
            }
        }
        if speaking {
            self.waiting_since = None;
            return None;
        }
        if self.stage == Stage::Doing {
            let done = if step.goal == Goal::Replugged {
                self.was_gone && plugged
            } else {
                self.done(step)
            };
            if done {
                return Some(self.ask(step));
            }
        }
        let since = *self.waiting_since.get_or_insert(now);
        let patience = if self.at == 0 {
            PATIENCE_AT_FIRST
        } else {
            self.round.patience
        };
        if now - since < patience {
            return None;
        }
        if self.reminded >= REMINDERS {
            return Some(self.answer(Verdict::Skip, "We leave that one out."));
        }
        let line = match (self.stage, step.asks) {
            (Stage::Asking, Some(asks)) => format!("{asks} Hold for yes, pull back for no."),
            _ => format!("Once more. {}", step.says),
        };
        Some(self.again(&line))
    }

    fn come_up(&mut self, lead: &str) -> Line {
        self.stage = Stage::Doing;
        self.waiting_since = None;
        self.reminded = 0;
        self.hands = Default::default();
        self.signs = Default::default();
        self.said = None;
        self.was_gone = false;
        let Some(step) = self.step() else {
            return Line {
                says: lead.to_string(),
                log: "end".to_string(),
            };
        };
        let mut says = format!("{lead} {}", step.says).trim().to_string();
        if let (Goal::Asked | Goal::AskedOf(_), Some(asks)) = (step.goal, step.asks) {
            self.stage = Stage::Asking;
            let _ = write!(says, " Take your time. Then tell me. {asks}");
        }
        Line {
            says,
            log: format!("step {} {}", self.at + 1, step.name),
        }
    }

    fn ask(&mut self, step: &Step) -> Line {
        let Some(asks) = step.asks else {
            self.at += 1;
            let mut line = self.come_up("Good.");
            line.log = format!("heard {}; {}", step.name, line.log);
            return line;
        };
        self.stage = Stage::Asking;
        self.waiting_since = None;
        self.reminded = 0;
        self.signs = Default::default();
        self.said = None;
        Line {
            says: asks.to_string(),
            log: format!("heard {}", step.name),
        }
    }

    fn again(&mut self, says: &str) -> Line {
        self.waiting_since = None;
        self.reminded += 1;
        Line {
            says: says.to_string(),
            log: "again".to_string(),
        }
    }

    fn answer(&mut self, verdict: Verdict, lead: &str) -> Line {
        let name = self.step().map_or("", |s| s.name);
        self.answers.push((self.at, verdict));
        self.at += 1;
        let mut line = self.come_up(lead);
        line.log = format!("{} {name}; {}", verdict.word(), line.log);
        line
    }
}

/// The steps that ask about an item.
fn steps_for(round: &Round, item: &Item) -> Vec<usize> {
    (0..round.steps.len())
        .filter(|&s| {
            round.steps[s]
                .covers
                .iter()
                .any(|words| item.text.contains(words))
        })
        .collect()
}

/// The checklist items a walk settles: failed if any of its steps failed,
/// passed if all of them passed, and otherwise left for `make rig`.
fn settle(
    round: &Round,
    items: &[Item],
    answers: &[(usize, Verdict)],
) -> BTreeMap<String, (Verdict, String)> {
    let mut out = BTreeMap::new();
    for item in items {
        let steps = steps_for(round, item);
        if steps.is_empty() {
            continue;
        }
        let given = |s: &usize| {
            answers
                .iter()
                .rev()
                .find(|(at, _)| at == s)
                .map(|(_, v)| *v)
        };
        let failed: Vec<&str> = steps
            .iter()
            .filter(|s| given(s) == Some(Verdict::Fail))
            .map(|&s| round.steps[s].name)
            .collect();
        if !failed.is_empty() {
            let note = format!("walk: no at {}", failed.join(", "));
            out.insert(item.id.clone(), (Verdict::Fail, note));
        } else if steps.iter().all(|s| given(s) == Some(Verdict::Pass)) {
            out.insert(item.id.clone(), (Verdict::Pass, String::new()));
        }
    }
    out
}

/// The interface's two turntable pairs, there or not.
struct Decks {
    device: String,
    channels: Vec<i32>,
    input: Option<AudioInput>,
    /// The last count of the driver's calls, and when it last moved.
    calls: (u64, Instant),
    tried: Instant,
}

/// A driver that hasn't called for this long is an interface that is gone.
const GONE: Duration = Duration::from_millis(700);

impl Decks {
    fn open(device: &str) -> Result<Self> {
        let first = crate::device_profiles::match_device(device)
            .map_or((0, 2), |p| (p.deck_a_zero_based(), p.deck_b_zero_based()));
        let pair = |at: u32| [at as i32, at as i32 + 1];
        let mut decks = Self {
            device: device.to_string(),
            channels: [pair(first.0), pair(first.1)].concat(),
            input: None,
            calls: (0, Instant::now()),
            tried: Instant::now(),
        };
        decks.input = Some(decks.start()?);
        decks.calls = (0, Instant::now());
        Ok(decks)
    }

    fn start(&self) -> Result<AudioInput> {
        AudioInput::start_with_options(&InputOptions {
            device_name: Some(self.device.clone()),
            channels: 4,
            channel_map: Some(self.channels.clone()),
            output_pairs: Some(vec![(0, 1), (2, 3)]),
            ringbuf_frames: 192_000,
            ..InputOptions::default()
        })
        .with_context(|| format!("listening to {}", self.device))
    }

    fn plugged(&mut self) -> bool {
        if let Some(input) = &self.input {
            let calls = input.callback_count();
            if calls != self.calls.0 {
                self.calls = (calls, Instant::now());
            } else if self.calls.1.elapsed() > GONE {
                self.input = None;
                self.tried = Instant::now();
            }
        } else if self.tried.elapsed() > Duration::from_secs(1) {
            self.tried = Instant::now();
            self.input = self.start().ok();
            self.calls = (0, Instant::now());
        }
        self.input.is_some()
    }

    /// One block of both decks, once both have it.
    fn read(&mut self, blocks: &mut [Vec<f32>; 2]) -> bool {
        let Some(input) = self.input.as_mut() else {
            return false;
        };
        if (0..2).any(|d| input.available_pair(d) < BLOCK * 2) {
            return false;
        }
        for (deck, block) in blocks.iter_mut().enumerate() {
            input.read_into_pair(deck, block);
        }
        true
    }
}

/// The recording of the walk and the log beside it.
struct Tape {
    wav: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
    log: std::fs::File,
    frames: u64,
    rate: f64,
}

impl Tape {
    fn new(path: &Path, rate: f32) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        let spec = hound::WavSpec {
            channels: 4,
            sample_rate: rate as u32,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let wav = hound::WavWriter::create(path, spec)
            .with_context(|| format!("creating {}", path.display()))?;
        Ok(Self {
            wav,
            log: std::fs::File::create(path.with_extension("log"))?,
            frames: 0,
            rate: f64::from(rate),
        })
    }

    fn write(&mut self, blocks: &[Vec<f32>; 2]) -> Result<()> {
        self.frames += BLOCK as u64;
        for (left, right) in blocks[0].chunks_exact(2).zip(blocks[1].chunks_exact(2)) {
            for sample in left.iter().chain(right) {
                self.wav.write_sample(*sample)?;
            }
        }
        Ok(())
    }

    fn secs(&self) -> f64 {
        self.frames as f64 / self.rate
    }

    /// The seconds are the recording's own; a header kept up to date means a
    /// walk that is cut off leaves a file that opens.
    fn note(&mut self, line: &str) -> Result<()> {
        writeln!(self.log, "{:9.2}  {line}", self.secs())?;
        self.wav.flush()?;
        Ok(())
    }
}

struct Args {
    round: &'static Round,
    device: Option<String>,
    from: usize,
    list: bool,
    mute: bool,
    take: Option<PathBuf>,
}

fn parse_args(args: &[String]) -> Result<Args> {
    let mut out = Args {
        round: &WHOLE,
        device: None,
        from: 0,
        list: false,
        mute: false,
        take: None,
    };
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let mut value = || {
            rest.next()
                .cloned()
                .ok_or_else(|| anyhow!("{flag} expects a value"))
        };
        match flag.as_str() {
            "--open" => out.round = &OPEN,
            "--list" => out.list = true,
            "--mute" => out.mute = true,
            "--device" => out.device = Some(value()?),
            "--take" => out.take = Some(PathBuf::from(value()?)),
            "--from" => {
                let step: usize = value()?.parse().context("--from not a number")?;
                out.from = step.checked_sub(1).context("--from counts from 1")?;
            }
            other => bail!("unknown rig-walk argument: {other}\n{USAGE}"),
        }
    }
    // After the loop: which round it is may come behind it.
    let steps = out.round.steps.len();
    if out.from >= steps {
        bail!("--from is a step from 1 to {steps}");
    }
    Ok(out)
}

/// `dub rig-walk` — see the module docs.
///
/// # Errors
/// No interface, a checklist that can't be read, or a run that can't be
/// written.
pub(crate) fn run(args: &[String]) -> Result<()> {
    let args = parse_args(args)?;
    if args.list {
        for (n, step) in args.round.steps.iter().enumerate() {
            println!("{:>3}  {}", n + 1, step.says);
            if let Some(asks) = step.asks {
                println!("     {asks}");
            }
        }
        return Ok(());
    }
    let markdown = std::fs::read_to_string(CHECKLIST)
        .with_context(|| format!("reading {CHECKLIST} (run from the repository root)"))?;
    let items: Vec<Item> = parse_checklist(&markdown)
        .into_iter()
        .filter(|i| i.tag == "hands")
        .collect();
    if let Some(take) = &args.take {
        return replay(take, &items, args.round, args.from);
    }

    let (device, _) = recording_device(args.device.as_deref())
        .ok_or_else(|| anyhow!("no DJ interface plugged in"))?;
    if command_line("pgrep", &["-x", "Dub"]).is_none() {
        bail!("Dub is not open: start it first, the walk listens beside it");
    }
    let mut decks = Decks::open(&device)?;
    let rate = decks
        .input
        .as_ref()
        .map_or(48_000.0, AudioInput::sample_rate);

    let header = new_header("hands");
    let run_file = PathBuf::from(RUNS).join(run_file_name(&header));
    let stem = run_file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned());
    let tape_path = PathBuf::from(TAKES)
        .join(stem.unwrap_or_else(|| "walk".to_string()))
        .join("walk.wav");
    let mut tape = Tape::new(&tape_path, rate)?;
    let mut voice = Voice::new(args.mute);
    let stalls_in = stall_dir();
    let mut stalls_seen = stall_dumps(stalls_in.as_deref());
    let mut stalls: Vec<(usize, String)> = Vec::new();

    let mut platters = [Platter::new(rate), Platter::new(rate)];
    let mut blocks = [vec![0.0; BLOCK * 2], vec![0.0; BLOCK * 2]];
    let mut walk = Walk::new(args.round, args.from);
    let clock = Instant::now();
    println!("listening to {device}; recording {}", tape_path.display());
    while walk.step().is_some() {
        let plugged = decks.plugged();
        while decks.read(&mut blocks) {
            tape.write(&blocks)?;
            for deck in 0..2 {
                walk.hear(deck, platters[deck].hear(&blocks[deck]));
            }
        }
        let step = walk.at;
        if let Some(line) = walk.tick(clock.elapsed().as_secs_f64(), voice.speaking(), plugged) {
            let now = stall_dumps(stalls_in.as_deref());
            for stall in now.difference(&stalls_seen) {
                tape.note(&format!(
                    "stall during {}: {stall}",
                    args.round.steps[step].name
                ))?;
                stalls.push((step, stall.clone()));
            }
            stalls_seen = now;
            tape.note(&line.log)?;
            println!("{:>7.0} s  {}", tape.secs(), line.says);
            voice.say(&line.says);
            write_run(&run_file, &header, &items, &walk, &tape_path, &stalls)?;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    voice.finish();

    for (platter, side) in platters.iter().zip(["left", "right"]) {
        let record = platter
            .record()
            .unwrap_or_else(|| "nothing heard".to_string());
        let plugs = if platter.plugs_swapped() {
            ", plugs swapped"
        } else {
            ""
        };
        tape.note(&format!("{side}: {record}{plugs}"))?;
    }
    let summary = summary(&walk);
    tape.note(&summary)?;
    println!("{summary}\nwritten to {}", run_file.display());
    voice.say(&format!("That was it. {summary} Thank you."));
    voice.finish();
    Ok(())
}

fn summary(walk: &Walk) -> String {
    let named = |v: Verdict| -> Vec<&str> {
        walk.answers
            .iter()
            .filter(|(_, a)| *a == v)
            .map(|(s, _)| walk.round.steps[*s].name)
            .collect()
    };
    let mut out = format!("{} good.", named(Verdict::Pass).len());
    for (verdict, words) in [(Verdict::Fail, "To look at"), (Verdict::Skip, "Left out")] {
        let steps = named(verdict);
        if !steps.is_empty() {
            let _ = write!(out, " {words}: {}.", steps.join(", "));
        }
    }
    out
}

/// After every answer, so a walk that is broken off keeps what it has.
fn write_run(
    path: &Path,
    header: &rig_coach::RunHeader,
    items: &[Item],
    walk: &Walk,
    take: &Path,
    stalls: &[(usize, String)],
) -> Result<()> {
    let settled = settle(walk.round, items, &walk.answers);
    if settled.is_empty() {
        return Ok(());
    }
    let during = |id: &str| -> Vec<String> {
        let steps = items
            .iter()
            .find(|i| i.id == id)
            .map(|item| steps_for(walk.round, item));
        let steps = steps.unwrap_or_default();
        let own = stalls.iter().filter(|(at, _)| steps.contains(at));
        own.map(|(_, name)| name.clone()).collect()
    };
    let answers: BTreeMap<String, Answer> = settled
        .into_iter()
        .map(|(id, (verdict, note))| {
            let answer = Answer {
                verdict,
                note,
                stalls: during(&id),
                take: Some(take.display().to_string()),
            };
            (id, answer)
        })
        .collect();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    std::fs::write(path, render_run(header, items, &answers))
        .with_context(|| format!("writing {}", path.display()))
}

/// How long the voice needs for a line, near enough for a run without one.
fn speech_secs(line: &str) -> f64 {
    line.split_whitespace().count() as f64 / 3.0
}

/// The walk over a recording of both decks: nothing is spoken or written.
fn replay(take: &Path, items: &[Item], round: &'static Round, from: usize) -> Result<()> {
    let mut reader =
        hound::WavReader::open(take).with_context(|| format!("opening {}", take.display()))?;
    let spec = reader.spec();
    if spec.channels != 4 {
        bail!(
            "{} has {} channels, not both decks' 4",
            take.display(),
            spec.channels
        );
    }
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let full = (1_i64 << (spec.bits_per_sample - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|s| s as f32 / full))
                .collect::<Result<_, _>>()?
        }
    };
    let walk = Walk::new(round, from);
    let walk = walk_through(&samples, spec.sample_rate as f32, walk, |secs, says| {
        println!("{secs:>7.1} s  {says}");
    });
    println!("{}", summary(&walk));
    for (id, (verdict, note)) in settle(round, items, &walk.answers) {
        println!("{} {id} {note}", verdict.word());
    }
    Ok(())
}

fn walk_through(both: &[f32], rate: f32, mut walk: Walk, mut said: impl FnMut(f64, &str)) -> Walk {
    let mut platters = [Platter::new(rate), Platter::new(rate)];
    let mut quiet_from = 0.0;
    for (n, frames) in both.chunks_exact(BLOCK * 4).enumerate() {
        let now = (n * BLOCK) as f64 / f64::from(rate);
        for (deck, platter) in platters.iter_mut().enumerate() {
            let own: Vec<f32> = frames
                .chunks_exact(4)
                .flat_map(|f| [f[deck * 2], f[deck * 2 + 1]])
                .collect();
            walk.hear(deck, platter.hear(&own));
        }
        if let Some(line) = walk.tick(now, now < quiet_from, true) {
            quiet_from = now + speech_secs(&line.says);
            said(now, &line.says);
        }
    }
    walk
}

#[cfg(test)]
mod tests {
    use super::*;
    use dub_timecode::signal::Generator;
    use dub_timecode::Format;

    const REAL: &str = include_str!("../../../docs/RIG-CHECKLIST.md");
    const SR: f32 = 48_000.0;

    fn hands_items() -> Vec<Item> {
        parse_checklist(REAL)
            .into_iter()
            .filter(|i| i.tag == "hands")
            .collect()
    }

    /// Two turntables and somebody at them, who does what the voice says.
    struct Dj {
        records: [Generator; 2],
        platters: [Platter; 2],
        walk: Walk,
        now: f64,
        quiet_from: f64,
        plugged: bool,
        heard: Vec<String>,
    }

    impl Dj {
        fn new(from: usize) -> Self {
            Self::on(&WHOLE, from)
        }

        fn on(round: &'static Round, from: usize) -> Self {
            Self {
                records: [
                    Generator::new(Format::SeratoCv02, SR),
                    Generator::new(Format::TraktorMk2, SR),
                ],
                platters: [Platter::new(SR), Platter::new(SR)],
                walk: Walk::new(round, from),
                now: 0.0,
                quiet_from: 0.0,
                plugged: true,
                heard: Vec::new(),
            }
        }

        /// `secs` with the records at these speeds.
        fn turn(&mut self, secs: f64, speed: impl Fn(f64) -> [f64; 2]) {
            let block_secs = BLOCK as f64 / f64::from(SR);
            let mut block = vec![0.0; BLOCK * 2];
            for n in 0..(secs / block_secs) as usize {
                let rates = speed(n as f64 * block_secs);
                for (deck, &rate) in rates.iter().enumerate() {
                    let level = 0.3 * rate.abs().min(1.0) as f32;
                    self.records[deck].render(&mut block, rate, level);
                    self.walk.hear(deck, self.platters[deck].hear(&block));
                }
                self.now += block_secs;
                if let Some(line) =
                    self.walk
                        .tick(self.now, self.now < self.quiet_from, self.plugged)
                {
                    self.quiet_from = self.now + speech_secs(&line.says);
                    self.heard.push(line.says);
                }
            }
        }

        fn play(&mut self, secs: f64) {
            self.turn(secs, |_| [1.0, 1.0]);
        }

        /// Wait for the voice, then move one record and let it play.
        fn moves(&mut self, deck: usize, secs: f64, speed: impl Fn(f64) -> f64) {
            let left = self.quiet_from - self.now;
            self.play(left.max(0.0) + 0.3);
            self.turn(secs, |t| {
                let mut both = [1.0, 1.0];
                both[deck] = speed(t);
                both
            });
            self.play(2.6);
        }

        fn does(&mut self, step: &Step) {
            let deck = usize::from(step.deck == Deck::Right);
            match step.goal {
                Goal::Asked | Goal::AskedOf(_) => {}
                Goal::Plays(secs) => self.play(self.quiet_from - self.now + secs + 0.5),
                Goal::Breaks | Goal::HeldStill => self.moves(deck, 1.0, |_| 0.0),
                Goal::PulledBack => self.moves(deck, 0.8, |_| -0.9),
                Goal::Turns(times) => self.moves(deck, f64::from(times) * 0.27 + 1.0, |t| {
                    1.5 * (t * 12.0).sin()
                }),
                Goal::Rides => {
                    self.moves(deck, 12.0, |t| {
                        1.0 + 0.08 * (t * std::f64::consts::TAU / 12.0).sin()
                    });
                }
                Goal::Stays(..) => self.moves(deck, 13.0, |_| 1.06),
                Goal::Replugged => {
                    self.plugged = false;
                    self.play(2.0);
                    self.plugged = true;
                    self.play((self.quiet_from - self.now).max(0.0) + 0.1);
                }
            }
        }

        fn says(&mut self, yes: bool) {
            self.says_on(0, yes);
        }

        fn says_on(&mut self, deck: usize, yes: bool) {
            let speed = if yes { 0.0 } else { -0.8 };
            self.moves(deck, 0.8, |_| speed);
        }
    }

    /// Does every step, and answers no to the ones named.
    fn walk_with(round: &'static Round, no: &[&str]) -> Dj {
        let mut dj = Dj::on(round, 0);
        dj.play(0.1);
        for (n, step) in round.steps.iter().enumerate() {
            assert_eq!(dj.walk.at, n, "{}: {:?}", step.name, dj.heard.last());
            dj.does(step);
            if step.asks.is_some() {
                let on = usize::from(step.goal == Goal::AskedOf(Deck::Right));
                dj.says_on(on, !no.contains(&step.name));
            }
        }
        dj
    }

    #[test]
    fn a_whole_walk_without_a_key() {
        let dj = walk_with(&WHOLE, &["right lift", "siren let go"]);
        assert!(dj.walk.step().is_none());
        for (at, verdict) in &dj.walk.answers {
            let no = ["right lift", "siren let go"].contains(&STEPS[*at].name);
            let want = if no { Verdict::Fail } else { Verdict::Pass };
            assert_eq!(*verdict, want, "{}", STEPS[*at].name);
        }
        let settled = settle(&WHOLE, &hands_items(), &dj.walk.answers);
        let (verdict, note) = settled
            .iter()
            .find(|(id, _)| {
                hands_items()
                    .iter()
                    .any(|i| i.id == **id && i.text.contains("Lift the needle mid-play"))
            })
            .map(|(_, v)| v.clone())
            .expect("the lift is in the list");
        assert_eq!(
            (verdict, note.as_str()),
            (Verdict::Fail, "walk: no at right lift")
        );
    }

    #[test]
    fn the_open_ones_without_a_key() {
        let dj = walk_with(&OPEN, &["plugs back"]);
        assert!(dj.walk.step().is_none());
        let settled = settle(&OPEN, &hands_items(), &dj.walk.answers);
        let failed: Vec<&str> = settled
            .values()
            .filter(|(verdict, _)| *verdict == Verdict::Fail)
            .map(|(_, note)| note.as_str())
            .collect();
        assert_eq!(failed, ["walk: no at plugs back"]);
        assert_eq!(settled.len(), 11);
    }

    /// The left turntable with its plugs swapped runs backwards, and stands
    /// still while they are changed: neither is the answer asked of the right.
    #[test]
    fn the_deck_being_worked_on_does_not_answer() {
        let at = OPEN_STEPS
            .iter()
            .position(|s| s.name == "plugs swapped")
            .expect("in the list");
        let mut dj = Dj::on(&OPEN, at - 1);
        dj.play(8.0);
        dj.says(true);
        assert_eq!(dj.walk.at, at);
        dj.turn(4.0, |_| [0.0, 1.0]);
        dj.turn(4.0, |_| [-1.0, 1.0]);
        dj.turn(1.0, |_| [0.0, 1.0]);
        dj.play(3.0);
        assert_eq!(dj.walk.at, at, "{:?}", dj.walk.answers);
        dj.says_on(1, true);
        assert_eq!(dj.walk.answers.last(), Some(&(at, Verdict::Pass)));
    }

    #[test]
    fn a_record_that_plays_on_is_no_answer() {
        let mut dj = Dj::new(3);
        dj.play(40.0);
        assert_eq!((dj.walk.at, dj.walk.stage), (3, Stage::Asking));
        assert!(dj.walk.answers.is_empty());
    }

    #[test]
    fn a_quick_stop_is_a_yes() {
        let mut dj = Dj::new(3);
        dj.play(12.0);
        dj.moves(0, 0.32, |_| 0.0);
        assert_eq!(dj.walk.answers, [(3, Verdict::Pass)]);
    }

    #[test]
    fn a_scratch_is_no_answer() {
        let mut dj = Dj::new(3);
        dj.play(12.0);
        assert_eq!(dj.walk.stage, Stage::Asking);
        dj.moves(0, 3.0, |t| 1.5 * (t * 12.0).sin());
        dj.moves(1, 2.0, |t| 1.2 * (t * 8.0).cos());
        assert!(dj.walk.answers.is_empty(), "{:?}", dj.walk.answers);
        dj.says(false);
        assert_eq!(dj.walk.answers, [(3, Verdict::Fail)]);
    }

    #[test]
    fn a_lifted_needle_is_no_answer() {
        let mut dj = Dj::new(3);
        for record in &mut dj.records {
            assert!(record.enable_absolute(Format::SeratoCv02, 0.3));
        }
        dj.play(12.0);
        assert_eq!(dj.walk.stage, Stage::Asking);
        dj.turn(1.5, |_| [0.0, 1.0]);
        dj.records[0].skip_cycles(60_000);
        dj.play(3.0);
        assert!(dj.walk.answers.is_empty(), "{:?}", dj.walk.answers);
        dj.says(true);
        assert_eq!(dj.walk.answers, [(3, Verdict::Pass)]);
    }

    #[test]
    fn nobody_there_is_reminded_and_then_left_alone() {
        let mut dj = Dj::new(5);
        dj.turn(260.0, |_| [0.0, 0.0]);
        assert_eq!(dj.walk.answers.first(), Some(&(5, Verdict::Skip)));
        assert!(
            dj.heard
                .iter()
                .filter(|l| l.starts_with("Once more"))
                .count()
                >= 3
        );
        let settled = settle(&WHOLE, &hands_items(), &dj.walk.answers);
        assert!(
            settled.is_empty(),
            "a step left out settles nothing: {settled:?}"
        );
    }

    #[test]
    fn every_step_answers_an_item_of_the_checklist() {
        let items = hands_items();
        for step in STEPS.iter().chain(OPEN_STEPS) {
            assert_eq!(step.asks.is_none(), step.covers.is_empty(), "{}", step.name);
            for words in step.covers {
                let found = items.iter().filter(|i| i.text.contains(words)).count();
                assert_eq!(found, 1, "{}: “{words}”", step.name);
            }
        }
    }

    #[test]
    fn parses_arguments() {
        let parse =
            |a: &[&str]| parse_args(&a.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());
        let args = parse(&["--device", "SL 3", "--from", "4", "--mute"]).expect("valid");
        assert_eq!(
            (args.device.as_deref(), args.from, args.mute),
            (Some("SL 3"), 3, true)
        );
        let open = parse(&["--from", "17", "--open"]).expect("valid");
        assert_eq!((open.round.steps.len(), open.from), (17, 16));
        assert!(parse(&["--from", "18", "--open"]).is_err());
        assert!(parse(&["--from", "0"]).is_err());
        assert!(parse(&["--from", "99"]).is_err());
        assert!(parse(&["--loud"]).is_err());
    }
}
