//! What the SL 1's thread does every two milliseconds: take in what the
//! turntables brought, have Dub render, and send that out some packets
//! ahead of the bus. Both directions on one thread, so a record played
//! through Dub finds the same fill in its ring every time.
//!
//! The USB side is behind [`Pipe`], so stalls and a pulled cable are tested
//! without the box.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use ringbuf::traits::Producer;
use ringbuf::HeapProd;

use super::curve::VinylCurve;
use super::packets::{
    from_pcm16, to_pcm16, BusClock, PacketSizes, PairSource, FRAME_BYTES, PACKET_BYTES, RATE,
};

/// Packets handed over at a time, and the milliseconds between two turns.
/// One would double the calls into the kernel, which take a third of the
/// time of a turn as it is.
pub(super) const BATCH: usize = 2;
/// The packets rendered now play this many bus frames after the ones just
/// heard. What it has to cover, measured in the app on 2027-01-01: the engine
/// takes under a millisecond as a rule and 5 at the moment a calibration
/// ends, and one call into the USB side up to 7. At 10 there were holes.
pub(super) const LEAD: u64 = 14;
/// A turn starts this long after its packets are over, which is when the
/// kernel gets round to saying so. At 0.4 ms the second pair's were not in
/// yet four times a second, and each was a click on THRU; at 1 none was late
/// in 15 s, and at 1.3 none in a minute.
const AFTER_THE_PACKETS_NS: f64 = 1_000e3;
/// Batches of input waiting for their turn on the bus: 48 ms of a Mac too
/// busy for Dub, with nothing lost of where the record went.
pub(super) const BATCHES_IN: usize = 24;
/// More than are ever under way, because the kernel can be 12 ms late to
/// give one back.
pub(super) const BATCHES_OUT: usize = 16;
/// The soonest a packet can still be handed over for.
const SOONEST: u64 = 2;

/// Dub's frames in place of a packet that did not come.
const MISSING_FRAMES: usize = 44;
/// The box has two stereo pairs each way.
pub(super) const PAIRS: usize = 2;
/// Dub frames in a batch, at most.
pub(super) const BATCH_FRAMES: usize = BATCH * PACKET_BYTES / FRAME_BYTES;

/// What came of one packet.
pub(super) struct Packet<'a> {
    pub(super) bytes: &'a [u8],
    /// The bus frame it was in.
    pub(super) frame: u64,
    pub(super) ok: bool,
    /// When it was over, in nanoseconds of the Mac's clock.
    pub(super) over_at: Option<f64>,
}

/// Why a batch was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refusal {
    /// Its frames are over, or too far ahead.
    WrongTime,
    /// The box is not there any more, or will not have it.
    Gone,
}

/// One stream of the box: batches of packets that go round.
pub(super) trait Pipe {
    fn batches(&self) -> usize;
    /// The kernel does not have batch `b`.
    fn is_free(&self, b: usize) -> bool;
    /// Every packet of batch `b` has come or never will.
    fn is_over(&self, b: usize) -> bool;
    /// Packet `p` of a batch that is over.
    fn packet(&self, b: usize, p: usize) -> Packet<'_>;
    /// The first `bytes` of batch `b`, to be filled with its packets one
    /// right behind the other: each starts where the one before it was asked
    /// to end. `None` while the kernel has them.
    fn batch_mut(&mut self, b: usize, bytes: usize) -> Option<&mut [u8]>;
    /// Hand batch `b` over for the bus frames from `first_frame`.
    fn submit(&mut self, b: usize, first_frame: u64, bytes: [usize; BATCH]) -> Result<(), Refusal>;
}

/// Counters somebody outside reads.
#[derive(Debug, Default, Clone)]
pub(super) struct Tally {
    pub(super) turns: Arc<AtomicU64>,
    pub(super) frames: Arc<AtomicU64>,
    /// Frames that never arrived, or that the box played without us.
    pub(super) lost: Arc<AtomicU64>,
    pub(super) overflows: Arc<AtomicU64>,
}

/// Where one of the box's pairs goes in Dub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Route {
    /// 0 for the box's channels 1+2, 1 for 3+4.
    pub(super) pair: usize,
    /// Left and right the other way round.
    pub(super) swap: bool,
}

/// One deck's share of it.
pub(super) struct Ear {
    route: Route,
    to: HeapProd<f32>,
    curves: [VinylCurve; 2],
    /// What has come and is not handed on yet, and how many samples of it.
    waiting: Vec<f32>,
    held: usize,
}

impl Ear {
    /// Frames kept back. The box and Dub both make every tenth packet a long
    /// one, but not the same one, so a turn brings a frame more or less than
    /// it has to fill. On THRU each was a click.
    const SPARE: usize = 2;

    pub(super) fn new(route: Route, to: HeapProd<f32>) -> Self {
        Self {
            route,
            to,
            curves: [VinylCurve::new(); 2],
            waiting: vec![0.0; 2 * (Self::SPARE + (BATCHES_IN + 1) * BATCH_FRAMES)],
            held: 2 * Self::SPARE,
        }
    }

    /// Returns whether there was room.
    fn take(&mut self, samples: &[f32]) -> bool {
        let room = &mut self.waiting[self.held..];
        let n = samples.len().min(room.len());
        room[..n].copy_from_slice(&samples[..n]);
        self.held += n;
        n == samples.len()
    }

    /// Hand on what a turn that renders `frames` needs: just as many, as
    /// long as about the spare stays. After a stall it is everything but the
    /// spare, for the engine to catch up with. Returns whether it all fitted.
    fn hand_on(&mut self, frames: usize) -> bool {
        let held = self.held / 2;
        let steady = (frames..=frames + 2 * Self::SPARE).contains(&held);
        let n = 2 * if steady {
            frames
        } else {
            held.saturating_sub(Self::SPARE)
        };
        let all = self.to.push_slice(&self.waiting[..n]) == n;
        self.waiting.copy_within(n..self.held, 0);
        self.held -= n;
        all
    }
}

/// Who takes in what the turntables bring.
pub(super) struct Listener {
    pub(super) ears: Vec<Ear>,
    /// Whether the box is set to PHONO: then it is a needle's signal.
    pub(super) phono: &'static AtomicBool,
    pub(super) tally: Tally,
}

/// `render(buffer, first_frame_ns)`: fill all of `buffer`, which is as wide
/// as [`Player::channels`]; its first frame leaves at that time.
pub(super) type Render = Box<dyn FnMut(&mut [f32], f64) + Send>;

/// Who is asked for what goes out.
pub(super) struct Player {
    pub(super) render: Render,
    pub(super) channels: usize,
    pub(super) pairs: [PairSource; PAIRS],
    pub(super) tally: Tally,
}

/// An input pipe and how far round its batches are.
struct In<P> {
    pipe: P,
    /// Batches read and handed over so far; the index is the remainder.
    read: u64,
    sent: u64,
    /// The bus frame the next one is for.
    next: u64,
}

impl<P: Pipe> In<P> {
    fn slot(&self, count: u64) -> usize {
        #[allow(clippy::cast_possible_truncation)] // less than the batches
        {
            (count % self.pipe.batches() as u64) as usize
        }
    }

    /// Hand over every batch that is free, each for the frames after the
    /// last. Returns the bus frames nobody listened to.
    fn refill(&mut self, now: u64) -> Result<u64, Refusal> {
        let mut missed = 0;
        while self.sent - self.read < self.pipe.batches() as u64 {
            let b = self.slot(self.sent);
            if !self.pipe.is_free(b) {
                break;
            }
            let soonest = now + SOONEST;
            if self.next < soonest {
                // Whole batches on, so that they still end when a turn starts.
                let on = (soonest - self.next).next_multiple_of(BATCH as u64);
                missed += on;
                self.next += on;
            }
            match self.pipe.submit(b, self.next, [PACKET_BYTES; BATCH]) {
                Ok(()) => {
                    self.sent += 1;
                    self.next += BATCH as u64;
                }
                // Tried again next turn, from where the bus is by then.
                Err(Refusal::WrongTime) => break,
                Err(Refusal::Gone) => return Err(Refusal::Gone),
            }
        }
        Ok(missed)
    }
}

/// The box while it plays.
pub(super) struct Pump<P> {
    ins: [In<P>; PAIRS],
    outs: [P; PAIRS],
    sent_out: usize,
    sizes: PacketSizes,
    clock: BusClock,
    /// The bus frame this turn starts at: everything before it has been
    /// heard, and `LEAD` after it is what is rendered.
    turn: u64,
    pub(super) listener: Option<Box<Listener>>,
    pub(super) player: Option<Box<Player>>,
    rendered: Vec<f32>,
    heard: Vec<f32>,
}

impl<P: Pipe> Pump<P> {
    /// Have the box listen from the bus frame `start` on. Off the real-time
    /// path: this is where the memory is taken.
    pub(super) fn new(
        ins: [P; PAIRS],
        outs: [P; PAIRS],
        clock: BusClock,
        start: u64,
    ) -> Result<Self, Refusal> {
        /// As wide as any output that can be asked for here.
        const WIDEST: usize = 2 * PAIRS;
        let mut ins = ins.map(|pipe| In {
            pipe,
            read: 0,
            sent: 0,
            next: start,
        });
        for input in &mut ins {
            input.refill(start.saturating_sub(SOONEST))?;
        }
        Ok(Self {
            ins,
            outs,
            sent_out: 0,
            sizes: PacketSizes::default(),
            clock,
            turn: start + BATCH as u64,
            listener: None,
            player: None,
            rendered: vec![0.0; BATCH_FRAMES * WIDEST],
            heard: vec![0.0; BATCH_FRAMES * 2],
        })
    }

    /// When the next turn is due, in nanoseconds of the Mac's clock.
    pub(super) fn due(&self) -> f64 {
        self.clock.starts_at(self.turn) + AFTER_THE_PACKETS_NS
    }

    /// Whether everything this turn is to take in has been reported.
    pub(super) fn has_come(&self) -> bool {
        self.ins.iter().all(|input| {
            let next = input.slot(input.read);
            input.read == input.sent
                || input.pipe.is_over(next)
                || input.pipe.packet(next, BATCH - 1).frame >= self.turn
        })
    }

    /// One turn, at `now` nanoseconds of the Mac's clock. Real-time: no
    /// memory, no locks, no waiting.
    pub(super) fn turn(&mut self, now: f64) -> Result<(), Refusal> {
        let on_the_bus = self.clock.frame_at(now);
        self.catch_up(on_the_bus);
        let sizes: [usize; BATCH] = std::array::from_fn(|_| self.sizes.next());
        self.take_in(sizes.iter().sum());
        self.send_out(sizes)?;
        let mut missed = 0;
        for input in &mut self.ins {
            missed = input.refill(on_the_bus)?.max(missed);
        }
        if let (Some(listener), true) = (&self.listener, missed > 0) {
            let lost = dub_frames(missed);
            listener.tally.lost.fetch_add(lost, Ordering::Relaxed);
        }
        self.turn += BATCH as u64;
        Ok(())
    }

    /// So late that what would be rendered now has no time left to get out:
    /// go on from where the bus is. The box has played silence meanwhile.
    fn catch_up(&mut self, on_the_bus: u64) {
        let soonest = on_the_bus + SOONEST;
        if self.turn + LEAD >= soonest {
            return;
        }
        let on = (on_the_bus - self.turn).next_multiple_of(BATCH as u64);
        self.turn += on;
        if let Some(player) = &self.player {
            player
                .tally
                .lost
                .fetch_add(dub_frames(on), Ordering::Relaxed);
        }
    }

    /// Everything that was over when this turn started. Not what came in
    /// since: after a stall each turn finds its own, as if nothing had been.
    /// `frames` is how many this turn is going to render.
    fn take_in(&mut self, frames: usize) {
        let mut any = false;
        for (pair, input) in self.ins.iter_mut().enumerate() {
            while input.read < input.sent {
                let b = input.slot(input.read);
                if !input.pipe.is_over(b) {
                    break;
                }
                if input.pipe.packet(b, BATCH - 1).frame >= self.turn {
                    break;
                }
                for p in 0..BATCH {
                    let packet = input.pipe.packet(b, p);
                    if let (0, Some(at)) = (pair, packet.over_at) {
                        self.clock.finished(packet.frame, at);
                    }
                    if let Some(listener) = self.listener.as_deref_mut() {
                        listener.hear(pair, &packet, &mut self.heard);
                        any = true;
                    }
                }
                input.read += 1;
            }
        }
        if let (Some(listener), true) = (self.listener.as_deref_mut(), any) {
            listener.hand_on(frames);
            listener.tally.turns.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn send_out(&mut self, sizes: [usize; BATCH]) -> Result<(), Refusal> {
        let frame = self.turn + LEAD;
        let frames: usize = sizes.iter().sum();
        let (channels, pairs) = match self.player.as_deref_mut() {
            Some(player) => {
                let buffer = &mut self.rendered[..frames * player.channels];
                (player.render)(buffer, self.clock.starts_at(frame));
                player.tally.turns.fetch_add(1, Ordering::Relaxed);
                player
                    .tally
                    .frames
                    .fetch_add(frames as u64, Ordering::Relaxed);
                (player.channels, player.pairs)
            }
            None => (2, [[None; 2]; PAIRS]),
        };
        let b = self.sent_out % BATCHES_OUT;
        let mut lost = false;
        for (pipe, from) in self.outs.iter_mut().zip(pairs) {
            let Some(bytes) = pipe.batch_mut(b, frames * FRAME_BYTES) else {
                lost = true;
                continue;
            };
            to_pcm16(&self.rendered[..frames * channels], channels, from, bytes);
            match pipe.submit(b, frame, sizes.map(|s| s * FRAME_BYTES)) {
                Ok(()) => {}
                Err(Refusal::WrongTime) => lost = true,
                Err(Refusal::Gone) => return Err(Refusal::Gone),
            }
        }
        self.sent_out = self.sent_out.wrapping_add(1);
        if let (Some(player), true) = (&self.player, lost) {
            player
                .tally
                .lost
                .fetch_add(frames as u64, Ordering::Relaxed);
        }
        Ok(())
    }
}

impl Listener {
    /// One packet of the box's pair `pair`. One that did not come is silence
    /// of its length, so a record stays as long as it is.
    fn hear(&mut self, pair: usize, packet: &Packet<'_>, scratch: &mut [f32]) {
        let mut counted = false;
        let phono = self.phono.load(Ordering::Relaxed);
        for ear in self.ears.iter_mut().filter(|e| e.route.pair == pair) {
            let samples = if packet.ok {
                from_pcm16(packet.bytes, ear.route.swap, scratch)
            } else {
                let missing = 2 * MISSING_FRAMES;
                scratch[..missing].fill(0.0);
                missing
            };
            if phono {
                for frame in scratch[..samples].chunks_exact_mut(2) {
                    for (sample, curve) in frame.iter_mut().zip(&mut ear.curves) {
                        *sample = curve.next(*sample);
                    }
                }
            }
            if !ear.take(&scratch[..samples]) {
                self.tally.overflows.fetch_add(1, Ordering::Relaxed);
            }
            if !counted {
                counted = true;
                let frames = samples as u64 / 2;
                let count = if packet.ok {
                    &self.tally.frames
                } else {
                    &self.tally.lost
                };
                count.fetch_add(frames, Ordering::Relaxed);
            }
        }
    }

    fn hand_on(&mut self, frames: usize) {
        for ear in &mut self.ears {
            if !ear.hand_on(frames) {
                self.tally.overflows.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// Dub's frames in so many of the bus's, a hair under.
fn dub_frames(bus_frames: u64) -> u64 {
    bus_frames * u64::from(RATE) / 1_000
}

#[cfg(test)]
mod tests {
    use super::*;
    use ringbuf::traits::{Consumer, Observer, Split};
    use ringbuf::{HeapCons, HeapRb};
    use std::cell::Cell;
    use std::rc::Rc;

    /// The bus, as far as a pipe has to know it: what frame is on.
    #[derive(Clone, Default)]
    struct Bus {
        now: Rc<Cell<f64>>,
        unplugged: Rc<Cell<bool>>,
    }

    impl Bus {
        fn frame(&self) -> u64 {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            {
                (self.now.get() / 1e6) as u64
            }
        }
    }

    /// A pipe whose input is a ramp of the bus frame, and whose output is
    /// kept by bus frame.
    struct Fake {
        bus: Bus,
        input: bool,
        first: Vec<Option<u64>>,
        /// A batch is one run of bytes, as it is for the kernel.
        data: Vec<Vec<u8>>,
        played: Played,
    }

    impl Fake {
        fn new(bus: &Bus, input: bool) -> Self {
            let batches = if input { BATCHES_IN } else { BATCHES_OUT };
            Self {
                bus: bus.clone(),
                input,
                first: vec![None; batches],
                data: vec![vec![0; PACKET_BYTES * BATCH]; batches],
                played: Rc::default(),
            }
        }
    }

    /// Frames in the box's packet of a bus frame. Every tenth is a long one,
    /// as Dub's are, and not the same ones: the box counts for itself.
    fn brought_in(frame: u64) -> usize {
        44 + usize::from(frame % 10 == 4)
    }

    fn heard_in(frame: u64) -> i16 {
        #[allow(clippy::cast_possible_truncation)]
        {
            (frame % 30_000) as i16
        }
    }

    impl Pipe for Fake {
        fn batches(&self) -> usize {
            self.first.len()
        }
        fn is_free(&self, b: usize) -> bool {
            self.first[b].is_none_or(|f| f + BATCH as u64 <= self.bus.frame())
        }
        fn is_over(&self, b: usize) -> bool {
            self.is_free(b)
        }
        fn packet(&self, b: usize, p: usize) -> Packet<'_> {
            let frame = self.first[b].unwrap_or(0) + p as u64;
            #[allow(clippy::cast_precision_loss)]
            Packet {
                bytes: &self.data[b][p * PACKET_BYTES..][..brought_in(frame) * FRAME_BYTES],
                frame,
                ok: true,
                over_at: Some((frame + 1) as f64 * 1e6),
            }
        }
        fn batch_mut(&mut self, b: usize, bytes: usize) -> Option<&mut [u8]> {
            self.is_free(b).then(|| &mut self.data[b][..bytes])
        }
        fn submit(
            &mut self,
            b: usize,
            first_frame: u64,
            bytes: [usize; BATCH],
        ) -> Result<(), Refusal> {
            if self.bus.unplugged.get() {
                return Err(Refusal::Gone);
            }
            if first_frame <= self.bus.frame() {
                return Err(Refusal::WrongTime);
            }
            self.first[b] = Some(first_frame);
            // As IOKit has it: a packet starts where the one before it was
            // asked to end, not at a place of its own.
            let mut rest = &mut self.data[b][..];
            for (p, bytes) in bytes.into_iter().enumerate() {
                let frame = first_frame + p as u64;
                let (packet, after) = rest.split_at_mut(bytes);
                rest = after;
                if self.input {
                    for s in packet.chunks_exact_mut(2) {
                        s.copy_from_slice(&heard_in(frame).to_le_bytes());
                    }
                } else {
                    self.played.borrow_mut().push((frame, packet.to_vec()));
                }
            }
            Ok(())
        }
    }

    type Played = Rc<std::cell::RefCell<Vec<(u64, Vec<u8>)>>>;

    fn pump(bus: &Bus) -> (Pump<Fake>, [Played; 2]) {
        bus.now.set(100e6);
        let ins = [Fake::new(bus, true), Fake::new(bus, true)];
        let outs = [Fake::new(bus, false), Fake::new(bus, false)];
        let played = [Rc::clone(&outs[0].played), Rc::clone(&outs[1].played)];
        let pump = Pump::new(ins, outs, BusClock::new(100, 100e6), 110).expect("plugged in");
        (pump, played)
    }

    static LINE: AtomicBool = AtomicBool::new(false);
    static PHONO: AtomicBool = AtomicBool::new(true);

    fn listener(routes: &[Route]) -> (Box<Listener>, Vec<HeapCons<f32>>, Tally) {
        let tally = Tally::default();
        let (ears, rx) = routes
            .iter()
            .map(|&route| {
                let (tx, rx) = HeapRb::<f32>::new(200_000).split();
                (Ear::new(route, tx), rx)
            })
            .unzip();
        let listener = Listener {
            ears,
            phono: &LINE,
            tally: tally.clone(),
        };
        (Box::new(listener), rx, tally)
    }

    fn player(render: impl FnMut(&mut [f32], f64) + Send + 'static) -> (Box<Player>, Tally) {
        let tally = Tally::default();
        let player = Player {
            render: Box::new(render),
            channels: 4,
            pairs: [[Some(0), Some(1)], [Some(2), Some(3)]],
            tally: tally.clone(),
        };
        (Box::new(player), tally)
    }

    const STRAIGHT: [Route; 2] = [
        Route {
            pair: 0,
            swap: false,
        },
        Route {
            pair: 1,
            swap: false,
        },
    ];

    fn run(pump: &mut Pump<Fake>, bus: &Bus, turns: usize) {
        for _ in 0..turns {
            bus.now.set(pump.due().max(bus.now.get()));
            pump.turn(bus.now.get()).expect("plugged in");
        }
    }

    /// Bus frames whose first left sample is `wanted`, in the order heard.
    fn frames_heard(rx: &mut HeapCons<f32>) -> Vec<u64> {
        let mut frames: Vec<u64> = rx
            .pop_iter()
            .map(|sample| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                {
                    (sample * 32_768.0) as u64
                }
            })
            .skip_while(|&frame| frame == 0)
            .collect();
        frames.dedup();
        frames
    }

    #[test]
    fn everything_the_records_bring_arrives_once_and_in_order() {
        let bus = Bus::default();
        let (mut pump, _) = pump(&bus);
        let (ears, mut rx, tally) = listener(&STRAIGHT);
        pump.listener = Some(ears);
        run(&mut pump, &bus, 500);
        for rx in &mut rx {
            let heard = frames_heard(rx);
            assert!(heard.len() > 950, "{}", heard.len());
            assert!(heard.windows(2).all(|w| w[1] == w[0] + 1));
        }
        assert_eq!(tally.lost.load(Ordering::Relaxed), 0);
        assert_eq!(tally.overflows.load(Ordering::Relaxed), 0);
    }

    /// On THRU a block of the record is the block that goes out. One frame
    /// more or less is a click, and it was two in every ten milliseconds
    /// (Daniel, 2027-01-01).
    #[test]
    fn every_block_finds_as_much_of_the_record_as_it_has_to_fill() {
        let bus = Bus::default();
        let (mut pump, _) = pump(&bus);
        let (ears, rx, _) = listener(&STRAIGHT);
        pump.listener = Some(ears);
        let blocks = Arc::new(AtomicU64::new(0));
        let wrong = Arc::new(AtomicU64::new(0));
        let (count, miss) = (Arc::clone(&blocks), Arc::clone(&wrong));
        let mut rx = rx;
        let (voice, _) = player(move |buffer, _| {
            count.fetch_add(1, Ordering::Relaxed);
            for deck in &mut rx {
                if deck.pop_iter().count() / 2 != buffer.len() / 4 {
                    miss.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        pump.player = Some(voice);
        run(&mut pump, &bus, 1_000);
        assert_eq!(blocks.load(Ordering::Relaxed), 1_000);
        assert_eq!(wrong.load(Ordering::Relaxed), 0);
    }

    /// The fake box brings a level that only moves slowly. On PHONO that is
    /// a warped record, and on LINE it is what was played.
    #[test]
    fn the_vinyl_curve_is_for_phono_only() {
        let bus = Bus::default();
        let (mut pump, _) = pump(&bus);
        let (mut ears, mut rx, _) = listener(&STRAIGHT[..1]);
        ears.phono = &PHONO;
        pump.listener = Some(ears);
        run(&mut pump, &bus, 500);
        let mut curve = VinylCurve::new();
        let heard: Vec<f32> = rx[0].pop_iter().step_by(2).collect();
        let brought = [0.0; Ear::SPARE]
            .into_iter()
            .chain((110..).flat_map(|frame| {
                let level = f32::from(heard_in(frame)) / 32_768.0;
                std::iter::repeat_n(level, brought_in(frame))
            }));
        assert!(heard.len() > 950 * 44);
        for (n, (&heard, brought)) in heard.iter().zip(brought).enumerate() {
            // The spare is kept behind the curve.
            let want = if n < Ear::SPARE {
                0.0
            } else {
                curve.next(brought)
            };
            assert_eq!(heard.to_bits(), want.to_bits());
        }
    }

    #[test]
    fn what_is_rendered_goes_out_gapless_on_both_pairs_at_the_same_time() {
        let bus = Bus::default();
        let (mut pump, played) = pump(&bus);
        let mut n = 0_i32;
        let (voice, tally) = player(move |buffer, _| {
            for frame in buffer.chunks_exact_mut(4) {
                n += 1;
                #[allow(clippy::cast_precision_loss)]
                let at = (n % 30_000) as f32 / 32_768.0;
                frame.copy_from_slice(&[at, at, -at, -at]);
            }
        });
        pump.player = Some(voice);
        run(&mut pump, &bus, 300);
        let sides: Vec<Vec<i16>> = played
            .iter()
            .map(|p| {
                p.borrow()
                    .iter()
                    .flat_map(|(_, bytes)| {
                        bytes
                            .chunks_exact(FRAME_BYTES)
                            .map(|f| i16::from_le_bytes([f[0], f[1]]))
                            .collect::<Vec<_>>()
                    })
                    .collect()
            })
            .collect();
        assert_eq!(sides[0].len(), 300 * 2 * 441 / 10);
        assert!(sides[0].iter().zip(1..).all(|(&s, n)| i32::from(s) == n));
        assert!(sides[1].iter().zip(1..).all(|(&s, n)| i32::from(s) == -n));
        let frames = |p: &Played| p.borrow().iter().map(|(f, _)| *f).collect::<Vec<_>>();
        assert_eq!(frames(&played[0]), frames(&played[1]));
        assert!(frames(&played[0]).windows(2).all(|w| w[1] == w[0] + 1));
        assert_eq!(tally.lost.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_turn_knows_whether_its_part_of_the_record_is_in() {
        let bus = Bus::default();
        let (mut pump, _) = pump(&bus);
        run(&mut pump, &bus, 10);
        assert!(!pump.has_come());
        bus.now.set(pump.due());
        assert!(pump.has_come());
    }

    #[test]
    fn a_block_is_told_the_moment_it_leaves() {
        let bus = Bus::default();
        let (mut pump, _) = pump(&bus);
        let told = Arc::new(AtomicU64::new(0));
        let tell = Arc::clone(&told);
        let (voice, _) = player(move |buffer, at| {
            buffer.fill(0.0);
            tell.store(at.to_bits(), Ordering::Relaxed);
        });
        pump.player = Some(voice);
        run(&mut pump, &bus, 100);
        let at = f64::from_bits(told.load(Ordering::Relaxed));
        #[allow(clippy::cast_precision_loss)]
        let leaves = (pump.turn - BATCH as u64 + LEAD) as f64 * 1e6;
        assert!((at - leaves).abs() < 1.0, "{at} for {leaves}");
    }

    /// A record through THRU is clicked by the engine as soon as more than
    /// two blocks wait in its ring, so after a stall every block has to find
    /// its own input and no more.
    #[test]
    fn a_short_stall_leaves_no_trace() {
        let bus = Bus::default();
        let (mut pump, played) = pump(&bus);
        let (ears, mut rx, heard) = listener(&STRAIGHT[..1]);
        let mut rx = rx.remove(0);
        pump.listener = Some(ears);
        let (voice, sent) = player(|buffer, _| buffer.fill(0.0));
        pump.player = Some(voice);
        run(&mut pump, &bus, 50);
        rx.clear();
        bus.now.set(bus.now.get() + 5e6);
        let mut most = 0;
        for _ in 0..20 {
            bus.now.set(pump.due().max(bus.now.get()));
            pump.turn(bus.now.get()).expect("plugged in");
            most = most.max(rx.occupied_len());
            rx.clear();
        }
        assert!(most <= BATCH_FRAMES * 2, "{most}");
        assert_eq!(sent.lost.load(Ordering::Relaxed), 0);
        assert_eq!(heard.lost.load(Ordering::Relaxed), 0);
        let frames: Vec<u64> = played[0].borrow().iter().map(|(f, _)| *f).collect();
        assert!(frames.windows(2).all(|w| w[1] == w[0] + 1));
    }

    #[test]
    fn a_long_stall_is_counted_and_then_over() {
        let bus = Bus::default();
        let (mut pump, played) = pump(&bus);
        let (ears, mut rx, heard) = listener(&STRAIGHT[..1]);
        pump.listener = Some(ears);
        let (voice, sent) = player(|buffer, _| buffer.fill(0.0));
        pump.player = Some(voice);
        run(&mut pump, &bus, 50);
        bus.now.set(bus.now.get() + 200e6);
        run(&mut pump, &bus, 200);
        // Nothing went out for as long as it took. 48 ms of the record were
        // waiting to be heard, and are.
        let ms = |t: &Tally| t.lost.load(Ordering::Relaxed) * 1_000 / 44_100;
        assert!((194..=202).contains(&ms(&sent)), "{} out", ms(&sent));
        assert!((145..=170).contains(&ms(&heard)), "{} in", ms(&heard));
        let heard = frames_heard(&mut rx[0]);
        assert_eq!(heard.windows(2).filter(|w| w[1] != w[0] + 1).count(), 1);
        let frames: Vec<u64> = played[0].borrow().iter().map(|(f, _)| *f).collect();
        assert_eq!(frames.windows(2).filter(|w| w[1] != w[0] + 1).count(), 1);
        // And it is back in step, not running after the bus.
        assert!(pump.due() > bus.now.get());
    }

    #[test]
    fn a_pulled_cable_is_noticed_at_once() {
        let bus = Bus::default();
        let (mut pump, _) = pump(&bus);
        run(&mut pump, &bus, 10);
        bus.unplugged.set(true);
        bus.now.set(pump.due());
        assert_eq!(pump.turn(bus.now.get()), Err(Refusal::Gone));
    }

    #[test]
    fn both_decks_can_be_on_any_pair_and_either_way_round() {
        let (mut ears, mut rx, _) = listener(&[
            Route {
                pair: 1,
                swap: true,
            },
            Route {
                pair: 0,
                swap: false,
            },
        ]);
        let bytes: Vec<u8> = [16_384_i16, -16_384]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let packet = Packet {
            bytes: &bytes,
            frame: 1,
            ok: true,
            over_at: None,
        };
        let mut scratch = [0.0; BATCH_FRAMES * 2];
        ears.hear(1, &packet, &mut scratch);
        ears.hear(1, &packet, &mut scratch);
        ears.hear(1, &packet, &mut scratch);
        ears.hand_on(3);
        assert_eq!(rx[0].pop_iter().skip(4).collect::<Vec<_>>(), [-0.5, 0.5]);
        assert!(rx[1].is_empty());
    }

    #[test]
    fn a_packet_that_did_not_come_is_silence_and_counted() {
        let (mut ears, mut rx, tally) = listener(&STRAIGHT);
        let packet = Packet {
            bytes: &[],
            frame: 1,
            ok: false,
            over_at: None,
        };
        let mut scratch = [0.5; BATCH_FRAMES * 2];
        ears.hear(0, &packet, &mut scratch);
        ears.hand_on(44);
        assert_eq!(rx[0].pop_iter().collect::<Vec<_>>(), [0.0; 88]);
        assert_eq!(tally.lost.load(Ordering::Relaxed), 44);
    }
}
