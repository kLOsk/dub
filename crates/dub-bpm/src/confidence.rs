//! Confidence state machine for live BPM tracking.
//!
//! Wraps the raw [`BpmEstimate`] stream emitted by [`BpmEstimator`]
//! into a three-state UI-facing model:
//!
//! * `Searching` — no usable estimate yet. The default at construction
//!   and the state we return to after sustained signal loss.
//! * `Tentative { bpm }` — we have a candidate tempo but haven't seen
//!   it confirmed often enough to commit. Common during the first
//!   ~5 s of analysis or while a track is breaking down / quiet.
//! * `Locked { bpm }` — the candidate has been confirmed for
//!   `LOCK_CONSECUTIVE` successive updates within `LOCK_TOLERANCE_BPM`
//!   and confidence stayed at `LOCK_THRESHOLD` or above. The DJ-facing
//!   "this is the BPM" UI state.
//!
//! ## Why hysteresis?
//!
//! Raw `BpmEstimate` from the M7.5 algorithm wobbles bin-to-bin even
//! on perfect input (parabolic interpolation isn't a perfect fit; ODF
//! grows over time and shifts the autocorrelation peaks). Surfacing
//! that wobble unfiltered would mean the BPM number on screen flickers
//! at every analysis pass — visually distracting and useless for
//! beat-matching. The state machine smooths that out: the *value*
//! shown in `Locked` is the median of the last few estimates that
//! agree with the lock — it follows a pitch ride and the music's own
//! drift, a tenth at a time, and not a stray reading (until 2026-11-29
//! it kept the value it locked at, and two records matched by ear read
//! 129.8 and 126.9) — and the transition out of `Locked` only happens when
//! the underlying estimate has either degraded (confidence drop) or
//! genuinely changed: a different tempo, *held* for
//! [`REJECT_CONSECUTIVE`] updates in a row. One stray estimate used to
//! be enough, and on a live record the readout flickered from solid to
//! dim and back — a reggae 12″ locked at 133.4 dropped a second later on
//! a single 88.8 (rig, 2026-11-14). A record swap does not need the
//! jump rule: lifting the needle resets the tracker
//! ([`crate::BpmStream::spawn_live`]).
//!
//! The thresholds and tolerances below are an initial calibration
//! based on M7.5's algorithm characteristics. Expect to revisit once
//! real-music validation (M8 acceptance) starts surfacing genre
//! sensitivities.
//!
//! ## Where this lives in the pipeline
//!
//! ```text
//!  CoreAudio input ─► ThruSource ─► tee ring ─► [analysis thread]
//!                                                      │
//!                                                      ▼
//!                                          BpmEstimator (M7.5)
//!                                                      │
//!                                                      ▼ BpmEstimate
//!                                          ConfidenceTracker (this module)
//!                                                      │
//!                                                      ▼ TrackerEvent
//!                                          UI / CLI consumer
//! ```
//!
//! The state machine is intentionally pure (no IO, no threading, no
//! `BpmEstimator` field) so it can be unit-tested by hand-rolling
//! `BpmEstimate` sequences. The wiring to a real estimator lives in
//! [`crate::tracker::BpmTracker`].

use crate::BpmEstimate;

/// Confidence floor below which we treat the estimator's output as
/// noise. M7.5 already refuses estimates below `0.05` inside the
/// algorithm and returns `BpmEstimate::NONE` (confidence == 0), so
/// any input with confidence strictly greater than zero already
/// cleared the algorithm's internal honesty bar. This bound is
/// higher: it gates entry into `Tentative` so we don't latch onto a
/// borderline detection that won't survive the next update.
pub const TENTATIVE_THRESHOLD: f32 = 0.20;

/// Confidence required to allow a `Tentative → Locked` transition.
/// Higher than [`TENTATIVE_THRESHOLD`] so locking always reflects a
/// strong signal, not just a slightly-better-than-Tentative one.
pub const LOCK_THRESHOLD: f32 = 0.40;

/// Consecutive updates the candidate BPM must remain within
/// [`LOCK_TOLERANCE_BPM`] before we transition `Tentative → Locked`.
/// 3 means roughly 3 × analysis cadence — at the default ~250 ms
/// cadence that's about 750 ms of agreement before lock.
pub const LOCK_CONSECUTIVE: u32 = 3;

/// Max BPM drift allowed across [`LOCK_CONSECUTIVE`] consecutive
/// updates and still count as "the same tempo." 1.5 BPM is generous
/// enough for M7.5's parabolic-peak wobble but tight enough that a
/// genuine tempo change (mix, record swap) breaks the streak.
pub const LOCK_TOLERANCE_BPM: f64 = 1.5;

/// Once in `Locked`, a new estimate beyond this many BPM away from
/// the locked value drops us back to `Tentative` with the new value.
/// Larger than [`LOCK_TOLERANCE_BPM`] so a brief estimator wobble
/// doesn't unlock us, but small enough that a real tempo change
/// (typically ≥ 4 BPM in DJ practice) does.
pub const REJECT_TOLERANCE_BPM: f64 = 4.0;

/// Readings the followed tempo is the middle one of, once locked. Five
/// (five seconds on a THRU deck): a reading or two out of line never
/// moves it, and a pitch ride shows three readings after it began.
pub const FOLLOW_WINDOW: usize = 5;

/// Consecutive updates a new tempo must hold — each within
/// [`LOCK_TOLERANCE_BPM`] of the one before — before it replaces a lock.
/// At a THRU deck's one analysis a second that is six seconds of a
/// different beat: a DJ riding the pitch gets there, a stray estimate
/// does not.
pub const REJECT_CONSECUTIVE: u32 = 6;

/// The same, for a challenger at ×2, ÷2, ×3/2, ×2/3, ×3 or ÷3 of the
/// lock. That is the estimator changing its mind about which pulse is the
/// beat, not the music changing — the reggae record's 88.8 against 133.4
/// held for five seconds at a time — so it takes much longer.
pub const RELATED_REJECT_CONSECUTIVE: u32 = 20;

/// Whether `b` is a whole-ratio relative of `a` (within 3 %): ×2, ÷2,
/// ×3/2, ×2/3, ×3, ÷3.
fn related_tempo(a: f64, b: f64) -> bool {
    if a <= 0.0 || b <= 0.0 {
        return false;
    }
    let r = b / a;
    [2.0, 0.5, 1.5, 2.0 / 3.0, 3.0, 1.0 / 3.0]
        .iter()
        .any(|f| (r / f - 1.0).abs() < 0.03)
}

/// Consecutive zero-confidence (`BpmEstimate::NONE`) updates that
/// drop us out of `Tentative` back to `Searching`. From `Locked`
/// the bar is higher (see [`LOST_LOCKED_CONSECUTIVE`]) because we
/// already had a confirmed tempo and a single bad block shouldn't
/// erase it.
pub const LOST_TENTATIVE_CONSECUTIVE: u32 = 5;

/// Consecutive zero-confidence updates that drop us out of `Locked`.
/// Higher than [`LOST_TENTATIVE_CONSECUTIVE`] because losing lock
/// is the bigger UI-visible event; we want it to mean "the input
/// genuinely went away," not "one analysis block had a bad ODF."
pub const LOST_LOCKED_CONSECUTIVE: u32 = 12;

/// Externally-visible tracker state. The `bpm` payload is the
/// algorithm's best estimate at the moment of transition; for
/// `Locked` it then follows the readings that confirm the lock — the
/// median of the last [`FOLLOW_WINDOW`] — so a record ridden on the
/// pitch fader reads its tempo as it is, to the tenth, while a stray
/// reading moves nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackerState {
    /// No usable tempo estimate. Default at construction; returned
    /// to after sustained signal loss.
    Searching,
    /// Candidate tempo identified but not yet confirmed for long
    /// enough. UI may render as a flickering / italic number.
    Tentative {
        /// Most recent BPM estimate; will fluctuate update-to-update.
        bpm: f64,
    },
    /// Confirmed tempo. UI may render as a solid number. Follows the
    /// confirming updates.
    Locked {
        /// The tempo now: the median of the last [`FOLLOW_WINDOW`]
        /// readings that confirmed the lock.
        bpm: f64,
    },
}

impl TrackerState {
    /// BPM payload if the state carries one (`Tentative` or `Locked`).
    #[must_use]
    pub fn bpm(self) -> Option<f64> {
        match self {
            Self::Searching => None,
            Self::Tentative { bpm } | Self::Locked { bpm } => Some(bpm),
        }
    }

    /// Convenience: is the state `Locked`?
    #[must_use]
    pub fn is_locked(self) -> bool {
        matches!(self, Self::Locked { .. })
    }
}

/// State-transition event emitted by the tracker. The single variant
/// today (`StateChanged`) covers everything an external consumer
/// needs; we anticipate adding raw-estimate events in M9+ for
/// waveform-overlay decoration, hence the enum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum TrackerEvent {
    /// The tracker entered a new state. Payload is the new state.
    StateChanged(TrackerState),
}

/// Hysteresis state machine over a stream of [`BpmEstimate`].
///
/// Constructed in [`TrackerState::Searching`]. Drive with [`update`]
/// for every estimator output. [`update`] returns `Some(TrackerEvent)`
/// when (and only when) the externally-visible state changes — drive
/// it on every update regardless; the tracker decides when to emit.
///
/// [`update`]: Self::update
#[derive(Debug)]
pub struct ConfidenceTracker {
    state: TrackerState,
    /// Number of consecutive updates whose `bpm` agreed with the
    /// current `Tentative` candidate within [`LOCK_TOLERANCE_BPM`].
    /// Reset to 0 on disagreement; reaches [`LOCK_CONSECUTIVE`]
    /// triggers `Tentative → Locked`.
    lock_streak: u32,
    /// Number of consecutive zero-confidence updates. Triggers
    /// `Tentative → Searching` at [`LOST_TENTATIVE_CONSECUTIVE`]
    /// and `Locked → Tentative` at [`LOST_LOCKED_CONSECUTIVE`].
    lost_streak: u32,
    /// While locked: a different tempo the estimates keep landing on,
    /// and for how many updates in a row. See [`REJECT_CONSECUTIVE`].
    challenger: Option<(f64, u32)>,
    /// While locked: the last [`FOLLOW_WINDOW`] readings that confirmed
    /// the lock, and where the next goes. The lock's tempo is their
    /// median.
    confirming: [f64; FOLLOW_WINDOW],
    confirming_at: usize,
}

impl Default for ConfidenceTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfidenceTracker {
    /// Fresh tracker in [`TrackerState::Searching`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: TrackerState::Searching,
            lock_streak: 0,
            lost_streak: 0,
            challenger: None,
            confirming: [0.0; FOLLOW_WINDOW],
            confirming_at: 0,
        }
    }

    /// Current state. Always present; never panics.
    #[must_use]
    pub fn state(&self) -> TrackerState {
        self.state
    }

    /// Wipe to fresh `Searching` state. Use when the source audio
    /// changes underneath us (deck reattached, track swapped).
    pub fn reset(&mut self) {
        self.state = TrackerState::Searching;
        self.lock_streak = 0;
        self.lost_streak = 0;
        self.challenger = None;
    }

    /// Consume one estimator output and step the state machine.
    ///
    /// Returns `Some(TrackerEvent::StateChanged(new_state))` when the
    /// state changed; `None` when the state was unchanged. Drive on
    /// *every* estimator output regardless of whether it carries
    /// confidence — the "signal lost" path needs to see the zeros.
    pub fn update(&mut self, estimate: BpmEstimate) -> Option<TrackerEvent> {
        let new_state = self.step(estimate);
        if new_state == self.state {
            return None;
        }
        self.state = new_state;
        Some(TrackerEvent::StateChanged(new_state))
    }

    /// Pure state-transition function. Returns the next state given
    /// the current state, the estimate, and the streak counters
    /// (which it also mutates as a side-effect of transitioning).
    /// Separated from [`update`] so the equality check + emission
    /// logic lives in one place above.
    fn step(&mut self, estimate: BpmEstimate) -> TrackerState {
        let is_silent = estimate.confidence == 0.0;

        if is_silent {
            self.lock_streak = 0;
            self.lost_streak = self.lost_streak.saturating_add(1);
        } else {
            self.lost_streak = 0;
        }

        match self.state {
            TrackerState::Searching => {
                if !is_silent && estimate.confidence >= TENTATIVE_THRESHOLD {
                    self.lock_streak = 1;
                    TrackerState::Tentative { bpm: estimate.bpm }
                } else {
                    TrackerState::Searching
                }
            }

            TrackerState::Tentative { bpm: current } => {
                if self.lost_streak >= LOST_TENTATIVE_CONSECUTIVE {
                    self.lock_streak = 0;
                    return TrackerState::Searching;
                }

                if is_silent {
                    return TrackerState::Tentative { bpm: current };
                }

                let agrees = (estimate.bpm - current).abs() <= LOCK_TOLERANCE_BPM;

                if agrees {
                    self.lock_streak = self.lock_streak.saturating_add(1);
                    if estimate.confidence >= LOCK_THRESHOLD && self.lock_streak >= LOCK_CONSECUTIVE
                    {
                        self.confirming = [current; FOLLOW_WINDOW];
                        self.confirming_at = 0;
                        TrackerState::Locked { bpm: current }
                    } else {
                        // Update the tentative payload with the new
                        // estimate so the displayed Tentative number
                        // tracks the latest information. Locked
                        // semantics are different: once locked, the
                        // payload is frozen until we leave Locked.
                        TrackerState::Tentative { bpm: estimate.bpm }
                    }
                } else {
                    self.lock_streak = 1;
                    TrackerState::Tentative { bpm: estimate.bpm }
                }
            }

            TrackerState::Locked { bpm: current } => {
                if self.lost_streak >= LOST_LOCKED_CONSECUTIVE {
                    self.lock_streak = 0;
                    self.challenger = None;
                    return TrackerState::Tentative { bpm: current };
                }
                if is_silent {
                    return TrackerState::Locked { bpm: current };
                }

                let drift = (estimate.bpm - current).abs();
                if drift <= REJECT_TOLERANCE_BPM {
                    // The lock is confirmed; any challenge is over. And
                    // the reading says where the tempo is now: a record
                    // ridden on the pitch fader moves a tenth at a time,
                    // well inside this band, and a lock that kept its
                    // first value showed two matched records 3 BPM apart
                    // (see `FOLLOW_WINDOW`). The median of the last few
                    // is what the estimator's wobble does not move.
                    self.challenger = None;
                    self.confirming[self.confirming_at] = estimate.bpm;
                    self.confirming_at = (self.confirming_at + 1) % FOLLOW_WINDOW;
                    let mut sorted = self.confirming;
                    sorted.sort_unstable_by(f64::total_cmp);
                    return TrackerState::Locked {
                        bpm: sorted[FOLLOW_WINDOW / 2],
                    };
                }
                // A different tempo: count it while it holds steady.
                let count = match self.challenger {
                    Some((bpm, n)) if (estimate.bpm - bpm).abs() <= LOCK_TOLERANCE_BPM => n + 1,
                    _ => 1,
                };
                self.challenger = Some((estimate.bpm, count));
                let needed = if related_tempo(current, estimate.bpm) {
                    RELATED_REJECT_CONSECUTIVE
                } else {
                    REJECT_CONSECUTIVE
                };
                if count >= needed {
                    self.challenger = None;
                    self.lock_streak = 1;
                    TrackerState::Tentative { bpm: estimate.bpm }
                } else {
                    TrackerState::Locked { bpm: current }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn est(bpm: f64, confidence: f32) -> BpmEstimate {
        BpmEstimate { bpm, confidence }
    }

    #[test]
    fn starts_in_searching() {
        let t = ConfidenceTracker::new();
        assert_eq!(t.state(), TrackerState::Searching);
    }

    #[test]
    fn searching_to_tentative_on_confident_estimate() {
        let mut t = ConfidenceTracker::new();
        let ev = t.update(est(128.0, 0.5)).expect("should transition");
        assert_eq!(
            ev,
            TrackerEvent::StateChanged(TrackerState::Tentative { bpm: 128.0 })
        );
        assert_eq!(t.state(), TrackerState::Tentative { bpm: 128.0 });
    }

    #[test]
    fn low_confidence_keeps_searching() {
        let mut t = ConfidenceTracker::new();
        assert!(t.update(est(128.0, 0.10)).is_none());
        assert!(t.update(est(128.0, TENTATIVE_THRESHOLD - 0.01)).is_none());
        assert_eq!(t.state(), TrackerState::Searching);
    }

    #[test]
    fn tentative_locks_after_consecutive_agreement() {
        let mut t = ConfidenceTracker::new();

        // Update 1: Searching → Tentative (streak = 1).
        let ev = t.update(est(120.0, 0.5));
        assert!(matches!(
            ev,
            Some(TrackerEvent::StateChanged(TrackerState::Tentative { .. }))
        ));

        // Update 2: still Tentative, streak = 2, payload may shift.
        t.update(est(120.2, 0.5));
        assert!(matches!(t.state(), TrackerState::Tentative { .. }));

        // Update 3: streak reaches LOCK_CONSECUTIVE = 3 → Locked.
        let ev = t.update(est(119.8, 0.5));
        match ev {
            Some(TrackerEvent::StateChanged(TrackerState::Locked { bpm })) => {
                // Locked BPM is the prior Tentative payload (frozen at
                // the moment of transition; the new estimate's value
                // is only used for the agrees-with-current check).
                assert!(
                    (bpm - 120.0).abs() < 1.0,
                    "locked bpm should be ~120, got {bpm}"
                );
            }
            other => panic!("expected Locked transition, got {other:?}"),
        }
        assert!(t.state().is_locked());
    }

    #[test]
    fn drift_within_tolerance_does_not_break_streak() {
        let mut t = ConfidenceTracker::new();
        // Three consecutive updates, each drifting by ≤ 0.5 BPM (all
        // within LOCK_TOLERANCE_BPM = 1.5) → lock on the third.
        t.update(est(128.0, 0.5));
        t.update(est(128.5, 0.5));
        let ev = t.update(est(127.5, 0.5));
        assert!(
            matches!(
                ev,
                Some(TrackerEvent::StateChanged(TrackerState::Locked { .. }))
            ),
            "expected Locked transition on 3rd agreeing update, got {ev:?}"
        );
    }

    #[test]
    fn drift_does_not_lock_in_fewer_than_lock_consecutive_updates() {
        // Defensive coverage of the LOCK_CONSECUTIVE constant: even
        // with perfect confidence and exact-BPM agreement, locking
        // shouldn't happen until LOCK_CONSECUTIVE updates have
        // accumulated.
        let mut t = ConfidenceTracker::new();
        for _ in 0..(LOCK_CONSECUTIVE - 1) {
            t.update(est(128.0, 0.9));
        }
        assert!(
            !t.state().is_locked(),
            "should not lock in fewer than {LOCK_CONSECUTIVE} updates"
        );
    }

    #[test]
    fn drift_outside_tolerance_resets_streak() {
        let mut t = ConfidenceTracker::new();
        t.update(est(120.0, 0.5));
        t.update(est(120.2, 0.5)); // ok
                                   // Jump outside tolerance: streak resets to 1
        t.update(est(140.0, 0.5));
        // Now we need LOCK_CONSECUTIVE more agreeing updates near 140.
        let ev = t.update(est(140.5, 0.5));
        // Still tentative (one or two short of lock).
        assert!(!matches!(
            ev,
            Some(TrackerEvent::StateChanged(TrackerState::Locked { .. }))
        ));
    }

    #[test]
    fn requires_lock_threshold_confidence_to_lock() {
        let mut t = ConfidenceTracker::new();
        // Above TENTATIVE_THRESHOLD but below LOCK_THRESHOLD.
        let mid = (TENTATIVE_THRESHOLD + LOCK_THRESHOLD) / 2.0;
        for _ in 0..10 {
            t.update(est(128.0, mid));
        }
        assert!(
            !t.state().is_locked(),
            "should not lock at sub-lock-threshold confidence"
        );
        assert!(matches!(t.state(), TrackerState::Tentative { .. }));
    }

    #[test]
    fn locked_stays_locked_on_brief_silence() {
        let mut t = ConfidenceTracker::new();
        for _ in 0..(LOCK_CONSECUTIVE + 2) {
            t.update(est(128.0, 0.5));
        }
        assert!(t.state().is_locked());

        // A handful of zero-confidence updates: still locked.
        for _ in 0..(LOST_LOCKED_CONSECUTIVE - 1) {
            t.update(BpmEstimate::NONE);
        }
        assert!(
            t.state().is_locked(),
            "should not drop lock on brief silence"
        );
    }

    #[test]
    fn locked_drops_to_tentative_on_sustained_silence() {
        let mut t = ConfidenceTracker::new();
        for _ in 0..(LOCK_CONSECUTIVE + 2) {
            t.update(est(128.0, 0.5));
        }
        assert!(t.state().is_locked());

        for _ in 0..LOST_LOCKED_CONSECUTIVE {
            t.update(BpmEstimate::NONE);
        }
        assert!(
            matches!(t.state(), TrackerState::Tentative { bpm } if (bpm - 128.0).abs() < 0.1),
            "should drop to Tentative with last-known BPM, got {:?}",
            t.state()
        );
    }

    #[test]
    fn locked_holds_its_bpm_even_when_estimate_drifts() {
        let mut t = ConfidenceTracker::new();
        for _ in 0..(LOCK_CONSECUTIVE + 2) {
            t.update(est(128.0, 0.5));
        }
        let locked_bpm = match t.state() {
            TrackerState::Locked { bpm } => bpm,
            _ => panic!("expected Locked"),
        };

        // Feed slightly drifting estimates within tolerance — locked
        // BPM must not change.
        t.update(est(128.4, 0.5));
        t.update(est(127.6, 0.5));
        t.update(est(128.7, 0.5));
        match t.state() {
            TrackerState::Locked { bpm } => {
                #[allow(clippy::float_cmp)]
                {
                    assert_eq!(bpm, locked_bpm, "locked BPM must not mutate");
                }
            }
            other => panic!("expected still-Locked, got {other:?}"),
        }
    }

    /// Lock at `bpm` and return the tracker.
    fn locked_at(bpm: f64) -> ConfidenceTracker {
        let mut t = ConfidenceTracker::new();
        for _ in 0..(LOCK_CONSECUTIVE + 2) {
            t.update(est(bpm, 0.5));
        }
        assert!(t.state().is_locked());
        t
    }

    fn shown(t: &ConfidenceTracker) -> f64 {
        match t.state() {
            TrackerState::Locked { bpm } => bpm,
            other => panic!("expected Locked, got {other:?}"),
        }
    }

    /// Two records on THRU, matched by ear, read 129.8 and 126.9: what
    /// each had locked at, minutes before (first set, 2026-11-28). The
    /// estimates had followed both rides to 129.1; the lock ignored
    /// anything within 4 BPM of itself. A lock now follows the readings
    /// that confirm it. These are deck A's, a second apart.
    #[test]
    fn a_locked_tempo_follows_a_pitch_ride() {
        let mut t = locked_at(129.8);
        let ride = [
            129.9, 129.7, 129.7, 129.6, 129.6, 129.5, 129.5, 129.3, 129.3, 129.2, 129.2, 129.1,
        ];
        for bpm in ride {
            t.update(est(bpm, 0.6));
            assert!(
                (shown(&t) - bpm).abs() <= 0.31,
                "shows {} with the record at {bpm}",
                shown(&t)
            );
        }
        for _ in 0..3 {
            t.update(est(129.1, 0.6));
        }
        assert!((shown(&t) - 129.1).abs() < 1e-9, "rests at {}", shown(&t));
    }

    /// A ride is followed however far it goes — a fader's whole travel is
    /// 10 BPM at 128 — because each step confirms the lock it moved.
    #[test]
    fn a_long_ride_never_drops_the_lock() {
        let mut t = locked_at(126.8);
        let mut bpm = 126.8;
        while bpm < 137.0 {
            bpm += 0.3;
            let ev = t.update(est(bpm, 0.6));
            assert!(
                !matches!(
                    ev,
                    Some(TrackerEvent::StateChanged(TrackerState::Tentative { .. }))
                ),
                "the lock dropped at {bpm}"
            );
        }
        assert!((shown(&t) - bpm).abs() < 1.0);
    }

    /// One reading out of line, still inside the band, is not a ride.
    #[test]
    fn a_stray_reading_inside_the_band_does_not_move_the_lock() {
        let mut t = locked_at(129.1);
        for stray in [131.6, 127.0, 132.9] {
            t.update(est(stray, 0.6));
            assert!((shown(&t) - 129.1).abs() < 1e-9, "moved to {}", shown(&t));
            t.update(est(129.1, 0.6));
            t.update(est(129.1, 0.6));
            assert!((shown(&t) - 129.1).abs() < 1e-9);
        }
    }

    /// Silence, and readings on another tempo altogether, leave the
    /// followed value where it was.
    #[test]
    fn nothing_but_confirming_readings_moves_a_lock() {
        let mut t = locked_at(129.1);
        t.update(est(129.3, 0.6));
        t.update(est(129.3, 0.6));
        t.update(est(129.3, 0.6));
        assert!((shown(&t) - 129.3).abs() < 1e-9);
        for _ in 0..4 {
            t.update(BpmEstimate::NONE);
            t.update(est(86.2, 0.7));
        }
        assert!((shown(&t) - 129.3).abs() < 1e-9, "moved to {}", shown(&t));
    }

    #[test]
    fn locked_unlocks_on_big_bpm_jump() {
        let mut t = ConfidenceTracker::new();
        for _ in 0..(LOCK_CONSECUTIVE + 2) {
            t.update(est(120.0, 0.5));
        }
        assert!(t.state().is_locked());

        // A 20 BPM jump (well beyond REJECT_TOLERANCE_BPM = 4), held
        // for REJECT_CONSECUTIVE updates → drop to Tentative carrying the
        // new value. Until then the lock stands.
        for _ in 1..REJECT_CONSECUTIVE {
            assert!(t.update(est(140.0, 0.5)).is_none(), "unlocked too early");
        }
        let ev = t.update(est(140.0, 0.5));
        assert!(matches!(
            ev,
            Some(TrackerEvent::StateChanged(TrackerState::Tentative { .. }))
        ));
        if let TrackerState::Tentative { bpm } = t.state() {
            assert!((bpm - 140.0).abs() < 0.1);
        }
    }

    /// One stray estimate does not move a lock — the readout flickered
    /// solid → dim → solid on a live record when it did.
    #[test]
    fn a_single_stray_estimate_keeps_the_lock() {
        let mut t = ConfidenceTracker::new();
        for _ in 0..(LOCK_CONSECUTIVE + 2) {
            t.update(est(133.4, 0.5));
        }
        assert!(t.state().is_locked());
        assert!(t.update(est(150.0, 0.5)).is_none());
        assert!(t.update(est(133.5, 0.5)).is_none());
        assert_eq!(t.state(), TrackerState::Locked { bpm: 133.4 });
    }

    /// Estimates that disagree with the lock but not with each other are
    /// not a new tempo: the challenge starts over each time.
    #[test]
    fn a_wandering_challenger_never_unlocks() {
        let mut t = ConfidenceTracker::new();
        for _ in 0..(LOCK_CONSECUTIVE + 2) {
            t.update(est(120.0, 0.5));
        }
        for i in 0..40 {
            let bpm = if i % 2 == 0 { 140.0 } else { 100.0 };
            assert!(t.update(est(bpm, 0.5)).is_none());
        }
        assert!(t.state().is_locked());
    }

    /// The reggae 12″: locked at 133.4, the estimator wanders to 88.8 —
    /// two-thirds, the same beat counted differently — for five seconds.
    /// The lock holds; only a related tempo held far longer takes over.
    #[test]
    fn a_related_tempo_needs_far_longer_to_take_over() {
        let mut t = ConfidenceTracker::new();
        for _ in 0..(LOCK_CONSECUTIVE + 2) {
            t.update(est(133.4, 0.5));
        }
        for _ in 0..(REJECT_CONSECUTIVE * 2) {
            t.update(est(88.8, 0.5));
        }
        assert_eq!(t.state(), TrackerState::Locked { bpm: 133.4 });
        for _ in (REJECT_CONSECUTIVE * 2)..RELATED_REJECT_CONSECUTIVE {
            t.update(est(88.8, 0.5));
        }
        assert!(matches!(t.state(), TrackerState::Tentative { .. }));
    }

    #[test]
    fn related_tempos_are_the_whole_ratios() {
        assert!(related_tempo(133.4, 88.8));
        assert!(related_tempo(116.6, 174.9));
        assert!(related_tempo(90.0, 180.0));
        assert!(related_tempo(140.0, 70.0));
        assert!(!related_tempo(120.0, 140.0));
        assert!(!related_tempo(0.0, 120.0));
    }

    #[test]
    fn tentative_drops_to_searching_on_sustained_silence() {
        let mut t = ConfidenceTracker::new();
        t.update(est(128.0, 0.5));
        assert!(matches!(t.state(), TrackerState::Tentative { .. }));
        for _ in 0..LOST_TENTATIVE_CONSECUTIVE {
            t.update(BpmEstimate::NONE);
        }
        assert_eq!(t.state(), TrackerState::Searching);
    }

    #[test]
    fn reset_returns_to_searching() {
        let mut t = ConfidenceTracker::new();
        for _ in 0..10 {
            t.update(est(128.0, 0.6));
        }
        assert!(t.state().is_locked());
        t.reset();
        assert_eq!(t.state(), TrackerState::Searching);
    }

    #[test]
    fn no_event_emitted_when_state_unchanged() {
        let mut t = ConfidenceTracker::new();
        t.update(est(128.0, 0.5));
        // Same exact estimate — payload is identical to the last
        // Tentative, no transition.
        let ev = t.update(est(128.0, 0.5));
        assert!(ev.is_none(), "no transition expected, got {ev:?}");
    }

    #[test]
    fn state_bpm_accessor() {
        assert_eq!(TrackerState::Searching.bpm(), None);
        assert_eq!(TrackerState::Tentative { bpm: 128.0 }.bpm(), Some(128.0));
        assert_eq!(TrackerState::Locked { bpm: 140.0 }.bpm(), Some(140.0));
    }
}
