//! How loud a stretch of music is, for the colours of the waveform.
//!
//! The strip's colours come from fixed thresholds on each band's loudness,
//! so they used to depend on how loud a record was mastered: the same song
//! 12 dB quieter changed colour on about 40 % of its strip, and old quiet
//! records went grey (measured on 24 songs, 2026-12-27). [`colour_gain`]
//! says how much to turn the music up, for the colours only, before those
//! thresholds are asked. The height of the strip is never touched: it shows
//! the file as it is.

use crate::PeakChunk;

/// The programme level the strip's colour thresholds are right for, in dBFS
/// of the mono mix. About the middle of a DJ's library (median −12.4 over
/// 883 songs), so a typical song looks the way it did.
const REFERENCE_DB: f64 = -12.5;

/// Length of one measured block, in seconds.
const BLOCK_SECS: f64 = 0.4;

/// Blocks below this mean square (−70 dBFS) are silence, not music.
const SILENCE: f64 = 1e-7;

/// Blocks this far under the average (−10 dB) are breaks and fades: they
/// say little about how loud the song is.
const RELATIVE_GATE: f64 = 0.1;

/// The most the colours are turned down (−12 dB) and up (+24 dB). Past
/// that a source is noise, or so quiet that its colours would be noise.
const GAIN_RANGE: (f64, f64) = (0.25, 16.0);

/// The linear gain that brings `chunks` to the level the colours are tuned
/// for, or `None` where there is no music to judge by.
///
/// The level is a gated mean square, as programme loudness is measured:
/// 0.4 s blocks, silence left out, then everything 10 dB under the average.
/// A sample shorter than one block is judged as a whole.
#[must_use]
pub fn colour_gain(
    chunks: &[PeakChunk],
    sample_rate: u32,
    samples_per_chunk: usize,
) -> Option<f32> {
    if sample_rate == 0 || samples_per_chunk == 0 || chunks.is_empty() {
        return None;
    }
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let per_block =
        ((BLOCK_SECS * f64::from(sample_rate) / samples_per_chunk as f64) as usize).max(1);
    let per_block = per_block.min(chunks.len());
    let blocks = || {
        chunks
            .chunks_exact(per_block)
            .map(mean_square)
            .filter(|ms| ms.is_finite() && *ms > SILENCE)
    };
    let gate = mean(blocks())? * RELATIVE_GATE;
    let level = mean(blocks().filter(|ms| *ms > gate))?;
    let gain = 10f64.powf((REFERENCE_DB - 10.0 * level.log10()) / 20.0);
    #[allow(clippy::cast_possible_truncation)]
    Some(gain.clamp(GAIN_RANGE.0, GAIN_RANGE.1) as f32)
}

fn mean_square(block: &[PeakChunk]) -> f64 {
    #[allow(clippy::cast_precision_loss)]
    let n = block.len() as f64;
    block.iter().map(|c| f64::from(c.rms).powi(2)).sum::<f64>() / n
}

fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, n) = values.fold((0.0, 0u32), |(s, n), v| (s + v, n + 1));
    (n > 0).then(|| sum / f64::from(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: u32 = 44_100;

    fn music(rms: f32, secs: f32) -> Vec<PeakChunk> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let n = (secs * 44_100.0 / 64.0) as usize;
        vec![
            PeakChunk {
                min: -rms * 1.4,
                max: rms * 1.4,
                rms,
            };
            n
        ]
    }

    #[test]
    fn a_quieter_master_is_turned_up_by_what_it_lacks() {
        let loud = colour_gain(&music(0.25, 20.0), SR, 64).expect("music");
        let quiet = colour_gain(&music(0.25 / 4.0, 20.0), SR, 64).expect("music");
        assert!((quiet / loud - 4.0).abs() < 1e-3, "{quiet} against {loud}");
    }

    #[test]
    fn a_song_at_the_reference_is_left_alone() {
        #[allow(clippy::cast_possible_truncation)]
        let rms = 10f64.powf(REFERENCE_DB / 20.0) as f32;
        let gain = colour_gain(&music(rms, 20.0), SR, 64).expect("music");
        assert!((gain - 1.0).abs() < 1e-3, "{gain}");
    }

    #[test]
    fn silence_and_a_quiet_break_do_not_count() {
        let song = music(0.2, 30.0);
        let mut padded = music(0.0, 20.0);
        padded.extend(music(0.02, 10.0));
        padded.extend(&song);
        let a = colour_gain(&song, SR, 64).expect("music");
        let b = colour_gain(&padded, SR, 64).expect("music");
        assert!((a - b).abs() < 0.02 * a, "{a} against {b}");
    }

    #[test]
    fn a_short_sample_is_judged_as_a_whole() {
        assert!(colour_gain(&music(0.2, 0.1), SR, 64).is_some());
    }

    #[test]
    fn nothing_to_hear_gives_no_answer() {
        assert_eq!(colour_gain(&[], SR, 64), None);
        assert_eq!(colour_gain(&music(0.0, 5.0), SR, 64), None);
        assert_eq!(colour_gain(&music(0.2, 5.0), 0, 64), None);
    }

    #[test]
    fn the_gain_stays_in_range() {
        assert_eq!(colour_gain(&music(0.0005, 5.0), SR, 64), Some(16.0));
        let hot = colour_gain(&music(1.0, 5.0), SR, 64).expect("music");
        assert!(hot >= 0.25);
    }
}
