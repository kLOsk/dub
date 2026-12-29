//! A session on a controller that stands in for turntables and mixer
//! (PRD §5.6): the engine as it is for a pair of records, with a platter
//! turned by each wheel where the records would be, and a mixer behind the
//! decks. The app sees two decks on TC and nothing else.
//!
//! What a controller says comes in here whether there is a session or not:
//! which of its controls is which part is its map, and a part can be asked
//! for at any time ([`DubEngine::controller_learn`]).

use std::collections::BTreeMap;
use std::sync::{Arc, MutexGuard, PoisonError};

use dub_audio::{AudioOutput, OutputOptions};
use dub_controller::lesson::Ask;
use dub_controller::map::{Job, Kind};
use dub_controller::{flx2, Lesson, Map, Part, Unit};
use dub_engine::stand_in::{
    DeskClock, DeskEvent, DeskMove, DeskOuts, DeskShared, StandIn, DESK_ROUTING, STEPS_PER_TURN,
};
use dub_engine::{
    DeckSharedState, Engine, EngineHandle, OutputRouting, TimecodeInputConfig,
    INTERNAL_MIXER_ROUTING,
};
use ringbuf::traits::Producer;
use ringbuf::HeapProd;

use super::{
    DubEngine, EngineError, LiveDeckTaps, RunningState, ENGINE_BLOCK_FRAMES, THRU_MAX_BLOCK_FRAMES,
};

/// The rate a controller's sound card is opened at.
const SAMPLE_RATE: f32 = 48_000.0;
/// The blocks it is asked for. The wheels are read once a block, so the
/// record is behind the hand by one: at the 512 a Mac gives by itself, 10 ms.
const BLOCK_FRAMES: u32 = 256;

/// The way from the controllers to the audio thread, and their lights back.
pub(super) struct Link {
    moves: HeapProd<DeskEvent>,
    shared: Arc<DeskShared>,
    /// The steps in a turn the platters go by.
    steps_per_turn: [u32; 2],
}

impl Link {
    /// `steps_per_turn` is the wheel's, for a move of one.
    fn press(&mut self, what: DeskMove, steps_per_turn: impl Fn(usize) -> u32, at_ns: u64) {
        if let DeskMove::Top { deck, .. }
        | DeskMove::Rim { deck, .. }
        | DeskMove::Search { deck, .. } = what
        {
            let steps = steps_per_turn(deck);
            if let Some(known) = self.steps_per_turn.get_mut(deck).filter(|k| **k != steps) {
                *known = steps;
                self.push(
                    DeskMove::Wheel {
                        deck,
                        steps_per_turn: steps,
                    },
                    at_ns,
                );
            }
        }
        self.push(what, at_ns);
    }

    fn push(&mut self, what: DeskMove, at_ns: u64) {
        // Room for a second of both hands; more is a cable gone mad.
        let _ = self.moves.try_push(DeskEvent { at_ns, what });
    }
}

/// A part being asked for, on one controller.
struct Learning {
    device: String,
    lesson: Lesson,
    /// What was learned is in the map.
    kept: bool,
}

/// Every controller that has said something, or has a map.
#[derive(Default)]
pub(super) struct Controllers {
    units: BTreeMap<String, Unit>,
    learning: Option<Learning>,
    /// The session, while there is one.
    link: Option<Link>,
}

impl Controllers {
    fn unit(&mut self, device: &str) -> &mut Unit {
        if !self.units.contains_key(device) {
            self.units.insert(device.to_owned(), Unit::new(device));
        }
        self.units
            .entry(device.to_owned())
            .or_insert_with(|| Unit::new(device))
    }

    /// Whether the message was for a lesson or for the rig, and not the app's.
    fn hear(&mut self, device: &str, message: [u8; 3], at_ns: u64) -> bool {
        let at = secs(at_ns);
        if let Some(l) = self.learning.as_mut().filter(|l| l.device == device) {
            if !l.kept {
                l.lesson.hear(message, at);
                self.keep_what_was_learned(at_ns);
                return true;
            }
        }
        self.unit(device);
        let (Some(unit), link) = (self.units.get_mut(device), self.link.as_mut()) else {
            return false;
        };
        let has_it = unit.is_the_rigs(message) && (unit.is_a_rig_by_itself() || link.is_some());
        let what = unit.hear(message, at);
        if let (Some(link), Some(what)) = (link, what) {
            link.press(what, |deck| unit.steps_per_turn(deck), at_ns);
        }
        has_it
    }

    fn keep_what_was_learned(&mut self, at_ns: u64) {
        let Some(l) = self.learning.as_mut().filter(|l| !l.kept) else {
            return;
        };
        let Some(job) = l.lesson.learned() else {
            return;
        };
        l.kept = true;
        let (device, part, place) = (l.device.clone(), l.lesson.part(), l.lesson.ends_at());
        let stands = self.unit(&device).learned(part, job, place, secs(at_ns));
        if let (Some(link), Some(stands)) = (self.link.as_mut(), stands) {
            link.push(stands, at_ns);
        }
    }
}

#[allow(clippy::cast_precision_loss)] // A Mac is not up for a hundred days.
fn secs(ns: u64) -> f64 {
    ns as f64 / 1e9
}

/// An engine with a controller in the rig's place and both decks on it.
fn build(
    clock: DeskClock,
    deck_shared: &[Arc<DeckSharedState>; 2],
) -> Result<(Engine, EngineHandle, [LiveDeckTaps; 2], Link), EngineError> {
    for slot in deck_shared.iter() {
        slot.reset();
    }
    let (mut engine, mut handle) =
        Engine::new_with_handle_using_shared(SAMPLE_RATE, ENGINE_BLOCK_FRAMES, deck_shared.clone());
    let (stand_in, link) = StandIn::new(SAMPLE_RATE, clock);
    engine.attach_stand_in(stand_in);
    let config = TimecodeInputConfig {
        hold_until_calibrated: false,
        made_here: true,
        input_sample_rate: SAMPLE_RATE,
        max_block_frames: THRU_MAX_BLOCK_FRAMES,
        ..TimecodeInputConfig::default()
    };
    let mut live_taps: [LiveDeckTaps; 2] = Default::default();
    for (deck, rx) in link.signals.into_iter().enumerate() {
        let taps = handle
            .attach_timecode_input_with_live_taps(deck, rx, config)
            .map_err(|e| EngineError::AudioStartFailed(format!("deck {deck}: {e}")))?;
        live_taps[deck] = LiveDeckTaps::from_consumers(taps);
    }
    let link = Link {
        moves: link.moves,
        shared: link.shared,
        steps_per_turn: [STEPS_PER_TURN; 2],
    };
    Ok((engine, handle, live_taps, link))
}

/// Where the room and the headphones go on the sound card a controller's
/// session plays on, each by its first channel. FFI 112.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct ControllerOuts {
    /// The master: 0 is the first pair.
    pub room: u32,
    /// The headphones, where there are any.
    pub phones: Option<u32>,
}

impl From<ControllerOuts> for DeskOuts {
    fn from(outs: ControllerOuts) -> Self {
        Self {
            room: outs.room as usize,
            phones: outs.phones.map(|at| at as usize),
        }
    }
}

/// How to open the sound card called `device_name`, with as many channels as
/// `outs` needs. With no name and no uid it is whichever the Mac plays
/// through, and goes on being that.
fn way_out(
    device_name: &str,
    uid: Option<String>,
    outs: ControllerOuts,
) -> (OutputOptions, OutputRouting) {
    let last = outs.room.max(outs.phones.unwrap_or(0));
    let routing = if DeskOuts::from(outs) == DeskOuts::OWN_CARD {
        DESK_ROUTING
    } else {
        INTERNAL_MIXER_ROUTING
    };
    let options = OutputOptions {
        channels: last.saturating_add(2),
        buffer_frames: Some(BLOCK_FRAMES),
        device_uid: uid.filter(|s| !s.is_empty()),
        // This one or none, never the Mac's own speakers instead.
        device_name: Some(device_name.to_owned()).filter(|s| !s.is_empty()),
        ..OutputOptions::default()
    };
    (options, routing)
}

/// A part of a controller as it is mapped and as it stands: see
/// [`DubEngine::controller_parts`]. FFI 112.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ControllerPart {
    /// `a.wheel`, `b.high`, `crossfader`.
    pub id: String,
    /// What the control is called: `CC22`, `N12`.
    pub label: String,
    /// A wheel's steps in one turn, 0 for anything else.
    pub steps_per_turn: u32,
    /// A wheel that knows a hand on top.
    pub feels: bool,
    /// Where it is, 0 to 1, or how far round. `None` until it has moved.
    pub at: Option<f32>,
    /// How long it has said nothing, in milliseconds.
    pub quiet_ms: u32,
}

/// What a hand has to do for a part to be learned. FFI 112.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ControllerAsk {
    /// Press it once.
    Press,
    /// All the way to where the part is slowest, shut, left or at A.
    ToZero,
    /// All the way to where it is fastest, open, right or at B.
    ToOne,
    /// Lay a hand on the wheel and lift it.
    Touch,
    /// Turn the wheel once round, forwards.
    Round,
    /// Push it by the edge.
    Nudge,
}

impl From<Ask> for ControllerAsk {
    fn from(ask: Ask) -> Self {
        match ask {
            Ask::Press => Self::Press,
            Ask::AllTheWay(false) => Self::ToZero,
            Ask::AllTheWay(true) => Self::ToOne,
            Ask::Touch => Self::Touch,
            Ask::Round => Self::Round,
            Ask::Nudge => Self::Nudge,
        }
    }
}

/// How far a part has been learned. FFI 112.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ControllerLesson {
    /// The controller it is learned on.
    pub device: String,
    /// The part, by its id.
    pub part: String,
    /// Everything asked for, in order.
    pub asks: Vec<ControllerAsk>,
    /// Which of those is next. As many as there are once it is over.
    pub step: u32,
    /// The wheel's steps in this turn so far.
    pub count: u32,
    /// The button is down, and has to come up.
    pub held: bool,
    /// It is in the map: save that, and end the lesson.
    pub learned: bool,
}

fn session(
    handle: EngineHandle,
    live_taps: [LiveDeckTaps; 2],
    output: Option<AudioOutput>,
    parked_engine: Option<Box<Engine>>,
) -> RunningState {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let sample_rate = SAMPLE_RATE as u32;
    RunningState {
        peaks: [None, None],
        live_taps,
        file_tracks: [None, None],
        sampler_tracks: std::array::from_fn(|_| None),
        sampler_peaks: std::array::from_fn(|_| None),
        sampler_records: std::array::from_fn(|_| None),
        quick_scratch_record: [None, None],
        quick_scratch_parked: [None, None],
        double_host_view: [None, None],
        handle,
        output,
        parked_engine,
        input: None,
        sample_rate,
        record_taps: [None, None],
    }
}

impl DubEngine {
    fn controllers(&self) -> MutexGuard<'_, Controllers> {
        self.controllers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The session is over, and with it the way in.
    pub(super) fn drop_controller(&self) {
        self.controllers().link = None;
    }
}

#[uniffi::export]
impl DubEngine {
    /// Whether the sound card called `device_name` is a controller that
    /// stands in for turntables and mixer by itself: start it with
    /// [`Self::start_controller`], not as an interface. FFI 103.
    #[must_use]
    pub fn is_controller(&self, device_name: String) -> bool {
        flx2::is(&device_name)
    }

    /// Begin a two-deck session on a controller: both decks on the platters
    /// its wheels turn, and the mixer it works. `device_name` is the sound
    /// card, its own or another, or empty for the one the Mac plays through,
    /// and `outs` what goes where on it. No input is opened. FFI 103, `outs` FFI 112.
    ///
    /// # Errors
    ///
    /// As [`Self::start_engine`].
    pub fn start_controller(
        &self,
        device_name: String,
        output_device_uid: Option<String>,
        outs: ControllerOuts,
    ) -> Result<(), EngineError> {
        let mut way_in = None;
        self.install_session(|| {
            let (mut engine, handle, live_taps, link) = build(DeskClock::Host, &self.deck_shared)?;
            engine.set_stand_in_outs(outs.into());
            let (options, routing) = way_out(&device_name, output_device_uid, outs);
            let output = AudioOutput::start_with_options(engine, &options, routing)
                .map_err(|e| EngineError::AudioStartFailed(format!("starting output: {e}")))?;
            way_in = Some(link);
            Ok(session(handle, live_taps, Some(output), None))
        })?;
        self.controllers().link = way_in;
        self.bump_peak_generation(0);
        self.bump_peak_generation(1);
        Ok(())
    }

    /// Put a running controller session on its sound card again after the
    /// cable was out, or on another one, decks and all. As [`Self::reconnect_performance`],
    /// which is for an interface. FFI 103, `outs` FFI 112.
    ///
    /// # Errors
    ///
    /// As [`Self::reconnect_performance`].
    pub fn reconnect_controller(
        &self,
        device_name: String,
        output_device_uid: Option<String>,
        outs: ControllerOuts,
    ) -> Result<(), EngineError> {
        self.reconnect_with(|mut engine| {
            engine.set_stand_in_outs(outs.into());
            let (options, routing) = way_out(&device_name, output_device_uid, outs);
            AudioOutput::restart(engine, &options, routing)
                .map(|output| (output, None))
                .map_err(|(e, engine)| {
                    let e = EngineError::AudioStartFailed(format!("starting output: {e}"));
                    (e, engine)
                })
        })
    }

    /// What the controller called `device` has said: whole MIDI messages,
    /// three bytes each, `age_ns` old. Gives back the ones that are the app's,
    /// to be mapped there. The rest belong to a lesson, or to the turntables
    /// and the mixer: those of one for which [`Self::is_controller`] holds
    /// whether a session has them or not, those of any other during one. Never
    /// waits for anything the screen holds: call it from the thread that heard
    /// it. FFI 103, `device` FFI 112.
    #[must_use]
    pub fn controller_midi(&self, device: String, messages: Vec<u8>, age_ns: u64) -> Vec<u8> {
        let at_ns = DeckSharedState::host_time_now_ns().saturating_sub(age_ns);
        let mut controllers = self.controllers();
        let mut rest = Vec::new();
        for m in messages.chunks_exact(3) {
            if !controllers.hear(&device, [m[0], m[1], m[2]], at_ns) {
                rest.extend_from_slice(m);
            }
        }
        rest
    }

    /// PLAY on a deck, as the button on the controller. Nothing with no
    /// controller session. FFI 106.
    pub fn controller_play(&self, deck_idx: u64) {
        let Ok(deck) = usize::try_from(deck_idx) else {
            return;
        };
        if let Some(link) = self.controllers().link.as_mut() {
            link.push(DeskMove::Play { deck }, DeckSharedState::host_time_now_ns());
        }
    }

    /// Whether the controller's PLAY is lit on a deck: its platter runs,
    /// under a hand or not. FFI 106.
    #[must_use]
    pub fn controller_plays(&self, deck_idx: u64) -> bool {
        let controllers = self.controllers();
        let lit = controllers.link.as_ref().map(|l| l.shared.lights().play);
        usize::try_from(deck_idx)
            .ok()
            .and_then(|deck| lit?.get(deck).copied())
            .unwrap_or(false)
    }

    /// The messages that put PLAY, CUE and the headphone buttons' lights on
    /// the controller called `device` as they should be, three bytes each;
    /// empty with no controller session. The same ones in the same order
    /// until its map changes. FFI 103, `device` FFI 112.
    #[must_use]
    pub fn controller_lights(&self, device: String) -> Vec<u8> {
        let mut controllers = self.controllers();
        let Some(lights) = controllers.link.as_ref().map(|l| l.shared.lights()) else {
            return Vec::new();
        };
        controllers.unit(&device).light(lights).concat()
    }

    /// The map of the controller called `device`, as text to be kept: empty
    /// for one that has none, or only the one it comes with. FFI 112.
    #[must_use]
    pub fn controller_map(&self, device: String) -> String {
        let mut controllers = self.controllers();
        let map = controllers.unit(&device).map();
        if *map == *Unit::new(&device).map() {
            String::new()
        } else {
            map.to_text()
        }
    }

    /// Give the controller called `device` a map that was kept, or with an
    /// empty text the one it comes with, which for most is none. FFI 112.
    pub fn set_controller_map(&self, device: String, map: String) {
        let map = if map.is_empty() {
            Unit::new(&device).map().clone()
        } else {
            Map::from_text(&map)
        };
        self.controllers().unit(&device).set_map(map);
    }

    /// The parts of the controller called `device` that have a control, and
    /// how they stand. FFI 112.
    #[must_use]
    pub fn controller_parts(&self, device: String) -> Vec<ControllerPart> {
        let now = secs(DeckSharedState::host_time_now_ns());
        let mut controllers = self.controllers();
        let unit = controllers.unit(&device);
        unit.map()
            .iter()
            .map(|(part, job)| {
                let stand = unit.stand(part);
                let (steps_per_turn, feels) = match job {
                    Job::Wheel {
                        steps_per_turn,
                        touch,
                        ..
                    } => (steps_per_turn, touch.is_some()),
                    _ => (0, false),
                };
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let quiet_ms = stand.map_or(u32::MAX, |s| ((now - s.since) * 1_000.0) as u32);
                ControllerPart {
                    id: part.id(),
                    label: job.label(),
                    steps_per_turn,
                    feels,
                    at: stand.map(|s| s.at),
                    quiet_ms,
                }
            })
            .collect()
    }

    /// Whether the controller called `device` has what it takes to turn a
    /// record: a wheel or PLAY on either deck. FFI 112.
    #[must_use]
    pub fn controller_has_a_deck(&self, device: String) -> bool {
        self.controllers().unit(&device).map().has_a_deck()
    }

    /// Ask for a part, by its id, on the controller called `device`. All it
    /// says goes into the lesson until that is over. A lesson there was is
    /// given up. `false` for a part there is not. FFI 112.
    pub fn controller_learn(&self, device: String, part: String) -> bool {
        let Some(part) = Part::named(&part) else {
            return false;
        };
        self.controllers().learning = Some(Learning {
            device,
            lesson: Lesson::new(part),
            kept: false,
        });
        true
    }

    /// The lesson, if there is one. Ask while it runs: a hand that is quiet
    /// is part of it. FFI 112.
    #[must_use]
    pub fn controller_lesson(&self) -> Option<ControllerLesson> {
        let now = DeckSharedState::host_time_now_ns();
        let mut controllers = self.controllers();
        controllers.learning.as_mut()?.lesson.time_is(secs(now));
        controllers.keep_what_was_learned(now);
        let l = controllers.learning.as_ref()?;
        #[allow(clippy::cast_possible_truncation)] // Three at most.
        let step = l.lesson.step() as u32;
        Some(ControllerLesson {
            device: l.device.clone(),
            part: l.lesson.part().id(),
            asks: l.lesson.asks().iter().map(|a| (*a).into()).collect(),
            step,
            count: l.lesson.count(),
            held: l.lesson.is_held(),
            learned: l.kept,
        })
    }

    /// The wheel has not got what the lesson asks for, a touch or an edge.
    /// FFI 112.
    pub fn controller_has_none(&self) {
        let mut controllers = self.controllers();
        if let Some(l) = controllers.learning.as_mut() {
            l.lesson.has_none();
        }
        controllers.keep_what_was_learned(DeckSharedState::host_time_now_ns());
    }

    /// End the lesson, over or not. FFI 112.
    pub fn end_controller_lesson(&self) {
        self.controllers().learning = None;
    }

    /// Take a part's control away. FFI 112.
    pub fn clear_controller_part(&self, device: String, part: String) {
        let Some(part) = Part::named(&part) else {
            return;
        };
        let mut controllers = self.controllers();
        let unit = controllers.unit(&device);
        let mut map = unit.map().clone();
        map.clear(part);
        unit.set_map(map);
        // A wheel gone in the middle of a scratch holds nothing.
        let at_ns = DeckSharedState::host_time_now_ns();
        if let (Kind::Wheel, Some(link)) = (part.kind, controllers.link.as_mut()) {
            link.push(
                DeskMove::Touch {
                    deck: part.deck,
                    down: false,
                },
                at_ns,
            );
        }
    }
}

#[cfg(test)]
#[path = "controller_tests.rs"]
mod tests;
