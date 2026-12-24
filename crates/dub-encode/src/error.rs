//! Error type shared by the encode and tag halves of the crate.

/// Errors from FLAC encoding and tagging.
#[derive(Debug, thiserror::Error)]
pub enum EncodeError {
    /// The caller handed us audio we refuse up front: zero or more-than-two
    /// channels, zero sample rate, an empty buffer, or a buffer that isn't
    /// frame-aligned to the channel count.
    #[error("invalid input: {0}")]
    InvalidInput(String),

    /// The FLAC encoder rejected the configuration or the sample stream.
    #[error("FLAC encode failed: {0}")]
    Encode(String),

    /// The file was written but does not decode to the samples that went in.
    /// It has been removed; whatever it was made from is still the only copy.
    #[error("the saved FLAC does not read back whole: {0}")]
    ReadBack(String),

    /// Filesystem error while writing the encoded stream.
    #[error(transparent)]
    Io(#[from] std::io::Error),

    /// Reading or writing the FLAC metadata blocks failed.
    #[error("FLAC tagging failed: {0}")]
    Tag(String),
}
