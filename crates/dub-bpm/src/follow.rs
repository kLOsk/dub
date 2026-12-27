//! A beat grid that follows the band.
//!
//! [`crate::analyze_beat_grid`] lays one tempo evenly across a track.
//! That is the truth for a drum machine and wrong for a drummer: *Cherry
//! Bomb* and *Ain't No Mountain High Enough* sit hundreds of milliseconds
//! off any even grid within half a minute, whichever tempo and phase it
//! is given (2026-11-14, investigation doc §7.5a). This puts a line on
//! each beat the band actually played.
//!
//! The beats are found the way Ellis's tracker finds them (*Beat
//! Tracking by Dynamic Programming*, 2007): every onset frame is scored
//! as "a beat here" — its own onset strength, plus the best-scoring
//! earlier beat, less a penalty for how far the gap between the two is
//! from the track's period. The best chain of beats through the whole
//! track is read back from its end. The period is the even grid's: the
//! band is taken to play *around* one tempo, which is what makes a
//! chain through a quiet bar or a fill hold its place.
//!
//! A track the even grid already fits is left alone — [`follow_grid`]
//! answers `None`, and the even grid, exact and drift-free, stands.
//!
//! Since 2026-11-20 that chain decides *whether* a track is followed and
//! the lines themselves are laid on the band's pulse ([`crate::pulse`]):
//! a line on each hit moves a percent or two from bar to bar on a record
//! a drum machine made, which is the players' feel and not the tempo.

use crate::beats::BeatGrid;
use dub_spectral::HOP_SIZE;

/// How strongly a gap between beats is held to the period: the penalty
/// is `TIGHTNESS × ln(gap / period)²`, against onset strengths measured
/// in standard deviations. Ellis's value. A band 3 % off its tempo pays
/// 0.09 a beat — nothing; a chain that would skip to the off-beat pays
/// 16.
const TIGHTNESS: f64 = 100.0;

/// The even grid stands unless the followed beats wander at least
/// this far against an even pulse ([`wander_secs`]). Not enough on its
/// own — a chain that loses count through a breakdown wanders too — but
/// it keeps out a steady track whose even grid merely sits on the wrong
/// hit.
const WANDER_SECS_TO_FOLLOW: f64 = 0.060;

/// The followed beats must also land on this much more onset than the
/// even grid's do. Measured over 125 real tracks (2026-11-14): steady,
/// programmed tracks read 1.0–1.1× — the even grid already has their
/// hits — and live reggae, soul and rock 1.5–3.9×. Between the two sit
/// swung and sample-loop tracks, which keep their even grid: a line that
/// wobbles for nothing is worse than one that is even.
const FIT_GAIN_TO_FOLLOW: f64 = 1.5;

/// The even grid also gives way when the band's pulse leaves it by this
/// much ([`leaves_the_grid_secs`]), whatever the hits say. *Ain't No
/// Mountain High Enough* is why: its band wanders a third of a second
/// off any even grid, and the hits land on only 1.1× the onset the even
/// grid's lines do — under [`FIT_GAIN_TO_FOLLOW`] — because a line a
/// little off a soft soul kick loses little. The pulse does not ask how
/// loud the hits are.
const PULSE_LEAVES_GRID_SECS: f64 = 0.150;

/// How far the pulse's beats move against a grid of `period` seconds a
/// beat: each beat's distance from where its count puts it, as the
/// spread between the 5th and 95th percentile. A drum machine at the
/// grid's tempo reads next to nothing; a band, or a steady record whose
/// grid has the tempo a little wrong, reads a large part of a beat.
fn leaves_the_grid_secs(pulse: &[f64], period: f64) -> f64 {
    if pulse.len() < 16 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    let mut off: Vec<f64> = pulse
        .iter()
        .enumerate()
        .map(|(i, &at)| at - i as f64 * period)
        .collect();
    off.sort_by(f64::total_cmp);
    off[off.len() * 95 / 100] - off[off.len() * 5 / 100]
}

/// The band's own beats for a track `grid` lays evenly, or `None` when
/// the even grid already fits (or nothing better is found) and should
/// stand.
///
/// The answer keeps `grid`'s tempo, quality and confidence — the tempo
/// is still the one the band plays around — and puts the 1 on the
/// followed beat nearest the even grid's 1.
#[must_use]
pub fn follow_grid(
    samples: &[f32],
    sample_rate: u32,
    channels: u8,
    grid: &BeatGrid,
) -> Option<BeatGrid> {
    follow_grid_when(samples, sample_rate, channels, grid, false)
}

/// [`follow_grid`] for a track the DJ said follows its band: the beats
/// the tracker finds, whether or not they leave the even grid by enough
/// to pass its own test. `None` only when it finds no beats to lay.
///
/// The test was fitted on about a hundred of one DJ's tracks and is
/// unsure on some of them; the DJ hears which it is.
#[must_use]
pub fn follow_grid_always(
    samples: &[f32],
    sample_rate: u32,
    channels: u8,
    grid: &BeatGrid,
) -> Option<BeatGrid> {
    follow_grid_when(samples, sample_rate, channels, grid, true)
}

fn follow_grid_when(
    samples: &[f32],
    sample_rate: u32,
    channels: u8,
    grid: &BeatGrid,
    always: bool,
) -> Option<BeatGrid> {
    if grid.bpm <= 0.0 || grid.beats.len() < 8 || sample_rate == 0 {
        return None;
    }
    let (odf, _) = crate::offline::onset_envelopes(samples, sample_rate, channels).ok()?;
    #[allow(clippy::cast_precision_loss)]
    let odf_sr = f64::from(sample_rate) / HOP_SIZE as f64;
    let hits = beats_on_the_band(&odf, odf_sr, samples, sample_rate, channels, grid.bpm)?;
    if hits.len() < 8 {
        return None;
    }
    // Whether to follow is asked of the hits: a line on each is what
    // shows a band wandering off the even grid. Where the lines then go
    // is the pulse underneath (`crate::pulse`) — the tempo the band keeps,
    // which is what a deck's tempo readout and steadying want, and not
    // each laid-back snare. The hits say which side of the beat it is on.
    let pulse = crate::pulse::pulse_near(
        &odf,
        odf_sr,
        samples,
        sample_rate,
        channels,
        grid.bpm,
        &hits,
    )
    .filter(|pulse| pulse.len() >= 8);
    let leaves = pulse
        .as_ref()
        .is_some_and(|p| leaves_the_grid_secs(p, 60.0 / grid.bpm) >= PULSE_LEAVES_GRID_SECS);
    if !always && !leaves && !worth_following(&odf, odf_sr, &hits, &grid.beats) {
        return None;
    }
    let beats = pulse.unwrap_or(hits);

    let bar = usize::from(grid.beats_per_bar.max(1));
    let one = grid.beats[usize::from(grid.bar_phase).min(grid.beats.len() - 1)];
    let nearest = beats
        .iter()
        .enumerate()
        .min_by(|a, b| (a.1 - one).abs().total_cmp(&(b.1 - one).abs()))
        .map_or(0, |(i, _)| i);
    #[allow(clippy::cast_possible_truncation)]
    let bar_phase = (nearest % bar) as u8;
    Some(BeatGrid {
        beats,
        bar_phase,
        ..grid.clone()
    })
}

/// The beats of a band playing around `bpm`, whether or not they fit the
/// track better than an even grid does. [`follow_grid`] is this behind its
/// gate; the benchmark in `tests/follow_corpus.rs` reads it bare, to see
/// what the tracker does on a track that is steady.
#[must_use]
pub fn followed_beats(
    samples: &[f32],
    sample_rate: u32,
    channels: u8,
    bpm: f64,
) -> Option<Vec<f64>> {
    if bpm <= 0.0 || sample_rate == 0 {
        return None;
    }
    let (odf, _) = crate::offline::onset_envelopes(samples, sample_rate, channels).ok()?;
    #[allow(clippy::cast_precision_loss)]
    let odf_sr = f64::from(sample_rate) / HOP_SIZE as f64;
    beats_on_the_band(&odf, odf_sr, samples, sample_rate, channels, bpm)
}

fn beats_on_the_band(
    odf: &[f32],
    odf_sr: f64,
    samples: &[f32],
    sample_rate: u32,
    channels: u8,
    bpm: f64,
) -> Option<Vec<f64>> {
    let frames = chain(odf, 60.0 / bpm * odf_sr)?;
    let mut beats: Vec<f64> = frames.iter().map(|&f| f / odf_sr).collect();
    // The onsets peak mid-attack; the lines go on the kick's visible
    // edge, as the even grid's do.
    let shift = crate::beats::kick_edge_offset_secs(&beats, samples, sample_rate, channels);
    for b in &mut beats {
        *b += shift;
    }
    beats.retain(|&b| b >= 0.0);
    Some(beats)
}

/// How far from a line, in beats, a tap still means that line. A followed
/// grid has a line on every beat the band played, so what a tap can put
/// right is which of them is the 1 and, now and then, that they are all on
/// the off-beat. The lines have the band behind them and a tap is a hand's
/// width out, so it has to be nearer the middle than a hand is wrong.
const A_LINE_HOLDS_BEATS: f64 = 1.0 / 3.0;

/// The line of a followed grid a tap is by.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TappedLine {
    /// Its number in the grid's beats: before the first one below nought,
    /// after the last one past the end, counted on at the tempo there.
    pub line: i64,
    /// Where it is, in seconds.
    pub at_secs: f64,
    /// How far the tap was from it, in beats, −½ to ½.
    pub off_beats: f64,
}

impl TappedLine {
    /// The tap was for the off-beat: the lines are half a beat out.
    #[must_use]
    pub fn is_between_lines(&self) -> bool {
        self.off_beats.abs() > A_LINE_HOLDS_BEATS
    }
}

/// The line of `beats`, a followed grid's, that a tap at `tap_secs` is by.
/// `playing` when the DJ tapped along by ear, which reads a little early.
/// `None` on fewer than two beats.
///
/// The tap picks among the band's own beats and nothing is followed again:
/// following knows the track's tempo but not where the DJ tapped, and put
/// the 1 back where it had been a second later (Daniel, *Bam Bam*,
/// 2026-12-26).
#[must_use]
pub fn line_by_tap(beats: &[f64], tap_secs: f64, playing: bool) -> Option<TappedLine> {
    let (&first, &last) = (beats.first()?, beats.last()?);
    if beats.len() < 2 || !tap_secs.is_finite() {
        return None;
    }
    let meant = if playing {
        tap_secs + crate::beats::PLAYING_TAP_LEAD_SECS
    } else {
        tap_secs
    };
    let gap = |i: usize| (beats[i + 1] - beats[i]).max(1e-3);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        clippy::cast_precision_loss
    )]
    let (line, at_secs, gap) = if meant <= first {
        let (n, gap) = (((meant - first) / gap(0)).round(), gap(0));
        (n as i64, first + n * gap, gap)
    } else if meant >= last {
        let gap = gap(beats.len() - 2);
        let n = ((meant - last) / gap).round();
        ((beats.len() - 1) as i64 + n as i64, last + n * gap, gap)
    } else {
        let after = beats.partition_point(|&b| b <= meant).max(1);
        let gap = gap(after - 1);
        let line = after - usize::from(meant - beats[after - 1] < gap / 2.0);
        (line as i64, beats[line], gap)
    };
    Some(TappedLine {
        line,
        at_secs,
        off_beats: (meant - at_secs) / gap,
    })
}

/// A followed grid's `beats` moved over to the off-beats, on the edge of
/// what is played there.
#[must_use]
pub fn half_a_beat_over(
    samples: &[f32],
    sample_rate: u32,
    channels: u8,
    beats: &[f64],
) -> Vec<f64> {
    let mut over: Vec<f64> = beats.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
    let shift = crate::beats::kick_edge_offset_secs(&over, samples, sample_rate, channels);
    for beat in &mut over {
        *beat += shift;
    }
    over.retain(|&beat| beat >= 0.0);
    over
}

/// How many beats back the local tempo is read over: two bars. One
/// beat's gap on a live drummer jumps about; two bars move slowly enough
/// to read off a deck and fast enough to follow a band pushing.
const LOCAL_TEMPO_BEATS: usize = 8;

/// A grid whose gaps differ by less than this is even — every grid the
/// analyser or a tap lays — and has one tempo, its own.
const EVEN_GAP_TOLERANCE_SECS: f64 = 0.001;

/// The tempo the band is playing at `at_secs` on a followed grid: the
/// average over the [`LOCAL_TEMPO_BEATS`] beats up to the playhead (the
/// first ones, before that many have gone by). `None` for an even grid —
/// its tempo is the grid's — or one too short to read.
#[must_use]
pub fn local_bpm(beats: &[f64], at_secs: f64) -> Option<f64> {
    if beats.len() <= LOCAL_TEMPO_BEATS {
        return None;
    }
    let (mut least, mut most) = (f64::MAX, f64::MIN);
    for w in beats.windows(2) {
        least = least.min(w[1] - w[0]);
        most = most.max(w[1] - w[0]);
    }
    if most - least < EVEN_GAP_TOLERANCE_SECS {
        return None;
    }
    let at = beats
        .partition_point(|&b| b <= at_secs)
        .saturating_sub(1)
        .clamp(LOCAL_TEMPO_BEATS, beats.len() - 1);
    let span = beats[at] - beats[at - LOCAL_TEMPO_BEATS];
    #[allow(clippy::cast_precision_loss)]
    (span > 0.0).then(|| 60.0 * LOCAL_TEMPO_BEATS as f64 / span)
}

/// The best chain of beats through `odf` at about `period` frames
/// apart, as fractional frame positions, oldest first.
fn chain(odf: &[f32], period: f64) -> Option<Vec<f64>> {
    let n = odf.len();
    if period < 4.0 || (n as f64) < period * 8.0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let mean = odf.iter().map(|&v| f64::from(v)).sum::<f64>() / n as f64;
    #[allow(clippy::cast_precision_loss)]
    let var = odf
        .iter()
        .map(|&v| (f64::from(v) - mean).powi(2))
        .sum::<f64>()
        / n as f64;
    let sd = var.sqrt();
    if sd <= 0.0 {
        return None;
    }
    let strength = |i: usize| (f64::from(odf[i]) - mean) / sd;

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let (near, far) = (
        (period / 2.0).round() as usize,
        (period * 2.0).round() as usize,
    );
    let mut score = vec![0.0f64; n];
    let mut from = vec![usize::MAX; n];
    for t in 0..n {
        let mut best = (0.0f64, usize::MAX);
        if t >= near {
            let first = t.saturating_sub(far);
            for (k, &before) in score[first..=t - near].iter().enumerate() {
                let prev = first + k;
                #[allow(clippy::cast_precision_loss)]
                let gap = (t - prev) as f64;
                let s = before - TIGHTNESS * (gap / period).ln().powi(2);
                if s > best.0 {
                    best = (s, prev);
                }
            }
        }
        score[t] = strength(t) + best.0;
        from[t] = best.1;
    }

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let tail = n.saturating_sub(period.round() as usize);
    let mut at = (tail..n).max_by(|&a, &b| score[a].total_cmp(&score[b]))?;
    let mut frames = Vec::new();
    loop {
        frames.push(peak_within_frame(odf, at));
        if from[at] == usize::MAX {
            break;
        }
        at = from[at];
    }
    frames.reverse();
    Some(frames)
}

/// Frame `i`, moved by up to half a frame toward its stronger
/// neighbour: the parabola through the three onset values.
fn peak_within_frame(odf: &[f32], i: usize) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let at = i as f64;
    if i == 0 || i + 1 >= odf.len() {
        return at;
    }
    let (a, b, c) = (
        f64::from(odf[i - 1]),
        f64::from(odf[i]),
        f64::from(odf[i + 1]),
    );
    let denom = a - 2.0 * b + c;
    if denom >= -1e-12 {
        return at;
    }
    at + (0.5 * (a - c) / denom).clamp(-0.5, 0.5)
}

/// How far the followed beats wander against an even pulse: each
/// beat's distance from where its count puts it on the best-fitting
/// even line through all of them, smoothed over a couple of bars so a
/// swung or flammed hit does not count, as the spread between the 5th
/// and 95th percentile. A steady track reads a frame or so whatever
/// hit the chain rides; a band reads tens or hundreds of ms.
fn wander_secs(followed: &[f64]) -> f64 {
    let n = followed.len();
    if n < 16 {
        return 0.0;
    }
    #[allow(clippy::cast_precision_loss)]
    let (nf, mean_i) = (n as f64, (n as f64 - 1.0) / 2.0);
    let mean_t = followed.iter().sum::<f64>() / nf;
    let (mut num, mut den) = (0.0, 0.0);
    for (i, &t) in followed.iter().enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let di = i as f64 - mean_i;
        num += di * (t - mean_t);
        den += di * di;
    }
    let slope = num / den;
    #[allow(clippy::cast_precision_loss)]
    let off: Vec<f64> = followed
        .iter()
        .enumerate()
        .map(|(i, &t)| t - (mean_t + (i as f64 - mean_i) * slope))
        .collect();
    let mut smooth: Vec<f64> = off
        .windows(9)
        .map(|w| {
            let mut w = w.to_vec();
            w.sort_by(f64::total_cmp);
            w[4]
        })
        .collect();
    smooth.sort_by(f64::total_cmp);
    smooth[smooth.len() * 95 / 100] - smooth[smooth.len() * 5 / 100]
}

/// Whether `followed` beats the `even` grid by enough to replace it.
fn worth_following(odf: &[f32], odf_sr: f64, followed: &[f64], even: &[f64]) -> bool {
    let onset_at = |beats: &[f64]| -> f64 {
        let sum: f64 = beats
            .iter()
            .map(|&b| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let i = (b * odf_sr).round().max(0.0) as usize;
                (i.saturating_sub(1)..=i + 1)
                    .filter_map(|j| odf.get(j))
                    .fold(0.0f32, |m, &v| m.max(v))
            })
            .map(f64::from)
            .sum();
        #[allow(clippy::cast_precision_loss)]
        let n = beats.len().max(1) as f64;
        sum / n
    };
    let (wander, gain) = (
        wander_secs(followed),
        onset_at(followed) / onset_at(even).max(1e-12),
    );
    wander >= WANDER_SECS_TO_FOLLOW && gain >= FIT_GAIN_TO_FOLLOW
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::beats::uniform_beats;
    use crate::synthetic::click_track;

    const SR: u32 = 48_000;

    fn even_grid(bpm: f64, secs: f64) -> BeatGrid {
        let mut grid = BeatGrid::none();
        grid.bpm = bpm;
        grid.confidence = 1.0;
        grid.beats = uniform_beats(bpm, 0.0, secs);
        grid.beats_per_bar = 4;
        grid
    }

    /// A band that starts at 126 and ends at 132 — five percent over two
    /// minutes. No even grid holds it; the followed beats sit on the
    /// clicks it played.
    #[test]
    fn a_band_that_speeds_up_gets_a_line_on_every_beat() {
        let sr = f64::from(SR);
        let secs = 120.0;
        let mut samples = vec![0.0f32; (secs * sr) as usize];
        let mut played = Vec::new();
        let mut t = 0.5f64;
        while t < secs - 1.0 {
            played.push(t);
            let at = (t * sr) as usize;
            for (i, s) in samples[at..].iter_mut().take(2_400).enumerate() {
                *s += (-(i as f32) / 600.0).exp();
            }
            t += 60.0 / (126.0 + 6.0 * t / secs);
        }
        let followed = follow_grid(&samples, SR, 1, &even_grid(129.0, secs)).expect("followed");
        let on = played
            .iter()
            .filter(|&&p| followed.beats.iter().any(|b| (b - p).abs() < 0.015))
            .count();
        assert!(
            on * 100 >= played.len() * 95,
            "{on} of {} played beats have a line within 15 ms",
            played.len()
        );
        assert!(
            followed.beats.len() <= played.len() + 4,
            "{} lines for {} beats",
            followed.beats.len(),
            played.len()
        );
    }

    /// On a followed grid the tempo is the band's at the playhead: 100
    /// where it plays 100, 110 where it has sped up to 110.
    #[test]
    fn the_local_tempo_is_the_bands_at_the_playhead() {
        let mut beats = vec![0.0];
        for i in 0..32 {
            let bpm = if i < 16 { 100.0 } else { 110.0 };
            beats.push(beats[i] + 60.0 / bpm);
        }
        let early = local_bpm(&beats, beats[12]).expect("followed");
        let late = local_bpm(&beats, beats[30]).expect("followed");
        assert!((early - 100.0).abs() < 0.01, "{early}");
        assert!((late - 110.0).abs() < 0.01, "{late}");
        // Before two bars have gone by, the first two bars' tempo.
        assert!((local_bpm(&beats, 0.0).expect("followed") - 100.0).abs() < 0.01);
    }

    /// A tap is by the nearest of the band's beats, however far they have
    /// wandered, and before the first and after the last it counts on.
    #[test]
    fn a_tap_is_by_one_of_the_bands_beats() {
        let beats: Vec<f64> = (0..40)
            .map(|i| f64::from(i) * 0.7 + 0.002 * f64::from(i * i) + 1.0)
            .collect();
        for (i, &at) in beats.iter().enumerate() {
            for early in [-0.15, 0.0, 0.05, 0.2] {
                let tap = line_by_tap(&beats, at - early, false).expect("a line");
                assert_eq!(tap.line, i64::try_from(i).unwrap());
                assert!((tap.at_secs - at).abs() < 1e-9);
                assert!(!tap.is_between_lines());
            }
            let by_ear = line_by_tap(&beats, at - 0.030, true).expect("a line");
            assert!(by_ear.off_beats.abs() < 1e-9, "a hand is a little early");
        }
        let between = line_by_tap(&beats, (beats[8] + beats[9]) / 2.0, false).expect("a line");
        assert!(between.is_between_lines());
        let before = line_by_tap(&beats, beats[0] - 2.0 * (beats[1] - beats[0]), false);
        assert_eq!(before.expect("a line").line, -2);
        let after = line_by_tap(&beats, beats[39] + 3.0 * (beats[39] - beats[38]), false);
        assert_eq!(after.expect("a line").line, 42);
        assert_eq!(line_by_tap(&beats[..1], 1.0, false), None);
    }

    /// Lines on the off-beat go over to the beat.
    #[test]
    fn lines_half_a_beat_out_go_over() {
        let samples = click_track(120.0, 30.0, SR);
        let out: Vec<f64> = (0..58).map(|i| 0.25 + 0.5 * f64::from(i)).collect();
        for beat in half_a_beat_over(&samples, SR, 1, &out) {
            let off = (beat + 0.25).rem_euclid(0.5) - 0.25;
            assert!(off.abs() < 0.010, "{beat} is {off} s off its click");
        }
    }

    /// An even grid has no local tempo of its own.
    #[test]
    fn an_even_grid_has_one_tempo() {
        assert_eq!(local_bpm(&uniform_beats(174.0, 0.0, 60.0), 20.0), None);
        assert_eq!(local_bpm(&[0.0, 0.5, 1.0], 0.5), None);
    }

    /// A steady track keeps its even grid: nothing to follow.
    #[test]
    fn a_steady_track_keeps_its_even_grid() {
        let samples = click_track(174.0, 60.0, SR);
        assert!(follow_grid(&samples, SR, 1, &even_grid(174.0, 60.0)).is_none());
    }

    /// The DJ said this track follows its band: the tracker's own test
    /// is not asked, and a steady track gets lines where its clicks are.
    #[test]
    fn a_track_the_dj_says_follows_is_followed_whatever_the_test_says() {
        let samples = click_track(174.0, 60.0, SR);
        let grid = even_grid(174.0, 60.0);
        assert!(follow_grid(&samples, SR, 1, &grid).is_none());
        let followed = follow_grid_always(&samples, SR, 1, &grid).expect("followed");
        let period = 60.0 / 174.0;
        let off = followed
            .beats
            .windows(2)
            .map(|w| (w[1] - w[0] - period).abs())
            .fold(0.0, f64::max);
        assert!(off < 0.02, "a steady track's lines moved {off} s apart");
    }

    /// The 1 stays where the even grid had it.
    #[test]
    fn the_one_stays_on_the_even_grids_one() {
        let sr = f64::from(SR);
        let secs = 90.0;
        let mut samples = vec![0.0f32; (secs * sr) as usize];
        let mut t = 0.5f64;
        while t < secs - 1.0 {
            let at = (t * sr) as usize;
            for (i, s) in samples[at..].iter_mut().take(2_400).enumerate() {
                *s += (-(i as f32) / 600.0).exp();
            }
            t += 60.0 / (100.0 + 5.0 * t / secs);
        }
        let mut even = even_grid(102.5, secs);
        even.beats = uniform_beats(102.5, 0.5, secs);
        even.bar_phase = 2;
        let one = even.beats[2];
        let followed = follow_grid(&samples, SR, 1, &even).expect("followed");
        let got = followed.beats[usize::from(followed.bar_phase)];
        let bar = 4.0 * 60.0 / 102.5;
        let off = (got - one).rem_euclid(bar).min((one - got).rem_euclid(bar));
        assert!(off < 0.15, "the 1 moved {off:.3} s round the bar");
    }
}
