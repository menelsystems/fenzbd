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

/// Whether lower-cased `text` contains any of `hints`.
fn mentions_any(text: &str, hints: &[&str]) -> bool {
    hints.iter().any(|h| text.contains(h))
}

/// Does a rejection message say the account's connection limit is reached? Messages about
/// download volume or quota are excluded: those are account problems, not connection counts.
pub(crate) fn says_connection_limit(text: &str) -> bool {
    const LIMIT_WORDS: &[&str] = &["too many", "connections", "threads", "limit", "exceed"];
    const VOLUME_WORDS: &[&str] = &["download", "byte", "quota"];
    let lower = text.to_ascii_lowercase();
    mentions_any(&lower, LIMIT_WORDS) && !mentions_any(&lower, VOLUME_WORDS)
}

/// Does a rejection message say the account is in use from too many addresses?
pub(crate) fn says_ip_limit(text: &str) -> bool {
    mentions_any(
        &text.to_ascii_lowercase(),
        &["simultaneous ip", "multiple ip"],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_messages() {
        assert!(says_connection_limit(
            "502 too many connections for this user"
        ));
        assert!(says_connection_limit("Thread count exceeded"));
        assert!(says_connection_limit("Connection LIMIT reached"));
        assert!(!says_connection_limit("Daily download limit exceeded"));
        assert!(!says_connection_limit("Byte allowance exceeded"));
        assert!(!says_connection_limit("Quota exhausted, limit hit"));
        assert!(!says_connection_limit("Temporarily unavailable"));
        assert!(says_ip_limit("Account used from multiple IPs"));
        assert!(says_ip_limit("SIMULTANEOUS IP login refused"));
        assert!(!says_ip_limit("too many connections"));
    }
}
