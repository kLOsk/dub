//! A controller standing in for the rig: two turntables and a mixer that are
//! not there (PRD §5.6).
//!
//! What the DJ does on it arrives as [`DeskMove`]s, stamped with when. The
//! wheels, PLAY and the tempo faders turn a [`Platter`] each, whose signal
//! the deck decodes like any control record's; the rest is the [`Desk`]'s,
//! which mixes the two decks after they have rendered. Nothing else in the
//! engine knows.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

use crate::desk::Desk;
pub use crate::jog::STEPS_PER_TURN;
use crate::jog::{self, LOOK_BACK_SECS};
use crate::platter::{Heard, Platter};
use crate::{DeckSharedState, OutputRouting, DECK_COUNT};

/// Moves waiting for the audio thread: a second of both hands on it.
const MOVES: usize = 4_096;
/// Frames of signal a block may ask for.
const SIGNAL_FRAMES: usize = 16_384;
/// The platters turn this many frames at a time.
const CHUNK_FRAMES: usize = 512;

/// What the mixer works on: a pair for each deck going in, the room's and
/// the headphones' coming out.
pub(crate) const DESK_CHANNELS: usize = 4;
/// Where the decks are in it.
pub const DESK_ROUTING: OutputRouting = [Some(0), Some(2)];

/// Where the mixer's two pairs go on the sound card, by their first channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeskOuts {
    /// The room.
    pub room: usize,
    /// The headphones, where there are any.
    pub phones: Option<usize>,
}

impl DeskOuts {
    /// The controller's own card: the room on 1+2, the headphones on 3+4.
    pub const OWN_CARD: Self = Self {
        room: 0,
        phones: Some(2),
    };
    /// Any other: the room, and no headphones.
    pub const ROOM_ONLY: Self = Self {
        room: 0,
        phones: None,
    };

    /// The mixer's four channels are the card's first four, as they are.
    pub(crate) fn are_the_desks(self, channels: usize) -> bool {
        self == Self::OWN_CARD && channels >= DESK_CHANNELS
    }
}

/// How long a deck is held on its cue point: the decoder still hears the
/// record for a few milliseconds after it has stopped.
const SEAT_SECS: f64 = 0.02;

/// How long the copy of a running deck runs by itself. Its record turns from
/// the start, but the decoder wants to hear some of it before it follows, and
/// what it misses until then the copy would be late by.
const DOUBLE_SECS: f64 = 0.15;

/// A whole turn of the wheel with SHIFT held.
pub const SEARCH_SECS_PER_TURN: f64 = 30.0;
/// Searching goes in jumps this far apart, so that between them there is
/// something to hear.
const SEARCH_EVERY_SECS: f64 = 0.06;

/// The wheels are read further back when the sound card turns out to want
/// longer blocks, by this much of the time that passes.
const BACK_GROWS: f64 = 0.02;

/// The clock is pulled this far towards the host's each block, and set to it
/// when it is further off than [`CLOCK_LOST_SECS`].
const CLOCK_PULL: f64 = 0.05;
const CLOCK_LOST_SECS: f64 = 0.05;

/// One thing done on the controller. `at` is 0 to 1, left to right or bottom
/// to top; the tempo fader's 1 is the end that is fast.
#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(missing_docs)]
pub enum DeskMove {
    /// PLAY pressed.
    Play {
        deck: usize,
    },
    /// CUE pressed or let go.
    Cue {
        deck: usize,
        down: bool,
    },
    /// A hand on top of the wheel, or off it.
    Touch {
        deck: usize,
        down: bool,
    },
    /// The wheel turned with the hand on top, in steps; negative is back.
    Top {
        deck: usize,
        steps: i32,
    },
    /// Its wheel has this many steps to a turn, from here on. Without a word
    /// it is a DDJ-FLX2's, [`STEPS_PER_TURN`].
    Wheel {
        deck: usize,
        steps_per_turn: u32,
    },
    /// The wheel turned by its rim.
    Rim {
        deck: usize,
        steps: i32,
    },
    /// The wheel turned with SHIFT held: through the track, a whole turn
    /// [`SEARCH_SECS_PER_TURN`].
    Search {
        deck: usize,
        steps: i32,
    },
    /// Back to the start of the track, and stop.
    ToStart {
        deck: usize,
    },
    Tempo {
        deck: usize,
        at: f32,
    },
    Volume {
        deck: usize,
        at: f32,
    },
    High {
        deck: usize,
        at: f32,
    },
    Mid {
        deck: usize,
        at: f32,
    },
    Low {
        deck: usize,
        at: f32,
    },
    Filter {
        deck: usize,
        at: f32,
    },
    /// The channel's headphone button pressed.
    Phones {
        deck: usize,
    },
    /// 0 is all the way over to deck A.
    Crossfader {
        at: f32,
    },
    /// The master's headphone button pressed.
    PhonesMaster,
}

/// A move and when it was made, in the engine's nanoseconds
/// ([`DeckSharedState::host_time_now_ns`]).
#[derive(Debug, Clone, Copy)]
pub struct DeskEvent {
    /// When.
    pub at_ns: u64,
    /// What.
    pub what: DeskMove,
}

/// What the controller's own buttons should show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DeskLights {
    /// PLAY: the platter is running.
    pub play: [bool; DECK_COUNT],
    /// CUE: the deck stands on its cue point.
    pub cue: [bool; DECK_COUNT],
    /// The channel is in the headphones.
    pub phones: [bool; DECK_COUNT],
    /// So is the master.
    pub phones_master: bool,
}

impl DeskLights {
    fn to_bits(self) -> u32 {
        [
            self.play[0],
            self.play[1],
            self.cue[0],
            self.cue[1],
            self.phones[0],
            self.phones[1],
            self.phones_master,
        ]
        .into_iter()
        .enumerate()
        .fold(0, |bits, (i, on)| bits | u32::from(on) << i)
    }

    fn from_bits(bits: u32) -> Self {
        let on = |i: u32| bits >> i & 1 == 1;
        Self {
            play: [on(0), on(1)],
            cue: [on(2), on(3)],
            phones: [on(4), on(5)],
            phones_master: on(6),
        }
    }
}

/// The lights, as the audio thread last left them.
#[derive(Debug, Default)]
pub struct DeskShared(AtomicU32);

impl DeskShared {
    /// What they show now.
    #[must_use]
    pub fn lights(&self) -> DeskLights {
        DeskLights::from_bits(self.0.load(Ordering::Relaxed))
    }
}

/// Whose time the moves are stamped with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeskClock {
    /// The computer's.
    Host,
    /// Counted from the first block on: for playing back what was done, at
    /// any speed.
    Counted,
}

/// The other ends of a [`StandIn`]: what each deck's timecode input reads,
/// where the moves go in, and the lights.
pub struct StandInLink {
    /// The signal of each deck's platter, stereo interleaved.
    pub signals: [HeapCons<f32>; DECK_COUNT],
    /// The moves' way in.
    pub moves: HeapProd<DeskEvent>,
    /// The lights' way out.
    pub shared: Arc<DeskShared>,
}

/// The rig that is not there. Hand it to
/// [`Engine::attach_stand_in`](crate::Engine::attach_stand_in).
pub struct StandIn {
    platters: [Platter; DECK_COUNT],
    signals: [HeapProd<f32>; DECK_COUNT],
    moves: HeapCons<DeskEvent>,
    desk: Desk,
    /// Each deck's cue point, in its track's frames.
    cues: [f64; DECK_COUNT],
    /// A deck CUE has put somewhere, and until when it is held there.
    seats: [Option<(f64, f64)>; DECK_COUNT],
    /// CUE is held and plays.
    trying: [bool; DECK_COUNT],
    /// A deck that has just become the copy of a running one: how fast it
    /// runs, and until when by itself.
    doubles: [Option<(f64, f64)>; DECK_COUNT],
    /// What a deck had under it before it took in another one's tune.
    lent: [Option<Lent>; DECK_COUNT],
    /// Turned with SHIFT and not gone yet, in seconds of track, and when
    /// each deck may go again.
    search: [f64; DECK_COUNT],
    search_at: [f64; DECK_COUNT],
    shared: Arc<DeskShared>,
    clock: DeskClock,
    now: f64,
    /// How far back the wheels are read; what the longest block so far takes.
    back: f64,
    sample_rate: f64,
    chunk: Vec<f32>,
    /// Where the mixer goes on the sound card.
    pub(crate) outs: DeskOuts,
    /// The mixer's channels, for a sound card that has others
    /// (`Engine::render_apart`).
    pub(crate) wide: Vec<f32>,
}

/// A platter and its cue point, from before another deck's tune came on.
#[derive(Debug, Clone, Copy)]
struct Lent {
    runs: bool,
    tempo: f64,
    /// The tempo the tune brought along.
    came_with: f64,
    cue: f64,
}

/// What CUE and PLAY ask of the deck itself, which the engine has.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Ask {
    Play(usize),
    Cue(usize, bool),
    ToStart(usize),
}

impl StandIn {
    /// Allocates; build it before the audio thread has it.
    #[must_use]
    pub fn new(sample_rate: f32, clock: DeskClock) -> (Self, StandInLink) {
        let ring = || HeapRb::<f32>::new(SIGNAL_FRAMES * 2).split();
        let ((tx_a, rx_a), (tx_b, rx_b)) = (ring(), ring());
        let (moves_tx, moves) = HeapRb::<DeskEvent>::new(MOVES).split();
        let shared = Arc::new(DeskShared::default());
        let this = Self {
            platters: [Platter::new(sample_rate), Platter::new(sample_rate)],
            signals: [tx_a, tx_b],
            moves,
            desk: Desk::new(sample_rate),
            cues: [0.0; DECK_COUNT],
            seats: [None; DECK_COUNT],
            trying: [false; DECK_COUNT],
            doubles: [None; DECK_COUNT],
            lent: [None; DECK_COUNT],
            search: [0.0; DECK_COUNT],
            search_at: [0.0; DECK_COUNT],
            shared: shared.clone(),
            clock,
            now: 0.0,
            back: LOOK_BACK_SECS,
            sample_rate: f64::from(sample_rate),
            chunk: vec![0.0; CHUNK_FRAMES * 2],
            outs: DeskOuts::OWN_CARD,
            wide: vec![0.0; SIGNAL_FRAMES * DESK_CHANNELS],
        };
        let link = StandInLink {
            signals: [rx_a, rx_b],
            moves: moves_tx,
            shared,
        };
        (this, link)
    }

    /// Put both needles down `secs` further into their records: for a test
    /// that has no time to play a side. Not for the audio thread.
    #[must_use]
    pub fn with_needles_at(mut self, secs: f64) -> Self {
        for platter in &mut self.platters {
            platter.skip(secs);
        }
        self
    }

    /// Where the block that starts now is on the clock the moves are
    /// stamped with. The host's comes in the callback's own jitter; the
    /// frames do not.
    pub(crate) fn begin_block(&mut self) {
        if self.clock == DeskClock::Host {
            #[allow(clippy::cast_precision_loss)]
            let host = DeckSharedState::host_time_now_ns() as f64 * 1e-9;
            let off = host - self.now;
            self.now = if off.abs() > CLOCK_LOST_SECS {
                host
            } else {
                self.now + off * CLOCK_PULL
            };
        }
    }

    /// The speed `deck`'s fader asks for.
    pub(crate) fn tempo(&self, deck: usize) -> f64 {
        self.platters[deck].tempo()
    }

    /// Whether `deck`'s platter runs, a hand on it or not. CUE held is a try,
    /// not a tune that plays. What the PLAY light shows.
    pub(crate) fn plays(&self, deck: usize) -> bool {
        self.platters[deck].is_running() && !self.trying[deck]
    }

    /// The next move that is for the deck itself; everything before it has
    /// been seen to.
    pub(crate) fn next_ask(&mut self) -> Option<Ask> {
        while let Some(event) = self.moves.try_pop() {
            #[allow(clippy::cast_precision_loss)]
            let at = event.at_ns as f64 * 1e-9;
            // Nothing comes from the future, whatever a stamp says.
            let at = at.min(self.now + CLOCK_LOST_SECS);
            let known = |deck: usize| deck < DECK_COUNT;
            match event.what {
                DeskMove::Play { deck } if known(deck) => return Some(Ask::Play(deck)),
                DeskMove::Cue { deck, down } if known(deck) => return Some(Ask::Cue(deck, down)),
                DeskMove::ToStart { deck } if known(deck) => return Some(Ask::ToStart(deck)),
                DeskMove::Search { deck, steps } if known(deck) => {
                    self.search[deck] += self.platters[deck].turns(steps) * SEARCH_SECS_PER_TURN;
                }
                DeskMove::Touch { deck, down } if known(deck) => self.platters[deck].touch(down),
                DeskMove::Top { deck, steps } if known(deck) => {
                    self.platters[deck].turn_top(at, steps);
                }
                DeskMove::Wheel {
                    deck,
                    steps_per_turn,
                } if known(deck) => self.platters[deck].set_steps_per_turn(steps_per_turn),
                DeskMove::Rim { deck, steps } if known(deck) => {
                    self.platters[deck].turn_rim(at, steps);
                }
                DeskMove::Tempo { deck, at } if known(deck) => {
                    self.platters[deck].set_tempo(f64::from(at));
                    self.doubles[deck] = None;
                }
                DeskMove::Volume { deck, at } if known(deck) => {
                    self.desk.strips[deck].set_volume(at);
                }
                DeskMove::High { deck, at } if known(deck) => {
                    self.desk.strips[deck].eq.set_high(at);
                }
                DeskMove::Mid { deck, at } if known(deck) => self.desk.strips[deck].eq.set_mid(at),
                DeskMove::Low { deck, at } if known(deck) => self.desk.strips[deck].eq.set_low(at),
                DeskMove::Filter { deck, at } if known(deck) => {
                    self.desk.strips[deck].filter.set(at);
                }
                DeskMove::Phones { deck } if known(deck) => {
                    self.desk.strips[deck].switch_phones();
                }
                // Its cuts keep time with the wheels, which are read this far
                // back: what two hands do together is heard together, and at
                // the same distance however the blocks fall.
                DeskMove::Crossfader { at: stands } => {
                    self.desk.set_crossfader(stands, at + self.back);
                }
                DeskMove::PhonesMaster => self.desk.switch_room_phones(),
                _ => {}
            }
        }
        None
    }

    /// PLAY: whether the platter runs now.
    pub(crate) fn play(&mut self, deck: usize) -> bool {
        // Pressed while CUE is held, it goes on playing.
        let trying = std::mem::take(&mut self.trying[deck]);
        let on = trying || !self.platters[deck].is_running();
        self.seats[deck] = None;
        self.doubles[deck] = None;
        self.platters[deck].run(on);
        on
    }

    /// CUE, with the deck at `at` (track frames). Where the deck has to go,
    /// standing still, if it has to.
    pub(crate) fn cue(&mut self, deck: usize, down: bool, at: f64) -> Option<f64> {
        let at = self.seats[deck].map_or(at, |(to, _)| to);
        self.doubles[deck] = None;
        let platter = &mut self.platters[deck];
        if !down {
            if !std::mem::take(&mut self.trying[deck]) {
                return None;
            }
        } else if !platter.is_running() {
            if (at - self.cues[deck]).abs() < 1.0 {
                self.trying[deck] = true;
                self.seats[deck] = None;
                platter.run(true);
            } else {
                self.cues[deck] = at;
            }
            return None;
        }
        platter.halt();
        self.seats[deck] = Some((self.cues[deck], self.now + SEAT_SECS));
        Some(self.cues[deck])
    }

    /// The start of the track, standing: where the deck has to go.
    pub(crate) fn go_to_start(&mut self, deck: usize) -> f64 {
        self.trying[deck] = false;
        self.doubles[deck] = None;
        self.cues[deck] = 0.0;
        self.platters[deck].halt();
        self.seats[deck] = Some((0.0, self.now + SEAT_SECS));
        0.0
    }

    /// How far deck `deck` goes through its track now, in seconds.
    pub(crate) fn searched(&mut self, deck: usize) -> Option<f64> {
        if self.search[deck] == 0.0 || self.now < self.search_at[deck] {
            return None;
        }
        self.search_at[deck] = self.now + SEARCH_EVERY_SECS;
        self.seats[deck] = None;
        self.doubles[deck] = None;
        Some(std::mem::take(&mut self.search[deck]))
    }

    /// Where deck `deck` has to stay this block, if it has to.
    pub(crate) fn seat(&mut self, deck: usize) -> Option<f64> {
        let (to, until) = self.seats[deck]?;
        if self.now > until {
            self.seats[deck] = None;
        }
        Some(to)
    }

    /// Another track on the deck: its cue point is its start.
    pub(crate) fn new_track(&mut self, deck: usize) {
        if let (Some(cue), Some(trying)) = (self.cues.get_mut(deck), self.trying.get_mut(deck)) {
            *cue = 0.0;
            *trying = false;
            self.seats[deck] = None;
            self.search[deck] = 0.0;
            self.doubles[deck] = None;
            self.lent[deck] = None;
        }
    }

    /// Deck `to` has become a copy of deck `from`, standing at `at` (track
    /// frames): its record does what the other's does, at once, and it has the
    /// same cue point. `source` is whether the other plays and how fast, for
    /// one that is off its platter; `on_platter` whether the copy is on its.
    pub(crate) fn double(
        &mut self,
        from: usize,
        to: usize,
        source: Option<(bool, f64)>,
        on_platter: bool,
        at: f64,
    ) {
        self.new_track(to);
        self.cues[to] = self.cues[from];
        if !on_platter {
            return;
        }
        let (on, tempo) = source.unwrap_or_else(|| (self.plays(from), self.tempo(from)));
        self.platters[to].go_like(on, tempo);
        if on {
            self.doubles[to] = Some((tempo, self.now + DOUBLE_SECS));
        } else {
            self.seats[to] = Some((at, self.now + SEAT_SECS));
        }
    }

    /// Deck `to` takes in deck `from`'s tune for the length of a Quick
    /// Scratch, as [`Self::double`] would. `source` is whether it plays and
    /// how fast.
    pub(crate) fn host(&mut self, from: usize, to: usize, source: (bool, f64), at: f64) {
        let lent = Lent {
            runs: self.plays(to),
            tempo: self.tempo(to),
            came_with: source.1,
            cue: self.cues[to],
        };
        self.double(from, to, Some(source), true, at);
        self.lent[to] = Some(lent);
    }

    /// The tune has left deck `deck`, whose own track is at `at` again: what
    /// it had before, but for a fader that was moved meanwhile.
    pub(crate) fn give_back(&mut self, deck: usize, at: f64) {
        let Some(lent) = self.lent[deck].take() else {
            return;
        };
        let now = self.tempo(deck);
        let moved = (now - lent.came_with).abs() > 0.0;
        self.new_track(deck);
        self.cues[deck] = lent.cue;
        self.platters[deck].go_like(lent.runs, if moved { now } else { lent.tempo });
        if !lent.runs {
            self.seats[deck] = Some((at, self.now + SEAT_SECS));
        }
    }

    /// Deck `deck` has got a tune that is playing: its platter runs, from now
    /// on if it stood.
    pub(crate) fn keep_playing(&mut self, deck: usize) {
        if self.platters[deck].is_running() {
            return;
        }
        let tempo = self.tempo(deck);
        self.seats[deck] = None;
        self.platters[deck].go_like(true, tempo);
        self.doubles[deck] = Some((tempo, self.now + DOUBLE_SECS));
    }

    /// How fast deck `deck` runs by itself this block, if it does.
    pub(crate) fn runs_by_itself(&mut self, deck: usize) -> Option<f64> {
        let (tempo, until) = self.doubles[deck]?;
        if self.now > until || self.platters[deck].is_held() {
            self.doubles[deck] = None;
            return None;
        }
        Some(tempo)
    }

    /// Turn both platters for `frames` and put their signal where the decks
    /// read it.
    pub(crate) fn turn(&mut self, frames: usize) {
        #[allow(clippy::cast_precision_loss)]
        let secs = frames as f64 / self.sample_rate;
        // Little by little: a hand may be on the wheel.
        let late = self.platters[0].late().max(self.platters[1].late());
        let more = jog::look_back(secs) + late - self.back;
        self.back += more.clamp(0.0, secs * BACK_GROWS);
        let heard = Heard {
            until: self.now,
            back: self.back,
        };
        for (platter, tx) in self.platters.iter_mut().zip(&mut self.signals) {
            let (mut left, mut now) = (frames, self.now);
            while left > 0 {
                let n = left.min(CHUNK_FRAMES);
                let chunk = &mut self.chunk[..n * 2];
                platter.render(now, heard, self.sample_rate, chunk);
                // Room for sixteen thousand frames, emptied every block.
                let _ = tx.push_slice(chunk);
                left -= n;
                #[allow(clippy::cast_precision_loss)]
                let secs = n as f64 / self.sample_rate;
                now += secs;
            }
        }
        self.now += secs;
    }

    /// Mix the block the platters were last turned for.
    pub(crate) fn mix(&mut self, out: &mut [f32], channels: usize) {
        #[allow(clippy::cast_precision_loss)]
        let secs = (out.len() / channels) as f64 / self.sample_rate;
        self.desk.mix(out, channels, self.now - secs);
    }

    /// Where the needle is on deck `deck`'s record, in seconds since it went
    /// down: what the deck should have followed, for a test to hold it to.
    #[must_use]
    pub fn needle_secs(&self, deck: usize) -> f64 {
        self.platters[deck].needle_secs()
    }

    /// `plays` for a deck off the platter, `at` where each deck is.
    pub(crate) fn publish(&self, plays: [Option<bool>; DECK_COUNT], at: [Option<f64>; DECK_COUNT]) {
        let mut lights = DeskLights {
            phones: [0, 1].map(|i| self.desk.strips[i].is_in_phones()),
            phones_master: self.desk.is_room_in_phones(),
            ..DeskLights::default()
        };
        for i in 0..DECK_COUNT {
            let on = plays[i].unwrap_or(self.platters[i].is_running());
            lights.play[i] = on && !self.trying[i];
            lights.cue[i] =
                self.trying[i] || !on && at[i].is_some_and(|at| (at - self.cues[i]).abs() < 1.0);
        }
        self.shared.0.store(lights.to_bits(), Ordering::Relaxed);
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

    #[test]
    fn the_lights_come_through_as_they_are() {
        for bits in 0..128 {
            assert_eq!(DeskLights::from_bits(bits).to_bits(), bits);
        }
    }
}
