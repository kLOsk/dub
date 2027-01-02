//! The Rane / Serato SL 1 without a driver.
//!
//! Its maker's driver ended years ago, and macOS knows no class for it. But
//! the box is plain USB Audio 1.0 behind class numbers of its own, so Dub
//! talks to it over USB from here: two stereo pairs in, two out, 16 bit,
//! 44.1 kHz. `docs/investigations/SL1-OVER-USB.md` has what was found out.
//!
//! [`macos`](crate::macos) opens it behind [`AudioInput`](crate::AudioInput)
//! and [`AudioOutput`](crate::AudioOutput) like any interface. Both share the
//! one thread that serves the box, [`Session`]; it starts with the first of
//! them and ends with the last. Nobody else can have the box meanwhile.

mod curve;
mod packets;
mod pump;
mod time;
mod usb;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use ringbuf::traits::{Consumer, Producer, Split};
use ringbuf::{HeapCons, HeapProd, HeapRb};

use crate::AudioError;
use pump::{Ear, Listener, Player, Pump, Route, Tally, PAIRS};
use usb::{Stream, StreamId, Way};

/// What the box is called in Dub: as its maker printed it on it, beside the
/// `SL 3` macOS gives the next one.
pub(crate) const NAME: &str = "SL 1";
pub(crate) const MANUFACTURER: &str = "Rane";
/// The only rate it is run at, in Hz.
#[allow(clippy::cast_precision_loss)] // 44100
pub(crate) const SAMPLE_RATE: f32 = packets::RATE as f32;
pub(crate) const CHANNELS: u32 = 4;
/// Frames Dub renders at a time.
#[allow(clippy::cast_possible_truncation)] // 2
pub(crate) const BUFFER_FRAMES: u32 = packets::RATE * pump::BATCH as u32 / 1_000;

const VENDOR: i32 = 0x13E5;
const PRODUCT: i32 = 0x0001;
/// What a UID of ours starts with. CoreAudio's never look like this.
const UID_PREFIX: &str = "usb:13e5:0001:";

const OUT: [StreamId; PAIRS] = [stream(1, 0x01, Way::Out), stream(4, 0x04, Way::Out)];
const IN: [StreamId; PAIRS] = [stream(2, 0x82, Way::In), stream(5, 0x84, Way::In)];

/// Where the box takes words that are not sound. What they mean is not
/// written down anywhere; these were tried on one on 2027-01-01.
const CONTROL: u8 = 8;
const INPUT_LEVEL: u8 = 0x07;

/// PHONO or LINE, as the DJ has it. Both turntables go by one setting, and
/// the box has no switch of its own for it.
static PHONO: AtomicBool = AtomicBool::new(true);

/// Set the SL 1's inputs to PHONO or LINE, now if it is plugged in and
/// whenever it is opened from here on. Returns what the box says it is at,
/// true for PHONO; `None` with no box or no answer. Waits for the answer: a
/// few milliseconds as a rule, and under two seconds always.
pub fn set_sl1_phono(on: bool) -> Option<bool> {
    PHONO.store(on, Ordering::Relaxed);
    set_input_level()
}

fn set_input_level() -> Option<bool> {
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _turn = lock(&ONE_AT_A_TIME);
    let found = usb::find(VENDOR, PRODUCT)?;
    let words = [INPUT_LEVEL, u8::from(!PHONO.load(Ordering::Relaxed))];
    let answer = std::thread::Builder::new()
        .name("dub-sl1-switch".to_owned())
        .spawn(move || usb::ask(&found, CONTROL, &words))
        .ok()?
        .join()
        .ok()?;
    says_phono(&answer.ok()?)
}

fn says_phono(answer: &[u8]) -> Option<bool> {
    match answer {
        [INPUT_LEVEL, 0x00, ..] => Some(true),
        [INPUT_LEVEL, 0xFF, ..] => Some(false),
        _ => None,
    }
}

const fn stream(interface: u8, endpoint: u8, way: Way) -> StreamId {
    StreamId {
        interface,
        endpoint,
        way,
        batches: match way {
            Way::In => pump::BATCHES_IN,
            Way::Out => pump::BATCHES_OUT,
        },
    }
}

/// The UID of the box plugged in, if there is one. Only looks.
pub(crate) fn plugged_in() -> Option<String> {
    usb::find(VENDOR, PRODUCT).map(|found| format!("{UID_PREFIX}{:08x}", found.location))
}

pub(crate) fn is_uid(uid: &str) -> bool {
    uid.starts_with(UID_PREFIX)
}

/// Seconds from the start of a render to its first frame at the sockets.
pub(crate) fn output_latency_secs() -> f64 {
    f64::from(u32::try_from(pump::LEAD).unwrap_or(0)) / 1_000.0
}

/// Something for the thread to change, and what comes back: the one that was
/// there before, to be dropped where that may take its time.
enum Order {
    Listen(Option<Box<Listener>>),
    Play(Option<Box<Player>>),
}

struct Desk {
    orders: HeapProd<Order>,
    returns: HeapCons<Order>,
    listening: bool,
    playing: bool,
}

#[derive(Default)]
struct State {
    stop: AtomicBool,
    /// The cable is out, or the box stopped answering. The thread stays for
    /// its orders and does nothing else.
    gone: AtomicBool,
}

/// The box in use: a thread of its own, for as long as anything holds this.
struct Session {
    desk: Mutex<Desk>,
    state: Arc<State>,
    thread: Option<JoinHandle<()>>,
}

/// The session everybody joins.
static OPEN: Mutex<Weak<Session>> = Mutex::new(Weak::new());

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Session {
    /// The one that is running, or a new one.
    fn join() -> Result<Arc<Self>, AudioError> {
        /// One that is just being closed has the box for this long at most.
        const PATIENCE: Duration = Duration::from_secs(1);
        let mut open = lock(&OPEN);
        if let Some(session) = open.upgrade() {
            if !session.is_gone() {
                return Ok(session);
            }
        }
        let asked = Instant::now();
        let session = loop {
            match Self::start() {
                Ok(session) => break Arc::new(session),
                Err(usb::code::EXCLUSIVE_ACCESS) if asked.elapsed() < PATIENCE => {
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(explain(e)),
            }
        };
        *open = Arc::downgrade(&session);
        Ok(session)
    }

    fn start() -> Result<Self, usb::IoReturn> {
        let (orders, orders_in) = HeapRb::new(4).split();
        let (returns_out, returns) = HeapRb::new(4).split();
        let state = Arc::new(State::default());
        let (report, opened) = mpsc::channel();
        let for_thread = Arc::clone(&state);
        let thread = std::thread::Builder::new()
            .name("dub-sl1".to_owned())
            .spawn(move || {
                // Opened in here: the kernel reports to the run loop of the
                // thread that asked.
                match open() {
                    Ok(pump) => {
                        let _ = report.send(Ok(()));
                        serve(pump, orders_in, returns_out, &for_thread);
                    }
                    Err(e) => {
                        let _ = report.send(Err(e));
                    }
                }
            })
            .map_err(|_| usb::code::NO_DEVICE)?;
        let session = Self {
            desk: Mutex::new(Desk {
                orders,
                returns,
                listening: false,
                playing: false,
            }),
            state,
            thread: Some(thread),
        };
        opened.recv().unwrap_or(Err(usb::code::NO_DEVICE))?;
        Ok(session)
    }

    fn is_gone(&self) -> bool {
        self.state.gone.load(Ordering::Acquire)
            || self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Give the thread an order and wait for what it puts aside for it,
    /// which is dropped here.
    fn give(&self, desk: &mut Desk, order: Order) {
        /// Many turns. The thread is gone if it takes this long.
        const PATIENCE: Duration = Duration::from_secs(2);
        let asked = Instant::now();
        if desk.orders.try_push(order).is_err() {
            return;
        }
        while asked.elapsed() < PATIENCE {
            if let Some(old) = desk.returns.try_pop() {
                drop(old);
                return;
            }
            if self.thread.as_ref().is_none_or(JoinHandle::is_finished) {
                return;
            }
            std::thread::sleep(Duration::from_micros(500));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn explain(code: usb::IoReturn) -> AudioError {
    AudioError::Device(match code {
        usb::code::EXCLUSIVE_ACCESS => {
            format!("the {NAME} is in use by another app (close Scratch Live or the other Dub)")
        }
        usb::code::NO_DEVICE => format!("no input device matching '{NAME}': it is not plugged in"),
        code => format!("the {NAME} did not start ({code:#010x}); unplug it and plug it in again"),
    })
}

fn open() -> Result<Pump<Stream>, usb::IoReturn> {
    /// Enough to fall close to the start of a frame once.
    const LOOKS: usize = 120;
    /// Milliseconds, for everything between here and the first turn.
    const SOON: u64 = 10;
    // A box that does not answer still plays.
    let _ = set_input_level();
    let found = usb::find(VENDOR, PRODUCT).ok_or(usb::code::NO_DEVICE)?;
    let all = [IN[0], IN[1], OUT[0], OUT[1]];
    let streams = usb::open(&found, &all, packets::RATE)?;
    let [in_0, in_1, out_0, out_1]: [Stream; 4] =
        streams.try_into().map_err(|_| usb::code::NO_DEVICE)?;

    let looks: Vec<(u64, f64)> = (0..LOOKS)
        .filter_map(|_| {
            std::thread::sleep(Duration::from_micros(80));
            let (frame, ticks) = in_0.look_at_bus()?;
            Some((frame, time::ns_from_ticks(ticks)))
        })
        .collect();
    let clock = packets::anchored(&looks).ok_or(usb::code::NO_DEVICE)?;
    let start = clock.frame_at(time::now_ns()) + SOON;
    Pump::new([in_0, in_1], [out_0, out_1], clock, start).map_err(|_| usb::code::NO_DEVICE)
}

/// The thread, once the box is open.
fn serve(
    pump: Pump<Stream>,
    mut orders: HeapCons<Order>,
    mut returns: HeapProd<Order>,
    state: &State,
) {
    #[allow(clippy::cast_precision_loss)] // 2
    let period_ms = pump::BATCH as f64;
    time::flush_denormals();
    time::run_first(period_ms);
    let mut pump = pump;
    let mut plugged_in = true;
    while !state.stop.load(Ordering::Acquire) {
        if plugged_in {
            time::wait_until(pump.due());
            usb::take_reports(0.0);
            // A busy Mac reports later still. There is time to wait for it,
            // and going on without is a click on THRU.
            for _ in 0..5 {
                if pump.has_come() {
                    break;
                }
                time::wait_until(time::now_ns() + 200e3);
                usb::take_reports(0.0);
            }
            plugged_in = pump.turn(time::now_ns()).is_ok();
            if !plugged_in {
                state.gone.store(true, Ordering::Release);
            }
        } else {
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(order) = orders.try_pop() {
            let old = match order {
                Order::Listen(new) => Order::Listen(std::mem::replace(&mut pump.listener, new)),
                Order::Play(new) => Order::Play(std::mem::replace(&mut pump.player, new)),
            };
            // One order at a time is under way, so there is room.
            let _ = returns.try_push(old);
        }
    }
}

/// The records, as long as this is held.
pub(crate) struct Ears {
    session: Arc<Session>,
}

impl Ears {
    /// Have each pair of `pairs`, two of the box's channels counted from 0,
    /// go to the ring beside it.
    pub(crate) fn open(
        pairs: Vec<((u32, u32), HeapProd<f32>)>,
        counts: InputCounts,
    ) -> Result<Self, AudioError> {
        let ears = pairs
            .into_iter()
            .map(|(pair, ring)| Ok(Ear::new(route(pair)?, ring)))
            .collect::<Result<Vec<_>, AudioError>>()?;
        let session = Session::join()?;
        {
            let mut desk = lock(&session.desk);
            if desk.listening {
                return Err(taken("recorded from"));
            }
            desk.listening = true;
            let listener = Listener {
                ears,
                phono: &PHONO,
                tally: Tally {
                    turns: counts.callbacks,
                    frames: counts.frames,
                    lost: counts.lost,
                    overflows: counts.overflows,
                },
            };
            session.give(&mut desk, Order::Listen(Some(Box::new(listener))));
        }
        Ok(Self { session })
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        let mut desk = lock(&self.session.desk);
        self.session.give(&mut desk, Order::Listen(None));
        desk.listening = false;
    }
}

/// The counters of an [`AudioInput`](crate::AudioInput).
pub(crate) struct InputCounts {
    pub(crate) callbacks: Arc<AtomicU64>,
    pub(crate) frames: Arc<AtomicU64>,
    pub(crate) lost: Arc<AtomicU64>,
    pub(crate) overflows: Arc<AtomicU64>,
}

/// What Dub plays, as long as this is held.
pub(crate) struct Voice {
    session: Arc<Session>,
}

impl Voice {
    /// Have `render(buffer, ticks)` fill every block: `channels` wide, its
    /// first frame at the sockets at `ticks` of the Mac's clock. `map` says
    /// which of the box's channels each of those goes to, -1 for none, as
    /// CoreAudio's channel map does; `None` is one after the other.
    pub(crate) fn open(
        channels: u32,
        map: Option<&[i32]>,
        callbacks: Arc<AtomicU64>,
        lost: Arc<AtomicU64>,
        mut render: impl FnMut(&mut [f32], u64) + Send + 'static,
    ) -> Result<Self, AudioError> {
        let pairs = pairs_from(channels, map)?;
        let session = Session::join()?;
        {
            let mut desk = lock(&session.desk);
            if desk.playing {
                return Err(taken("played on"));
            }
            desk.playing = true;
            let player = Player {
                render: Box::new(move |buffer, ns| render(buffer, time::ticks_from_ns(ns))),
                channels: channels as usize,
                pairs,
                tally: Tally {
                    turns: callbacks,
                    lost,
                    ..Tally::default()
                },
            };
            session.give(&mut desk, Order::Play(Some(Box::new(player))));
        }
        Ok(Self { session })
    }

    /// The box still answers.
    pub(crate) fn is_there(&self) -> bool {
        !self.session.is_gone()
    }
}

impl Drop for Voice {
    fn drop(&mut self) {
        let mut desk = lock(&self.session.desk);
        self.session.give(&mut desk, Order::Play(None));
        desk.playing = false;
    }
}

fn taken(how: &str) -> AudioError {
    AudioError::Device(format!("the {NAME} is being {how} already"))
}

/// Two of the box's channels as one of its pairs.
fn route((left, right): (u32, u32)) -> Result<Route, AudioError> {
    if left / 2 == right / 2 && left != right && left.max(right) < CHANNELS {
        return Ok(Route {
            pair: (left / 2) as usize,
            swap: left > right,
        });
    }
    Err(AudioError::Device(format!(
        "the {NAME} has its inputs as 1+2 and 3+4; {}+{} is not one of them",
        left + 1,
        right + 1
    )))
}

fn pairs_from(
    channels: u32,
    map: Option<&[i32]>,
) -> Result<[packets::PairSource; PAIRS], AudioError> {
    if !(2..=CHANNELS).contains(&channels) {
        return Err(AudioError::Device(format!(
            "the {NAME} has {CHANNELS} outputs; {channels} were asked for"
        )));
    }
    let mut pairs = [[None; 2]; PAIRS];
    for channel in 0..channels as usize {
        let socket = match map {
            Some(map) => map.get(channel).copied().unwrap_or(-1),
            None => i32::try_from(channel).unwrap_or(-1),
        };
        let Ok(socket) = usize::try_from(socket) else {
            continue;
        };
        let side = pairs.get_mut(socket / 2).ok_or_else(|| {
            AudioError::Device(format!("the {NAME} has no output {}", socket + 1))
        })?;
        side[socket % 2] = Some(channel);
    }
    Ok(pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As one answered on 2027-01-01, with the level to go with it.
    #[test]
    fn the_box_says_what_it_is_set_to() {
        let rest = [0x06, 0x00, 0x01, 0x00];
        let answer = |level| [&[INPUT_LEVEL, level][..], &rest].concat();
        assert_eq!(says_phono(&answer(0x00)), Some(true));
        assert_eq!(says_phono(&answer(0xFF)), Some(false));
        assert_eq!(says_phono(&answer(0x01)), None);
        assert_eq!(says_phono(&[0x05, 0x00]), None);
        assert_eq!(says_phono(&[]), None);
    }

    #[test]
    fn a_pair_is_one_of_the_boxs_own() {
        let straight = route((2, 3)).expect("3+4");
        assert_eq!((straight.pair, straight.swap), (1, false));
        let crossed = route((1, 0)).expect("2+1");
        assert_eq!((crossed.pair, crossed.swap), (0, true));
        for wrong in [(1, 2), (0, 0), (4, 5)] {
            assert!(route(wrong).is_err(), "{wrong:?}");
        }
    }

    #[test]
    fn channels_go_to_the_sockets_the_map_names() {
        assert_eq!(
            pairs_from(4, None).expect("as it is"),
            [[Some(0), Some(1)], [Some(2), Some(3)]]
        );
        // Prep: one pair, on the first two.
        assert_eq!(
            pairs_from(2, None).expect("stereo"),
            [[Some(0), Some(1)], [None, None]]
        );
        // `dub loopback` plays on one pair through a map.
        assert_eq!(
            pairs_from(2, Some(&[2, 3])).expect("3+4"),
            [[None, None], [Some(0), Some(1)]]
        );
        assert_eq!(
            pairs_from(2, Some(&[-1, 0])).expect("one side"),
            [[Some(1), None], [None, None]]
        );
        assert!(pairs_from(6, None).is_err());
        assert!(pairs_from(2, Some(&[4, 5])).is_err());
    }

    #[test]
    fn our_uid_is_told_from_coreaudios() {
        assert!(is_uid("usb:13e5:0001:14200000"));
        assert!(!is_uid("AppleUSBAudioEngine:Native Instruments:..."));
        assert!(!is_uid(""));
    }

    #[test]
    fn a_turn_is_88_frames_and_16_ms_from_the_needle_to_the_mixer() {
        assert_eq!(BUFFER_FRAMES, 88);
        let heard_after = f64::from(BUFFER_FRAMES) / f64::from(SAMPLE_RATE);
        let round_trip = heard_after + output_latency_secs();
        assert!((0.015..0.017).contains(&round_trip), "{round_trip}");
    }
}
