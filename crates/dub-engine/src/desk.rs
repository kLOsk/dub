//! The mixer of a rig that has none: two channels, a crossfader and a pair
//! of headphones.
//!
//! Dub has no mixer (PRD §1, §5.3): the DJ's own does the mixing. This one
//! is for a controller that stands in for turntables *and* mixer (§5.6). It
//! exists only while one is plugged in, is worked from the controller alone
//! and is shown nowhere.
//!
//! It works in place on a four-channel block: deck A comes in on 1+2 and
//! deck B on 3+4, as they would on the way to a mixer; the room goes out on
//! 1+2 and the headphones on 3+4.

use dub_dsp::{Isolator, Limiter, SweepFilter};

/// The crossfader cuts and never fades (Daniel, 2026-12-27): this much of its
/// way off an end the far channel is open, all of it, and so are both from
/// there on. It had a ramp here, a twentieth of the way long, which a hand
/// takes 20 ms over: that is a fade.
const OPENS: f32 = 0.015;
/// Back within this much of the end it is shut. The two are apart so that a
/// fader resting between them does not flutter.
const SHUTS: f32 = 0.010;
/// Cuts on their way to the sound. A fader says something new once in a
/// millisecond at most, and they wait for some ten.
const CUTS: usize = 32;

/// How fast a fader is followed, and how long a cut takes, as time
/// constants. The cut's is as short as it can be without a click.
const FADER_SECS: f32 = 0.004;
const CROSS_SECS: f32 = 0.0008;

#[derive(Debug, Clone, Copy)]
struct Ride {
    now: f32,
    to: f32,
    coeff: f32,
}

impl Ride {
    fn new(at: f32, secs: f32, sample_rate: f32) -> Self {
        Self {
            now: at,
            to: at,
            coeff: 1.0 - (-1.0 / (secs * sample_rate)).exp(),
        }
    }

    #[inline]
    fn next(&mut self) -> f32 {
        let d = self.to - self.now;
        self.now = if d.abs() < 1e-6 {
            self.to
        } else {
            self.now + d * self.coeff
        };
        self.now
    }
}

#[derive(Debug)]
pub(crate) struct Strip {
    pub(crate) eq: Isolator,
    pub(crate) filter: SweepFilter,
    fader: Ride,
    cross: Ride,
    phones: Ride,
    in_phones: bool,
}

impl Strip {
    fn new(sample_rate: f32) -> Self {
        Self {
            eq: Isolator::new(sample_rate),
            filter: SweepFilter::new(sample_rate),
            // Where the faders stand is not known until they move. Open: a
            // tune that is heard is easier to put right than one that is not.
            fader: Ride::new(1.0, FADER_SECS, sample_rate),
            cross: Ride::new(1.0, CROSS_SECS, sample_rate),
            phones: Ride::new(0.0, FADER_SECS, sample_rate),
            in_phones: false,
        }
    }

    pub(crate) fn set_volume(&mut self, at: f32) {
        let at = at.clamp(0.0, 1.0);
        self.fader.to = at * at;
    }

    pub(crate) fn is_in_phones(&self) -> bool {
        self.in_phones
    }

    pub(crate) fn switch_phones(&mut self) {
        self.in_phones = !self.in_phones;
        self.phones.to = f32::from(u8::from(self.in_phones));
    }
}

/// Which channels the crossfader lets through, and from when on.
#[derive(Debug, Clone, Copy, Default)]
struct Cut {
    at: f64,
    open: [bool; 2],
}

#[derive(Debug)]
pub(crate) struct Desk {
    pub(crate) strips: [Strip; 2],
    /// Where the crossfader stands, which the sound reaches with the last
    /// of the `waiting` cuts.
    open: [bool; 2],
    cuts: [Cut; CUTS],
    waiting: usize,
    sample_rate: f64,
    room_in_phones: bool,
    room_phones: Ride,
    limiters: [Limiter; 2],
}

impl Desk {
    /// Everything open and in the middle, nothing in the headphones.
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            strips: [Strip::new(sample_rate), Strip::new(sample_rate)],
            open: [true; 2],
            cuts: [Cut::default(); CUTS],
            waiting: 0,
            sample_rate: f64::from(sample_rate),
            room_in_phones: false,
            room_phones: Ride::new(0.0, FADER_SECS, sample_rate),
            limiters: [Limiter::new(sample_rate), Limiter::new(sample_rate)],
        }
    }

    /// The crossfader stands at `at`, 0 all the way over to deck A. If that
    /// opens or shuts a channel, it is heard at `when`, on the clock
    /// [`Self::mix`] is given.
    pub(crate) fn set_crossfader(&mut self, at: f32, when: f64) {
        let mut open = self.open;
        for (open, off_its_end) in open.iter_mut().zip([1.0 - at, at]) {
            if off_its_end >= OPENS {
                *open = true;
            } else if off_its_end <= SHUTS {
                *open = false;
            }
        }
        if open == self.open {
            return;
        }
        self.open = open;
        if self.waiting == CUTS {
            self.cut();
        }
        self.cuts[self.waiting] = Cut { at: when, open };
        self.waiting += 1;
    }

    /// The first of the waiting cuts, now.
    fn cut(&mut self) {
        for (strip, open) in self.strips.iter_mut().zip(self.cuts[0].open) {
            strip.cross.to = f32::from(u8::from(open));
        }
        self.cuts.copy_within(1..self.waiting, 0);
        self.waiting -= 1;
    }

    /// The frame the next cut is due at in a block that starts at `from`.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn cut_due(&self, from: f64) -> usize {
        if self.waiting == 0 {
            return usize::MAX;
        }
        ((self.cuts[0].at - from) * self.sample_rate).max(0.0) as usize
    }

    pub(crate) fn is_room_in_phones(&self) -> bool {
        self.room_in_phones
    }

    pub(crate) fn switch_room_phones(&mut self) {
        self.room_in_phones = !self.room_in_phones;
        self.room_phones.to = f32::from(u8::from(self.room_in_phones));
    }

    /// Mix one block in place, which starts at `from` seconds. RT-safe.
    pub(crate) fn mix(&mut self, out: &mut [f32], channels: usize, from: f64) {
        debug_assert!(channels >= 4);
        let mut due = self.cut_due(from);
        for (n, frame) in out.chunks_exact_mut(channels).enumerate() {
            while n >= due {
                self.cut();
                due = self.cut_due(from);
            }
            let (mut room, mut phones) = ([0.0_f32; 2], [0.0_f32; 2]);
            for (i, strip) in self.strips.iter_mut().enumerate() {
                let x = strip.eq.process([frame[i * 2], frame[i * 2 + 1]]);
                let x = strip.filter.process(x);
                let to_room = strip.fader.next() * strip.cross.next();
                let to_phones = strip.phones.next();
                for ch in 0..2 {
                    room[ch] += x[ch] * to_room;
                    phones[ch] += x[ch] * to_phones;
                }
            }
            let to_phones = self.room_phones.next();
            for ch in 0..2 {
                phones[ch] += room[ch] * to_phones;
            }
            let [room_limiter, phones_limiter] = &mut self.limiters;
            frame[..2].copy_from_slice(&room_limiter.process(room));
            frame[2..4].copy_from_slice(&phones_limiter.process(phones));
        }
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

    const SR: f32 = 48_000.0;

    /// Deck A plays `a`, deck B `b`, both flat; `(room, phones)` once it has
    /// settled.
    fn levels(desk: &mut Desk, a: f32, b: f32) -> (f32, f32) {
        let mut out: Vec<f32> = (0..9_600)
            .flat_map(|i| {
                let s = (i as f32 * 0.1).sin();
                [a * s, a * s, b * s, b * s]
            })
            .collect();
        desk.mix(&mut out, 4, 0.0);
        let top = |ch: usize| {
            out[out.len() / 2..]
                .chunks_exact(4)
                .fold(0.0_f32, |m, f| m.max(f[ch].abs()))
        };
        (top(0), top(2))
    }

    #[test]
    fn the_crossfader_is_open_or_shut_and_nothing_between() {
        let mut desk = Desk::new(SR);
        let ends = [0.0, 0.003, 0.008, 0.012, 0.016, 0.03, 0.05, 0.07];
        let there = ends.iter().copied().chain([0.5]);
        let back = ends.iter().rev().map(|at| 1.0 - at);
        let way: Vec<f32> = there.chain(back).collect();
        for at in way.iter().chain(way.iter().rev()).copied() {
            desk.set_crossfader(at, 0.0);
            let heard_a = levels(&mut desk, 0.4, 0.0).0;
            let heard_b = levels(&mut desk, 0.0, 0.4).0;
            for (heard, off_its_end) in [(heard_a, 1.0 - at), (heard_b, at)] {
                let (open, shut) = ((heard - 0.4).abs() < 0.002, heard < 0.002);
                assert!(open || shut, "half open at {at}: {heard}");
                assert!(open || off_its_end < 0.015, "shut at {at}");
                assert!(shut || off_its_end > 0.010, "open at {at}");
            }
        }
    }

    #[test]
    fn a_fader_resting_on_the_edge_does_not_flutter() {
        let mut desk = Desk::new(SR);
        for (first, open) in [(0.0, false), (0.5, true)] {
            desk.set_crossfader(first, 0.0);
            for i in 0..100_u8 {
                desk.set_crossfader(0.011 + 0.003 * f32::from(i % 2), 0.0);
                assert_eq!(desk.open, [true, open]);
            }
        }
    }

    #[test]
    fn more_cuts_than_can_wait_end_where_the_fader_does() {
        let mut desk = Desk::new(SR);
        for i in 0..=CUTS * 3 {
            desk.set_crossfader(if i % 2 == 0 { 0.0 } else { 0.5 }, 0.05);
        }
        levels(&mut desk, 0.0, 0.4);
        assert!(levels(&mut desk, 0.0, 0.4).0 < 0.002, "deck B is shut");
        assert_eq!(desk.waiting, 0);
    }

    #[test]
    fn a_channel_is_in_the_phones_with_its_fader_down() {
        let mut desk = Desk::new(SR);
        desk.strips[1].set_volume(0.0);
        assert_eq!(levels(&mut desk, 0.0, 0.4).1, 0.0, "nobody asked for it");
        desk.strips[1].switch_phones();
        let (room, phones) = levels(&mut desk, 0.0, 0.4);
        assert!(room < 1e-4 && (phones - 0.4).abs() < 0.002);
        desk.switch_room_phones();
        let (_, phones) = levels(&mut desk, 0.3, 0.0);
        assert!((phones - 0.3).abs() < 0.002, "the room is not in there");
    }

    #[test]
    fn two_loud_records_fit() {
        let mut desk = Desk::new(SR);
        let (room, _) = levels(&mut desk, 0.95, 0.95);
        assert!((0.9..=0.985).contains(&room), "{room}");
    }
}
