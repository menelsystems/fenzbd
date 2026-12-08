//! Error type for the store crate.

/// Everything that can go wrong in the store.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The underlying SQLite call failed.
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// A JSON column could not be encoded or decoded.
    #[error("invalid JSON in database: {0}")]
    Json(#[from] serde_json::Error),
    /// A stored value had an unexpected shape (unknown enum code, bad id, ...).
    #[error("corrupt data: {0}")]
    Corrupt(String),
    /// The database was written by a newer fenzbd.
    #[error("database schema version {found} is newer than supported version {supported}")]
    UnsupportedSchema {
        /// `PRAGMA user_version` found in the file.
        found: i64,
        /// Highest version this build understands.
        supported: i64,
    },
    /// An I/O problem (compression, creating directories).
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// A referenced row does not exist.
    #[error("not found: {0}")]
    NotFound(String),
    /// The internal connection mutex was poisoned by a panicking thread.
    #[error("store lock poisoned")]
    Poisoned,
}

/// Crate result alias.
pub type Result<T, E = Error> = std::result::Result<T, E>;
