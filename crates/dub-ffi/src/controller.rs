//! A session on a controller that stands in for turntables and mixer
//! (PRD §5.6): the engine as it is for a pair of records, with a platter
//! turned by each wheel where the records would be, and a mixer behind the
//! decks. The app sees two decks on TC and nothing else.

use std::sync::{Arc, MutexGuard, PoisonError};

use dub_audio::{AudioOutput, OutputOptions};
use dub_controller::{flx2, Flx2};
use dub_engine::stand_in::{DeskClock, DeskEvent, DeskMove, DeskShared, StandIn};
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

/// The way from the controller to the audio thread, and its lights back.
pub(super) struct Link {
    said: Flx2,
    moves: HeapProd<DeskEvent>,
    shared: Arc<DeskShared>,
}

impl Link {
    fn hear(&mut self, message: [u8; 3], at_ns: u64) {
        if let Some(what) = self.said.hear(message) {
            self.press(what, at_ns);
        }
    }

    fn press(&mut self, what: DeskMove, at_ns: u64) {
        // Room for a second of both hands; more is a cable gone mad.
        let _ = self.moves.try_push(DeskEvent { at_ns, what });
    }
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
        said: Flx2::default(),
        moves: link.moves,
        shared: link.shared,
    };
    Ok((engine, handle, live_taps, link))
}

/// How to open the sound card called `device_name`, and where the decks go
/// on it. The controller's own has the room's pair and the headphones';
/// before the mixer they are deck A's and B's. Any other gets the room.
fn way_out(device_name: &str, uid: Option<String>) -> (OutputOptions, OutputRouting) {
    let (channels, routing) = if device_name.contains(flx2::NAME) {
        (4, [Some(0), Some(2)])
    } else {
        (2, INTERNAL_MIXER_ROUTING)
    };
    let options = OutputOptions {
        channels,
        buffer_frames: Some(BLOCK_FRAMES),
        device_uid: uid.filter(|s| !s.is_empty()),
        // This one or none, never the Mac's own speakers instead.
        device_name: Some(device_name.to_owned()),
        ..OutputOptions::default()
    };
    (options, routing)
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
    fn controller_link(&self) -> MutexGuard<'_, Option<Link>> {
        self.controller
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The session is over, and with it the way in.
    pub(super) fn drop_controller(&self) {
        *self.controller_link() = None;
    }
}

#[uniffi::export]
impl DubEngine {
    /// Whether the sound card called `device_name` is a controller that
    /// stands in for turntables and mixer: start it with
    /// [`Self::start_controller`], not as an interface. FFI 103.
    #[must_use]
    pub fn is_controller(&self, device_name: String) -> bool {
        device_name.contains(flx2::NAME)
    }

    /// Begin a two-deck session on a controller: both decks on the platters
    /// its wheels turn, and the mixer it works. `device_name` is the sound
    /// card, its own or another: that one gets the room and there are no
    /// headphones. No input is opened. FFI 103.
    ///
    /// # Errors
    ///
    /// As [`Self::start_engine`].
    pub fn start_controller(
        &self,
        device_name: String,
        output_device_uid: Option<String>,
    ) -> Result<(), EngineError> {
        let mut way_in = None;
        self.install_session(|| {
            let (engine, handle, live_taps, link) = build(DeskClock::Host, &self.deck_shared)?;
            let (options, routing) = way_out(&device_name, output_device_uid);
            let output = AudioOutput::start_with_options(engine, &options, routing)
                .map_err(|e| EngineError::AudioStartFailed(format!("starting output: {e}")))?;
            way_in = Some(link);
            Ok(session(handle, live_taps, Some(output), None))
        })?;
        *self.controller_link() = way_in;
        self.bump_peak_generation(0);
        self.bump_peak_generation(1);
        Ok(())
    }

    /// Put a running controller session on its sound card again after the
    /// cable was out, or on another one, decks and all. As [`Self::reconnect_performance`],
    /// which is for an interface. FFI 103.
    ///
    /// # Errors
    ///
    /// As [`Self::reconnect_performance`].
    pub fn reconnect_controller(
        &self,
        device_name: String,
        output_device_uid: Option<String>,
    ) -> Result<(), EngineError> {
        self.reconnect_with(|engine| {
            let (options, routing) = way_out(&device_name, output_device_uid);
            AudioOutput::restart(engine, &options, routing)
                .map(|output| (output, None))
                .map_err(|(e, engine)| {
                    let e = EngineError::AudioStartFailed(format!("starting output: {e}"));
                    (e, engine)
                })
        })
    }

    /// What a controller for which [`Self::is_controller`] holds has said:
    /// whole MIDI messages, three bytes each, `age_ns` old. Gives back the
    /// ones that are the app's, to be mapped like any controller's; the rest
    /// belong to the turntables and the mixer, whether a session has them or
    /// not. Never waits for anything the screen holds: call it from the
    /// thread that heard it. FFI 103.
    #[must_use]
    pub fn controller_midi(&self, messages: Vec<u8>, age_ns: u64) -> Vec<u8> {
        let at_ns = DeckSharedState::host_time_now_ns().saturating_sub(age_ns);
        let mut link = self.controller_link();
        let mut rest = Vec::new();
        for m in messages.chunks_exact(3) {
            let message = [m[0], m[1], m[2]];
            if !Flx2::is_the_rigs(message) {
                rest.extend_from_slice(m);
            } else if let Some(link) = link.as_mut() {
                link.hear(message, at_ns);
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
        if let Some(link) = self.controller_link().as_mut() {
            link.press(DeskMove::Play { deck }, DeckSharedState::host_time_now_ns());
        }
    }

    /// Whether the controller's PLAY is lit on a deck: its platter runs,
    /// under a hand or not. FFI 106.
    #[must_use]
    pub fn controller_plays(&self, deck_idx: u64) -> bool {
        let link = self.controller_link();
        let lit = link.as_ref().map(|link| link.shared.lights().play);
        usize::try_from(deck_idx)
            .ok()
            .and_then(|deck| lit?.get(deck).copied())
            .unwrap_or(false)
    }

    /// The messages that put PLAY, CUE and the headphone buttons' lights as
    /// they should be, three bytes each; empty with no controller session.
    /// Always the same ones in the same order. FFI 103.
    #[must_use]
    pub fn controller_lights(&self) -> Vec<u8> {
        self.controller_link()
            .as_ref()
            .map_or_else(Vec::new, |link| Flx2::light(link.shared.lights()).concat())
    }
}

#[cfg(test)]
#[path = "controller_tests.rs"]
mod tests;
