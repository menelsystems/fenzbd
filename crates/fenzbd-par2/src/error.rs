//! Error type for the crate.

use std::path::PathBuf;

/// Result alias.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Everything that can go wrong loading, verifying, repairing or creating.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// An I/O operation on `path` failed.
    #[error("I/O error on {}: {source}", path.display())]
    Io {
        /// File the operation was on.
        path: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
    /// None of the given files contained a valid PAR 2.0 packet.
    #[error("no valid par2 packets found")]
    NoPackets,
    /// The recovery set has no (valid) main packet.
    #[error("par2 set {0} has no main packet")]
    NoMainPacket(String),
    /// Critical packets (file description or slice checksums) are missing.
    #[error("par2 set is incomplete: {0}")]
    IncompleteSet(String),
    /// Fewer recovery slices are available than input slices are missing.
    #[error(
        "not enough recovery blocks: {needed} needed, {available} available ({} short)",
        needed.saturating_sub(*available)
    )]
    InsufficientRecovery {
        /// Missing input slices.
        needed: u32,
        /// Recovery slices available.
        available: u32,
    },
    /// Enough recovery slices exist, but they are linearly dependent for this
    /// pattern of missing slices; at least `needed - usable` more recovery
    /// slices (with other exponents) are required.
    #[error(
        "recovery blocks cannot rebuild the missing blocks: {needed} needed, only {usable} usable"
    )]
    Unsolvable {
        /// Missing input slices.
        needed: u32,
        /// Rank of the available recovery slices for the missing ones.
        usable: u32,
    },
    /// Files outside the recoverable set are missing or damaged.
    #[error("files not covered by recovery data are missing or damaged: {}", .0.join(", "))]
    Unrecoverable(Vec<String>),
    /// A repaired file still did not match its checksums.
    #[error("repaired file {0} failed verification")]
    RepairVerificationFailed(String),
    /// Files changed between verification and repair.
    #[error("{} changed since it was verified", .0.display())]
    StaleReport(PathBuf),
    /// More than 32768 input slices would be needed.
    #[error("too many input slices ({0}, max 32768)")]
    TooManySlices(u64),
    /// Invalid creation or repair options.
    #[error("invalid options: {0}")]
    InvalidOptions(String),
    /// The progress sink requested cancellation.
    #[error("cancelled")]
    Cancelled,
}

impl Error {
    pub(crate) fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}

/// Attach a path to an `io::Result`.
pub(crate) trait IoContext<T> {
    fn at(self, path: &std::path::Path) -> Result<T>;
}

impl<T> IoContext<T> for std::io::Result<T> {
    fn at(self, path: &std::path::Path) -> Result<T> {
        self.map_err(|e| Error::io(path, e))
    }
}
