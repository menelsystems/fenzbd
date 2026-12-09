//! The NNTP client connection.

use std::collections::VecDeque;
use std::fmt;
use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use bytes::Bytes;
use rustls::pki_types::ServerName;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;

use crate::error::{ArticleError, AuthError, Error, says_connection_limit, says_ip_limit};
use crate::message_id::MessageId;
use crate::options::{ConnectOptions, IpPreference, TlsMode};
use crate::reader::{FrameReader, Status};
use crate::tls;

/// Anything a [`Connection`] can run over.
pub trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

/// Upper bound for the pipelining depth. Commands are ~70 bytes each, so this keeps
/// everything we write ahead comfortably inside the socket send buffer (no write/read
/// deadlock with a server that is busy sending us a body).
pub const MAX_PIPELINE_DEPTH: usize = 256;

/// The raw payload of a `BODY` response.
///
/// **Contract with `fenzbd-yenc`:** the bytes are exactly what was on the wire between
/// the status line and the terminating `.\r\n` line:
///
/// * lines are CRLF-terminated, and the final line's CRLF is **kept**;
/// * NNTP dot-stuffing is **still present** (a data line starting with `.` has an extra
///   leading `.`); the yEnc decoder removes it inline while decoding, which saves a
///   full extra pass and copy over the article;
/// * the terminator line `.\r\n` has been removed.
///
/// An empty body is a zero-length `Body`. The bytes are a zero-copy slice of the
/// connection's read buffer.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Body(Bytes);

impl Body {
    /// Wrap raw bytes (mainly for tests of downstream crates).
    #[must_use]
    pub fn from_bytes(bytes: Bytes) -> Self {
        Body(bytes)
    }

    /// The raw, still dot-stuffed bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Take the underlying shared buffer.
    #[must_use]
    pub fn into_bytes(self) -> Bytes {
        self.0
    }
}

impl Deref for Body {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl AsRef<[u8]> for Body {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Body({} bytes)", self.0.len())
    }
}

/// Reply to `GROUP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupInfo {
    /// Estimated article count.
    pub count: u64,
    /// Lowest article number.
    pub low: u64,
    /// Highest article number.
    pub high: u64,
}

/// A logged-in NNTP connection.
///
/// ## Broken connections
///
/// Any transport failure (I/O error, timeout, EOF, framing error) *breaks* the
/// connection: [`is_broken`](Connection::is_broken) turns true and every later command
/// fails immediately with `Connection(Error::Broken)`. The owner must drop it and open a
/// new one. Protocol-level negative replies such as `430 no such article` do **not**
/// break it.
///
/// ## Cancel safety
///
/// Commands are **not** resumable, but cancelling them is detected: each command
/// records that a reply is owed before its first await and clears that only after the
/// complete reply was read. A future dropped in between (e.g. by
/// `tokio::time::timeout` or `select!`) therefore leaves
/// [`is_broken`](Connection::is_broken) true, and the connection must be discarded.
pub struct Connection {
    rd: FrameReader<Box<dyn Stream>>,
    broken: bool,
    /// Replies still owed by the server (requests written or being written).
    owed: usize,
    article_timeout: Duration,
    counter: Arc<AtomicU64>,
}

impl fmt::Debug for Connection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Connection")
            .field("broken", &self.is_broken())
            .field("bytes_received", &self.counter.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

impl Connection {
    /// Connect (TCP, then TLS if configured), read the greeting, authenticate if
    /// credentials are set, and send `GROUP` if configured.
    ///
    /// # Errors
    /// See [`Error`]; in particular [`Error::TooManyConnections`] when the server's
    /// refusal text indicates a connection limit and [`Error::Auth`] for bad credentials.
    pub async fn connect(opts: &ConnectOptions) -> Result<Connection, Error> {
        let tcp = connect_tcp(opts).await?;
        // Small request lines must not wait for Nagle.
        tcp.set_nodelay(true)?;
        let stream: Box<dyn Stream> = match opts.tls {
            TlsMode::None => Box::new(tcp),
            TlsMode::Tls { verify } => {
                if opts.ciphers.is_some() {
                    tracing::warn!("custom TLS ciphers are ignored (rustls fixed suite set)");
                }
                let config = tls::client_config(verify, &opts.extra_roots)?;
                let name = ServerName::try_from(opts.host.clone())
                    .map_err(|e| Error::Tls(format!("invalid server name {:?}: {e}", opts.host)))?;
                let tls = tokio::time::timeout(
                    opts.timeout,
                    TlsConnector::from(config).connect(name, tcp),
                )
                .await
                .map_err(|_| Error::Timeout)?
                .map_err(|e| Error::Tls(e.to_string()))?;
                Box::new(tls)
            }
        };
        Connection::establish(stream, opts).await
    }

    /// Run the NNTP handshake (greeting, auth, optional GROUP) over an already
    /// connected stream. `opts` supplies credentials, timeout, counter and limiter;
    /// host/port/TLS settings are ignored. Useful for custom transports and tests.
    ///
    /// # Errors
    /// Same as [`connect`](Connection::connect).
    pub async fn establish(
        stream: impl Stream + 'static,
        opts: &ConnectOptions,
    ) -> Result<Connection, Error> {
        let counter = opts.byte_counter.clone().unwrap_or_default();
        let boxed: Box<dyn Stream> = Box::new(stream);
        let mut conn = Connection {
            rd: FrameReader::new(
                boxed,
                opts.timeout,
                opts.max_body_size,
                counter.clone(),
                opts.rate_limiter.clone(),
            ),
            broken: false,
            owed: 0,
            article_timeout: opts.article_timeout,
            counter,
        };

        let greeting = conn.rd.read_status().await?;
        match greeting.code {
            200 | 201 => {}
            100..=399 => {
                return Err(Error::Protocol(format!(
                    "unexpected greeting: {} {}",
                    greeting.code, greeting.message
                )));
            }
            code => return Err(rejection(code, greeting.message)),
        }

        if let Some(user) = &opts.username {
            conn.authenticate(user, opts.password.as_deref().unwrap_or(""))
                .await?;
        }

        if let Some(group) = &opts.group {
            conn.group(group).await.map_err(|e| match e {
                ArticleError::Connection(e) => e,
                ArticleError::NoSuchGroup => Error::Rejected {
                    code: 411,
                    message: format!("no such newsgroup {group}"),
                },
                ArticleError::AuthRequired { message } => Error::Rejected { code: 480, message },
                ArticleError::Server { code, message } => Error::Rejected { code, message },
                ArticleError::NotFound => Error::Rejected {
                    code: 411,
                    message: "no such newsgroup".into(),
                },
            })?;
        }
        Ok(conn)
    }

    async fn authenticate(&mut self, user: &str, pass: &str) -> Result<(), Error> {
        reject_crlf(user)?;
        reject_crlf(pass)?;
        self.rd
            .write_all(format!("AUTHINFO USER {user}\r\n").as_bytes())
            .await?;
        let r = self.rd.read_status().await?;
        match r.code {
            281 => return Ok(()),
            381 => {}
            _ => return Err(auth_failure(r)),
        }
        self.rd
            .write_all(format!("AUTHINFO PASS {pass}\r\n").as_bytes())
            .await?;
        let r = self.rd.read_status().await?;
        match r.code {
            281 => Ok(()),
            _ => Err(auth_failure(r)),
        }
    }

    /// True once a transport error has occurred, or a command was cancelled before its
    /// reply was fully read; the connection must be dropped.
    #[must_use]
    pub fn is_broken(&self) -> bool {
        self.broken || self.owed > 0
    }

    /// Shared counter of bytes read from the socket (greeting included). Cheap to
    /// read from another task, e.g. a speed meter.
    #[must_use]
    pub fn byte_counter(&self) -> Arc<AtomicU64> {
        self.counter.clone()
    }

    /// Bytes read from the socket so far.
    #[must_use]
    pub fn bytes_received(&self) -> u64 {
        self.counter.load(Ordering::Relaxed)
    }

    // ---- low-level helpers -------------------------------------------------------

    /// Ready for a new standalone command: not broken and no reply outstanding.
    fn usable(&self) -> Result<(), ArticleError> {
        if self.broken || self.owed > 0 {
            Err(ArticleError::Connection(Error::Broken))
        } else {
            Ok(())
        }
    }

    /// Not broken (replies may still be owed; used when reading them).
    fn check_open(&self) -> Result<(), ArticleError> {
        if self.broken {
            Err(ArticleError::Connection(Error::Broken))
        } else {
            Ok(())
        }
    }

    /// Record a transport failure.
    fn break_with(&mut self, e: Error) -> ArticleError {
        self.broken = true;
        ArticleError::Connection(e)
    }

    /// Write `n` requests. `owed` is raised **before the first await**, so if this
    /// future is dropped mid-write the connection reads as broken.
    async fn write_requests(&mut self, data: &str, n: usize) -> Result<(), Error> {
        self.owed += n;
        match self.rd.write_all(data.as_bytes()).await {
            Ok(()) => Ok(()),
            Err(e) => {
                self.broken = true;
                Err(e)
            }
        }
    }

    async fn send(&mut self, line: &str) -> Result<(), ArticleError> {
        self.usable()?;
        self.write_requests(line, 1)
            .await
            .map_err(ArticleError::Connection)
    }

    /// One complete reply has been consumed.
    fn done(&mut self) {
        self.owed = self.owed.saturating_sub(1);
    }

    async fn status(&mut self) -> Result<Status, ArticleError> {
        match self.rd.read_status().await {
            Ok(s) => Ok(s),
            Err(e) => Err(self.break_with(e)),
        }
    }

    /// Map an unexpected status to an [`ArticleError`]. Codes outside 4xx/5xx here
    /// (including 1xx and surprise 2xx/3xx) are protocol errors that break the
    /// connection; 400/502/503 break it too since servers hang up after them.
    fn error_for(&mut self, st: Status) -> ArticleError {
        if !(400..600).contains(&st.code) {
            return self.unexpected("command", &st);
        }
        self.done();
        match st.code {
            430 | 423 | 420 => ArticleError::NotFound,
            411 => ArticleError::NoSuchGroup,
            412 | 480 => ArticleError::AuthRequired {
                message: st.message,
            },
            code => {
                if matches!(code, 400 | 502 | 503) {
                    self.broken = true;
                }
                ArticleError::Server {
                    code,
                    message: st.message,
                }
            }
        }
    }

    fn unexpected(&mut self, what: &str, st: &Status) -> ArticleError {
        self.break_with(Error::Protocol(format!(
            "unexpected reply to {what}: {} {}",
            st.code, st.message
        )))
    }

    // ---- commands ----------------------------------------------------------------
    //
    // Cancel safety: every command raises `owed` before its first await and lowers it
    // only after the complete reply was read, so dropping a command future at any await
    // point leaves `is_broken()` true instead of a silently desynchronised stream.

    /// `GROUP <name>`.
    ///
    /// # Errors
    /// [`ArticleError::NoSuchGroup`] for 411, or a connection error.
    pub async fn group(&mut self, name: &str) -> Result<GroupInfo, ArticleError> {
        reject_crlf(name).map_err(ArticleError::Connection)?;
        self.send(&format!("GROUP {name}\r\n")).await?;
        let st = self.status().await?;
        if st.code != 211 {
            return Err(self.error_for(st));
        }
        // "211 count low high name"
        let mut nums = st
            .message
            .split_ascii_whitespace()
            .map(|n| n.parse::<u64>().ok());
        match (
            nums.next().flatten(),
            nums.next().flatten(),
            nums.next().flatten(),
        ) {
            (Some(count), Some(low), Some(high)) => {
                self.done();
                Ok(GroupInfo { count, low, high })
            }
            _ => Err(self.unexpected("GROUP", &st)),
        }
    }

    /// `STAT <id>`: does the server have the article?
    ///
    /// # Errors
    /// [`ArticleError::NotFound`] if not, or any other [`ArticleError`].
    pub async fn stat(&mut self, id: &MessageId) -> Result<(), ArticleError> {
        self.send(&format!("STAT {id}\r\n")).await?;
        let st = self.status().await?;
        if st.code == 223 {
            self.done();
            Ok(())
        } else {
            Err(self.error_for(st))
        }
    }

    /// `BODY <id>`: fetch the raw article body. See [`Body`] for the exact byte contract.
    ///
    /// Reading the reply is bounded by both the per-read idle timeout and the overall
    /// [`article_timeout`](ConnectOptions::article_timeout).
    ///
    /// # Errors
    /// [`ArticleError::NotFound`] for 430/423/420; [`ArticleError::AuthRequired`] for
    /// 412/480; other statuses as [`ArticleError::Server`]; transport failures as
    /// [`ArticleError::Connection`] (and the connection is then broken).
    pub async fn body(&mut self, id: &MessageId) -> Result<Body, ArticleError> {
        self.send(&format!("BODY {id}\r\n")).await?;
        self.recv_body().await
    }

    async fn recv_body(&mut self) -> Result<Body, ArticleError> {
        self.check_open()?;
        let deadline = self.article_timeout;
        match tokio::time::timeout(deadline, self.recv_body_inner()).await {
            Ok(r) => r,
            Err(_) => Err(self.break_with(Error::Timeout)),
        }
    }

    async fn recv_body_inner(&mut self) -> Result<Body, ArticleError> {
        let st = self.status().await?;
        if st.code == 222 {
            match self.rd.read_block().await {
                Ok(b) => {
                    self.done();
                    Ok(Body(b))
                }
                Err(e) => Err(self.break_with(e)),
            }
        } else {
            Err(self.error_for(st))
        }
    }

    /// Fetch many bodies with up to `depth` requests in flight (RFC 3977 section 3.5
    /// pipelining; sabnzbd's `pipelining_requests`). Results come back **in request
    /// order** from [`BodyPipeline::next`]. `depth` is clamped to
    /// `1..=`[`MAX_PIPELINE_DEPTH`]; depth 1 behaves like sequential `body` calls.
    /// Requests are topped up in batches, one write per batch.
    ///
    /// The pipeline mutably borrows the connection, so it cannot be interleaved with
    /// other commands. Dropping it (or a pending `next()` future) with replies
    /// outstanding leaves the connection **broken**; use [`BodyPipeline::finish`] to
    /// drain instead.
    pub fn body_pipelined<I>(&mut self, ids: I, depth: usize) -> BodyPipeline<'_, I::IntoIter>
    where
        I: IntoIterator<Item = MessageId>,
    {
        BodyPipeline {
            conn: self,
            ids: ids.into_iter(),
            inflight: VecDeque::new(),
            send_err: None,
            depth: depth.clamp(1, MAX_PIPELINE_DEPTH),
        }
    }

    /// Say `QUIT` and close. Best effort: errors are ignored since the connection is
    /// being discarded anyway.
    pub async fn quit(mut self) {
        if self.send("QUIT\r\n").await.is_ok() {
            // Wait briefly for 205 so the server sees a clean close.
            let _ = tokio::time::timeout(Duration::from_secs(2), self.rd.read_status()).await;
        }
    }
}

/// In-order stream of pipelined `BODY` results. Created by [`Connection::body_pipelined`].
///
/// Not a `futures::Stream` (to avoid the dependency); call [`next`](BodyPipeline::next)
/// in a loop. Cancelling `next` breaks the connection (see [`Connection::is_broken`])
/// rather than corrupting results.
pub struct BodyPipeline<'c, I: Iterator<Item = MessageId>> {
    conn: &'c mut Connection,
    ids: I,
    /// Ids whose request was written (or being written), oldest first.
    inflight: VecDeque<MessageId>,
    /// The real error from a failed batch write, reported on the first affected id.
    send_err: Option<Error>,
    depth: usize,
}

impl<I: Iterator<Item = MessageId>> fmt::Debug for BodyPipeline<'_, I> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BodyPipeline")
            .field("in_flight", &self.inflight.len())
            .field("depth", &self.depth)
            .finish_non_exhaustive()
    }
}

impl<I: Iterator<Item = MessageId>> BodyPipeline<'_, I> {
    /// Top the pipeline up to `depth` with a single write.
    async fn fill(&mut self) {
        if self.conn.broken || self.send_err.is_some() {
            return;
        }
        let mut batch = String::new();
        let mut n = 0;
        while self.inflight.len() < self.depth {
            let Some(id) = self.ids.next() else { break };
            batch.push_str(&format!("BODY {id}\r\n"));
            self.inflight.push_back(id);
            n += 1;
        }
        if n > 0
            && let Err(e) = self.conn.write_requests(&batch, n).await
        {
            self.send_err = Some(e);
        }
    }

    /// Next result, in request order, or `None` when every id has been answered
    /// (or the connection broke and all in-flight requests have been reported).
    ///
    /// After a connection failure the first affected id gets the real error, the
    /// remaining in-flight ones `Connection(Error::Broken)`; ids never sent are available
    /// from [`into_unsent`](BodyPipeline::into_unsent).
    pub async fn next(&mut self) -> Option<(MessageId, Result<Body, ArticleError>)> {
        self.fill().await;
        if self.inflight.is_empty() {
            return None;
        }
        let result = match self.send_err.take() {
            Some(e) => Err(ArticleError::Connection(e)),
            None => self.conn.recv_body().await,
        };
        // Pop only once the reply is complete, so a cancelled `next` loses nothing.
        let id = self.inflight.pop_front()?;
        Some((id, result))
    }

    /// Ids that were never sent, to be re-queued after a connection failure.
    /// (In-flight ids were already reported by [`next`](BodyPipeline::next).)
    #[must_use]
    pub fn into_unsent(self) -> Vec<MessageId> {
        self.ids.collect()
    }

    /// Read and discard whatever is still in flight (sending nothing new), leaving the
    /// connection reusable if it is still healthy.
    pub async fn finish(mut self) {
        while !self.inflight.is_empty() {
            let _ = self.conn.recv_body().await;
            self.inflight.pop_front();
        }
    }
}

// ---- free functions ----------------------------------------------------------------

fn reject_crlf(s: &str) -> Result<(), Error> {
    if s.contains(['\r', '\n']) {
        Err(Error::Protocol(
            "CR/LF not allowed in command argument".into(),
        ))
    } else {
        Ok(())
    }
}

/// Classify a refusal to connect/log in, as sabnzbd's downloader does from the text.
fn rejection(code: u16, message: String) -> Error {
    if matches!(code, 502 | 481 | 482) && says_ip_limit(&message) {
        Error::TooManyIps { code, message }
    } else if matches!(code, 502 | 400 | 481 | 482) && says_connection_limit(&message) {
        Error::TooManyConnections { code, message }
    } else {
        Error::Rejected { code, message }
    }
}

fn auth_failure(st: Status) -> Error {
    let Status { code, message } = st;
    match code {
        481 | 482 => match rejection(code, message) {
            Error::Rejected { code, message } => AuthError::Rejected { code, message }.into(),
            other => other,
        },
        502 => match rejection(code, message) {
            Error::Rejected { code, message } => AuthError::AccessDenied { code, message }.into(),
            other => other,
        },
        400 | 500 => rejection(code, message),
        _ => AuthError::Unexpected { code, message }.into(),
    }
}

/// DNS plus all connection attempts share one `opts.timeout` deadline.
async fn connect_tcp(opts: &ConnectOptions) -> Result<TcpStream, Error> {
    tokio::time::timeout(opts.timeout, connect_tcp_inner(opts))
        .await
        .map_err(|_| Error::Timeout)?
}

async fn connect_tcp_inner(opts: &ConnectOptions) -> Result<TcpStream, Error> {
    let addrs = tokio::net::lookup_host((opts.host.as_str(), opts.port)).await?;
    let addrs = order_addrs(addrs.collect(), opts.ip);
    if addrs.is_empty() {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("no usable address for {} with {:?}", opts.host, opts.ip),
        )));
    }
    let mut last = None;
    for addr in addrs {
        match TcpStream::connect(addr).await {
            Ok(s) => return Ok(s),
            Err(e) => last = Some(Error::Io(e)),
        }
    }
    Err(last.unwrap_or(Error::Timeout))
}

fn order_addrs(mut addrs: Vec<SocketAddr>, pref: IpPreference) -> Vec<SocketAddr> {
    match pref {
        IpPreference::Any => {}
        IpPreference::V4Only => addrs.retain(SocketAddr::is_ipv4),
        IpPreference::V6Only => addrs.retain(SocketAddr::is_ipv6),
        IpPreference::PreferV4 => addrs.sort_by_key(|a| !a.is_ipv4()),
        IpPreference::PreferV6 => addrs.sort_by_key(|a| !a.is_ipv6()),
    }
    addrs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn address_ordering() {
        let v4: SocketAddr = "1.2.3.4:119".parse().unwrap();
        let v6: SocketAddr = "[::1]:119".parse().unwrap();
        let all = vec![v6, v4, v6];
        assert_eq!(order_addrs(all.clone(), IpPreference::Any), all);
        assert_eq!(order_addrs(all.clone(), IpPreference::V4Only), vec![v4]);
        assert_eq!(order_addrs(all.clone(), IpPreference::V6Only), vec![v6, v6]);
        assert_eq!(order_addrs(all, IpPreference::PreferV4)[0], v4);
        assert_eq!(order_addrs(vec![v4, v6], IpPreference::PreferV6)[0], v6);
    }

    #[test]
    fn rejection_classification() {
        assert!(matches!(
            rejection(502, "Too many connections".into()),
            Error::TooManyConnections { .. }
        ));
        assert!(matches!(
            rejection(400, "max connections exceeded".into()),
            Error::TooManyConnections { .. }
        ));
        assert!(matches!(
            rejection(502, "Simultaneous IP".into()),
            Error::TooManyIps { .. }
        ));
        assert!(matches!(
            rejection(502, "Access denied".into()),
            Error::Rejected { .. }
        ));
        assert!(matches!(
            rejection(500, "too many".into()),
            Error::Rejected { .. }
        ));
    }

    #[test]
    fn auth_classification() {
        assert!(matches!(
            auth_failure(Status {
                code: 481,
                message: "bad".into()
            }),
            Error::Auth(AuthError::Rejected { .. })
        ));
        assert!(matches!(
            auth_failure(Status {
                code: 482,
                message: "bad".into()
            }),
            Error::Auth(AuthError::Rejected { .. })
        ));
        assert!(matches!(
            auth_failure(Status {
                code: 502,
                message: "nope".into()
            }),
            Error::Auth(AuthError::AccessDenied { .. })
        ));
        assert!(matches!(
            auth_failure(Status {
                code: 502,
                message: "too many connections".into()
            }),
            Error::TooManyConnections { .. }
        ));
        assert!(matches!(
            auth_failure(Status {
                code: 481,
                message: "too many connections".into()
            }),
            Error::TooManyConnections { .. }
        ));
        assert!(matches!(
            auth_failure(Status {
                code: 333,
                message: "?".into()
            }),
            Error::Auth(AuthError::Unexpected { .. })
        ));
    }
}
