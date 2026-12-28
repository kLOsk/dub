//! A sample pressed onto a record of its own, for a Quick Scratch.
//!
//! A scratch DJ's battle record has the word on it over and over, one to a
//! turn, so it comes back under the needle with every turn and always at
//! the same place on the label. This makes that record: the sample from the
//! first frame, silence up to the next whole turn, and round again
//! ([`Track::repeating`]). A sample longer than a turn takes the turns it
//! needs. Nothing is cut off and nothing is squeezed to fit.
//!
//! The tone is the record's own way of changing it: slower and deeper, or
//! faster and higher, with the start staying where it is.

use crate::Track;

/// How far the tone goes either way, in semitones.
pub const TONE_RANGE: i32 = 12;

/// How much of a turn a sample may run over before it is given another one.
/// Eighteen milliseconds at 33⅓: the tail of a fade, against a whole turn of
/// silence.
const OVERHANG: f64 = 0.01;

/// The fade at the end of the sound, so a sample cut off mid-wave does not
/// click once a turn. As long as the deck's own at the end of a track.
const TAIL_SECS: f64 = 0.003;

/// How many turns of the record `secs` of sound take.
#[must_use]
pub fn turns_for(secs: f64, turn_secs: f64) -> u32 {
    if turn_secs.is_nan() || turn_secs <= 0.0 || !secs.is_finite() {
        return 1;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let turns = (secs / turn_secs - OVERHANG).ceil().clamp(1.0, 100_000.0) as u32;
    turns
}

/// `sample` as the record a Quick Scratch plays: `semitones` higher or
/// deeper, and with `every_turn` coming round again after as many whole
/// turns of `turn_secs` as it needs.
///
/// `None` for a sample that is empty or still decoding, or a turn of no
/// length. Allocates and reads the whole sample: not for the audio thread.
#[must_use]
pub fn press_sample(
    sample: &Track,
    turn_secs: f64,
    every_turn: bool,
    semitones: i32,
) -> Option<Track> {
    let channels = usize::from(sample.channels());
    let mut sound = retuned(sample, semitones)?;
    let rate = f64::from(sample.sample_rate());
    if !every_turn {
        return Track::from_interleaved(sound, sample.sample_rate(), sample.channels());
    }
    if !turn_secs.is_finite() || turn_secs * rate < 1.0 {
        return None;
    }
    #[allow(clippy::cast_precision_loss)]
    let secs = (sound.len() / channels) as f64 / rate;
    let turns = turns_for(secs, turn_secs);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let frames = (f64::from(turns) * turn_secs * rate).round() as usize;
    sound.truncate(frames * channels);
    fade_out(&mut sound, channels, rate);
    sound.resize(frames * channels, 0.0);
    Some(Track::from_interleaved(sound, sample.sample_rate(), sample.channels())?.repeating())
}

/// The sample's frames, played `semitones` higher or deeper.
fn retuned(sample: &Track, semitones: i32) -> Option<Vec<f32>> {
    let samples = sample.samples();
    let channels = usize::from(sample.channels());
    if samples.is_empty() {
        return None;
    }
    let semitones = semitones.clamp(-TONE_RANGE, TONE_RANGE);
    if semitones == 0 {
        return Some(samples.to_vec());
    }
    let step = (f64::from(semitones) / 12.0).exp2();
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let frames = ((samples.len() / channels) as f64 / step).floor() as usize;
    if frames == 0 {
        return None;
    }
    let mut out = Vec::with_capacity(frames * channels);
    for f in 0..frames {
        #[allow(clippy::cast_precision_loss)]
        let frame = sample.read_at(f as f64 * step, step);
        out.extend_from_slice(&frame[..channels]);
    }
    Some(out)
}

fn fade_out(sound: &mut [f32], channels: usize, rate: f64) {
    let frames = sound.len() / channels;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let tail = ((TAIL_SECS * rate) as usize).min(frames / 2);
    let from = (frames - tail) * channels;
    for (k, frame) in sound[from..].chunks_exact_mut(channels).enumerate() {
        #[allow(clippy::cast_precision_loss)]
        let left = 1.0 - (k + 1) as f32 / tail as f32;
        let gain = (left * std::f32::consts::FRAC_PI_2).sin().powi(2);
        for sample in frame {
            *sample *= gain;
        }
    }
}

#[cfg(test)]
#[allow(clippy::float_cmp, clippy::cast_precision_loss)]
mod tests {
    use super::*;

    const SR: u32 = 48_000;
    const TURN: f64 = 1.8;

    fn tone(secs: f64) -> Track {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let samples = (0..(secs * f64::from(SR)) as usize)
            .flat_map(|i| {
                let s = (i as f64 * 440.0 * std::f64::consts::TAU / f64::from(SR)).cos() as f32;
                [s * 0.5, s * 0.25]
            })
            .collect();
        Track::from_interleaved(samples, SR, 2).unwrap()
    }

    #[test]
    fn a_word_gets_one_turn_and_a_longer_one_the_turns_it_needs() {
        assert_eq!(turns_for(0.4, TURN), 1);
        assert_eq!(turns_for(1.8, TURN), 1);
        assert_eq!(turns_for(1.815, TURN), 1, "a fade's tail is not a turn");
        assert_eq!(turns_for(1.9, TURN), 2);
        assert_eq!(turns_for(3.6, TURN), 2);
        assert_eq!(turns_for(5.0, TURN), 3);
        assert_eq!(turns_for(0.0, TURN), 1);
        assert_eq!(turns_for(1.0, 0.0), 1);
    }

    #[test]
    fn the_record_is_whole_turns_long_and_comes_round_again() {
        for (secs, turns) in [(0.5, 1_usize), (2.5, 2), (4.0, 3)] {
            let sample = tone(secs);
            let record = press_sample(&sample, TURN, true, 0).unwrap();
            assert_eq!(record.frames(), turns * 86_400, "{secs} s");
            assert!(record.repeats());
            assert!(record.end_frame().is_infinite());
            let lap = record.frames() as f64;
            for at in [0.0, 1.0, 4_321.0, 12_000.5] {
                let here = record.read_at(at, 1.0);
                for far in [at + lap, at - lap, at + 40.0 * lap] {
                    let there = record.read_at(far, 1.0);
                    assert!(
                        (here[0] - there[0]).abs() < 1e-4 && (here[1] - there[1]).abs() < 1e-4,
                        "{secs} s: at {at} {here:?}, at {far} {there:?}"
                    );
                }
            }
        }
    }

    /// The word starts at the first frame, untouched, and ends in silence.
    #[test]
    fn the_start_is_the_samples_own_and_the_end_fades() {
        let sample = tone(0.5);
        let record = press_sample(&sample, TURN, true, 0).unwrap();
        for f in 0..20_000 {
            assert_eq!(record.frame(f), sample.frame(f));
        }
        let last = record.frame(sample.frames() - 1);
        assert!(last[0].abs() < 1e-6, "{last:?}");
        assert_eq!(record.frame(sample.frames() + 10), [0.0, 0.0]);
    }

    /// Over the join, both ways: nothing steps further than the sound does.
    #[test]
    fn a_sound_that_fills_the_turn_does_not_click_at_the_join() {
        let record = press_sample(&tone(3.0), 1.0, true, 0).unwrap();
        let lap = record.frames() as f64;
        for step in [1.0_f64, -1.0, 0.37, -2.4] {
            let mut pos = -100.0 * step;
            let mut before = record.read_at(pos, step)[0];
            let mut most = 0.0_f32;
            for _ in 0..200 {
                pos += step;
                let now = record.read_at(pos, step)[0];
                // The word's own start is a step and is meant to be there.
                if pos.abs() > 40.0 && (pos - lap).abs() > 40.0 {
                    most = most.max((now - before).abs());
                }
                before = now;
            }
            assert!(most < 0.08, "at {step}: {most}");
        }
    }

    #[test]
    fn deeper_is_longer_and_starts_at_the_same_place() {
        let sample = tone(0.5);
        let deep = press_sample(&sample, TURN, false, -12).unwrap();
        assert_eq!(deep.frames(), sample.frames() * 2);
        assert!(!deep.repeats());
        let high = press_sample(&sample, TURN, false, 12).unwrap();
        assert_eq!(high.frames(), sample.frames() / 2);
        // An octave down, frame 2n is what frame n was.
        for f in (100..2_000).step_by(97) {
            assert!((deep.frame(2 * f)[0] - sample.frame(f)[0]).abs() < 2e-3);
        }
        // A word that filled the turn runs into the next one, all of it.
        let long = press_sample(&tone(1.5), TURN, true, -12).unwrap();
        assert_eq!(long.frames(), 2 * 86_400);
        // Out of range is the end of the range.
        let far = press_sample(&sample, TURN, false, -40).unwrap();
        assert_eq!(far.frames(), deep.frames());
    }

    #[test]
    fn a_turn_at_45_is_shorter() {
        let record = press_sample(&tone(0.5), 1.8 / 1.35, true, 0).unwrap();
        assert_eq!(record.frames(), 64_000);
    }

    #[test]
    fn a_mono_sample_stays_mono() {
        let mono = Track::from_interleaved(vec![0.5; 4_800], SR, 1).unwrap();
        let record = press_sample(&mono, TURN, true, 0).unwrap();
        assert_eq!((record.channels(), record.frames()), (1, 86_400));
        assert_eq!(record.read_at(86_400.0 + 10.0, 1.0), [0.5, 0.5]);
    }

    #[test]
    fn a_turn_of_no_length_is_no_record() {
        assert!(press_sample(&tone(0.1), 0.0, true, 0).is_none());
        assert!(press_sample(&tone(0.1), f64::NAN, true, 0).is_none());
    }
}
