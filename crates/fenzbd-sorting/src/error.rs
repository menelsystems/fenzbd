//! Error type for the crate.

use std::path::PathBuf;

/// Errors produced by the sorting crate.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A release name was empty, so nothing can be guessed from it.
    #[error("a non-empty name is required for guessing")]
    EmptyName,
    /// The plan's target directory is not absolute.
    #[error("target directory {0} must be absolute")]
    RelativeTarget(PathBuf),
    /// A planned destination resolves outside the directory it must stay in.
    #[error("refusing to move {from} to {to}: destination is outside {root}")]
    OutsideRoot {
        /// Source path of the refused move.
        from: PathBuf,
        /// Destination path of the refused move.
        to: PathBuf,
        /// Directory the destination had to stay inside.
        root: PathBuf,
    },
    /// An I/O error while applying a plan.
    #[error("failed to move {from} to {to}: {source}")]
    Move {
        /// Source path.
        from: PathBuf,
        /// Destination path.
        to: PathBuf,
        /// Underlying error.
        #[source]
        source: std::io::Error,
    },
}

/// Convenience alias.
pub type Result<T> = std::result::Result<T, Error>;
