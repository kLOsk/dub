//! In-memory track buffer.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{Decoder, DecoderOptions, CODEC_TYPE_MP3, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, FormatReader};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::{MetadataOptions, MetadataRevision, StandardTagKey, Tag};
use symphonia::core::probe::{Hint, ProbeResult};

use crate::resident::{Budget, Resident};

/// Errors that can occur while loading a track.
#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    /// The file could not be opened.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),

    /// The file is in a format symphonia could not probe.
    #[error("unsupported or corrupt format: {0}")]
    Format(String),

    /// The file contained no audio tracks.
    #[error("file contains no audio tracks")]
    NoAudioTrack,

    /// Decoding produced an unexpected channel layout (zero or > 2 channels).
    #[error("unsupported channel layout: {0} channels")]
    UnsupportedChannels(u8),

    /// Decoding produced no usable samples.
    #[error("decode produced no samples")]
    Empty,
}

impl From<SymphoniaError> for LoadError {
    fn from(e: SymphoniaError) -> Self {
        Self::Format(e.to_string())
    }
}

/// Interleaved sample storage — either a plain one-shot buffer or a
/// streaming decode-ahead buffer behind a watermark.
///
/// The `Streaming` variant is fully allocated up front; a monotonic
/// `decoded` watermark (in interleaved samples) publishes how much of
/// it holds real audio. Samples are stored as `f32` **bit patterns in
/// `AtomicU32`s** so the writer (the decode thread driving
/// [`StreamingLoad`]) and concurrent readers are race-free in safe
/// Rust. Relaxed
/// per-element loads/stores compile to plain moves on every target we
/// ship; the watermark's Release/Acquire pair is what orders them.
///
/// `total` is the number of interleaved samples the track claims to
/// contain: the container-declared length at allocation, corrected
/// when the decode finishes or aborts, and before that if more comes
/// out of the file than it declared. Duration and
/// end-of-track semantics key off `total`; audible reads key off
/// `decoded`, so a playhead past the watermark renders silence
/// rather than not-yet-decoded data ([`Track::frame`]'s existing
/// out-of-range contract).
///
/// Tracks decoded in one shot ([`Track::load_from_path`],
/// [`Track::from_interleaved`]) use `Complete` and none of this
/// machinery is observable.
enum SampleStore {
    /// One-shot decode — plain contiguous storage, zero overhead,
    /// borrowable via [`Track::samples`].
    Complete(Box<[f32]>),
    /// Streaming decode-ahead. Not borrowable as `&[f32]`; read via
    /// [`Track::frame`] or copy out via [`Track::samples_to_vec`].
    Streaming(StreamingStore),
}

struct StreamingStore {
    /// `f32` bit patterns.
    buf: Box<[AtomicU32]>,
    /// Interleaved samples visible to readers. Monotonic;
    /// Release-published by the writer, Acquire-read by readers.
    decoded: AtomicUsize,
    /// Interleaved samples the track claims to contain
    /// (`<= buf.len()`). Corrected at decode completion, and raised
    /// before it by a file that runs past what it declared.
    total: AtomicUsize,
    /// No more is coming.
    closed: AtomicBool,
}

/// A track's samples, and what keeps them in memory while they are on a
/// deck. In this order: the hold goes before the buffer does.
struct Store {
    resident: OnceLock<Option<Resident>>,
    samples: SampleStore,
}

impl std::ops::Deref for Store {
    type Target = SampleStore;

    fn deref(&self) -> &SampleStore {
        &self.samples
    }
}

impl From<SampleStore> for Store {
    fn from(samples: SampleStore) -> Self {
        Self {
            resident: OnceLock::new(),
            samples,
        }
    }
}

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Store")
            .field("resident", &matches!(self.resident.get(), Some(Some(_))))
            .field("samples", &self.samples)
            .finish()
    }
}

impl std::fmt::Debug for SampleStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Complete(buf) => f
                .debug_struct("SampleStore::Complete")
                .field("len", &buf.len())
                .finish(),
            Self::Streaming(s) => f
                .debug_struct("SampleStore::Streaming")
                .field("capacity", &s.buf.len())
                .field("decoded", &s.decoded.load(Ordering::Acquire))
                .field("total", &s.total.load(Ordering::Acquire))
                .finish(),
        }
    }
}

impl SampleStore {
    /// Zero-filled streaming store awaiting a decode. `total` starts
    /// at the container-declared length and is corrected by
    /// [`Self::finalize`]; `spare` is room for a file that is longer.
    fn preallocated(declared: usize, spare: usize) -> Self {
        let buf: Box<[AtomicU32]> = (0..declared + spare).map(|_| AtomicU32::new(0)).collect();
        Self::Streaming(StreamingStore {
            buf,
            decoded: AtomicUsize::new(0),
            total: AtomicUsize::new(declared),
            closed: AtomicBool::new(false),
        })
    }

    /// Whether everything the track will ever hold can be read.
    fn is_closed(&self) -> bool {
        match self {
            Self::Complete(_) => true,
            Self::Streaming(s) => {
                s.closed.load(Ordering::Acquire) || s.decoded.load(Ordering::Acquire) == s.buf.len()
            }
        }
    }

    /// Interleaved samples visible to readers.
    fn decoded_len(&self) -> usize {
        match self {
            Self::Complete(buf) => buf.len(),
            Self::Streaming(s) => s.decoded.load(Ordering::Acquire),
        }
    }

    /// Interleaved samples the track claims to contain.
    fn total_len(&self) -> usize {
        match self {
            Self::Complete(buf) => buf.len(),
            Self::Streaming(s) => s.total.load(Ordering::Acquire),
        }
    }

    /// Read one interleaved sample. Callers bound `i` by
    /// [`Self::decoded_len`] first.
    fn sample(&self, i: usize) -> f32 {
        match self {
            Self::Complete(buf) => buf[i],
            Self::Streaming(s) => f32::from_bits(s.buf[i].load(Ordering::Relaxed)),
        }
    }

    /// Writer-side append (streaming stores only). Returns how many
    /// samples were accepted — clamped at capacity, so a container
    /// that under-declared its length gets the excess dropped and
    /// counted by the caller.
    fn append(&self, chunk: &[f32]) -> usize {
        let Self::Streaming(s) = self else {
            return 0;
        };
        let start = s.decoded.load(Ordering::Relaxed);
        let room = s.buf.len().saturating_sub(start);
        let n = chunk.len().min(room);
        for (i, &v) in chunk[..n].iter().enumerate() {
            s.buf[start + i].store(v.to_bits(), Ordering::Relaxed);
        }
        s.total.fetch_max(start + n, Ordering::AcqRel);
        s.decoded.store(start + n, Ordering::Release);
        n
    }

    /// Close a streaming store: clamp `total` down to what actually
    /// decoded. Called on decode completion *and* on mid-file decode
    /// failure, so `is_fully_decoded` observers always unblock.
    fn finalize(&self) {
        if let Self::Streaming(s) = self {
            let decoded = s.decoded.load(Ordering::Acquire);
            s.total.fetch_min(decoded, Ordering::AcqRel);
            s.closed.store(true, Ordering::Release);
        }
    }
}

/// An in-memory audio track.
///
/// Audio is stored interleaved (`L, R, L, R, …` for stereo, `M, M, …` for mono),
/// 32-bit float, in the file's original sample rate. Resampling to engine SR
/// happens at the engine boundary if needed (PRD §4.4).
///
/// Tracks are immutable after construction; the engine accesses them via
/// `Arc<Track>` so multiple decks can hold the same track without copies.
/// (A streaming load fills the pre-allocated sample buffer behind a
/// watermark — see [`SampleStore`] — but the reader-visible contract is
/// unchanged: what you can read never mutates.)
///
/// ## Metadata
///
/// Tempo lives here as an optional field, filled in by callers that have
/// run BPM analysis. `dub-io` deliberately does *not* depend on
/// `dub-bpm` — that would force every audio-loading site to pay the
/// analysis cost up-front. Instead, a typical pipeline is:
///
/// ```ignore
/// let track = Track::load_from_path(p)?;
/// let est = dub_bpm::analyze_bpm(track.samples(), track.sample_rate(), track.channels())?;
/// let track = track.with_bpm(Some(est.bpm));
/// ```
///
/// See PRD §5.3 (M7.5 / library import).
#[derive(Debug, Clone)]
pub struct Track {
    store: Arc<Store>,
    sample_rate: u32,
    channels: u8,
    bpm: Option<f64>,
    metadata: TrackMetadata,
    repeats: bool,
}

/// Lightweight metadata-only snapshot of an audio file. Returned by
/// [`read_metadata`] for library browsing where decoding the whole
/// file would be wasteful, and exposed on every fully loaded
/// [`Track`] via the `title()` / `artist()` / `album()` accessors plus
/// the [`Track::extended_metadata`] surface for the larger field set.
///
/// Field-naming follows the [`StandardTagKey`] enum and maps onto the
/// columns in the `track_metadata_source` table documented in
/// `docs/spec/LIBRARY-SCHEMA.md`. The dub-library M11c importer is the
/// primary consumer of the extended fields.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrackMetadata {
    /// Track title (`TIT2` ID3 / `TITLE` Vorbis / `©nam` MP4).
    pub title: Option<String>,
    /// Track artist (`TPE1` ID3 / `ARTIST` Vorbis / `©ART` MP4).
    pub artist: Option<String>,
    /// Album (`TALB` / `ALBUM` / `©alb`).
    pub album: Option<String>,
    /// Genre (`TCON` ID3 / `GENRE` Vorbis / `©gen` MP4).
    pub genre: Option<String>,
    /// Free-text comment (`COMM` ID3 / `COMMENT` Vorbis / `©cmt` MP4).
    /// Some apps (Mixed In Key) write structured data here; the
    /// importer stores the verbatim text.
    pub comment: Option<String>,
    /// Composer (`TCOM` ID3 / `COMPOSER` Vorbis / `©wrt` MP4).
    pub composer: Option<String>,
    /// Year (`TYER` ID3 / `DATE` Vorbis / `©day` MP4). Parsed to an
    /// `i32` from whatever ISO-style string the container carries
    /// (typical forms: `"1996"`, `"1996-04-23"`); `None` on parse
    /// failure rather than a partial value.
    pub year: Option<i32>,
    /// Track number (`TRCK` ID3 / `TRACKNUMBER` Vorbis / `trkn` MP4).
    /// Tag-side strings of the form `"3/12"` keep only the lead
    /// component.
    pub track_number: Option<i32>,
    /// BPM as reported by the file's tag (`TBPM` ID3 / `BPM` Vorbis /
    /// `tmpo` MP4). Stored alongside Dub's own measured grid in
    /// `track_beatgrids(source='id3')` per PRD §8.3.
    pub bpm: Option<f64>,
    /// Musical key in whatever notation the source uses (`TKEY`
    /// ID3 / `INITIALKEY` Vorbis). Browser normalises for display.
    pub key: Option<String>,
    /// Track-gain in dB from a `ReplayGain` frame (`RVA2` /
    /// `REPLAYGAIN_TRACK_GAIN`). The importer stores it but does
    /// not apply it (PRD §8.4: "Measured, not applied" in v1).
    pub gain_db: Option<f64>,
}

impl TrackMetadata {
    /// `true` when no field carries any tag text.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.artist.is_none()
            && self.album.is_none()
            && self.genre.is_none()
            && self.comment.is_none()
            && self.composer.is_none()
            && self.year.is_none()
            && self.track_number.is_none()
            && self.bpm.is_none()
            && self.key.is_none()
            && self.gain_db.is_none()
    }
}

/// Read tag metadata from an audio file *without* decoding samples.
///
/// Uses symphonia's probe to locate the metadata revision attached to
/// the container (`ID3v2` for MP3, MP4 atoms for AAC / ALAC, Vorbis
/// comments for FLAC / OGG, RIFF INFO for WAV). Cheap: opens the file,
/// reads the metadata block, closes the file.
///
/// Returns [`TrackMetadata::default`] when the file has no recognised
/// tags. Returns [`LoadError::Io`] / [`LoadError::Format`] for the
/// same cases [`Track::load_from_path`] would.
///
/// Intended for library browsing — the file-browser populates each
/// row's title / artist columns by calling this function lazily and
/// caching by URL.
///
/// # Errors
///
/// * [`LoadError::Io`] when the file can't be opened.
/// * [`LoadError::Format`] when symphonia can't probe the file's
///   container.
pub fn read_metadata(path: impl AsRef<Path>) -> Result<TrackMetadata, LoadError> {
    let path = path.as_ref();
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe().format(
        &hint,
        mss,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    )?;
    Ok(extract_metadata(probed))
}

fn extract_metadata(mut probed: ProbeResult) -> TrackMetadata {
    let mut out = TrackMetadata::default();
    // Container-level metadata (ID3 in MP3, MP4 atoms in m4a, RIFF
    // INFO in WAV). `metadata.get()` is consumed via `current()`;
    // we walk the most recent revision.
    if let Some(meta) = probed.metadata.get().as_ref().and_then(|m| m.current()) {
        merge_metadata(&mut out, meta);
    }
    // Format-level metadata (Vorbis comments for OGG/FLAC, some
    // MP4 atoms). Symphonia keeps these on the format reader.
    if let Some(meta) = probed.format.metadata().current() {
        merge_metadata(&mut out, meta);
    }
    out
}

fn merge_metadata(out: &mut TrackMetadata, revision: &MetadataRevision) {
    for tag in revision.tags() {
        copy_tag(out, tag);
    }
}

/// Whether a raw tag name is the file's musical-key field. Symphonia
/// 0.5.5 has no `StandardTagKey` for it, so the ID3 `TKEY` frame
/// (v2.2 `TKE` arrives already mapped), the Vorbis `INITIALKEY`
/// comment and the iTunes freeform `com.apple.iTunes:initialkey`
/// atom all come through with `std_key == None` and are matched by
/// name. `KEY` is what a few Vorbis taggers write instead.
fn is_initial_key_tag(raw_key: &str) -> bool {
    let upper = raw_key.to_ascii_uppercase();
    upper == "TKEY" || upper == "INITIALKEY" || upper == "KEY" || upper.ends_with(":INITIALKEY")
}

fn copy_tag(out: &mut TrackMetadata, tag: &Tag) {
    let value = tag.value.to_string();
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return;
    }
    let owned = trimmed.to_string();
    let Some(key) = tag.std_key else {
        if out.key.is_none() && is_initial_key_tag(&tag.key) {
            out.key = Some(owned);
        }
        return;
    };
    match key {
        StandardTagKey::TrackTitle if out.title.is_none() => out.title = Some(owned),
        // `Artist` (TPE1 / TPE2-when-only-TPE2 is present in some
        // libraries) takes precedence over `AlbumArtist` (TPE2)
        // — the second arm only fills the slot when the first
        // didn't.
        StandardTagKey::Artist | StandardTagKey::AlbumArtist if out.artist.is_none() => {
            out.artist = Some(owned);
        }
        StandardTagKey::Album if out.album.is_none() => out.album = Some(owned),
        StandardTagKey::Genre if out.genre.is_none() => out.genre = Some(owned),
        StandardTagKey::Comment if out.comment.is_none() => out.comment = Some(owned),
        StandardTagKey::Composer if out.composer.is_none() => out.composer = Some(owned),
        StandardTagKey::Date if out.year.is_none() => {
            // The Date tag may carry a full ISO string ("1996-04-23"),
            // a four-digit year ("1996"), or junk. Take the first
            // 4 chars that parse as an i32; ignore otherwise.
            if let Some(prefix) = trimmed.get(..4) {
                if let Ok(year) = prefix.parse::<i32>() {
                    out.year = Some(year);
                }
            }
        }
        StandardTagKey::TrackNumber if out.track_number.is_none() => {
            // ID3 TRCK can be "3" or "3/12"; keep the lead.
            let lead = trimmed.split('/').next().unwrap_or(trimmed);
            if let Ok(n) = lead.parse::<i32>() {
                out.track_number = Some(n);
            }
        }
        StandardTagKey::Bpm if out.bpm.is_none() => {
            if let Ok(b) = trimmed.parse::<f64>() {
                if b > 0.0 && b < 500.0 {
                    out.bpm = Some(b);
                }
            }
        }
        // The musical key has no `StandardTagKey`; see
        // `is_initial_key_tag`, which catches it before this match.
        StandardTagKey::ReplayGainTrackGain if out.gain_db.is_none() => {
            // ReplayGain frames carry strings like "-7.20 dB". Strip
            // the unit suffix before parsing.
            let cleaned = trimmed
                .trim_end_matches("dB")
                .trim_end_matches("Db")
                .trim_end_matches("DB")
                .trim_end_matches("db")
                .trim();
            if let Ok(g) = cleaned.parse::<f64>() {
                out.gain_db = Some(g);
            }
        }
        _ => {}
    }
}

impl Track {
    /// Construct a `Track` directly from interleaved samples. Useful for tests.
    ///
    /// `samples.len()` must equal `frames * channels`. Channels must be 1 or 2.
    /// Returns `None` if the constraints are violated.
    #[must_use]
    pub fn from_interleaved(samples: Vec<f32>, sample_rate: u32, channels: u8) -> Option<Self> {
        if !(1..=2).contains(&channels) || sample_rate == 0 {
            return None;
        }
        let n = samples.len();
        if n == 0 || !n.is_multiple_of(usize::from(channels)) {
            return None;
        }
        Some(Self {
            store: Arc::new(SampleStore::Complete(samples.into_boxed_slice()).into()),
            sample_rate,
            channels,
            bpm: None,
            metadata: TrackMetadata::default(),
            repeats: false,
        })
    }

    /// Load a track from a path. Decodes the entire file into RAM.
    ///
    /// Format detection uses the file extension as a hint plus symphonia's
    /// content sniffer. WAV/PCM is the only format guaranteed in M1; other
    /// formats are added per-milestone via symphonia features.
    ///
    /// # Errors
    ///
    /// Returns [`LoadError`] if the file is missing, in an unsupported
    /// format, contains no audio tracks, has more than 2 channels, or
    /// produces no decodable samples.
    pub fn load_from_path(path: impl AsRef<Path>) -> Result<Self, LoadError> {
        let path = path.as_ref();

        let file = File::open(path)?;
        let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());

        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
            hint.with_extension(ext);
        }

        let mut probed = symphonia::default::get_probe().format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )?;

        // Snapshot any container-level metadata before we move
        // `probed.format` below. Vorbis-style format-level tags are
        // read again after decode (the format reader may surface
        // additional revisions once it has walked the headers).
        let mut metadata = TrackMetadata::default();
        if let Some(meta) = probed.metadata.get().as_ref().and_then(|m| m.current()) {
            merge_metadata(&mut metadata, meta);
        }
        if let Some(meta) = probed.format.metadata().current() {
            merge_metadata(&mut metadata, meta);
        }

        let mut format = probed.format;
        let primary = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or(LoadError::NoAudioTrack)?;
        let track_id = primary.id;

        let codec_params = primary.codec_params.clone();
        let mut decoder =
            symphonia::default::get_codecs().make(&codec_params, &DecoderOptions::default())?;

        // Sample rate / channels MAY come from codec params (typical for
        // RIFF formats) or only become known after the first packet is
        // decoded (typical for ISO MP4 / AAC where the channel count
        // lives in the audio object type, not the sample entry box). We
        // try params first, then fall back to the first decoded buffer's
        // spec inside the loop below.
        let mut sample_rate = codec_params.sample_rate;
        let mut channels: Option<u8> = codec_params
            .channels
            .map(|c| u8::try_from(c.count()).unwrap_or(u8::MAX));

        let mut samples: Vec<f32> = Vec::new();
        let mut sample_buf: Option<SampleBuffer<f32>> = None;

        loop {
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    break;
                }
                Err(SymphoniaError::ResetRequired) => {
                    return Err(LoadError::Format("decoder reset required".into()));
                }
                Err(e) => return Err(e.into()),
            };
            if packet.track_id() != track_id {
                continue;
            }

            let audio = match decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => return Err(e.into()),
            };

            // First decoded packet: lock in any spec fields we couldn't
            // get from codec_params. After this point, spec changes mean
            // a stream-format-change which we don't support yet.
            let spec = *audio.spec();
            if sample_rate.is_none() {
                sample_rate = Some(spec.rate);
            }
            if channels.is_none() {
                let count = spec.channels.count();
                channels = Some(u8::try_from(count).unwrap_or(u8::MAX));
            }

            // Capacity grows lazily here too — `audio.capacity()` is the
            // packet's max frame count, fixed for the codec.
            let buf = sample_buf
                .get_or_insert_with(|| SampleBuffer::<f32>::new(audio.capacity() as u64, spec));
            buf.copy_interleaved_ref(audio);
            samples.extend_from_slice(buf.samples());
        }

        let sample_rate =
            sample_rate.ok_or_else(|| LoadError::Format("no sample rate found".into()))?;
        let channels =
            channels.ok_or_else(|| LoadError::Format("no channel layout found".into()))?;
        if !(1..=2).contains(&channels) {
            return Err(LoadError::UnsupportedChannels(channels));
        }

        if samples.is_empty() {
            return Err(LoadError::Empty);
        }

        // The format reader may have surfaced additional Vorbis-style
        // metadata revisions while walking packets; merge them in
        // after decode completes.
        if let Some(meta) = format.metadata().current() {
            merge_metadata(&mut metadata, meta);
        }

        Ok(Self {
            store: Arc::new(SampleStore::Complete(samples.into_boxed_slice()).into()),
            sample_rate,
            channels,
            bpm: None,
            metadata,
            repeats: false,
        })
    }

    /// Begin a streaming (decode-ahead) load.
    ///
    /// Probes the container, allocates the full-length sample buffer
    /// from the declared frame count, and returns a [`StreamingLoad`]
    /// whose [`StreamingLoad::track`] is immediately constructible —
    /// but silent until [`StreamingLoad::decode_until_secs`] makes the
    /// head audible. The intended sequence (`dub-ffi::load_track`):
    ///
    /// 1. `begin_streaming` + `decode_until_secs(HEAD)` on the caller
    ///    thread — O(head), independent of track length.
    /// 2. Install the track on the deck; playback is live.
    /// 3. Move the `StreamingLoad` to a worker thread and
    ///    [`StreamingLoad::finish`] — the watermark advances behind
    ///    the playhead at hundreds of times realtime.
    ///
    /// Falls back to a one-shot [`Self::load_from_path`] internally
    /// (returning an already-finished handle) when the container
    /// doesn't declare a usable frame count / sample rate / channel
    /// layout up front — rare in practice (headerless streams);
    /// MP3-with-Xing, WAV, AIFF, FLAC, ALAC and MP4/AAC all declare.
    ///
    /// Streaming tracks carry the container's *pre-decode* metadata
    /// revision only; the post-decode Vorbis-style revisions
    /// `load_from_path` merges at EOF are not awaited. Library
    /// metadata comes from [`read_metadata`] / the importers, so
    /// nothing user-visible keys off that difference.
    ///
    /// # Errors
    ///
    /// Same failure surface as [`Self::load_from_path`]: I/O,
    /// unsupported format, no audio track, unsupported channel
    /// layout.
    pub fn begin_streaming(path: impl AsRef<Path>) -> Result<StreamingLoad, LoadError> {
        let path = path.as_ref();
        let mut probed = probe(path)?;

        let mut metadata = TrackMetadata::default();
        if let Some(meta) = probed.metadata.get().as_ref().and_then(|m| m.current()) {
            merge_metadata(&mut metadata, meta);
        }
        if let Some(meta) = probed.format.metadata().current() {
            merge_metadata(&mut metadata, meta);
        }

        let format = probed.format;
        let primary = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or(LoadError::NoAudioTrack)?;
        let track_id = primary.id;
        let codec_params = primary.codec_params.clone();
        let is_mp3 = codec_params.codec == CODEC_TYPE_MP3;

        // Everything the pre-allocation needs must be declared up
        // front; otherwise fall back to the one-shot decode.
        let declared = (|| {
            let sample_rate = codec_params.sample_rate?;
            let channels = codec_params
                .channels
                .map(|c| u8::try_from(c.count()).unwrap_or(u8::MAX))?;
            let said = codec_params.n_frames;
            let counted = if is_mp3 && !said.is_some_and(|n| header_agrees(path, n)) {
                count_frames(path)
            } else {
                None
            };
            let n_frames = counted.or(said)?;
            Some((sample_rate, channels, n_frames))
        })();
        let Some((sample_rate, channels, n_frames)) = declared else {
            let track = Self::load_from_path(path)?;
            return Ok(StreamingLoad::finished(track));
        };
        if !(1..=2).contains(&channels) {
            return Err(LoadError::UnsupportedChannels(channels));
        }
        // Guard the allocation against garbage frame counts from a
        // corrupt header (`n_frames` is attacker-ish input): anything
        // claiming more than MAX_PREALLOC_SAMPLES (~8 GiB of f32, ~
        // 6.7 h of 48 kHz stereo) falls back to the one-shot path,
        // which only allocates what actually decodes. A declared
        // zero also falls back (the one-shot path surfaces `Empty`
        // faithfully if nothing decodes).
        let capacity = u64::from(channels).checked_mul(n_frames);
        let capacity = match capacity {
            Some(c) if c > 0 && c <= MAX_PREALLOC_SAMPLES => usize::try_from(c).ok(),
            _ => None,
        };
        let Some(capacity) = capacity else {
            let track = Self::load_from_path(path)?;
            return Ok(StreamingLoad::finished(track));
        };

        // For a header that is a little short. The end used to be cut off.
        let spare = if is_mp3 {
            let two_secs = 2 * sample_rate as usize * usize::from(channels);
            let room = capacity / 20 + two_secs;
            room - room % usize::from(channels)
        } else {
            0
        };

        let decoder =
            symphonia::default::get_codecs().make(&codec_params, &DecoderOptions::default())?;
        let track = Self {
            store: Arc::new(SampleStore::preallocated(capacity, spare).into()),
            sample_rate,
            channels,
            bpm: None,
            metadata,
            repeats: false,
        };
        Ok(StreamingLoad {
            format: Some(format),
            decoder: Some(decoder),
            track_id,
            sample_buf: None,
            track,
            overflow: 0,
            done: false,
        })
    }

    /// Return a copy of this track with its BPM annotation updated.
    ///
    /// Cloning is cheap — the underlying sample buffer is shared via
    /// `Arc`. This is a builder-style helper because `Track` is
    /// otherwise immutable after construction, which keeps the engine
    /// thread free of mutation hazards.
    #[must_use]
    pub fn with_bpm(self, bpm: Option<f64>) -> Self {
        Self { bpm, ..self }
    }

    /// Tempo annotation, or `None` if BPM analysis has not been run on
    /// this track yet.
    #[must_use]
    pub fn bpm(&self) -> Option<f64> {
        self.bpm
    }

    /// Track title from container metadata (ID3 `TIT2`, Vorbis
    /// `TITLE`, MP4 `©nam`, …). `None` when the file is untagged.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.metadata.title.as_deref()
    }

    /// Track artist from container metadata. Falls back to album
    /// artist when only that tag was present.
    #[must_use]
    pub fn artist(&self) -> Option<&str> {
        self.metadata.artist.as_deref()
    }

    /// Album name from container metadata. `None` when the file is
    /// untagged.
    #[must_use]
    pub fn album(&self) -> Option<&str> {
        self.metadata.album.as_deref()
    }

    /// Full container-metadata snapshot (`genre` / `comment` /
    /// `composer` / `year` / `track_number` / `bpm` / `key` /
    /// `gain_db` in addition to the title / artist / album surfaced
    /// by the dedicated accessors). Used by the M11c library
    /// importer to populate the `track_metadata_source(source='id3')`
    /// row per `docs/spec/LIBRARY-SCHEMA.md`.
    #[must_use]
    pub fn extended_metadata(&self) -> &TrackMetadata {
        &self.metadata
    }

    /// Number of audio frames (one frame = one sample per channel).
    ///
    /// For a streaming load this is the *declared* length of the
    /// track (the container's frame count), independent of how much
    /// has decoded so far — duration display and end-of-track
    /// semantics stay stable while the tail streams in. Corrected
    /// once, at decode completion, if the container over-declared.
    #[must_use]
    pub fn frames(&self) -> usize {
        self.store.total_len() / usize::from(self.channels)
    }

    /// Number of audio frames already decoded and audible. Equal to
    /// [`Self::frames`] for one-shot loads; trails it while a
    /// streaming load's tail is still decoding.
    #[must_use]
    pub fn decoded_frames(&self) -> usize {
        self.store.decoded_len() / usize::from(self.channels)
    }

    /// `true` once every frame the track claims to contain is
    /// audible. One-shot loads are born fully decoded; streaming
    /// loads flip to `true` when the tail decode completes (or
    /// aborts — a mid-file decode failure closes the track at the
    /// watermark rather than stranding observers).
    #[must_use]
    pub fn is_fully_decoded(&self) -> bool {
        self.store.is_closed()
    }

    /// The same audio as a record that comes round again: past the last
    /// frame is the first, both ways and for ever. Read at any position it
    /// has no start and no end ([`Self::end_frame`]).
    #[must_use]
    pub fn repeating(mut self) -> Self {
        self.repeats = true;
        self
    }

    /// Whether the record comes round again ([`Self::repeating`]).
    #[must_use]
    pub fn repeats(&self) -> bool {
        self.repeats
    }

    /// The position the audio runs out at: [`Self::frames`], or infinity on
    /// a record that comes round again.
    #[must_use]
    pub fn end_frame(&self) -> f64 {
        if self.repeats {
            return f64::INFINITY;
        }
        #[allow(clippy::cast_precision_loss)]
        let frames = self.frames() as f64;
        frames
    }

    /// Sample rate the track was decoded at.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// 1 (mono) or 2 (stereo).
    #[must_use]
    pub fn channels(&self) -> u8 {
        self.channels
    }

    /// Length of the track in seconds (independent of any engine sample rate).
    #[must_use]
    pub fn duration_seconds(&self) -> f64 {
        // Practical limit: a single track cannot exceed 2^52 frames (~3
        // million years at 48kHz), which is well within f64 mantissa range.
        #[allow(clippy::cast_precision_loss)]
        let frames_f = self.frames() as f64;
        frames_f / f64::from(self.sample_rate)
    }

    /// Borrow the raw interleaved sample buffer.
    ///
    /// Only one-shot loads ([`Self::load_from_path`],
    /// [`Self::from_interleaved`]) are borrowable; a track still
    /// owned by a [`StreamingLoad`] stores samples behind atomics
    /// and returns an **empty slice** here. Offline analysis of a
    /// streaming track should wait for [`Self::is_fully_decoded`]
    /// and copy out via [`Self::samples_to_vec`]; the audio thread
    /// reads through [`Self::frame`], which works for both.
    #[must_use]
    pub fn samples(&self) -> &[f32] {
        match &self.store.samples {
            SampleStore::Complete(buf) => buf,
            SampleStore::Streaming(_) => &[],
        }
    }

    /// Hold the samples in memory until the last copy of this track goes:
    /// for one that is on a deck or a pad. Without it macOS moves what has
    /// not been played yet out to disk when memory is short, and the audio
    /// thread waits for it.
    ///
    /// Where the Mac has no memory to give for it, the track plays all the
    /// same ([`Self::is_kept_in_memory`]). Not for the audio thread.
    pub fn keep_in_memory(&self) {
        let hold = || {
            let budget = Budget::of_this_mac();
            match &self.store.samples {
                SampleStore::Complete(buf) => Resident::hold(buf, budget),
                SampleStore::Streaming(s) => Resident::hold(&s.buf, budget),
            }
        };
        self.store.resident.get_or_init(hold);
    }

    /// Whether [`Self::keep_in_memory`] was asked for and granted.
    #[must_use]
    pub fn is_kept_in_memory(&self) -> bool {
        matches!(self.store.resident.get(), Some(Some(_)))
    }

    /// Copy the decoded interleaved samples into a fresh `Vec`.
    ///
    /// Works for both storage modes; the intended consumer is
    /// offline analysis (peaks / BPM) of a streaming track after
    /// [`Self::is_fully_decoded`], where [`Self::samples`] cannot
    /// borrow. O(n) copy — call from a background thread.
    #[must_use]
    pub fn samples_to_vec(&self) -> Vec<f32> {
        match &self.store.samples {
            SampleStore::Complete(buf) => buf.to_vec(),
            SampleStore::Streaming(_) => {
                let n = self.store.decoded_len();
                (0..n).map(|i| self.store.sample(i)).collect()
            }
        }
    }

    /// Read one stereo frame at the given integer position.
    ///
    /// Mono tracks are duplicated to both channels. Out-of-range
    /// positions return silence — including positions past a
    /// streaming load's decode watermark, so a needle drop ahead of
    /// the decode frontier renders silence and self-heals once the
    /// frontier passes it.
    #[must_use]
    pub fn frame(&self, frame_index: usize) -> [f32; 2] {
        let decoded_samples = self.store.decoded_len();
        match self.channels {
            1 => {
                if frame_index >= decoded_samples {
                    return [0.0, 0.0];
                }
                let s = self.store.sample(frame_index);
                [s, s]
            }
            2 => {
                if frame_index >= decoded_samples / 2 {
                    return [0.0, 0.0];
                }
                let i = frame_index * 2;
                [self.store.sample(i), self.store.sample(i + 1)]
            }
            // The constructor guarantees 1..=2.
            _ => unreachable!(),
        }
    }

    /// The record at `pos`, in frames, played at `step` frames per output
    /// frame — read with [`dub_dsp::sinc`], so between two frames it is the
    /// wave that runs through them. Forwards and backwards read alike.
    ///
    /// Silence off either end, and past a streaming load's decode
    /// watermark. Right at an edge the last frame there is held, so the
    /// curve reaching over it does not ring. A record that comes round
    /// ([`Self::repeating`]) has no ends.
    ///
    /// Audio thread safe once [`dub_dsp::sinc::table`] has been built.
    #[must_use]
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    pub fn read_at(&self, pos: f64, step: f64) -> [f32; 2] {
        let there = self.store.decoded_len() / usize::from(self.channels);
        let pos = if self.repeats && there > 0 {
            // A hair below zero comes back as the whole length.
            let round = pos.rem_euclid(there as f64);
            if round < there as f64 {
                round
            } else {
                0.0
            }
        } else {
            pos
        };
        if !(pos >= 0.0 && pos < there as f64) {
            return [0.0, 0.0];
        }
        if pos.fract() == 0.0 && step.abs() <= 1.0 {
            return self.frame(pos as usize);
        }
        let (first, count) = dub_dsp::sinc::SincTable::span(pos, step);
        // The small buffer is nearly every read; clearing the large one
        // for each would cost as much as reading.
        if count == 2 * dub_dsp::sinc::REACH {
            let mut frames = [[0.0f32; 2]; 2 * dub_dsp::sinc::REACH];
            self.frames_from(first, there, &mut frames);
            dub_dsp::sinc::table().read(&frames, pos, step)
        } else {
            let mut frames = [[0.0f32; 2]; dub_dsp::sinc::MOST_FRAMES];
            self.frames_from(first, there, &mut frames[..count]);
            dub_dsp::sinc::table().read(&frames[..count], pos, step)
        }
    }

    /// Copy out the frames from `first` on, of the `there` that can be
    /// read. Off either end the last one is held, or the record goes on
    /// round.
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap
    )]
    fn frames_from(&self, first: i64, there: usize, out: &mut [[f32; 2]]) {
        if let (SampleStore::Complete(buf), 2, true) =
            (&self.store.samples, self.channels, first >= 0)
        {
            let from = first as usize * 2;
            if let Some(inside) = buf.get(from..from + out.len() * 2) {
                for (frame, pair) in out.iter_mut().zip(inside.chunks_exact(2)) {
                    *frame = [pair[0], pair[1]];
                }
                return;
            }
        }
        let last = there as i64 - 1;
        for (k, frame) in out.iter_mut().enumerate() {
            let i = first + k as i64;
            let i = if self.repeats {
                i.rem_euclid(there as i64)
            } else {
                i.clamp(0, last)
            } as usize;
            *frame = if self.channels == 2 {
                [self.store.sample(i * 2), self.store.sample(i * 2 + 1)]
            } else {
                [self.store.sample(i); 2]
            };
        }
    }
}

/// Pre-allocation ceiling for streaming loads, in interleaved f32
/// samples (~8 GiB / ~6.7 h of 48 kHz stereo). A header declaring
/// more is treated as corrupt and the load falls back to the
/// one-shot path, which only allocates what actually decodes.
const MAX_PREALLOC_SAMPLES: u64 = 2 * 1024 * 1024 * 1024;

/// Driver for a streaming (decode-ahead) [`Track`] load. Created by
/// [`Track::begin_streaming`]; owns the symphonia decode state and
/// is the **single writer** to the shared sample buffer.
///
/// `Send` (symphonia's `FormatReader` / `Decoder` are `Send`), so the
/// intended pattern is: decode the head on the calling thread, then
/// move the handle into a background thread to [`Self::finish`] the
/// tail while the deck already plays.
pub struct StreamingLoad {
    // `None` only for the already-finished fallback handle.
    format: Option<Box<dyn FormatReader>>,
    decoder: Option<Box<dyn Decoder>>,
    track_id: u32,
    sample_buf: Option<SampleBuffer<f32>>,
    track: Track,
    /// Interleaved samples dropped because the container declared
    /// fewer frames than it actually decodes (encoder-padding
    /// mismatches). Logged at completion.
    overflow: u64,
    done: bool,
}

impl StreamingLoad {
    /// Wrap an already-complete track (the fallback path for
    /// containers the streaming loader can't pre-allocate for).
    fn finished(track: Track) -> Self {
        Self {
            format: None,
            decoder: None,
            track_id: 0,
            sample_buf: None,
            track,
            overflow: 0,
            done: true,
        }
    }

    /// The shared track handle. Playable as soon as enough head has
    /// decoded; positions past the watermark render silence.
    #[must_use]
    pub fn track(&self) -> Track {
        self.track.clone()
    }

    /// `true` once the decode has reached end-of-stream (or the
    /// store filled up) and the track's length has been finalized.
    #[must_use]
    pub fn is_done(&self) -> bool {
        self.done
    }

    /// Decode until at least `secs` seconds of audio are audible (or
    /// the stream ends). Returns immediately when the watermark is
    /// already past the target.
    ///
    /// # Errors
    ///
    /// Same decode-failure surface as [`Track::load_from_path`].
    /// [`LoadError::Empty`] when the stream ends with zero decoded
    /// samples. On any error the store is finalized (closed at the
    /// current watermark) so `is_fully_decoded` observers unblock.
    pub fn decode_until_secs(&mut self, secs: f64) -> Result<(), LoadError> {
        let target_frames = (secs * f64::from(self.track.sample_rate)).ceil();
        // Saturating f64 → usize conversion for absurd targets. The
        // 2^53 pivot is exactly representable in f64 and far above
        // any real allocation (MAX_PREALLOC_SAMPLES).
        let target_frames = if target_frames >= 9_007_199_254_740_992.0 {
            usize::MAX
        } else {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            {
                target_frames.max(0.0) as usize
            }
        };
        let target_samples = target_frames.saturating_mul(usize::from(self.track.channels));
        self.decode_until_samples(target_samples)
    }

    /// Decode the remainder of the stream and finalize the track's
    /// length. Call from a background thread — this is the
    /// O(track-length) part. A streamed track is one for a deck, so it is
    /// held in memory from here on ([`Track::keep_in_memory`]).
    ///
    /// # Errors
    ///
    /// Same surface as [`Self::decode_until_secs`]; the store is
    /// finalized even on error, so the track stays coherent (it
    /// simply ends at the watermark).
    pub fn finish(mut self) -> Result<(), LoadError> {
        let decoded = self.decode_until_samples(usize::MAX);
        // Last, so that the deck never waited for it: what was just decoded
        // is the newest memory there is and in no danger yet.
        self.track.keep_in_memory();
        decoded
    }

    fn decode_until_samples(&mut self, target_samples: usize) -> Result<(), LoadError> {
        if self.done {
            return Ok(());
        }
        let result = self.decode_loop(target_samples);
        if let Err(_) | Ok(true) = &result {
            // EOF or failure: close the store at the watermark so
            // duration matches what actually decoded and
            // `is_fully_decoded` observers unblock. (A short read
            // that merely hit `target_samples` stays open.)
            self.track.store.finalize();
            self.done = true;
            if self.overflow > 0 {
                eprintln!(
                    "dub-io: streaming decode produced {} samples past the \
                     container-declared length; excess dropped",
                    self.overflow
                );
            }
            if self.track.store.decoded_len() == 0 {
                return Err(LoadError::Empty);
            }
        }
        result.map(|_| ())
    }

    /// Inner packet loop. `Ok(true)` = end of stream, `Ok(false)` =
    /// target reached with stream still open.
    fn decode_loop(&mut self, target_samples: usize) -> Result<bool, LoadError> {
        let (Some(format), Some(decoder)) = (self.format.as_mut(), self.decoder.as_mut()) else {
            return Ok(true);
        };
        while self.track.store.decoded_len() < target_samples {
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(true);
                }
                Err(SymphoniaError::ResetRequired) => {
                    return Err(LoadError::Format("decoder reset required".into()));
                }
                Err(e) => return Err(e.into()),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let audio = match decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(e) => return Err(e.into()),
            };
            let spec = *audio.spec();
            let buf = self
                .sample_buf
                .get_or_insert_with(|| SampleBuffer::<f32>::new(audio.capacity() as u64, spec));
            buf.copy_interleaved_ref(audio);
            let chunk = buf.samples();
            let accepted = self.track.store.append(chunk);
            if accepted < chunk.len() {
                self.overflow += (chunk.len() - accepted) as u64;
                // Store full — declared length reached; everything
                // further would be dropped anyway.
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Open `path` and find out what it is.
fn probe(path: &Path) -> Result<ProbeResult, LoadError> {
    let file = File::open(path)?;
    let mss = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }
    Ok(symphonia::default::get_probe().format(
        &hint,
        mss,
        &FormatOptions::default(),
        &MetadataOptions::default(),
    )?)
}

/// Whether the `said` frames of an MP3 are what its Xing header says, and the
/// header is still this file's.
///
/// Neither is a given. Without a header, or with one symphonia does not read,
/// the length is worked out from the bitrate the song starts with, and one
/// that starts loud is longer than that. And some headers are out of date:
/// the file has grown since. That shows, as a header also holds the size:
/// over 573 of Daniel's songs it is right to 5 kB, over the 57 with a wrong
/// length it is 11 to 890 kB out. Three of 913 lost their last seconds on a
/// deck, which has no room for what it was not told of (2026-12-28).
fn header_agrees(path: &Path, said: u64) -> bool {
    /// A tag at the end of the file is not in the header's size.
    const TAGS: u64 = 8_192;
    let read = || -> std::io::Result<(u64, [u8; 64])> {
        let mut file = File::open(path)?;
        let mut tag = [0u8; 10];
        file.read_exact(&mut tag)?;
        // An ID3v2 tag, cover and all, with its size in seven bits a byte.
        let skip = if tag.starts_with(b"ID3") {
            let size = tag[6..].iter().fold(0, |n, b| n << 7 | u64::from(b & 0x7F));
            10 + size
        } else {
            0
        };
        file.seek(SeekFrom::Start(skip))?;
        let mut first = [0u8; 64];
        file.read_exact(&mut first)?;
        Ok((file.metadata()?.len().saturating_sub(skip), first))
    };
    let Ok((size, first)) = read() else {
        return false;
    };
    let word = |at: usize| {
        let bytes = first.get(at..at + 4)?;
        Some(u32::from_be_bytes(bytes.try_into().ok()?))
    };
    let agrees = || {
        let at = first
            .windows(4)
            .position(|w| matches!(w, b"Xing" | b"Info"))?;
        // Which fields there are: how many MP3 frames, then how many bytes.
        let both = word(at + 4)? & 3 == 3;
        let (frames, bytes) = (u64::from(word(at + 8)?), u64::from(word(at + 12)?));
        let same = said == frames * 1_152 || said == frames * 576;
        Some(both && same && size.abs_diff(bytes) <= TAGS)
    };
    agrees().unwrap_or(false)
}

/// How long a file is, by going through it without decoding. The file is
/// read to its end, which the load does next anyway.
fn count_frames(path: &Path) -> Option<u64> {
    let mut format = probe(path).ok()?.format;
    let id = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)?
        .id;
    let mut frames = 0;
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() == id {
            frames += packet.dur();
        }
    }
    (frames > 0).then_some(frames)
}

/// Convert `track` to `target_sr`, for callers that need a buffer the
/// audio thread can read with an integer cursor (M17 §7.1's sampler
/// slots).
///
/// **Off the audio thread, once, at bind time.** A sampler one-shot has
/// to sound on the frame the key goes down, so it cannot decode on the
/// press and it should not be doing rate conversion per frame either;
/// doing the conversion when the slot is bound moves both costs to a
/// moment where a few milliseconds do not matter.
///
/// Read with the curve the deck reads with ([`Track::read_at`]), so a
/// sample keeps its treble and going down in rate folds none of it back.
///
/// Returns the track unchanged when it is already at `target_sr`.
/// Returns `None` for a zero target rate, or for a streaming track
/// whose samples are not all resident — the caller wants a complete
/// buffer, and half a horn is worse than a refused bind.
#[must_use]
pub fn resample_track(track: &Track, target_sr: u32) -> Option<Track> {
    if target_sr == 0 {
        return None;
    }
    let source_sr = track.sample_rate();
    let channels = track.channels();
    let samples = track.samples();
    if samples.is_empty() {
        return None;
    }
    if source_sr == target_sr {
        return Track::from_interleaved(samples.to_vec(), target_sr, channels);
    }

    let ch = usize::from(channels);
    let in_frames = samples.len() / ch;
    let ratio = f64::from(source_sr) / f64::from(target_sr);
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let out_frames = ((in_frames as f64) / ratio).floor() as usize;
    if out_frames == 0 {
        return None;
    }

    let mut out = Vec::with_capacity(out_frames * ch);
    for f in 0..out_frames {
        #[allow(clippy::cast_precision_loss)]
        let frame = track.read_at(f as f64 * ratio, ratio);
        out.extend_from_slice(&frame[..ch]);
    }
    Track::from_interleaved(out, target_sr, channels)
}

#[cfg(test)]
mod tests {

    // ---- M17 §7.1: bind-time rate conversion ----

    #[test]
    fn resample_is_a_copy_when_the_rate_already_matches() {
        let track = Track::from_interleaved(vec![0.5, -0.5, 0.25, -0.25], 48_000, 2).unwrap();
        let out = resample_track(&track, 48_000).expect("same-rate conversion");
        assert_eq!(out.sample_rate(), 48_000);
        assert_eq!(out.samples(), track.samples());
    }

    /// The case the sampler exists for: a 44.1k horn on a 48k engine.
    /// Played one-for-one it would come out 8.8 % sharp and short.
    #[test]
    fn resample_44k_to_48k_lengthens_by_the_rate_ratio() {
        let frames = 4410;
        let track = Track::from_interleaved(vec![0.25; frames * 2], 44_100, 2).unwrap();
        let out = resample_track(&track, 48_000).expect("conversion");

        assert_eq!(out.sample_rate(), 48_000);
        assert_eq!(out.channels(), 2);
        // 4410 frames at 44.1k is 100 ms; at 48k that is 4800 frames.
        assert_eq!(out.frames(), 4800);
        assert!(
            (out.duration_seconds() - track.duration_seconds()).abs() < 1e-3,
            "the horn must last as long as it did: {} vs {}",
            out.duration_seconds(),
            track.duration_seconds()
        );
    }

    #[test]
    fn resample_48k_to_44k_shortens_by_the_rate_ratio() {
        let track = Track::from_interleaved(vec![0.25; 4800 * 2], 48_000, 2).unwrap();
        let out = resample_track(&track, 44_100).expect("conversion");
        assert_eq!(out.frames(), 4410);
        assert!((out.duration_seconds() - track.duration_seconds()).abs() < 1e-3);
    }

    /// A constant signal must survive interpolation unchanged — the
    /// cheapest check that the kernel is not leaking energy or
    /// attenuating the body of a sample.
    #[test]
    fn resample_preserves_a_constant_signal() {
        let track = Track::from_interleaved(vec![0.75; 1000 * 2], 44_100, 2).unwrap();
        let out = resample_track(&track, 48_000).expect("conversion");
        // Skip the final frame, which holds the last input sample.
        for (i, s) in out.samples().iter().enumerate().take(out.frames() * 2 - 2) {
            assert!((s - 0.75).abs() < 1e-5, "sample {i} drifted to {s}");
        }
    }

    /// A ramp interpolates monotonically rather than stepping — linear
    /// interpolation's whole job.
    #[test]
    fn resample_interpolates_between_input_frames() {
        #[allow(clippy::cast_precision_loss)]
        let ramp: Vec<f32> = (0..200).map(|i| i as f32 / 200.0).collect();
        let track = Track::from_interleaved(ramp, 44_100, 1).unwrap();
        let out = resample_track(&track, 48_000).expect("conversion");
        let samples = out.samples();
        for pair in samples.windows(2) {
            assert!(pair[1] >= pair[0], "ramp must not step backwards");
        }
    }

    #[test]
    fn resample_mono_stays_mono() {
        let track = Track::from_interleaved(vec![0.5; 500], 22_050, 1).unwrap();
        let out = resample_track(&track, 48_000).expect("conversion");
        assert_eq!(out.channels(), 1);
        assert!(out.frames() > 1000, "22k → 48k roughly doubles the frames");
    }

    #[test]
    fn resample_refuses_what_it_cannot_convert() {
        let track = Track::from_interleaved(vec![0.5; 64], 44_100, 2).unwrap();
        assert!(resample_track(&track, 0).is_none(), "zero target rate");

        // A sample so short that the target rate rounds it away is a
        // refused bind rather than an empty buffer the voice would
        // render as silence.
        let tiny = Track::from_interleaved(vec![0.5; 2], 48_000, 2).unwrap();
        assert!(resample_track(&tiny, 8_000).is_none());
    }
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn from_interleaved_constructs_stereo() {
        let track = Track::from_interleaved(vec![0.1, 0.2, 0.3, 0.4], 48_000, 2).unwrap();
        assert_eq!(track.frames(), 2);
        assert_eq!(track.channels(), 2);
        assert_eq!(track.sample_rate(), 48_000);
        assert!((track.duration_seconds() - (2.0 / 48_000.0)).abs() < 1e-9);
    }

    #[test]
    fn from_interleaved_constructs_mono() {
        let track = Track::from_interleaved(vec![0.1, 0.2, 0.3], 44_100, 1).unwrap();
        assert_eq!(track.frames(), 3);
        assert_eq!(track.channels(), 1);
    }

    #[test]
    fn from_interleaved_rejects_bad_layouts() {
        // Mismatched length for stereo
        assert!(Track::from_interleaved(vec![0.1, 0.2, 0.3], 48_000, 2).is_none());
        // Empty
        assert!(Track::from_interleaved(vec![], 48_000, 2).is_none());
        // Too many channels
        assert!(Track::from_interleaved(vec![0.0; 6], 48_000, 6).is_none());
        // Zero sample rate
        assert!(Track::from_interleaved(vec![0.1, 0.2], 0, 2).is_none());
    }

    #[test]
    fn frame_at_returns_silence_past_end() {
        let track = Track::from_interleaved(vec![0.5, -0.5], 48_000, 2).unwrap();
        // Exact f32 equality is correct: these are literal stored samples.
        #[allow(clippy::float_cmp)]
        {
            assert_eq!(track.frame(0), [0.5, -0.5]);
            assert_eq!(track.frame(1), [0.0, 0.0]);
            assert_eq!(track.frame(usize::MAX), [0.0, 0.0]);
        }
    }

    #[test]
    fn mono_frame_duplicates_to_stereo() {
        let track = Track::from_interleaved(vec![0.7, -0.3], 48_000, 1).unwrap();
        #[allow(clippy::float_cmp)]
        {
            assert_eq!(track.frame(0), [0.7, 0.7]);
            assert_eq!(track.frame(1), [-0.3, -0.3]);
        }
    }

    #[test]
    fn bpm_defaults_to_none() {
        let track = Track::from_interleaved(vec![0.1, 0.2], 48_000, 2).unwrap();
        assert!(track.bpm().is_none());
    }

    #[test]
    fn with_bpm_attaches_and_overrides() {
        let track = Track::from_interleaved(vec![0.1, 0.2], 48_000, 2).unwrap();
        let with = track.clone().with_bpm(Some(128.0));
        assert_eq!(with.bpm(), Some(128.0));
        // Original is unchanged (builder-style).
        assert!(track.bpm().is_none());

        // Override clears.
        let cleared = with.with_bpm(None);
        assert!(cleared.bpm().is_none());
    }

    proptest! {
        #[test]
        fn frame_never_panics(
            samples in proptest::collection::vec(-1.0f32..=1.0, 0..1024),
            channels in 1u8..=2,
            sample_rate in 8_000u32..=192_000,
            idx in 0usize..1_000_000,
        ) {
            // Trim samples to a multiple of `channels`.
            let n = samples.len();
            let trimmed = n - (n % usize::from(channels));
            let mut samples = samples;
            samples.truncate(trimmed);

            if let Some(track) = Track::from_interleaved(samples, sample_rate, channels) {
                let _ = track.frame(idx);
            }
        }
    }

    #[test]
    fn read_metadata_on_untagged_wav_returns_empty() {
        // Plain hound-generated WAV has no INFO chunk → all tag
        // slots remain `None`, `is_empty()` is `true`. Guards the
        // "no metadata returns Some(default), not Err" contract.
        let path = std::env::temp_dir().join("dub-io-test-untagged.wav");
        {
            let spec = hound::WavSpec {
                channels: 1,
                sample_rate: 48_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            };
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            for _ in 0..480 {
                writer.write_sample(0i16).unwrap();
            }
            writer.finalize().unwrap();
        }

        let metadata = super::read_metadata(&path).expect("metadata probe");
        assert!(metadata.is_empty());
        assert!(metadata.title.is_none());
        assert!(metadata.artist.is_none());
        assert!(metadata.album.is_none());

        // Round-trip through Track also exposes None.
        let track = Track::load_from_path(&path).expect("load WAV");
        assert!(track.title().is_none());
        assert!(track.artist().is_none());

        std::fs::remove_file(&path).ok();
    }

    /// A minimal `ID3v2.3` tag: header plus one text frame per entry
    /// (ISO-8859-1). Symphonia's probe reads a leading `ID3v2` block
    /// before any container, so prepending this to a WAV is enough
    /// to exercise the tag path without shipping an MP3 fixture.
    fn id3v2_tag(frames: &[(&[u8; 4], &str)]) -> Vec<u8> {
        let mut body = Vec::new();
        for (id, text) in frames {
            let payload_len = u32::try_from(1 + text.len()).unwrap();
            body.extend_from_slice(*id);
            body.extend_from_slice(&payload_len.to_be_bytes());
            body.extend_from_slice(&[0, 0]);
            body.push(0);
            body.extend_from_slice(text.as_bytes());
        }
        let size = u32::try_from(body.len()).unwrap();
        let syncsafe = [
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ];
        let mut tag = b"ID3\x03\x00\x00".to_vec();
        tag.extend_from_slice(&syncsafe);
        tag.extend_from_slice(&body);
        tag
    }

    fn silent_wav_bytes() -> Vec<u8> {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut writer = hound::WavWriter::new(&mut cursor, spec).unwrap();
            for _ in 0..480 {
                writer.write_sample(0i16).unwrap();
            }
            writer.finalize().unwrap();
        }
        cursor.into_inner()
    }

    /// `TKEY` has no `StandardTagKey` in symphonia 0.5, so it reached
    /// the browser as nothing at all — a Mixed In Key / rekordbox /
    /// Traktor tag sat in the file while the KEY column stayed blank
    /// until Dub's own analyser ran. The tag is matched by name.
    #[test]
    fn read_metadata_reads_the_id3_initial_key() {
        let path = std::env::temp_dir().join("dub-io-test-tkey.wav");
        let mut bytes = id3v2_tag(&[(b"TKEY", "Ebm"), (b"TBPM", "174")]);
        bytes.extend_from_slice(&silent_wav_bytes());
        std::fs::write(&path, bytes).unwrap();

        let metadata = super::read_metadata(&path).expect("metadata probe");
        assert_eq!(metadata.key.as_deref(), Some("Ebm"));
        assert_eq!(metadata.bpm, Some(174.0));

        std::fs::remove_file(&path).ok();
    }

    /// The ID3 "off key" marker and a blank frame are not keys.
    #[test]
    fn read_metadata_ignores_a_blank_initial_key() {
        let path = std::env::temp_dir().join("dub-io-test-tkey-blank.wav");
        let mut bytes = id3v2_tag(&[(b"TKEY", "  ")]);
        bytes.extend_from_slice(&silent_wav_bytes());
        std::fs::write(&path, bytes).unwrap();

        let metadata = super::read_metadata(&path).expect("metadata probe");
        assert!(metadata.key.is_none());

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn read_metadata_on_missing_file_returns_err() {
        let bogus = std::env::temp_dir().join("dub-io-test-does-not-exist.wav");
        let result = super::read_metadata(&bogus);
        assert!(matches!(result, Err(LoadError::Io(_))));
    }

    #[test]
    fn loads_a_real_wav_file() {
        // Generate a 0.1 s mono i16 WAV with hound, load it back, check
        // round-trip *and* that samples are properly normalized to f32 in
        // [-1.0, 1.0]. This guards against the (real) bug where a naive
        // cast from i16 → f32 would yield values up to 32767.
        let path = std::env::temp_dir().join("dub-io-test-sine.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        {
            let mut writer = hound::WavWriter::create(&path, spec).unwrap();
            for i in 0..4_800i32 {
                #[allow(clippy::cast_precision_loss)]
                let t = i as f32 / 48_000.0;
                let s = 0.5 * (t * 440.0 * std::f32::consts::TAU).sin();
                #[allow(clippy::cast_possible_truncation)]
                let q = (s * f32::from(i16::MAX)) as i16;
                writer.write_sample(q).unwrap();
            }
            writer.finalize().unwrap();
        }

        let track = Track::load_from_path(&path).expect("load WAV");
        assert_eq!(track.sample_rate(), 48_000);
        assert_eq!(track.channels(), 1);
        assert_eq!(track.frames(), 4_800);

        let peak = track
            .samples()
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0.0f32, f32::max);
        assert!(
            peak < 1.0,
            "peak should be < 1.0 (was {peak}); decoder likely failed to normalize"
        );
        assert!(
            peak > 0.4 && peak < 0.55,
            "peak should be ~0.5 (was {peak})"
        );

        std::fs::remove_file(&path).ok();
    }

    /// Write a `secs`-long stereo 16-bit WAV of two distinct sine
    /// tones (L 440 Hz / R 660 Hz) for streaming-load tests.
    fn write_stereo_wav(path: &Path, secs: f64) {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let frames = (secs * 48_000.0) as u32;
        for i in 0..frames {
            #[allow(clippy::cast_precision_loss)]
            let t = i as f32 / 48_000.0;
            for freq in [440.0f32, 660.0] {
                let s = 0.4 * (t * freq * std::f32::consts::TAU).sin();
                #[allow(clippy::cast_possible_truncation)]
                let q = (s * f32::from(i16::MAX)) as i16;
                writer.write_sample(q).unwrap();
            }
        }
        writer.finalize().unwrap();
    }

    #[test]
    // Strict float equality is the point: streaming and one-shot
    // decodes must be BYTE-identical, not merely close.
    #[allow(clippy::float_cmp)]
    fn streaming_load_is_byte_identical_to_one_shot() {
        // The RT-equivalence contract: once a streaming load
        // finishes, every frame read must match the one-shot decode
        // exactly — same bytes, same length, same duration.
        let path = std::env::temp_dir().join("dub-io-test-streaming-eq.wav");
        write_stereo_wav(&path, 2.0);

        let one_shot = Track::load_from_path(&path).expect("one-shot load");
        let mut streaming = Track::begin_streaming(&path).expect("begin streaming");
        streaming.decode_until_secs(0.25).expect("head decode");
        let track = streaming.track();

        // Head phase: declared length visible immediately, watermark
        // trails it, positions past the watermark render silence.
        assert_eq!(track.frames(), one_shot.frames(), "declared length");
        assert!(track.decoded_frames() >= 12_000, "head must be audible");
        assert!(
            track.decoded_frames() < track.frames(),
            "watermark must trail the declared length after a head decode"
        );
        assert!(!track.is_fully_decoded());
        assert_eq!(
            track.frame(track.frames() - 1),
            [0.0, 0.0],
            "past-watermark reads must be silence"
        );
        assert!(
            track.samples().is_empty(),
            "streaming tracks are not borrowable as a slice"
        );
        // The decoded head is already byte-identical.
        for idx in [0usize, 1, 4_800, 11_999] {
            assert_eq!(track.frame(idx), one_shot.frame(idx), "head frame {idx}");
        }

        streaming.finish().expect("tail decode");

        assert!(track.is_fully_decoded());
        assert!(track.is_kept_in_memory(), "a deck's track may go to disk");
        assert!(!one_shot.is_kept_in_memory(), "one that is only analysed");
        assert_eq!(track.decoded_frames(), one_shot.frames());
        for idx in (0..one_shot.frames()).step_by(997) {
            assert_eq!(track.frame(idx), one_shot.frame(idx), "frame {idx}");
        }
        assert_eq!(track.frame(one_shot.frames()), [0.0, 0.0]);
        assert_eq!(
            track.samples_to_vec(),
            one_shot.samples(),
            "copied-out samples must match the one-shot buffer"
        );
        assert!((track.duration_seconds() - one_shot.duration_seconds()).abs() < 1e-12);

        std::fs::remove_file(&path).ok();
    }

    #[test]
    // Strict float equality is the point — published frames must be
    // final, not approximately final.
    #[allow(clippy::float_cmp)]
    fn streaming_tail_decodes_concurrently_with_reads() {
        // The deck-load pattern: head on the caller thread, tail on
        // a worker, readers polling the shared track throughout. The
        // watermark must only grow, and every frame below it must
        // already carry final data.
        let path = std::env::temp_dir().join("dub-io-test-streaming-conc.wav");
        write_stereo_wav(&path, 2.0);

        let one_shot = Track::load_from_path(&path).expect("one-shot load");
        let mut streaming = Track::begin_streaming(&path).expect("begin streaming");
        streaming.decode_until_secs(0.1).expect("head decode");
        let track = streaming.track();

        let worker = std::thread::spawn(move || streaming.finish());

        let mut last_watermark = 0usize;
        while !track.is_fully_decoded() {
            let watermark = track.decoded_frames();
            assert!(watermark >= last_watermark, "watermark must be monotonic");
            if watermark > 0 {
                let idx = watermark - 1;
                assert_eq!(
                    track.frame(idx),
                    one_shot.frame(idx),
                    "published frames must be final"
                );
            }
            last_watermark = watermark;
            std::thread::yield_now();
        }
        worker.join().unwrap().expect("tail decode");
        assert_eq!(track.decoded_frames(), one_shot.frames());

        std::fs::remove_file(&path).ok();
    }

    #[test]
    fn streaming_short_file_finishes_during_head_decode() {
        // A file shorter than the requested head: decode_until hits
        // EOF, finalizes, and finish() is a no-op.
        let path = std::env::temp_dir().join("dub-io-test-streaming-short.wav");
        write_stereo_wav(&path, 0.05);

        let mut streaming = Track::begin_streaming(&path).expect("begin streaming");
        streaming.decode_until_secs(4.0).expect("head decode");
        assert!(streaming.is_done());
        let track = streaming.track();
        assert!(track.is_fully_decoded());
        assert_eq!(track.frames(), 2_400);
        streaming.finish().expect("finish after EOF is a no-op");

        std::fs::remove_file(&path).ok();
    }
}
