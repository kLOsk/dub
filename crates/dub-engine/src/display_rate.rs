//! The pitch / live-BPM **readout**: the rate the record is playing at,
//! shown as directly as a number can be read.
//!
//! Rebuilt 2026-11-29 from the first set played on Dub. What it replaced
//! had grown around a decoder that wandered: a wobble tracker that never
//! stopped adapting, a nine-block median, a pole that waited 0.3 s to
//! believe a move and took 2 s over a small one, a trend detector to
//! short-circuit the wait. With the decoder reading true the record's own
//! rate is steady to ±0.03 % over a fifth of a second (deck B, a clean
//! pressing), and on that set the filter was the noisiest thing in the
//! chain: after a fader move its wobble tracker, having adapted through
//! the move, wrote ±0.15 % onto a readout whose record sat within 0.02 %
//! — for seconds, which reads as "it is still moving after I let go".
//!
//! Three things stand between the decoded rate and the digits, each for
//! one measured reason:
//!
//! - **The record's own wobble, measured and divided out.** An off-centre
//!   pressing or a warp swings the rate once a turn by ±0.1–0.3 % (deck
//!   A's record: 0.22 %), and that is not the fader. It repeats with the
//!   record's angle, and the groove position is that angle: one turn is
//!   always [`REV_SECS`] of groove. So each whole turn is *measured* —
//!   its mean rate and how the rate leans against the angle — and the
//!   lean is kept only when the turn's mean agrees with the turn before
//!   ([`TURNS_AGREE`]): a turn the fader moved in teaches nothing. No
//!   feedback loop adapts while the DJ is pitching, so nothing learned
//!   during a move can come back as wobble after it.
//! - **A median of [`MED_WIN`] blocks**, for the block or two a dirty
//!   needle reads wild, and a **[`TAU_SECS`] pole** for the decoder's
//!   block-to-block grain.
//! - **A dead band of [`DEAD_BAND`]** so the last digit holds still on a
//!   still fader: the shown value stays put while the rate is inside the
//!   band around it, follows the rate outright from the moment it is not
//!   ([`FOLLOW_SECS`]), and meanwhile eases to the middle
//!   ([`CENTRE_TAU_SECS`]) so it never rests half a digit out. A nudge
//!   of a tenth of a percent is on the readout as the pole gets there;
//!   one inside the band eases in.
//!
//! On the set's own takes (ten minutes of steady play, eleven fader
//! moves, both decks): a move is half shown 85 ms after the record,
//! 224 at worst (171 and 661 before); the readout of a still record
//! stays where it is; and the tenths digit turns over 35 times a minute
//! where it was 24 — the price of following a nudge at once, and Daniel
//! asked for the direct reading.
//!
//! Display-only — playback consumes the [`dub_timecode::RateSmoother`]
//! output directly and is never delayed by this filter.
//!
//! **RT-safety**: a handful of scalar fields and fixed arrays, O(1) per
//! update, four `sin_cos` calls per block, no allocation, no locks.

/// Groove time per physical revolution. Every control record is cut at
/// 33⅓, so a turn holds 1.8 s of groove at either speed; the engine
/// feeds this filter groove time (track time × the platter's speed),
/// not the 45 rpm deck's track time.
const REV_SECS: f64 = 1.8;

/// Harmonics of the turn the wobble is measured in: once a turn for an
/// off-centre hole, twice for a warp, two more for a warp's shape.
const HARMONICS: usize = 4;

/// Median prefilter length, in blocks. A decode spike from a dirty
/// needle lasts a block or two; the median deletes it at any amplitude.
const MED_WIN: usize = 5;

/// The readout's pole. A tenth of a second: under it the decoder's grain
/// reaches the digits, over it the number trails the hand.
const TAU_SECS: f64 = 0.1;

/// Half-width of the band the shown value rests in. 0.05 % is 0.06 BPM
/// at 128, half the last digit of either readout. At 0.04 % the tenths
/// digit turned over 35 times a minute on the set's takes.
const DEAD_BAND: f64 = 0.0005;

/// Once the rate has left the band the shown value follows it outright
/// for this long: the pole is still arriving, and a value that stopped
/// at the band's edge would show half of a 0.1 % nudge and ease the rest
/// in over a second.
const FOLLOW_SECS: f64 = 0.3;

/// How far apart the readings in a fresh median window may be, as a
/// share of their median, for the readout to start from them. The first
/// blocks after a lift are turnaround garbage as often as not.
const PRIME_SPREAD: f64 = 0.02;

/// How quickly the shown value eases to the middle of its band.
const CENTRE_TAU_SECS: f64 = 1.0;

/// How near two successive turns' mean rates must be for the later one
/// to count as steady, as a share of the rate. A fader move of a tenth
/// of a percent across a turn is over it.
const TURNS_AGREE: f64 = 0.0003;

/// The share of a newly measured turn taken into the kept wobble. The
/// first steady turn is taken whole.
const LEARN_SHARE: f64 = 0.4;

/// Groove travel in one update beyond which the needle was moved, not
/// played there: a skip, a cue, a seek. The turn being measured is
/// dropped.
const MAX_STEP_SECS: f64 = 0.25;

/// Tracked time after which the readout is called settled: two turns to
/// measure the wobble by and a little over. The engine holds a freshly
/// attached deck's playback, and dims the readout, until then.
const SETTLE_SECS: f64 = 4.0;

/// The turn being measured.
#[derive(Debug, Clone, Copy)]
struct Turn {
    /// Which turn of the record (groove position / [`REV_SECS`], floored).
    index: f64,
    /// Begun at the turn's start, so it can be a whole one.
    whole: bool,
    /// Σ rate × groove travel, and Σ groove travel.
    rate_sum: f64,
    travel: f64,
    /// Σ rate × basis × travel and Σ basis × travel, per harmonic
    /// `[cos, sin]`. The second takes the mean's own leak out of the
    /// first: a turn is never sampled to exactly one turn.
    lean: [f64; 2 * HARMONICS],
    basis: [f64; 2 * HARMONICS],
}

impl Turn {
    const fn begin(index: f64, whole: bool) -> Self {
        Self {
            index,
            whole,
            rate_sum: 0.0,
            travel: 0.0,
            lean: [0.0; 2 * HARMONICS],
            basis: [0.0; 2 * HARMONICS],
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DisplayRateFilter {
    /// The record's wobble as a share of its rate, per harmonic
    /// `[cos, sin]` of the turn's angle.
    wobble: [f64; 2 * HARMONICS],
    wobble_known: bool,
    turn: Turn,
    /// The last whole turn's mean rate; NaN where the turn before was
    /// not one.
    last_turn_mean: f64,
    /// Groove position at the last update; NaN before the first and
    /// after a reset.
    last_position: f64,
    /// The last [`MED_WIN`] blocks: the rate with the wobble taken out
    /// (for the readout), and the rate as decoded with the groove
    /// position it was decoded at (for measuring the wobble by).
    med_win: [f64; MED_WIN],
    raw_win: [f64; MED_WIN],
    pos_win: [f64; MED_WIN],
    med_len: usize,
    med_pos: usize,
    pole: f64,
    shown: f64,
    primed: bool,
    /// Time left of following the pole outright — see [`FOLLOW_SECS`].
    following_secs: f64,
    tracked_secs: f64,
}

impl DisplayRateFilter {
    pub(crate) const fn new() -> Self {
        Self {
            wobble: [0.0; 2 * HARMONICS],
            wobble_known: false,
            turn: Turn::begin(0.0, false),
            last_turn_mean: f64::NAN,
            last_position: f64::NAN,
            med_win: [0.0; MED_WIN],
            raw_win: [0.0; MED_WIN],
            pos_win: [0.0; MED_WIN],
            med_len: 0,
            med_pos: 0,
            pole: 1.0,
            shown: 1.0,
            primed: false,
            following_secs: 0.0,
            tracked_secs: 0.0,
        }
    }

    /// Whether the readout has tracked the record long enough to have
    /// measured its wobble. Latches: a lift does not unsettle it.
    pub(crate) fn settled(&self) -> bool {
        self.tracked_secs >= SETTLE_SECS
    }

    /// How far along to [`Self::settled`], in `[0, 1]`.
    pub(crate) fn settle_progress(&self) -> f64 {
        (self.tracked_secs / SETTLE_SECS).min(1.0)
    }

    /// The carrier went away (lift, dropout, a hand on the record): hold
    /// the shown value, and take the next reading from a fresh median.
    /// The record's wobble is kept — it is the same record when the
    /// needle comes back.
    pub(crate) fn reset(&mut self) {
        self.primed = false;
        self.following_secs = 0.0;
        self.med_len = 0;
        self.med_pos = 0;
        self.last_position = f64::NAN;
        self.last_turn_mean = f64::NAN;
    }

    /// Fold one block's `rate` (spanning `dt` seconds, with the decoder's
    /// groove position at `position_secs`) into the filter and return the
    /// value to show.
    pub(crate) fn update(&mut self, rate: f64, position_secs: f64, dt: f64) -> f64 {
        let basis = turn_basis(position_secs);
        let wobble: f64 = self.wobble.iter().zip(&basis).map(|(w, b)| w * b).sum();

        self.med_win[self.med_pos] = rate / (1.0 + wobble);
        self.raw_win[self.med_pos] = rate;
        self.pos_win[self.med_pos] = position_secs;
        self.med_pos = (self.med_pos + 1) % MED_WIN;
        if self.med_len < MED_WIN {
            self.med_len += 1;
            if self.med_len < MED_WIN {
                return self.shown;
            }
        }
        // The wobble is measured off the median too — two wild blocks in
        // a turn are 0.6 % of wobble that is not there — at the groove
        // position of the block in the window's middle.
        let middle = (self.med_pos + MED_WIN / 2) % MED_WIN;
        self.measure_turn(median(&self.raw_win), self.pos_win[middle]);

        let steadied = median(&self.med_win);
        if !self.primed {
            // The first blocks after a lift are often turnaround
            // garbage (pitch flicking −119 % → −46 % at every stop and
            // start, on the rig): the shown value holds until a whole
            // window agrees with itself.
            let (lo, hi) = self
                .med_win
                .iter()
                .fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(*x), hi.max(*x)));
            if hi - lo > PRIME_SPREAD * steadied.abs() {
                return self.shown;
            }
            self.pole = steadied;
            self.shown = steadied;
            self.primed = true;
            return self.shown;
        }
        self.tracked_secs += dt;
        self.pole += (1.0 - (-dt / TAU_SECS).exp()) * (steadied - self.pole);
        let out = self.pole - self.shown;
        if out.abs() > DEAD_BAND {
            self.following_secs = FOLLOW_SECS;
            self.shown = self.pole;
        } else if self.following_secs > 0.0 {
            self.following_secs -= dt;
            self.shown = self.pole;
        } else {
            self.shown += (1.0 - (-dt / CENTRE_TAU_SECS).exp()) * out;
        }
        self.shown
    }

    /// Add this block to the turn being measured, and on entering a new
    /// turn take what the finished one says about the record's wobble —
    /// if it was a whole turn at a steady pitch.
    fn measure_turn(&mut self, rate: f64, position_secs: f64) {
        let basis = turn_basis(position_secs);
        let step = position_secs - self.last_position;
        self.last_position = position_secs;
        let index = (position_secs / REV_SECS).floor();
        // NaN (the first block, or the first after a reset) fails every
        // comparison and lands here too.
        if !(step > 0.0 && step <= MAX_STEP_SECS) {
            self.turn = Turn::begin(index, false);
            self.last_turn_mean = f64::NAN;
            return;
        }
        #[allow(clippy::float_cmp)] // whole numbers out of `floor`
        if index != self.turn.index {
            let done = self.turn;
            self.turn = Turn::begin(index, true);
            let whole = done.whole && (0.9 * REV_SECS..1.1 * REV_SECS).contains(&done.travel);
            let mean = done.rate_sum / done.travel;
            if whole && mean.abs() > 1e-6 {
                if (mean - self.last_turn_mean).abs() < TURNS_AGREE * mean.abs() {
                    let share = if self.wobble_known { LEARN_SHARE } else { 1.0 };
                    for (i, kept) in self.wobble.iter_mut().enumerate() {
                        let measured =
                            2.0 * (done.lean[i] - mean * done.basis[i]) / (done.travel * mean);
                        *kept += share * (measured - *kept);
                    }
                    self.wobble_known = true;
                }
                self.last_turn_mean = mean;
            } else {
                self.last_turn_mean = f64::NAN;
            }
        }
        self.turn.rate_sum += rate * step;
        self.turn.travel += step;
        for (i, b) in basis.iter().enumerate() {
            self.turn.lean[i] += rate * b * step;
            self.turn.basis[i] += b * step;
        }
    }
}

/// `[cos, sin]` of each harmonic of the record's angle at a groove
/// position.
fn turn_basis(position_secs: f64) -> [f64; 2 * HARMONICS] {
    let angle = std::f64::consts::TAU * (position_secs.rem_euclid(REV_SECS) / REV_SECS);
    let mut basis = [0.0_f64; 2 * HARMONICS];
    for (n, pair) in basis.chunks_exact_mut(2).enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let (sin, cos) = ((n + 1) as f64 * angle).sin_cos();
        pair[0] = cos;
        pair[1] = sin;
    }
    basis
}

fn median(window: &[f64; MED_WIN]) -> f64 {
    let mut sorted = *window;
    sorted.sort_unstable_by(f64::total_cmp);
    sorted[MED_WIN / 2]
}

#[cfg(test)]
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
mod tests {
    use super::*;

    /// The SL 3's buffer at 48 kHz: the cadence the readout runs at on
    /// the rig.
    const DT: f64 = 512.0 / 48_000.0;

    /// A record on a platter: its rate at `t` is `rate_at(t)` times its
    /// own wobble (`wob1` once a turn, `wob2` twice), plus `grain` of
    /// block-to-block noise, with the groove position integrated as the
    /// decoder reports it.
    struct Deck {
        pos: f64,
        t: f64,
        wob1: f64,
        wob2: f64,
        grain: f64,
        seed: u32,
        dt: f64,
    }

    impl Deck {
        fn new(wob1: f64, wob2: f64, grain: f64) -> Self {
            Self {
                pos: 300.0,
                t: 0.0,
                wob1,
                wob2,
                grain,
                seed: 0x9e37_79b9,
                dt: DT,
            }
        }

        /// One block: `(what the decoder reads, what the fader says)`.
        fn step(&mut self, rate_at: &impl Fn(f64) -> f64) -> (f64, f64) {
            let angle = std::f64::consts::TAU * (self.pos.rem_euclid(REV_SECS) / REV_SECS);
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 17;
            self.seed ^= self.seed << 5;
            let noise = (f64::from(self.seed) / f64::from(u32::MAX) - 0.5) * 2.0 * self.grain;
            let fader = rate_at(self.t);
            let wobble = self.wob1 * angle.sin() + self.wob2 * (2.0 * angle + 0.7).sin();
            let rate = fader * (1.0 + wobble) + noise;
            self.pos += rate * self.dt;
            self.t += self.dt;
            (rate, fader)
        }

        /// Run `secs`; the worst the shown value sat from the fader over
        /// the last `judge` seconds.
        fn run(
            &mut self,
            f: &mut DisplayRateFilter,
            secs: f64,
            judge: f64,
            rate_at: impl Fn(f64) -> f64,
        ) -> f64 {
            let end = self.t + secs;
            let mut worst = 0.0_f64;
            while self.t < end {
                let (rate, fader) = self.step(&rate_at);
                let shown = f.update(rate, self.pos, self.dt);
                if self.t > end - judge {
                    worst = worst.max((shown - fader).abs());
                }
            }
            worst
        }
    }

    #[test]
    fn a_steady_record_reads_its_rate() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0, 0.0, 0.0);
        let worst = deck.run(&mut f, 3.0, 2.5, |_| 1.0312);
        assert!(worst < 1e-6, "a clean +3.12 % read {worst} off");
    }

    /// Deck A's record on the first set: 0.22 % once a turn. Three turns
    /// in, the readout holds the fader's value through it.
    #[test]
    fn the_records_wobble_is_measured_and_taken_out() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0022, 0.0006, 0.0);
        let worst = deck.run(&mut f, 9.0, 3.0, |_| 0.9617);
        // Inside the dead band, which a wobble left in would not be.
        assert!(worst < DEAD_BAND, "wobble left {:.3} %", worst * 100.0);
    }

    /// The measured failure of the filter this replaced: a fader move
    /// taught its wobble tracker something, and for seconds after the
    /// move the readout swung ±0.15 % around a record that was not
    /// moving. A turn the fader moved in teaches this one nothing.
    #[test]
    fn a_fader_move_leaves_no_wobble_behind_it() {
        for wob in [0.0, 0.0022] {
            let mut f = DisplayRateFilter::new();
            let mut deck = Deck::new(wob, 0.0, 0.0);
            // −1.42 % to 0 over 1.5 s, as on deck B at 21:53:58.
            let fader = |t: f64| 0.9858 + 0.0142 * ((t - 8.0) / 1.5).clamp(0.0, 1.0);
            // The move ends at 9.5 s; half a second for the pole to arrive.
            deck.run(&mut f, 10.0, 0.0, fader);
            let worst = deck.run(&mut f, 8.0, 8.0, fader);
            assert!(
                worst < DEAD_BAND,
                "wobble {wob}: {:.3} % off after the move",
                worst * 100.0
            );
        }
    }

    /// The move itself shows as the hand makes it: never more than the
    /// pole's lag behind a fader travelling 1 % a second.
    #[test]
    fn a_fader_move_is_shown_as_it_is_made() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0022, 0.0, 0.0002);
        let fader = |t: f64| 1.0 + 0.02 * ((t - 8.0) / 2.0).clamp(0.0, 1.0);
        deck.run(&mut f, 8.0, 0.0, fader);
        let worst = deck.run(&mut f, 2.0, 2.0, fader);
        // 1 %/s × (0.1 s pole + half a median window) + the dead band.
        assert!(worst < 0.0022, "{:.3} % behind the fader", worst * 100.0);
        let settled = deck.run(&mut f, 1.0, 0.5, fader);
        assert!(settled < DEAD_BAND, "{:.3} % off at rest", settled * 100.0);
    }

    /// The last tenth of a BPM of a beatmatch: a nudge of 0.1 % is on the
    /// readout within a third of a second. It took two seconds to ease
    /// in before.
    #[test]
    fn a_small_nudge_reads_back_at_once() {
        for nudge in [0.001, -0.001, 0.0007] {
            let mut f = DisplayRateFilter::new();
            let mut deck = Deck::new(0.0015, 0.0, 0.0);
            let fader = move |t: f64| if t < 8.0 { 1.0 } else { 1.0 + nudge };
            deck.run(&mut f, 8.0, 0.0, fader);
            deck.run(&mut f, 0.3, 0.0, fader);
            let shown = f.update(1.0 + nudge, deck.pos, 0.0) - 1.0;
            assert!(
                (shown - nudge).abs() < 0.00012,
                "a {:+.2} % nudge shows as {:+.3} % after 0.3 s",
                nudge * 100.0,
                shown * 100.0
            );
        }
    }

    /// A still fader's last digit holds still: the decoder's grain
    /// (±0.03 % a block on a clean record) never turns a tenth of a
    /// percent over.
    #[test]
    fn a_still_fader_holds_its_digits() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.002, 0.0, 0.0003);
        let fader = |_: f64| 1.0102;
        deck.run(&mut f, 8.0, 0.0, fader);
        let (mut last, mut changes) = (i64::MIN, 0);
        for _ in 0..(60.0 / DT) as usize {
            let (rate, _) = deck.step(&fader);
            let digits = ((f.update(rate, deck.pos, DT) - 1.0) * 1000.0).round() as i64;
            if last != i64::MIN && digits != last {
                changes += 1;
            }
            last = digits;
        }
        assert!(
            changes <= 4,
            "the tenths digit changed {changes} times a minute"
        );
    }

    #[test]
    fn decode_spikes_never_reach_the_readout() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0, 0.0, 0.0);
        deck.run(&mut f, 6.0, 0.0, |_| 1.0);
        let mut worst = 0.0_f64;
        for b in 0..400 {
            let (rate, _) = deck.step(&|_| 1.0);
            // Two wild blocks every half second, either way.
            let spike = match b % 47 {
                0 | 1 => 0.5 * if b % 2 == 0 { 1.0 } else { -3.0 },
                _ => 0.0,
            };
            worst = worst.max((f.update(rate + spike, deck.pos, DT) - 1.0).abs());
        }
        assert!(worst < 1e-9, "a spike moved the readout {worst}");
    }

    #[test]
    fn a_lift_holds_the_value_and_keeps_the_wobble() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0022, 0.0, 0.0);
        deck.run(&mut f, 9.0, 0.0, |_| 1.0);
        let before = f.update(1.0, deck.pos, 0.0);
        f.reset();
        // Turnaround garbage on the way back: held, not shown.
        for wild in [0.2, -0.4, 0.54, 0.9] {
            deck.pos += wild * DT;
            let held = f.update(wild, deck.pos, DT);
            assert!((held - before).abs() < 1e-12, "garbage shown: {held}");
        }
        // And the record's wobble is still known when it plays again.
        let worst = deck.run(&mut f, 1.5, 1.2, |_| 1.0);
        assert!(worst < DEAD_BAND, "wobble back after a lift: {worst}");
    }

    /// A skip puts the needle a turn away in one block. The turn being
    /// measured is dropped; what was known of the record stays.
    #[test]
    fn a_needle_skip_teaches_nothing() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0022, 0.0, 0.0);
        deck.run(&mut f, 9.0, 0.0, |_| 1.0);
        for _ in 0..6 {
            deck.pos += REV_SECS - 0.4;
            deck.run(&mut f, 0.7, 0.0, |_| 1.0);
        }
        let worst = deck.run(&mut f, 4.0, 4.0, |_| 1.0);
        assert!(worst < DEAD_BAND, "{:.3} % after skips", worst * 100.0);
    }

    /// Backwards the readout still reads the rate, and a turn played
    /// backwards is not measured.
    #[test]
    fn a_reversed_record_is_read_but_not_learned_from() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.004, 0.0, 0.0);
        let worst = deck.run(&mut f, 6.0, 3.0, |_| -1.0);
        assert!(worst < 0.0055, "reverse read {worst} off");
        assert!(!f.wobble_known, "learned a wobble from a reversed record");
    }

    #[test]
    fn settles_after_four_seconds_and_stays_settled_across_lifts() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.003, 0.0, 0.0);
        assert!(!f.settled());
        deck.run(&mut f, 2.0, 0.0, |_| 1.0);
        assert!(!f.settled(), "settled too early");
        assert!((0.3..0.6).contains(&f.settle_progress()));
        deck.run(&mut f, 3.0, 0.0, |_| 1.0);
        assert!(f.settled(), "should be settled after 5 s of lock");
        f.reset();
        assert!(f.settled(), "a lift must not unsettle it");
    }

    /// The same record at a 64-frame cadence (an interface with a small
    /// buffer): eight times the blocks, the same reading.
    #[test]
    fn the_cadence_does_not_change_the_reading() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0022, 0.0006, 0.0002);
        deck.dt = 64.0 / 48_000.0;
        let fader = |t: f64| if t < 9.0 { 0.97 } else { 0.972 };
        let worst = deck.run(&mut f, 9.0, 3.0, fader);
        assert!(worst < DEAD_BAND, "{:.3} % off at 64 frames", worst * 100.0);
        deck.run(&mut f, 0.4, 0.0, fader);
        let worst = deck.run(&mut f, 3.0, 3.0, fader);
        assert!(worst < DEAD_BAND, "{:.3} % off after a move", worst * 100.0);
    }
}
