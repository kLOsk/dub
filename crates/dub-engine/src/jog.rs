//! A jog wheel, read finely enough to scratch with.
//!
//! A cheap wheel counts. The DDJ-FLX2's has about 415 steps to a turn, each
//! 4.3 ms of a record at 33⅓, and says so in whole milliseconds; played as
//! they come, the steps are a buzz on every stroke. [`Jog`] works out where
//! the hand was between them.
//!
//! - **A step is a place, not an amount.** It is heard when the wheel
//!   crosses a line, and the line is the same one going back over it. So a
//!   turnaround, two steps on one line, is known exactly.
//! - **The lines are not evenly spaced.** They come in fours, from a sensor
//!   with two eyes, and the spacing is the wheel's own (31 / 26 / 17 / 25 %
//!   on Daniel's, both sides, 2026-12-26). It is learned from steady turns.
//! - **It looks a little back** ([`look_back`]), to have steps on both
//!   sides of the moment it answers for. Without that the turnarounds missed
//!   the hand by 5 ms; with it by half of one. The delay is the same all the
//!   time, which is what makes it hard to feel. How far back goes with the
//!   sound card's block once that is longer than the one Dub asks for:
//!   nothing is heard of the hand while one renders, so the end of a long
//!   block is a guess unless it is looked at later, and at 1024 frames the
//!   record stopped following the hand (2026-12-26).
//!
//! Real-time safe: fixed arrays, no allocation.

/// Steps in one turn of the wheel: five turns by hand gave 2,073.
pub(crate) const STEPS_PER_TURN: f64 = 415.0;

/// Half the width of the window the wheel is averaged over, and how far back
/// from now it is read at least.
pub(crate) const LOOK_BACK_SECS: f64 = 0.009;
/// The longest block that is enough for.
const SHORT_BLOCK_SECS: f64 = 256.0 / 48_000.0;

/// How far back the wheel is read when the sound card asks for `block`
/// seconds at a time.
pub(crate) fn look_back(block: f64) -> f64 {
    LOOK_BACK_SECS + (block - SHORT_BLOCK_SECS).max(0.0)
}

/// Lines kept: more than the window holds at eight turns a second.
const KEPT: usize = 96;
const LINES: usize = 4;
const TAPS: usize = 13;

/// How much of each steady turn's spacing is believed.
const LEARN: f64 = 0.04;
/// Four steps have to take between these to be measured: faster, and the
/// milliseconds they are stamped with are too coarse.
const LEARN_SECS: std::ops::RangeInclusive<f64> = 0.012..=0.12;

/// Several steps in one message are spread over the time since the last one,
/// up to this.
const SPREAD_SECS: f64 = 0.004;

#[derive(Debug, Clone, Copy, Default)]
struct Crossing {
    at: f64,
    line: i64,
}

/// One wheel. Times are seconds on the caller's clock, places are steps.
#[derive(Debug)]
pub(crate) struct Jog {
    kept: [Crossing; KEPT],
    len: usize,
    /// The space the wheel is in: between this line and the next.
    space: i64,
    /// How wide each space is, ending on line `n % 4`; 1 is even.
    widths: [f64; LINES],
    /// How far each line is off an even spacing.
    off: [f64; LINES],
    taps: [(f64, f64); TAPS],
}

impl Jog {
    pub(crate) fn new() -> Self {
        let mut taps = [(0.0, 0.0); TAPS];
        let mut sum = 0.0;
        for (i, tap) in taps.iter_mut().enumerate() {
            #[allow(clippy::cast_precision_loss)]
            let u = 2.0 * (i as f64 + 1.0) / (TAPS as f64 + 1.0) - 1.0;
            let weight = 0.5 + 0.5 * (std::f64::consts::PI * u).cos();
            *tap = (u * LOOK_BACK_SECS, weight);
            sum += weight;
        }
        for tap in &mut taps {
            tap.1 /= sum;
        }
        Self {
            kept: [Crossing::default(); KEPT],
            len: 0,
            space: 0,
            widths: [1.0; LINES],
            off: [0.0; LINES],
            taps,
        }
    }

    /// The wheel said `steps` (negative is back) at `at`.
    pub(crate) fn turned(&mut self, at: f64, steps: i32) {
        let n = steps.unsigned_abs().min(16);
        // Time never runs back, whatever the stamps say.
        let last = self.last().map_or(at - SPREAD_SECS, |c| c.at);
        let at = at.max(last);
        let from = last.max(at - SPREAD_SECS);
        for i in 1..=n {
            let line = if steps > 0 {
                self.space += 1;
                self.space
            } else {
                self.space -= 1;
                self.space + 1
            };
            let at = from + (at - from) * f64::from(i) / f64::from(n);
            self.keep(Crossing { at, line });
        }
        if n == 1 {
            self.learn();
        }
    }

    /// Where the wheel was, `back` before `t`; `now` is how far its steps
    /// have been heard.
    pub(crate) fn place(&self, t: f64, now: f64, back: f64) -> f64 {
        if self.len == 0 {
            return 0.0;
        }
        let ahead = self.ahead();
        self.taps
            .iter()
            .map(|&(dt, weight)| weight * self.at(t - back + dt, now, &ahead))
            .sum()
    }

    fn last(&self) -> Option<Crossing> {
        self.len.checked_sub(1).map(|i| self.kept[i])
    }

    fn keep(&mut self, c: Crossing) {
        if self.len == KEPT {
            // By the block, not by the step: this is a copy.
            let drop = KEPT / 4;
            self.kept.copy_within(drop.., 0);
            self.len -= drop;
        }
        self.kept[self.len] = c;
        self.len += 1;
    }

    fn x(&self, i: usize) -> f64 {
        let line = self.kept[i].line;
        #[allow(clippy::cast_precision_loss)]
        let even = line as f64;
        even + self.off[phase(line)]
    }

    /// Between two lines, a curve through them; after the last, a guess.
    fn at(&self, t: f64, now: f64, ahead: &Ahead) -> f64 {
        let last = self.len - 1;
        if t >= self.kept[last].at {
            return self.x(last) + ahead.after(t - self.kept[last].at, now - self.kept[last].at);
        }
        let Some(i) = (1..=last).rev().find(|&i| self.kept[i - 1].at <= t) else {
            return self.x(0);
        };
        let (from, to) = (self.kept[i - 1], self.kept[i]);
        let (xa, xb) = (self.x(i - 1), self.x(i));
        let secs = to.at - from.at;
        if secs <= 0.0 {
            return xb;
        }
        let straight = (xb - xa) / secs;
        let (sa, sb) = (
            self.slope_at(i - 1).unwrap_or(straight),
            self.slope_at(i).unwrap_or(straight),
        );
        let u = (t - from.at) / secs;
        let v = 1.0 - u;
        let place =
            (1.0 + 2.0 * u) * v * v * xa + u * v * v * secs * sa + u * u * (3.0 - 2.0 * u) * xb
                - u * u * v * secs * sb;
        // Between two lines it stays between them. Over one line and back it
        // bulges, by less than a space.
        let bulge = if from.line == to.line { 0.5 } else { 0.0 };
        place.clamp(xa.min(xb) - bulge, xa.max(xb) + bulge)
    }

    /// The speed as the wheel crossed line `i`, from the lines beside it.
    fn slope_at(&self, i: usize) -> Option<f64> {
        if i == 0 || i + 1 >= self.len {
            return None;
        }
        let before = self.kept[i].at - self.kept[i - 1].at;
        let after = self.kept[i + 1].at - self.kept[i].at;
        if before <= 0.0 || after <= 0.0 {
            return None;
        }
        let coming = (self.x(i) - self.x(i - 1)) / before;
        let going = (self.x(i + 1) - self.x(i)) / after;
        Some((coming * after + going * before) / (before + after))
    }

    /// How the wheel goes on after the last line it crossed.
    fn ahead(&self) -> Ahead {
        let speed = |from: usize, to: usize| {
            let dt = self.kept[to].at - self.kept[from].at;
            if dt > 0.0 {
                (self.x(to) - self.x(from)) / dt
            } else {
                0.0
            }
        };
        let middle = |from: usize, to: usize| f64::midpoint(self.kept[from].at, self.kept[to].at);
        let last = self.len - 1;
        if self.len < 5 {
            return Ahead {
                speed: speed(last.saturating_sub(1), last),
                braking: 0.0,
            };
        }
        let (new, old) = (speed(last - 2, last), speed(last - 4, last - 2));
        let (at_new, at_old) = (middle(last - 2, last), middle(last - 4, last - 2));
        let mut change = if at_new > at_old {
            (new - old) / (at_new - at_old)
        } else {
            0.0
        };
        // A hand that brakes will turn. One that speeds up is not guessed at.
        if change * new > 0.0 {
            change = 0.0;
        }
        let now = new + change * (self.kept[last].at - at_new);
        if now * new <= 0.0 {
            return Ahead {
                speed: 0.0,
                braking: 0.0,
            };
        }
        Ahead {
            speed: now,
            braking: change,
        }
    }

    /// Four lines crossed at a steady speed show how far apart they are.
    fn learn(&mut self) {
        let Some(first) = self.len.checked_sub(2 * LINES + 1) else {
            return;
        };
        let run = &self.kept[first..self.len];
        let way = run[1].line - run[0].line;
        if way.abs() != 1 || run.windows(2).any(|w| w[1].line - w[0].line != way) {
            return;
        }
        let before = run[LINES].at - run[0].at;
        let four = run[2 * LINES].at - run[LINES].at;
        if !LEARN_SECS.contains(&four) || (before / four - 1.0).abs() > 0.08 {
            return;
        }
        let mut widths = self.widths;
        for w in run[LINES..].windows(2) {
            let line = w[0].line.max(w[1].line);
            #[allow(clippy::cast_precision_loss)]
            let share = (w[1].at - w[0].at) / four * LINES as f64;
            widths[phase(line)] += LEARN * (share - widths[phase(line)]);
        }
        self.set_widths(widths);
    }

    fn set_widths(&mut self, widths: [f64; LINES]) {
        #[allow(clippy::cast_precision_loss)]
        let scale = LINES as f64 / widths.iter().sum::<f64>();
        self.widths = widths.map(|w| w * scale);
        let mut off = [0.0; LINES];
        for n in 1..LINES {
            off[n] = off[n - 1] + self.widths[n] - 1.0;
        }
        #[allow(clippy::cast_precision_loss)]
        let mean = off.iter().sum::<f64>() / LINES as f64;
        self.off = off.map(|o| o - mean);
    }
}

fn phase(line: i64) -> usize {
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_sign_loss
    )]
    let phase = line.rem_euclid(LINES as i64) as usize;
    phase
}

/// The way on from the last line: never past the next one, which would have
/// been heard.
struct Ahead {
    speed: f64,
    braking: f64,
}

impl Ahead {
    /// How far, `dt` after the line; `quiet` is how long nothing came.
    fn after(&self, dt: f64, quiet: f64) -> f64 {
        let mut dt = dt;
        if self.braking != 0.0 {
            let turn = -self.speed / self.braking;
            // Back over the line by now, had it turned: so it stopped.
            if quiet > 2.4 * turn {
                dt = dt.min(turn);
            }
        }
        (self.speed * dt + 0.5 * self.braking * dt * dt).clamp(-1.0, 1.0)
    }
}

#[cfg(test)]
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::float_cmp
)]
pub(crate) mod tests {
    use super::*;

    /// Record seconds in a step, at 33⅓.
    pub(crate) const STEP: f64 = 1.8 / STEPS_PER_TURN;
    /// Daniel's wheel: the share of four steps' time each took.
    const WIDTHS: [f64; 4] = [0.315, 0.262, 0.170, 0.253];

    /// What a wheel says while a hand moves a record along `hand` (seconds
    /// of record): looked at every millisecond, as USB does.
    pub(crate) fn steps_of(hand: impl Fn(f64) -> f64, secs: f64) -> Vec<(f64, i32)> {
        let mut line = [0.0; 4];
        for n in 1..4 {
            line[n] = line[n - 1] + WIDTHS[n] * 4.0 - 1.0;
        }
        let mean = line.iter().sum::<f64>() / 4.0;
        let line = line.map(|l| l - mean);
        #[allow(clippy::cast_precision_loss)]
        let place = |n: i64| n as f64 + line[phase(n)];
        #[allow(clippy::cast_possible_truncation)]
        let mut space = (hand(0.0) / STEP).floor() as i64;
        let mut said = Vec::new();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        for ms in 0..(secs * 1000.0) as u32 {
            let t = f64::from(ms) / 1000.0;
            let x = hand(t) / STEP;
            while x >= place(space + 1) {
                space += 1;
                said.push((t + 0.0004, 1));
            }
            while x < place(space) {
                space -= 1;
                said.push((t + 0.0004, -1));
            }
        }
        said
    }

    /// How a record that follows the wheel misses the hand: the delay, the
    /// place at its worst tenth of a percent, and the speed (RMS).
    struct Miss {
        lag_ms: f64,
        place_ms: f64,
        speed: f64,
    }

    fn follow(hand: impl Fn(f64) -> f64 + Copy, secs: f64) -> Miss {
        const H: f64 = 64.0 / 48_000.0;
        let mut jog = Jog::new();
        jog.space = jog_place_of(-9.0);
        // Spun once by hand, as it is before any scratch.
        let warm = steps_of(|t| t * 0.9 - 9.0, 10.0);
        let zero = jog_place_of(hand(0.0));
        for (t, n) in warm {
            jog.turned(t - 20.0, n);
        }
        jog.space = zero;
        jog.len = 0;
        let said = steps_of(hand, secs);
        let mut next = said.iter().peekable();
        let mut path = Vec::new();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        for k in 0..(secs / H) as u32 {
            let t = f64::from(k) * H;
            // Heard by the callback this falls in: 128 frames at a time.
            let now = f64::from(k / 2 * 2) * H;
            while let Some(&&(at, n)) = next.peek() {
                if at > now {
                    break;
                }
                jog.turned(at, n);
                next.next();
            }
            path.push((t, jog.place(t, now, LOOK_BACK_SECS) * STEP));
        }
        let path = &path[(0.4 / H) as usize..];
        let miss_at = |lag: f64| {
            let sum: f64 = path.iter().map(|&(t, x)| (x - hand(t - lag)).powi(2)).sum();
            (sum / path.len() as f64).sqrt()
        };
        let lag = (0..60)
            .map(|half_ms| f64::from(half_ms) * 0.0005)
            .min_by(|a, b| miss_at(*a).total_cmp(&miss_at(*b)))
            .unwrap();
        let speeds: f64 = path
            .windows(2)
            .map(|w| {
                let t = f64::midpoint(w[0].0, w[1].0) - lag;
                let truth = (hand(t + H / 2.0) - hand(t - H / 2.0)) / H;
                ((w[1].1 - w[0].1) / H - truth).powi(2)
            })
            .sum();
        Miss {
            lag_ms: lag * 1000.0,
            place_ms: miss_at(lag) * 1000.0,
            speed: (speeds / path.len() as f64).sqrt(),
        }
    }

    #[allow(clippy::cast_possible_truncation)]
    fn jog_place_of(secs: f64) -> i64 {
        (secs / STEP).floor() as i64
    }

    fn check(name: &str, m: &Miss, place_ms: f64, speed: f64) {
        println!(
            "{name}: {:.1} ms behind, {:.2} ms off, speed ±{:.3}",
            m.lag_ms, m.place_ms, m.speed
        );
        assert!(m.lag_ms <= 11.0, "{name}: {} ms behind the hand", m.lag_ms);
        assert!(
            m.place_ms < place_ms,
            "{name}: {} ms off the hand",
            m.place_ms
        );
        assert!(m.speed < speed, "{name}: speed off by {}", m.speed);
    }

    #[test]
    fn a_steady_turn_is_steady() {
        check("at 33⅓", &follow(|t| 0.002 + t, 4.0), 0.35, 0.05);
        check(
            "at a third of it",
            &follow(|t| 0.002 + 0.3 * t, 4.0),
            0.25,
            0.035,
        );
        check("back", &follow(|t| 9.0 - 0.8 * t, 4.0), 0.35, 0.05);
    }

    #[test]
    fn a_scratch_is_the_hand_and_not_the_steps() {
        let rock = |depth: f64, hz: f64| {
            move |t: f64| 1.0 + depth * (std::f64::consts::TAU * hz * t).sin()
        };
        check("baby scratch", &follow(rock(0.10, 3.0), 4.0), 0.6, 0.20);
        check("slow drag", &follow(rock(0.20, 1.0), 4.0), 0.6, 0.18);
        check("chirp", &follow(rock(0.06, 6.0), 4.0), 0.8, 0.25);
    }

    #[test]
    fn a_hand_that_stops_stops_the_record() {
        let mut jog = Jog::new();
        for (t, n) in steps_of(|t| (0.6 * t).min(0.3), 0.6) {
            jog.turned(t, n);
        }
        let place = |t: f64| jog.place(t, t, LOOK_BACK_SECS);
        let (a, b) = (place(0.70), place(3.0));
        assert!((a - b).abs() < 1e-9, "crept from {a} to {b}");
        assert!(
            (b * STEP - 0.3).abs() < 1.6 * STEP,
            "stopped at {}",
            b * STEP
        );
    }

    #[test]
    fn there_and_back_is_where_it_was() {
        let hand = |t: f64| 0.5 + 0.12 * (std::f64::consts::TAU * 2.0 * t).sin();
        let mut jog = Jog::new();
        jog.space = jog_place_of(hand(0.0));
        let from = jog.space;
        for (t, n) in steps_of(hand, 30.0) {
            jog.turned(t, n);
        }
        assert!((jog.space - from).abs() <= 1, "{} → {}", from, jog.space);
    }

    #[test]
    fn several_steps_in_one_message_are_as_many_steps() {
        let mut jog = Jog::new();
        jog.turned(1.0, -2);
        jog.turned(1.002, 3);
        assert_eq!(jog.space, 1);
        // Out of order, as no clock should but one might.
        jog.turned(0.9, 1);
        assert!(jog.place(1.1, 1.1, LOOK_BACK_SECS).is_finite());
    }
}
