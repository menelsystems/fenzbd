//! Public data types.

use std::ops::Deref;

/// Whether the input still has NNTP dot-stuffing applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dots {
    /// Raw NNTP body: lines starting with `..` are unstuffed to `.`.
    Stuffed,
    /// Already unstuffed; lines are taken verbatim.
    Unstuffed,
}

/// The payload encoding of an article.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Encoding {
    /// yEnc.
    Yenc,
    /// UUencode.
    Uu,
}

/// Fatal decode errors (nothing usable was found).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Neither a `=ybegin` line nor a UU `begin <mode> <name>` line was found.
    #[error("no yEnc or UU header found")]
    NoHeader,
    /// A header was found but no data bytes could be decoded.
    #[error("{0:?} article contains no data")]
    NoData(Encoding),
}

/// Fields of the `=ybegin` line (or the UU `begin` line, where only `name` is set).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Header {
    /// File name. Taken as the rest of the `=ybegin` line after `name=`, so it may
    /// contain spaces; surrounding whitespace is trimmed. Bytes that are not valid
    /// UTF-8 are interpreted as Latin-1.
    pub name: String,
    /// Total file size (`size=`).
    pub size: Option<u64>,
    /// Encoder line length (`line=`).
    pub line: Option<u32>,
    /// Part number (`part=`); `None` for single-part posts.
    pub part: Option<u32>,
    /// Total number of parts (`total=`).
    pub total: Option<u32>,
}

/// The `=ypart` range. yEnc offsets are **1-based and inclusive**.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartRange {
    /// First byte of the file covered by this part (1-based).
    pub begin: u64,
    /// Last byte of the file covered by this part (inclusive).
    pub end: u64,
}

impl PartRange {
    /// Zero-based byte offset of this part within the file.
    pub fn offset(&self) -> u64 {
        self.begin.saturating_sub(1)
    }

    /// Number of bytes the range claims (0 if the range is invalid).
    pub fn len(&self) -> u64 {
        if self.begin >= 1 && self.end >= self.begin {
            self.end - self.begin + 1
        } else {
            0
        }
    }

    /// True if the range is empty or invalid.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Fields of the `=yend` line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Trailer {
    /// `size=`: bytes in this article (part size for multipart).
    pub size: Option<u64>,
    /// `part=`.
    pub part: Option<u32>,
    /// `pcrc32=`: CRC of this part.
    pub pcrc32: Option<u32>,
    /// `crc32=`: CRC of the whole file (or of this article for single-part posts).
    pub crc32: Option<u32>,
}

/// Result of comparing the computed CRC with the trailer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verification {
    /// The CRC matches.
    Match,
    /// The CRC differs.
    Mismatch {
        /// CRC claimed by the trailer.
        expected: u32,
        /// CRC of the decoded data.
        actual: u32,
    },
    /// No applicable CRC was available (UU, truncated article, or no `pcrc32`).
    Missing,
}

/// A problem found while decoding; the data was still returned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Damage {
    /// The article ended before a `=yend` line.
    #[error("article truncated before =yend")]
    TruncatedBeforeYend,
    /// `=ybegin` has `part=` but no `=ypart` line followed.
    #[error("multipart article without =ypart line")]
    MissingPartLine,
    /// The `=ypart` range is invalid (zero begin or end before begin).
    #[error("invalid =ypart range")]
    BadPartRange,
    /// Decoded length differs from a size claimed by the headers.
    #[error("size mismatch: expected {expected}, decoded {actual}")]
    SizeMismatch {
        /// Claimed size.
        expected: u64,
        /// Decoded size.
        actual: u64,
    },
    /// The CRC did not match.
    #[error("crc32 mismatch: expected {expected:08x}, actual {actual:08x}")]
    CrcMismatch {
        /// CRC claimed by the trailer.
        expected: u32,
        /// CRC of the decoded data.
        actual: u32,
    },
    /// A UU line contained invalid characters and was skipped.
    #[error("invalid UU line")]
    BadUuLine,
}

/// Everything about a decode except the data bytes themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// Detected encoding.
    pub encoding: Encoding,
    /// Parsed header.
    pub header: Header,
    /// `=ypart` range, if present.
    pub part: Option<PartRange>,
    /// `=yend` trailer, if present.
    pub trailer: Option<Trailer>,
    /// CRC32 of the bytes decoded by this call.
    pub crc32: u32,
    /// Number of bytes decoded by this call.
    pub decoded_len: usize,
    /// Problems found; empty means a clean article.
    pub damage: Vec<Damage>,
}

impl Info {
    /// Compare [`Info::crc32`] against the trailer. `pcrc32` is preferred; `crc32`
    /// is used only when this article carries the whole file.
    pub fn verification(&self) -> Verification {
        let Some(t) = &self.trailer else {
            return Verification::Missing;
        };
        let whole_file = match (&self.part, self.header.size) {
            (None, _) => self.header.part.is_none(),
            (Some(r), Some(size)) => r.begin == 1 && r.end == size,
            (Some(_), None) => false,
        };
        let expected = t.pcrc32.or(if whole_file { t.crc32 } else { None });
        match expected {
            None => Verification::Missing,
            Some(e) if e == self.crc32 => Verification::Match,
            Some(e) => Verification::Mismatch {
                expected: e,
                actual: self.crc32,
            },
        }
    }

    /// True only if the CRC was present and matched.
    pub fn crc_ok(&self) -> bool {
        self.verification() == Verification::Match
    }

    /// True if any [`Damage`] was recorded.
    pub fn is_damaged(&self) -> bool {
        !self.damage.is_empty()
    }

    /// Zero-based offset of the data in the file (0 for single-part articles).
    pub fn offset(&self) -> u64 {
        self.part.map_or(0, |p| p.offset())
    }
}

/// A decoded article. Dereferences to [`Info`] for the metadata fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// Metadata (`d.header`, `d.part`, `d.trailer`, ... via `Deref`).
    pub info: Info,
    /// Decoded payload (possibly partial if [`Info::is_damaged`]).
    pub data: Vec<u8>,
}

impl Deref for Decoded {
    type Target = Info;
    fn deref(&self) -> &Info {
        &self.info
    }
}
