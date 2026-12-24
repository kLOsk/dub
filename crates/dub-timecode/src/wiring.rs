//! How the needle's two sides reached the interface.
//!
//! A control record is cut so that its carrier turns one way while the
//! record plays. Swap the two sides (a crossed cable, RCA plugs in the
//! wrong sockets) or reverse one of them (two headshell wires the wrong
//! way round) and it turns the other way: the record plays forward and
//! reads as backward. The signal is whole all the same, so it can be put
//! right here, before anything reads it.
//!
//! Which of the two it was shows in the position code. The code's bit
//! changes at one place in the carrier's turn, a different one for each
//! record, and each fault moves that place by its own number of quarter
//! turns. [`CodeEdge`] measures it. Reversing both sides moves it half a
//! turn without turning the carrier round: the deck plays, and reads its
//! code badly.
//!
//! What the code can't show on a Serato record is whether it is miswired
//! or really turning backward. Its two sides are cut with mirrored codes
//! (`defs.rs`: the taps of `serato_2b` are those of `serato_2a` read the
//! other way), so either side through crossed cables is, bit for bit, the
//! other side turning backward. Traktor's two sides share one code whose
//! mirror is neither.

use crate::Format;

/// The change that makes a pair read as the record was cut: turned round
/// if the carrier runs backward, then moved on by quarter turns. All
/// eight are a swap of the two sides, a sign on either, or both, so
/// applying one is exact.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Wiring {
    mirrored: bool,
    quarters: u8,
}

/// What is wrong with the cables, as the DJ would look for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WiringFault {
    /// Left and right are swapped.
    SidesSwapped,
    /// One side's two wires are the wrong way round.
    OneSideReversed,
}

impl Wiring {
    /// Wired as the record was cut.
    pub const STRAIGHT: Self = Self {
        mirrored: false,
        quarters: 0,
    };

    /// The pair `(ch1, ch0)` as the record was cut. RT-safe.
    #[inline]
    #[must_use]
    pub fn apply(self, ch1: f64, ch0: f64) -> (f64, f64) {
        let (re, im) = if self.mirrored {
            (ch1, -ch0)
        } else {
            (ch1, ch0)
        };
        match self.quarters {
            0 => (re, im),
            1 => (-im, re),
            2 => (-re, -im),
            _ => (im, -re),
        }
    }

    /// This correction followed by another one measured on its output:
    /// turned round if `mirror`, then on by `quarters`.
    #[must_use]
    pub fn then(self, mirror: bool, quarters: u8) -> Self {
        let kept = if mirror {
            4 - self.quarters
        } else {
            self.quarters
        };
        Self {
            mirrored: self.mirrored != mirror,
            quarters: (kept + quarters) % 4,
        }
    }

    /// Whether the carrier had to be turned round: one fault, whichever.
    #[must_use]
    pub fn mirrored(self) -> bool {
        self.mirrored
    }

    /// Whether the two sides trade places.
    #[must_use]
    pub fn swaps_sides(self) -> bool {
        self.quarters % 2 == 1
    }

    /// The fault this puts right, when it is one the DJ can hear or fix.
    /// Both sides reversed is not: a real record sounds the same.
    #[must_use]
    pub fn fault(self) -> Option<WiringFault> {
        match (self.mirrored, self.swaps_sides()) {
            (true, true) => Some(WiringFault::SidesSwapped),
            (true, false) => Some(WiringFault::OneSideReversed),
            (false, _) => None,
        }
    }
}

/// Least of the four edges' difference that has to sit on one side of the
/// turn for the code to have a place at all. A Serato record reads 0.7 and
/// a Traktor MK1 0.8; MWM Phase, whose carrier has no code, 0.16 at most.
const MIN_EDGE: f64 = 0.35;

/// Where in the carrier's turn the position code's bit changes.
///
/// Each quarter of a turn is weighed as it passes. For each of the four
/// places a turn can start, the level of a whole turn is compared with
/// the one before it: started where the bit changes, a turn holds one
/// bit and the two differ by all of the code's depth; started half a turn
/// off, it holds halves of two and they differ least. The four together
/// point at the place.
///
/// `Copy`, RT-safe to accumulate.
#[derive(Debug, Clone, Copy, Default)]
pub struct CodeEdge {
    quadrant: Option<u8>,
    energy: f64,
    samples: u32,
    /// The last four quarters' `(Σ|s|², samples)`, a ring at `at`.
    quarters: [(f64, u32); 4],
    at: usize,
    /// Quarters in a row without a jump, up to a full ring.
    run: u8,
    last_level: [Option<f64>; 4],
    moved: [f64; 4],
    turns: [u32; 4],
}

impl CodeEdge {
    /// Take one sample of the carrier. RT-safe.
    pub fn on_sample(&mut self, re: f64, im: f64) {
        let quadrant = match (re >= 0.0, im >= 0.0) {
            (true, true) => 0,
            (false, true) => 1,
            (false, false) => 2,
            (true, false) => 3_u8,
        };
        if let Some(last) = self.quadrant {
            if quadrant != last {
                let step = (quadrant + 4 - last) % 4;
                // The place just passed: the start of the quadrant ahead
                // going forward, of the one left going back.
                self.cross(if step == 1 { quadrant } else { last }, step == 2);
            }
        }
        self.quadrant = Some(quadrant);
        self.energy += re * re + im * im;
        self.samples += 1;
    }

    fn cross(&mut self, edge: u8, jumped: bool) {
        self.quarters[self.at] = (self.energy, self.samples);
        self.at = (self.at + 1) % 4;
        self.energy = 0.0;
        self.samples = 0;
        if jumped {
            self.run = 0;
            self.last_level = [None; 4];
            return;
        }
        // The first quarter began wherever the measurement did.
        if self.run < 5 {
            self.run += 1;
        }
        if self.run < 5 {
            return;
        }
        let (energy, samples) = self
            .quarters
            .iter()
            .fold((0.0, 0), |(e, n), q| (e + q.0, n + q.1));
        let level = (energy / f64::from(samples.max(1))).sqrt();
        let e = usize::from(edge);
        if let Some(before) = self.last_level[e] {
            self.moved[e] += (level - before).powi(2);
            self.turns[e] += 1;
        }
        self.last_level[e] = Some(level);
    }

    /// The place, in quarter turns (0 up to 4) from the start of the
    /// turn, or `None` when nothing in the signal has one.
    #[must_use]
    pub fn place(&self) -> Option<f64> {
        let mut v = [0.0; 4];
        for (v, (moved, turns)) in v.iter_mut().zip(self.moved.iter().zip(self.turns)) {
            if turns == 0 {
                return None;
            }
            *v = moved / f64::from(turns);
        }
        let mean = v.iter().sum::<f64>() / 4.0;
        let (x, y) = (v[0] - v[2], v[1] - v[3]);
        if mean <= 0.0 || x.hypot(y) < MIN_EDGE * mean {
            return None;
        }
        Some((y.atan2(x) / std::f64::consts::FRAC_PI_2).rem_euclid(4.0))
    }

    /// How many quarter turns bring the code back to where `format` has
    /// it, once the carrier is turned round if `mirror`. `None` when the
    /// signal has no code.
    #[must_use]
    pub fn quarters_off(&self, format: Format, mirror: bool) -> Option<u8> {
        let seen = self.place()?;
        let seen = if mirror { -seen } else { seen };
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // 0..=4
        let quarters = (home(format) - seen).rem_euclid(4.0).round() as u8;
        Some(quarters % 4)
    }
}

/// Where a record's bit changes with everything wired right, in quarter
/// turns. Off six takes of real Serato and Traktor records, a second at a
/// time: 0.71 to 0.90 and 3.51 to 3.75, both decks, −8 to +8 %. MK2
/// carries no code we read; at 33 it sits beside an MK1 at 45, so it
/// takes that one's place.
fn home(format: Format) -> f64 {
    match format {
        Format::SeratoCv02 => 0.8,
        Format::TraktorMk1 | Format::TraktorMk2 => 3.6,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every way a pair can be wired, as `(ch1, ch0)` out of the record's
    /// own `(re, im)`, with the fault a DJ would name.
    type Fault = fn(f64, f64) -> (f64, f64);
    const FAULTS: [(Fault, Option<WiringFault>); 6] = [
        (|re, im| (re, im), None),
        (|re, im| (-re, -im), None),
        (|re, im| (im, re), Some(WiringFault::SidesSwapped)),
        (|re, im| (-im, -re), Some(WiringFault::SidesSwapped)),
        (|re, im| (re, -im), Some(WiringFault::OneSideReversed)),
        (|re, im| (-re, im), Some(WiringFault::OneSideReversed)),
    ];

    /// A carrier turning forward whose level steps at `home`, faulted.
    fn measure(format: Format, fault: Fault, depth: f64, wiring: Wiring) -> CodeEdge {
        let mut edge = CodeEdge::default();
        let mut bits = 0x5_9017_u32;
        let mut level = 1.0;
        let mut turn = 0;
        for i in 0..48_000 {
            let phase = f64::from(i) * 1000.0 / 48_000.0;
            #[allow(clippy::cast_possible_truncation)]
            let now = (phase - home(format) / 4.0).floor() as i64;
            if now != turn {
                turn = now;
                bits = (bits >> 1) ^ ((bits & 1) * 0x9_0000);
                level = if bits & 1 == 1 { 1.0 } else { 1.0 - depth };
            }
            let a = phase * std::f64::consts::TAU;
            let (ch1, ch0) = fault(level * a.cos(), level * a.sin());
            let (re, im) = wiring.apply(ch1, ch0);
            edge.on_sample(re, im);
        }
        edge
    }

    #[test]
    fn every_fault_is_measured_put_right_and_named() {
        for format in [Format::SeratoCv02, Format::TraktorMk1] {
            for (i, (fault, name)) in FAULTS.into_iter().enumerate() {
                let mirror = name.is_some();
                let edge = measure(format, fault, 0.1, Wiring::STRAIGHT);
                let quarters = edge.quarters_off(format, mirror).expect("there is a code");
                let wiring = Wiring::STRAIGHT.then(mirror, quarters);
                assert_eq!(wiring.fault(), name, "{format:?} fault {i}");
                let (ch1, ch0) = fault(0.3, 0.8);
                assert_eq!(wiring.apply(ch1, ch0), (0.3, 0.8), "{format:?} fault {i}");
                let again = measure(format, fault, 0.1, wiring);
                assert_eq!(again.quarters_off(format, false), Some(0));
            }
        }
    }

    #[test]
    fn a_correction_on_a_correction_is_one_correction() {
        for first in 0..8_u8 {
            for second in 0..8_u8 {
                let a = Wiring::STRAIGHT.then(first > 3, first % 4);
                let both = a.then(second > 3, second % 4);
                let b = Wiring::STRAIGHT.then(second > 3, second % 4);
                let (re, im) = a.apply(0.3, 0.8);
                assert_eq!(both.apply(0.3, 0.8), b.apply(re, im), "{first} {second}");
            }
        }
    }

    /// What stops a lock from proving that a Serato record turns backward,
    /// and lets it prove that a Traktor one does.
    #[test]
    fn seratos_two_sides_are_each_others_mirror_and_traktors_are_not() {
        let mirror = |def: &crate::TimecodeDef| {
            let whole = (1_u32 << def.bits) | def.taps | 1;
            whole.reverse_bits() >> (31 - def.bits)
        };
        let whole = |def: &crate::TimecodeDef| (1_u32 << def.bits) | def.taps | 1;
        let def = |name| crate::find_def(name).expect("a known side");
        assert_eq!(mirror(def("serato_2a")), whole(def("serato_2b")));
        for side in ["traktor_a", "traktor_b"] {
            for other in ["traktor_a", "traktor_b"] {
                assert_ne!(mirror(def(side)), whole(def(other)));
            }
        }
    }

    #[test]
    fn a_carrier_without_a_code_has_no_place() {
        let edge = measure(Format::SeratoCv02, |re, im| (re, im), 0.0, Wiring::STRAIGHT);
        assert_eq!(edge.place(), None);
        assert_eq!(CodeEdge::default().place(), None);
    }
}
