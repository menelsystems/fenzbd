//! Typed extraction errors.

use std::io;

/// Why an extraction (or file join) failed.
///
/// The variants are the outcomes post-processing needs to tell apart: a wrong password
/// triggers a retry with the next candidate, a missing volume means "wait for par2 repair",
/// a CRC error means the data is damaged, and so on.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExtractError {
    /// The archive is encrypted and none of the supplied passwords (including "no password")
    /// worked.
    #[error("archive requires a password, or the password is wrong")]
    WrongPassword,
    /// A file failed its CRC/checksum verification after decompression.
    #[error("CRC error in {file:?}")]
    CrcError {
        /// Name of the damaged entry (may be empty when the tool did not say).
        file: String,
    },
    /// A volume of a multi-volume set is not present.
    #[error("missing volume {name}")]
    MissingVolume {
        /// File name of the first missing volume.
        name: String,
    },
    /// The destination ran out of space.
    #[error("disk full")]
    DiskFull,
    /// The archive uses a feature or layout we cannot extract (e.g. split zip).
    #[error("unsupported archive: {0}")]
    Unsupported(String),
    /// The archive is structurally damaged or not an archive at all.
    #[error("corrupt archive: {0}")]
    Corrupt(String),
    /// The external tool failed in a way that does not map to a more specific variant.
    #[error("extraction tool failed (exit code {exit_code:?}): {stderr}")]
    Tool {
        /// Process exit code, when it exited normally.
        exit_code: Option<i32>,
        /// Collected diagnostic output of the tool.
        stderr: String,
    },
    /// `unrar` could not be located (set `FENZBD_UNRAR` or put it in `PATH`).
    #[error("unrar executable not found")]
    NotInstalled,
    /// An archive entry would be written outside the destination directory.
    #[error("archive entry {entry:?} escapes the destination directory")]
    PathTraversal {
        /// The offending entry name, as stored in the archive.
        entry: String,
    },
    /// The caller's cancel flag was raised.
    #[error("extraction cancelled")]
    Cancelled,
    /// Any other I/O failure (reading volumes, writing output).
    #[error("I/O error: {0}")]
    Io(io::Error),
}

impl From<io::Error> for ExtractError {
    fn from(e: io::Error) -> Self {
        if is_disk_full(&e) {
            Self::DiskFull
        } else {
            Self::Io(e)
        }
    }
}

/// Whether an I/O error means "no space left on device" (or quota exceeded).
pub(crate) fn is_disk_full(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded
    )
}
