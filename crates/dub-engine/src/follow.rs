//! How a deck keeps to the record: at the record's speed, eased onto its
//! position.
//!
//! The position read off a control record is off by a hair each time, because
//! the needle hears dust and the groove's own noise as well. A deck that plays
//! every one of those readings plays the hairs too: the platter turns evenly
//! and a held note trembles by 0.1 %. Easing onto the position takes four
//! fifths of that away (first set, 2026-11-28, measured 2026-12-27).
//!
//! What must not suffer is the hand. The playhead is never further from the
//! record than [`NEAR_SECS`], a scratch included: the further off it is, the
//! more of the way it goes at once, and at twice that distance all of it.

/// How long the playhead takes to come onto the record while it is near it.
const EASE_SECS: f64 = 0.1;

/// The furthest the playhead is ever left from the record. The readings are
/// off by a few hundredths of a millisecond; anything past this is the record
/// moving. It is under the time between two samples of a 4 kHz tone, and a
/// tenth of what the smallest audio buffer costs.
const NEAR_SECS: f64 = 0.000_25;

/// What one deck still owes the record, in seconds of track.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Follow {
    owed: f64,
}

impl Follow {
    /// How far the deck goes in a block of `block_secs` in which the record
    /// went `moved` seconds, turning at `rate`. The rest is [`Self::owed`].
    pub(crate) fn step(&mut self, moved: f64, rate: f64, block_secs: f64) -> f64 {
        let even = rate * block_secs;
        let off = self.owed + moved - even;
        let hurry = ((off.abs() - NEAR_SECS) / NEAR_SECS).clamp(0.0, 1.0);
        let ease = (block_secs / EASE_SECS).min(1.0);
        let step = even + off * (ease + (1.0 - ease) * hurry);
        self.owed += moved - step;
        step
    }

    /// The whole way at once, with whatever was still owed.
    pub(crate) fn catch_up(&mut self, moved: f64) -> f64 {
        moved + std::mem::take(&mut self.owed)
    }

    /// Seconds of track between the playhead and where the record is.
    pub(crate) fn owed(self) -> f64 {
        self.owed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const BLOCK: f64 = 512.0 / 48_000.0;

    #[test]
    fn an_even_record_with_a_noisy_needle_is_played_evenly() {
        let mut follow = Follow::default();
        // Each reading off by up to 40 µs, a different way every time.
        let hair = |n: u32| f64::from((n * 7_919) % 81) * 1e-6 - 40e-6;
        let (mut raw, mut played) = (0.0_f64, 0.0_f64);
        for n in 1..4_000 {
            let moved = BLOCK + hair(n) - hair(n - 1);
            let step = follow.step(moved, 1.0, BLOCK);
            raw += (moved / BLOCK - 1.0).powi(2);
            played += (step / BLOCK - 1.0).powi(2);
        }
        assert!(played.sqrt() < raw.sqrt() * 0.2, "{played} of {raw}");
    }

    #[test]
    fn a_nudge_is_on_the_record_within_a_moment() {
        let mut follow = Follow::default();
        let mut late = 0;
        // Half a percent faster, and the speed readout has not seen it yet.
        for n in 0..100 {
            let step = follow.step(1.005 * BLOCK, 1.0, BLOCK);
            if step < 1.0025 * BLOCK {
                late = n + 1;
            }
        }
        assert!(
            f64::from(late) * BLOCK < 0.07,
            "half of it after {late} blocks"
        );
    }

    proptest! {
        /// Any scratch, any buffer: the playhead stays on the record, and
        /// what it owes is exactly what it has not played.
        #[test]
        fn the_playhead_is_never_far_from_the_record(
            moves in prop::collection::vec((-6.0_f64..6.0, -0.5_f64..0.5), 1..200),
            frames in 32_u32..4_096,
        ) {
            let block = f64::from(frames) / 48_000.0;
            let mut follow = Follow::default();
            let (mut record, mut deck) = (0.0, 0.0);
            for (rate, misread) in moves {
                record += rate * block;
                deck += follow.step(rate * block, rate + misread, block);
                prop_assert!((record - deck).abs() <= NEAR_SECS + 1e-9);
                prop_assert!((record - deck - follow.owed()).abs() < 1e-9);
            }
        }
    }
}
