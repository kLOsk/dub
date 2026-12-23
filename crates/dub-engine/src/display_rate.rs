//! The pitch / live-BPM **readout**: the speed the record is playing at,
//! still while the platter is and quick when it is not.
//!
//! One rule for every deck, no modes. How it came to this:
//!
//! - *2026-11-29, direct.* The rate over a tenth of a second, because
//!   what it replaced trailed the hand and wrote its own wobble onto a
//!   still record.
//! - *2026-12-05, "the BPM jumps".* On the first set one deck's groove
//!   ran fast or slow by about 0.3 % for half a second at a time, and a
//!   tenth of a second shows every one of those as a jump of the digits.
//! - *2026-12-06, a turn's average* for every deck, then only for a deck
//!   that showed itself restless. Judged on the whole set (3.6 h, both
//!   decks, 2026-12-21) the per-deck version took 79 changes of the
//!   tenths digit a minute to 68, and showed small moves later for it.
//! - *2026-12-21, a median over [`SPAN_SECS`].* A bump shorter than half
//!   the span is not averaged in, it is outvoted; a move of the fader
//!   arrives whole after half the span.
//!
//! What stands between the decoded rate and the digits, each for one
//! measured reason:
//!
//! - **The record's own wobble, measured and divided out.** An off-centre
//!   pressing or a warp swings the rate once a turn by ±0.1–0.3 %. It
//!   repeats with the record's angle, and the groove position is that
//!   angle: one turn is always [`REV_SECS`] of groove. So each whole turn
//!   is *measured* — its mean rate and how the rate leans against the
//!   angle — and the lean is kept only when the turn's mean agrees with
//!   the turn before ([`TURNS_AGREE`]): a turn the fader moved in teaches
//!   nothing.
//! - **A median of [`MED_WIN`] blocks**, for the block or two a dirty
//!   needle reads wild.
//! - **The median over [`SPAN_SECS`]** ([`Span`]), for the bumps.
//! - **A [`TAU_SECS`] pole beside it**, for the hand: once the pole is
//!   further from the median than the bumps go ([`FAST_MOVE`]), or the
//!   median itself is travelling ([`MOVING`]), the readout is the pole,
//!   and stays it until the fader rests.
//! - **A dead band of [`DEAD_BAND`]** round the shown value, so it holds
//!   still on a still fader and eases to the middle meanwhile
//!   ([`CENTRE_TAU_SECS`]). The digit on screen has a margin of its own
//!   (`SteadyDigits`, in the app).
//!
//! Display-only — playback consumes the [`dub_timecode::RateSmoother`]
//! output directly and is never delayed by this filter.
//!
//! **RT-safety**: scalar fields and fixed arrays, one sort of at most
//! [`SLICES`] pairs on the stack and four `sin_cos` calls per block, no
//! allocation, no locks.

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
/// reaches the digits, over it a fast move trails the hand.
const TAU_SECS: f64 = 0.1;

/// Half-width of the band the shown value rests in. 0.05 % is 0.06 BPM
/// at 128, half the last digit of either readout. At 0.04 % the tenths
/// digit turned over 35 times a minute on the set's takes.
const DEAD_BAND: f64 = 0.0005;

/// How much playing the readout is the median of. The bumps measured on
/// the first set last 0.45 s (0.7 s at the 90th percentile), so in one
/// second most are outvoted; a fader move shows after half of it.
const SPAN_SECS: f64 = 1.0;

/// The span is kept in slices of this length, each the mean of its
/// blocks: fine enough that the median slides rather than steps, few
/// enough to sort every block at any buffer size.
const SLICE_SECS: f64 = 0.025;

/// Slices held at most: the span's worth and the one being filled.
const SLICES: usize = 42;

/// How far the pole may sit from the median before the readout stops
/// waiting for the median and follows the pole. Over what a groove does
/// on its own (the bumps of the first set averaged 0.27 %) and under any
/// move a DJ means to see at once. 0.4, 0.5 and 0.6 % hold a steady deck
/// equally still; 0.4 shows a half-percent move in 0.2 s, not 0.5.
const FAST_MOVE: f64 = 0.004;

/// How far the speed must travel in [`FOLLOW_SECS`] to be a fader on the
/// move. Of the median, it starts the following: a bump cannot move the
/// median that far, a slow ride does, and would otherwise be shown half
/// a span late all the way. Of the pole, it keeps the following up until
/// the fader rests.
const MOVING: f64 = 0.002;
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

/// The last [`SPAN_SECS`] of the rate, for its median.
#[derive(Debug, Clone, Copy)]
struct Span {
    /// Σ rate × time and Σ time, per slice; `head` is being filled.
    rate_secs: [f64; SLICES],
    secs: [f64; SLICES],
    head: usize,
    held: usize,
    total: f64,
}

impl Span {
    const fn new() -> Self {
        Self {
            rate_secs: [0.0; SLICES],
            secs: [0.0; SLICES],
            head: 0,
            held: 0,
            total: 0.0,
        }
    }

    fn clear(&mut self) {
        self.held = 0;
        self.total = 0.0;
    }

    fn add(&mut self, rate: f64, dt: f64) {
        if self.held == 0 || self.secs[self.head] >= SLICE_SECS {
            self.head = (self.head + 1) % SLICES;
            if self.held == SLICES {
                self.total -= self.secs[self.head];
            } else {
                self.held += 1;
            }
            self.rate_secs[self.head] = 0.0;
            self.secs[self.head] = 0.0;
        }
        self.rate_secs[self.head] += rate * dt;
        self.secs[self.head] += dt;
        self.total += dt;
        // A large buffer makes a slice of every block, and the span is
        // full long before the slices are.
        while self.held > 1 {
            let oldest = (self.head + SLICES + 1 - self.held) % SLICES;
            if self.total - self.secs[oldest] < SPAN_SECS {
                break;
            }
            self.total -= self.secs[oldest];
            self.held -= 1;
        }
    }

    /// The rate half the span was slower than and half faster, each
    /// slice counting for the time it holds.
    fn median(&self) -> Option<f64> {
        let mut slices = [(0.0_f64, 0.0_f64); SLICES];
        let mut n = 0;
        for back in 0..self.held {
            let i = (self.head + SLICES - back) % SLICES;
            if self.secs[i] > 0.0 {
                slices[n] = (self.rate_secs[i] / self.secs[i], self.secs[i]);
                n += 1;
            }
        }
        let slices = &mut slices[..n];
        slices.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let half = 0.5 * slices.iter().map(|s| s.1).sum::<f64>();
        let mut below = 0.0;
        for (rate, secs) in slices {
            below += *secs;
            if below >= half {
                return Some(*rate);
            }
        }
        None
    }
}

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
    span: Span,
    shown: f64,
    primed: bool,
    /// The readout is the pole, not the median: the fader is on the move
    /// — see [`FAST_MOVE`] and [`MOVING`]. Checked every [`FOLLOW_SECS`]
    /// against what was shown at the last check.
    following: bool,
    checked_secs: f64,
    checked_at: f64,
    /// Time left of showing the median outright after it left the dead
    /// band, so a fine move lands whole instead of stopping at the band's
    /// edge.
    landing_secs: f64,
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
            span: Span::new(),
            shown: 1.0,
            primed: false,
            following: false,
            checked_secs: 0.0,
            checked_at: 1.0,
            landing_secs: 0.0,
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
        self.following = false;
        self.landing_secs = 0.0;
        self.span.clear();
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
            self.checked_secs = 0.0;
            self.checked_at = steadied;
            return self.shown;
        }
        self.tracked_secs += dt;
        self.pole += (1.0 - (-dt / TAU_SECS).exp()) * (steadied - self.pole);
        self.span.add(steadied, dt);
        let median = self.span.median().unwrap_or(self.pole);

        let was_following = self.following;
        let speed = if was_following { self.pole } else { median };
        self.checked_secs += dt;
        if self.checked_secs >= FOLLOW_SECS {
            self.following = (speed - self.checked_at).abs() > MOVING;
            self.checked_secs = 0.0;
            self.checked_at = speed;
        }
        if !was_following && (self.pole - median).abs() > FAST_MOVE {
            self.following = true;
        }
        if self.following && !was_following {
            self.checked_secs = 0.0;
            self.checked_at = self.pole;
        }
        if self.following {
            // What the span held is the speed before the move.
            self.span.clear();
            self.shown = self.pole;
            return self.shown;
        }

        let out = median - self.shown;
        if out.abs() > DEAD_BAND {
            self.landing_secs = 0.5 * SPAN_SECS;
            self.shown = median;
        } else if self.landing_secs > 0.0 {
            self.landing_secs -= dt;
            self.shown = median;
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
        /// Bumps of the groove's speed that do not repeat with the turn
        /// (deck A on the first set: about ±0.3 % for 0.45 s).
        bumps: f64,
        seed: u32,
        dt: f64,
    }

    /// The groove's bump at `t`, −1 to 1: raised cosines, over a
    /// third of their peak for 0.45 s, a second and a third apart give or take, faster and
    /// slower in no order. Nothing about them repeats with the turn.
    fn bump_at(t: f64) -> f64 {
        const APART: f64 = 1.35;
        const HALF_WIDTH: f64 = 0.37;
        let mut sum = 0.0;
        let near = (t / APART).floor() as i64;
        for k in (near - 1)..=(near + 1) {
            let chance = |salt: f64| ((k as f64 * salt).sin() * 43_758.545_3).rem_euclid(1.0);
            let off = (t - (k as f64 + 0.3 * chance(12.9898)) * APART).abs();
            if off < HALF_WIDTH {
                let sign = if chance(78.233) < 0.5 { 1.0 } else { -1.0 };
                sum += sign * 0.5 * (1.0 + (std::f64::consts::PI * off / HALF_WIDTH).cos());
            }
        }
        sum
    }

    impl Deck {
        fn new(wob1: f64, wob2: f64, grain: f64) -> Self {
            Self {
                pos: 300.0,
                t: 0.0,
                wob1,
                wob2,
                grain,
                bumps: 0.0,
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
            let rate = fader * (1.0 + wobble + self.bumps * bump_at(self.t)) + noise;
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

    /// The move itself shows as the hand makes it: once it is past what a
    /// groove does on its own, never more than the pole's lag behind a
    /// fader travelling 1 % a second — and in one go, not in steps, until
    /// the fader rests.
    #[test]
    fn a_fader_move_is_shown_as_it_is_made() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0022, 0.0, 0.0002);
        let fader = |t: f64| 1.0 + 0.03 * ((t - 8.0) / 3.0).clamp(0.0, 1.0);
        deck.run(&mut f, 8.0, 0.0, fader);
        let starting = deck.run(&mut f, 0.8, 0.8, fader);
        assert!(
            starting < FAST_MOVE + 0.002,
            "{:.3} % behind at the start",
            starting * 100.0
        );
        let riding = deck.run(&mut f, 2.2, 2.2, fader);
        // 1 %/s × (0.1 s pole + half a median window) + the wobble's rest.
        assert!(riding < 0.0022, "{:.3} % behind the fader", riding * 100.0);
        let settled = deck.run(&mut f, 1.5, 0.5, fader);
        assert!(settled < DEAD_BAND, "{:.3} % off at rest", settled * 100.0);
    }

    /// The last tenth of a BPM of a beatmatch: a nudge of 0.1 % is on the
    /// readout, whole, once half the span has heard it.
    #[test]
    fn a_small_nudge_reads_back_after_half_the_span() {
        for nudge in [0.001, -0.001, 0.0007, 0.003] {
            let mut f = DisplayRateFilter::new();
            let mut deck = Deck::new(0.0015, 0.0, 0.0);
            let fader = move |t: f64| if t < 8.0 { 1.0 } else { 1.0 + nudge };
            deck.run(&mut f, 8.0, 0.0, fader);
            deck.run(&mut f, 0.5 * SPAN_SECS + 0.2, 0.0, fader);
            let shown = f.shown - 1.0;
            assert!(
                (shown - nudge).abs() < 0.0002,
                "a {:+.2} % nudge shows as {:+.3} % after 0.7 s",
                nudge * 100.0,
                shown * 100.0
            );
        }
    }

    /// A throw of the fader is followed at once: no groove does that.
    #[test]
    fn a_throw_is_followed_at_once() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0015, 0.0, 0.0002);
        let fader = |t: f64| if t < 8.0 { 1.0 } else { 1.03 };
        deck.run(&mut f, 8.0, 0.0, fader);
        deck.run(&mut f, 0.35, 0.0, fader);
        assert!(
            (f.shown - 1.03).abs() < 0.0015,
            "read {} after 0.35 s",
            f.shown
        );
    }

    /// Deck A on the first set: the groove runs fast or slow by 0.3 % for
    /// half a second at a time on a platter that holds its speed. Read
    /// over a tenth of a second every one of those was a jump of the
    /// digits (79 a minute over the whole set).
    #[test]
    fn bumps_in_the_groove_are_outvoted() {
        let mut f = DisplayRateFilter::new();
        let mut deck = Deck::new(0.0017, 0.0, 0.0002);
        deck.bumps = 0.003;
        deck.run(&mut f, 12.0, 0.0, |_| 1.01);
        let (mut off, mut off_direct) = (0, 0);
        for _ in 0..(60.0 / DT) as usize {
            let (rate, _) = deck.step(&|_| 1.01);
            let shown = f.update(rate, deck.pos, DT);
            off += i32::from((shown - 1.01).abs() > 0.001);
            off_direct += i32::from((f.pole - 1.01).abs() > 0.001);
        }
        // Bumps this close together outvote the median now and then.
        assert!(
            off * 5 < off_direct * 2,
            "a tenth of a percent off for {off} blocks, {off_direct} read directly"
        );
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

    /// A buffer longer than a slice: the span is still a second of
    /// playing, not a count of blocks.
    #[test]
    fn a_large_buffer_keeps_the_span() {
        let mut span = Span::new();
        for _ in 0..200 {
            span.add(1.0, 2048.0 / 44_100.0);
            assert!(span.total < SPAN_SECS + 0.06);
        }
        // Just over half the span at the new speed carries the median.
        for _ in 0..12 {
            span.add(1.01, 2048.0 / 44_100.0);
        }
        assert_eq!(span.median(), Some(1.01));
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
        deck.run(&mut f, 0.7, 0.0, fader);
        let worst = deck.run(&mut f, 3.0, 3.0, fader);
        assert!(worst < DEAD_BAND, "{:.3} % off after a move", worst * 100.0);
    }
}
