//! Error type for the crate.

/// Everything that can go wrong while reading, decoding or writing an NZB.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The document is not well-formed XML (includes truncated files).
    #[error("malformed NZB XML at byte {position}: {message}")]
    Xml {
        /// Byte offset in the (transcoded, UTF-8) document where parsing stopped.
        position: u64,
        /// Description from the XML reader.
        message: String,
    },
    /// The document is well-formed but holds no usable `<file>` with segments.
    #[error("NZB contains no files with valid segments")]
    NoFiles,
    /// A gzip/bzip2/zip container could not be decompressed.
    #[error("cannot decompress {kind} data: {message}")]
    Decompress {
        /// Container kind (`gzip`, `bzip2`, `zip`).
        kind: &'static str,
        /// Underlying error message.
        message: String,
    },
    /// The decompressed data exceeds [`MAX_DECODED_SIZE`](crate::MAX_DECODED_SIZE).
    #[error("decompressed data exceeds the {limit} byte limit")]
    TooLarge {
        /// The limit that was hit.
        limit: u64,
    },
    /// A zip archive was readable but contains no `.nzb` entries.
    #[error("archive contains no .nzb files")]
    NoNzbInArchive,
}
