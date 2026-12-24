//! Interleaved `f32` → 24-bit FLAC file encoding via `flacenc` (pure Rust).

use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use flacenc::bitsink::ByteSink;
use flacenc::component::BitRepr;
use flacenc::error::Verify;
use flacenc::source::MemSource;

use crate::error::EncodeError;

/// Full scale for 24-bit signed audio (2^23); `i24::MAX` is one step below.
const SCALE_24BIT: f32 = 8_388_608.0;
const MAX_24BIT: f32 = 8_388_607.0;

/// Encode interleaved `f32` samples to a 24-bit FLAC file at `out_path`.
///
/// `interleaved` is LRLR… for stereo (`channels == 2`) or a plain sample
/// sequence for mono (`channels == 1`); its length must be a multiple of the
/// channel count. Samples are expected in `[-1.0, 1.0]`; values outside that
/// range are clamped to full scale, never wrapped.
///
/// The file is read back with the decoder the decks use and compared sample
/// for sample before this returns: `Ok` means the audio is on disk. A rip
/// deletes its recording on the strength of that. A file that does not read
/// back whole is removed.
///
/// # Errors
///
/// [`EncodeError::InvalidInput`] for an unsupported channel count (0 or > 2),
/// zero sample rate, an empty buffer, or a non-frame-aligned buffer — all
/// checked before anything touches the filesystem. [`EncodeError::Encode`] if
/// the FLAC encoder rejects the stream, [`EncodeError::Io`] if writing the
/// output file fails, [`EncodeError::ReadBack`] if what was written does not
/// decode to the samples that went in.
pub fn encode_flac_24bit(
    interleaved: &[f32],
    sample_rate: u32,
    channels: u8,
    out_path: &Path,
) -> Result<(), EncodeError> {
    if channels == 0 || channels > 2 {
        return Err(EncodeError::InvalidInput(format!(
            "unsupported channel count {channels} (mono or stereo only)"
        )));
    }
    if sample_rate == 0 {
        return Err(EncodeError::InvalidInput(
            "sample rate must be non-zero".to_owned(),
        ));
    }
    if interleaved.is_empty() {
        return Err(EncodeError::InvalidInput("no samples to encode".to_owned()));
    }
    if !interleaved.len().is_multiple_of(usize::from(channels)) {
        return Err(EncodeError::InvalidInput(format!(
            "sample count {} is not a multiple of channel count {channels}",
            interleaved.len()
        )));
    }

    // No dither: 24-bit quantization noise sits near -144 dBFS, ~90 dB below
    // vinyl surface noise (roughly -50..-70 dBFS), so dither would only shape
    // noise the medium already buries. Round-to-nearest is enough.
    let quantized: Vec<i32> = interleaved
        .iter()
        .map(|&s| {
            // Clamp after scaling so hot input (>= 1.0) saturates at i24::MAX
            // instead of wrapping. The cast is lossless: the clamped range
            // fits i32 exactly (and non-finite input degrades to 0/full scale
            // via Rust's saturating float casts).
            (s * SCALE_24BIT).round().clamp(-SCALE_24BIT, MAX_24BIT) as i32
        })
        .collect();

    let mut config = flacenc::config::Encoder::default();
    // flacenc 0.5.1 counts the bits of a loud block in 28 bits, overflows,
    // and keeps the fixed predictor's coding on the strength of the wrong
    // count: frames several times larger than their own samples, which Dub
    // then skipped and Apple's decoder refused. The other predictor's real
    // size is compared with the plain samples before it is kept, so without
    // the fixed one no block can come out larger than plain. It costs
    // nothing: on three record sides the files are the same size as with
    // the count repaired.
    config.subframe_coding.use_fixed = false;
    let config = config
        .into_verified()
        .map_err(|(_, e)| EncodeError::Encode(format!("encoder config rejected: {e}")))?;
    // u32 → usize is a widening cast on every target we build for.
    let source =
        MemSource::from_samples(&quantized, usize::from(channels), 24, sample_rate as usize);
    let mut stream = flacenc::encode_with_fixed_block_size(&config, source, config.block_size)
        .map_err(|e| EncodeError::Encode(e.to_string()))?;

    // flacenc shrinks StreamInfo's min_block_size to the short final frame,
    // which makes decoders (symphonia included) classify the stream as
    // variable-blocksize and then reject its frame-numbered headers — the
    // file becomes undecodable by the app. The FLAC spec exempts the last
    // frame from the fixed block size, so force min == max like libFLAC does.
    stream
        .stream_info_mut()
        .set_block_sizes(config.block_size, config.block_size)
        .map_err(|e| EncodeError::Encode(format!("stream info rejected: {e}")))?;

    let mut sink = ByteSink::new();
    stream
        .write(&mut sink)
        .map_err(|e| EncodeError::Encode(e.to_string()))?;
    std::fs::write(out_path, sink.as_slice())?;
    if let Err(e) = read_back(out_path, &quantized) {
        // Best effort: the error that matters is the one being returned.
        let _ = std::fs::remove_file(out_path);
        return Err(e);
    }
    Ok(())
}

/// Decode `path` and compare it with the 24-bit samples it was made from.
fn read_back(path: &Path, expected: &[i32]) -> Result<(), EncodeError> {
    let failed = |what: String| EncodeError::ReadBack(what);
    let source = MediaSourceStream::new(Box::new(std::fs::File::open(path)?), Default::default());
    let mut format = symphonia::default::get_probe()
        .format(
            &Hint::new(),
            source,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|e| failed(e.to_string()))?
        .format;
    let track = format
        .default_track()
        .ok_or_else(|| failed("no audio in the file".to_owned()))?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .map_err(|e| failed(e.to_string()))?;

    let mut at = 0usize;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) if packet.track_id() == track_id => packet,
            Ok(_) => continue,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(e) => return Err(failed(format!("after {at} samples: {e}"))),
        };
        let decoded = decoder
            .decode(&packet)
            .map_err(|e| failed(format!("after {at} samples: {e}")))?;
        let mut block = SampleBuffer::<i32>::new(decoded.capacity() as u64, *decoded.spec());
        block.copy_interleaved_ref(decoded);
        let block = block.samples();
        // The decoder hands 24-bit samples out at the top of 32.
        let same = expected
            .get(at..at + block.len())
            .is_some_and(|want| want.iter().zip(block).all(|(w, got)| *w == got >> 8));
        if !same {
            return Err(failed(format!("the audio differs after {at} samples")));
        }
        at += block.len();
    }
    if at == expected.len() {
        Ok(())
    } else {
        Err(failed(format!(
            "{at} of {} samples came back",
            expected.len()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The check a rip's recording is deleted on: right samples pass, and
    /// one wrong or one missing does not.
    #[test]
    fn a_file_is_only_good_if_every_sample_comes_back() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("check.flac");
        #[allow(clippy::cast_precision_loss)]
        let input: Vec<f32> = (0..20_000).map(|n| (n as f32 * 0.05).sin() * 0.5).collect();
        encode_flac_24bit(&input, 48_000, 2, &path).expect("encode");

        #[allow(clippy::cast_possible_truncation)]
        let mut want: Vec<i32> = input
            .iter()
            .map(|s| (s * SCALE_24BIT).round() as i32)
            .collect();
        read_back(&path, &want).expect("reads back whole");

        want[12_345] += 1;
        assert!(matches!(
            read_back(&path, &want),
            Err(EncodeError::ReadBack(_))
        ));
        want[12_345] -= 1;
        want.push(0);
        assert!(matches!(
            read_back(&path, &want),
            Err(EncodeError::ReadBack(_))
        ));
    }

    /// Cut short, a file must not pass for a shorter one.
    #[test]
    fn a_truncated_file_does_not_pass() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("cut.flac");
        #[allow(clippy::cast_precision_loss)]
        let input: Vec<f32> = (0..60_000).map(|n| (n as f32 * 0.05).sin() * 0.5).collect();
        encode_flac_24bit(&input, 48_000, 2, &path).expect("encode");
        let whole = std::fs::read(&path).expect("read");
        std::fs::write(&path, &whole[..whole.len() / 2]).expect("cut");
        #[allow(clippy::cast_possible_truncation)]
        let want: Vec<i32> = input
            .iter()
            .map(|s| (s * SCALE_24BIT).round() as i32)
            .collect();
        assert!(read_back(&path, &want).is_err());
    }
}
