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

/// How much of the crossfader's way at either end closes the far channel.
/// Everywhere between, both are open: a scratch mixer's curve.
const CUT_IN: f32 = 0.05;
/// The last hair of its way counts as the end.
const CLOSED: f32 = 0.004;

/// How fast a fader and the crossfader are followed, as time constants. The
/// crossfader's is as short as it can be without a click.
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

#[derive(Debug)]
pub(crate) struct Desk {
    pub(crate) strips: [Strip; 2],
    room_in_phones: bool,
    room_phones: Ride,
    limiters: [Limiter; 2],
}

/// The channel gain with the crossfader `away` from this channel's end.
fn cross_gain(away: f32) -> f32 {
    ((1.0 - CLOSED - away) / CUT_IN).clamp(0.0, 1.0)
}

impl Desk {
    /// Everything open and in the middle, nothing in the headphones.
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            strips: [Strip::new(sample_rate), Strip::new(sample_rate)],
            room_in_phones: false,
            room_phones: Ride::new(0.0, FADER_SECS, sample_rate),
            limiters: [Limiter::new(sample_rate), Limiter::new(sample_rate)],
        }
    }

    /// 0 is all the way over to deck A.
    pub(crate) fn set_crossfader(&mut self, at: f32) {
        let at = at.clamp(0.0, 1.0);
        self.strips[0].cross.to = cross_gain(at);
        self.strips[1].cross.to = cross_gain(1.0 - at);
    }

    pub(crate) fn is_room_in_phones(&self) -> bool {
        self.room_in_phones
    }

    pub(crate) fn switch_room_phones(&mut self) {
        self.room_in_phones = !self.room_in_phones;
        self.room_phones.to = f32::from(u8::from(self.room_in_phones));
    }

    /// Mix one block in place. RT-safe.
    pub(crate) fn mix(&mut self, out: &mut [f32], channels: usize) {
        debug_assert!(channels >= 4);
        for frame in out.chunks_exact_mut(channels) {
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
        desk.mix(&mut out, 4);
        let top = |ch: usize| {
            out[out.len() / 2..]
                .chunks_exact(4)
                .fold(0.0_f32, |m, f| m.max(f[ch].abs()))
        };
        (top(0), top(2))
    }

    #[test]
    fn the_crossfader_is_open_until_it_is_shut() {
        let mut desk = Desk::new(SR);
        for (at, a, b) in [
            (0.5, true, true),
            (0.07, true, true),
            (0.93, true, true),
            (0.0, true, false),
            (1.0, false, true),
        ] {
            desk.set_crossfader(at);
            let heard_a = levels(&mut desk, 0.4, 0.0).0;
            let heard_b = levels(&mut desk, 0.0, 0.4).0;
            for (heard, open) in [(heard_a, a), (heard_b, b)] {
                let wanted = if open { 0.4 } else { 0.0 };
                assert!((heard - wanted).abs() < 0.002, "at {at}: {heard}");
            }
        }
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
