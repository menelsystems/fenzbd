//! Error types.
//!
//! Two layers: [`Error`] covers establishing a connection and anything that breaks the
//! transport; [`ArticleError`] is what per-command methods return, and separates
//! "the server answered, the connection is fine" (`NotFound`, `AuthRequired`, `Server`)
//! from "the connection is gone" (`Connection`).

use std::io;

/// Failure to connect, authenticate, or keep the transport alive.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Socket-level I/O failure (including DNS resolution).
    #[error("i/o error: {0}")]
    Io(#[from] io::Error),
    /// No data (or no connection progress) within the configured timeout.
    #[error("timed out")]
    Timeout,
    /// The peer closed the connection.
    #[error("connection closed by server")]
    Closed,
    /// TLS setup or handshake failure (including certificate verification).
    #[error("tls error: {0}")]
    Tls(String),
    /// The server sent something that is not valid NNTP framing.
    #[error("protocol error: {0}")]
    Protocol(String),
    /// The connection was already broken by an earlier error and must be discarded.
    #[error("connection is broken")]
    Broken,
    /// The server refused the connection (greeting 400/500/502 and similar).
    #[error("server rejected connection: {code} {message}")]
    Rejected {
        /// NNTP status code.
        code: u16,
        /// Text after the status code.
        message: String,
    },
    /// The server refused because this account has too many connections open
    /// (detected from the message text, as sabnzbd does). Callers should reduce
    /// their connection count for this server.
    #[error("too many connections: {code} {message}")]
    TooManyConnections {
        /// NNTP status code.
        code: u16,
        /// Text after the status code.
        message: String,
    },
    /// The server refused because the account is used from multiple IP addresses.
    #[error("account used from too many IP addresses: {code} {message}")]
    TooManyIps {
        /// NNTP status code.
        code: u16,
        /// Text after the status code.
        message: String,
    },
    /// Authentication failed.
    #[error(transparent)]
    Auth(#[from] AuthError),
}

impl Error {
    /// True if retrying later may succeed (network trouble, timeouts, connection
    /// limits) as opposed to a configuration problem such as bad credentials.
    #[must_use]
    pub fn is_transient(&self) -> bool {
        matches!(
            self,
            Error::Io(_)
                | Error::Timeout
                | Error::Closed
                | Error::TooManyConnections { .. }
                | Error::TooManyIps { .. }
        )
    }
}

/// `AUTHINFO` failure.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AuthError {
    /// 481/482: the credentials were refused.
    #[error("authentication rejected: {code} {message}")]
    Rejected {
        /// NNTP status code.
        code: u16,
        /// Text after the status code.
        message: String,
    },
    /// 502: access denied (account disabled, expired, IP blocked, ...).
    #[error("access denied: {code} {message}")]
    AccessDenied {
        /// NNTP status code.
        code: u16,
        /// Text after the status code.
        message: String,
    },
    /// Any other unexpected reply to `AUTHINFO`.
    #[error("unexpected reply to AUTHINFO: {code} {message}")]
    Unexpected {
        /// NNTP status code.
        code: u16,
        /// Text after the status code.
        message: String,
    },
}

/// Result of a per-article or per-group command.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ArticleError {
    /// 430/423/420: the server does not have this article.
    #[error("article not found")]
    NotFound,
    /// 411: no such newsgroup.
    #[error("no such newsgroup")]
    NoSuchGroup,
    /// 412/480: the server wants (re-)authentication. The connection is still usable.
    #[error("authentication required: {message}")]
    AuthRequired {
        /// Text after the status code.
        message: String,
    },
    /// Any other error status. The connection stays usable unless
    /// [`Connection::is_broken`](crate::Connection::is_broken) says otherwise
    /// (400/502/503 mark it broken, since servers close the connection after them).
    #[error("server error: {code} {message}")]
    Server {
        /// NNTP status code.
        code: u16,
        /// Text after the status code.
        message: String,
    },
    /// The transport failed. The connection is broken and must be discarded.
    #[error("connection error: {0}")]
    Connection(#[from] Error),
}

impl ArticleError {
    /// True when the connection can no longer be used after this error.
    ///
    /// Equivalent to checking [`Connection::is_broken`](crate::Connection::is_broken)
    /// after the call, but available from the error alone.
    #[must_use]
    pub fn is_connection_fatal(&self) -> bool {
        match self {
            ArticleError::Connection(_) => true,
            ArticleError::Server { code, .. } => matches!(code, 400 | 502 | 503),
            _ => false,
        }
    }
}

/// Port of sabnzbd's `clues_too_many`: does a rejection message mean "connection limit"?
pub(crate) fn clues_too_many(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    // "download limit exceeded" / quota errors are not connection limits.
    if t.contains("download") || t.contains("byte") || t.contains("quota") {
        return false;
    }
    ["exceed", "connections", "too many", "threads", "limit"]
        .iter()
        .any(|c| t.contains(c))
}

/// Port of sabnzbd's `clues_too_many_ip`.
pub(crate) fn clues_too_many_ip(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    t.contains("simultaneous ip") || t.contains("multiple ip")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn too_many_clues() {
        assert!(clues_too_many("Too many connections"));
        assert!(clues_too_many("Maximum number of threads exceeded"));
        assert!(!clues_too_many("Download limit exceeded"));
        assert!(!clues_too_many("Quota exceeded"));
        assert!(!clues_too_many("Service unavailable"));
        assert!(clues_too_many_ip("Simultaneous IP detected"));
        assert!(!clues_too_many_ip("too many connections"));
    }
}
