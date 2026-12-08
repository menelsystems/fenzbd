//! Error types shared by the services.

use crate::control::ControlError;

/// Everything that can go wrong inside a service.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The queue/engine refused or failed an operation.
    #[error(transparent)]
    Control(#[from] ControlError),
    /// The RSS/dedupe store failed.
    #[error("store error: {0}")]
    Store(#[from] fenzbd_store::Error),
    /// Local file system problem.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// HTTP transport problem.
    #[error("HTTP error: {0}")]
    Http(#[from] reqwest::Error),
    /// A feed document could not be parsed.
    #[error("cannot parse feed: {0}")]
    Feed(String),
    /// A schedule line could not be parsed.
    #[error("bad schedule: {0}")]
    Schedule(String),
    /// A notification could not be delivered (message is user facing).
    #[error("{0}")]
    Notify(String),
    /// Unknown feed name.
    #[error("unknown RSS feed {0:?}")]
    UnknownFeed(String),
}

/// `Result` alias for this crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;
