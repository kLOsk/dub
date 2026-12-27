//! A stretch of a loaded track as audio of its own: what the sample cutter
//! puts on a pad.

use crate::Track;

/// The start fades in over this much, so a cut through the middle of a
/// sound does not click. Short enough to leave the front of a kick alone.
const FADE_IN_SECS: f64 = 0.001;

/// The end has no front to protect, and a tail cut off is heard more.
const FADE_OUT_SECS: f64 = 0.005;

/// The audio between `in_secs` and `out_secs`, interleaved in the track's
/// own channels at its own rate, with both edges faded. The stretch is held
/// inside the track, and inside what has been decoded of it so far.
///
/// `None` when nothing is left: an empty, backward or non-finite stretch,
/// or one past the end.
#[must_use]
pub fn cut_piece(track: &Track, in_secs: f64, out_secs: f64) -> Option<Vec<f32>> {
    if !in_secs.is_finite() || !out_secs.is_finite() {
        return None;
    }
    let rate = f64::from(track.sample_rate());
    let there = track.decoded_frames().min(track.frames());
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let frame_at = |secs: f64| (secs * rate).round().clamp(0.0, there as f64) as usize;
    let (from, to) = (frame_at(in_secs), frame_at(out_secs));
    if to <= from {
        return None;
    }

    let channels = usize::from(track.channels());
    let frames = to - from;
    let mut piece = Vec::with_capacity(frames * channels);
    for index in from..to {
        let frame = track.frame(index);
        piece.extend_from_slice(&frame[..channels.min(2)]);
    }
    fade(&mut piece, channels, rate);
    Some(piece)
}

fn fade(piece: &mut [f32], channels: usize, rate: f64) {
    let frames = piece.len() / channels;
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let length = |secs: f64| ((secs * rate) as usize).clamp(1, (frames / 2).max(1));
    let (rise, fall) = (length(FADE_IN_SECS), length(FADE_OUT_SECS));
    #[allow(clippy::cast_precision_loss)]
    let gain = |at: usize, over: usize| at as f32 / over as f32;
    for (at, frame) in piece.chunks_exact_mut(channels).take(rise).enumerate() {
        for s in frame {
            *s *= gain(at, rise);
        }
    }
    for (at, frame) in piece
        .chunks_exact_mut(channels)
        .rev()
        .take(fall)
        .enumerate()
    {
        for s in frame {
            *s *= gain(at, fall);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    const RATE: u32 = 48_000;

    /// Every frame says which it is: the left counts up, the right down.
    fn counted(frames: usize) -> Track {
        #[allow(clippy::cast_precision_loss)]
        let samples = (0..frames)
            .flat_map(|i| [i as f32 + 1.0, -(i as f32) - 1.0])
            .collect();
        Track::from_interleaved(samples, RATE, 2).unwrap()
    }

    #[test]
    fn a_piece_is_the_track_between_its_edges() {
        let track = counted(RATE as usize);
        let piece = cut_piece(&track, 0.25, 0.75).unwrap();
        assert_eq!(piece.len(), RATE as usize, "half a second, two channels");
        let middle = piece.len() / 4 * 2;
        let source = track.frame(12_000 + middle / 2);
        assert!((piece[middle] - source[0]).abs() < f32::EPSILON);
        assert!((piece[middle + 1] - source[1]).abs() < f32::EPSILON);
    }

    #[test]
    fn both_edges_come_out_of_silence_and_a_hit_keeps_its_front() {
        let track = Track::from_interleaved(vec![1.0; 48_000], RATE, 1).unwrap();
        let piece = cut_piece(&track, 0.1, 0.5).unwrap();
        assert!(piece[0].abs() < 1e-6 && piece[piece.len() - 1].abs() < 1e-6);
        assert!(
            (piece[48] - 1.0).abs() < f32::EPSILON,
            "whole after a millisecond"
        );
        assert!((piece[piece.len() - 241] - 1.0).abs() < f32::EPSILON);
    }

    #[test]
    fn a_mono_track_gives_a_mono_piece() {
        let track = Track::from_interleaved(vec![0.5; 4_800], RATE, 1).unwrap();
        assert_eq!(cut_piece(&track, 0.0, 0.05).unwrap().len(), 2_400);
    }

    #[test]
    fn nothing_there_is_no_piece() {
        let track = counted(4_800);
        for (from, to) in [
            (0.05, 0.05),
            (0.06, 0.02),
            (3.0, 4.0),
            (f64::NAN, 1.0),
            (0.0, f64::INFINITY),
        ] {
            assert!(cut_piece(&track, from, to).is_none(), "{from}..{to}");
        }
    }

    proptest! {
        #[test]
        fn a_piece_never_reaches_past_the_track(from in -1.0f64..2.0, length in -0.5f64..2.0) {
            let track = counted(4_800);
            if let Some(piece) = cut_piece(&track, from, from + length) {
                prop_assert!(!piece.is_empty() && piece.len() <= 9_600);
                prop_assert_eq!(piece.len() % 2, 0);
                prop_assert!(piece.iter().all(|s| s.is_finite()));
            }
        }
    }
}
