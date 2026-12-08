//! Async NNTP client for fenzbd, plus an in-process mock server (feature `mock`).
//!
//! # Usage
//!
//! ```no_run
//! use fenzbd_nntp::{ConnectOptions, Connection, MessageId, TlsMode, Verify};
//!
//! # async fn demo() -> Result<(), Box<dyn std::error::Error>> {
//! let opts = ConnectOptions::new("news.example.com", 563)
//!     .with_tls(TlsMode::Tls { verify: Verify::Strict })
//!     .with_credentials("user", "pass");
//! let mut conn = Connection::connect(&opts).await?;
//! let id = MessageId::new("abc123@example")?;
//! let body = conn.body(&id).await?; // raw, still dot-stuffed bytes
//! println!("{} bytes", body.len());
//!
//! // Pipelined: 8 requests in flight, results in order.
//! let ids = ["a@x", "b@x", "c@x"].map(|s| MessageId::new(s).unwrap());
//! let mut pipe = conn.body_pipelined(ids, 8);
//! while let Some((id, result)) = pipe.next().await {
//!     println!("{id}: {:?}", result.map(|b| b.len()));
//! }
//! drop(pipe);
//! conn.quit().await;
//! # Ok(()) }
//! ```
//!
//! # Design
//!
//! * One [`Connection`] is one socket driven by one task; there is no internal locking.
//! * **Broken connections are explicit.** A transport failure sets
//!   [`Connection::is_broken`] and all later calls fail with `Error::Broken`; callers
//!   discard the connection. Negative NNTP replies (430, 480, ...) keep it usable.
//!   [`ArticleError::is_connection_fatal`] gives the same answer from the error alone.
//! * **Bodies are raw.** [`Body`] keeps NNTP dot-stuffing; `fenzbd-yenc` unstuffs inline.
//! * **Framing** ([`reader`](crate) internals): one `BytesMut`, `memchr::memmem`
//!   terminator search that never rescans old data, zero-copy `Bytes` hand-off.
//! * **TLS**: implicit TLS via `tokio-rustls` with the `ring` crypto provider and
//!   `webpki-roots`. [`Verify`] has three levels (strict / medium = ignore host name /
//!   none). `ConnectOptions::ciphers` (sabnzbd's OpenSSL cipher string) is accepted
//!   but **ignored**; rustls only offers a fixed modern suite set. No STARTTLS.
//! * **Counters**: every socket read adds to an `Arc<AtomicU64>` (supply your own via
//!   [`ConnectOptions::with_byte_counter`] to aggregate per server).
//! * **Speed limiting** is the caller's job; implement [`RateLimiter`] (a token bucket
//!   returning a pause per read) and pass it in the options.
//! * Connect/handshake/read/write all share one idle `timeout`. Happy eyeballs is not
//!   implemented: addresses are tried in turn, ordered by [`IpPreference`].
//!
//! # Mock server
//!
//! Enable feature `mock` (this crate's own tests do) for `mock::MockServer`.

mod connection;
mod error;
mod message_id;
mod options;
mod rate;
mod reader;
mod tls;

#[cfg(feature = "mock")]
pub mod mock;

pub use connection::{Body, BodyPipeline, Connection, GroupInfo, MAX_PIPELINE_DEPTH, Stream};
pub use error::{ArticleError, AuthError, Error};
pub use message_id::{InvalidMessageId, MessageId};
pub use options::{ConnectOptions, IpPreference, TlsMode, Verify};
pub use rate::RateLimiter;
/// Re-exported so callers can pass custom trust anchors without depending on rustls.
pub use rustls::pki_types::CertificateDer;
pub use tls::install_crypto_provider;
