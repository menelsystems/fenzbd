//! In-process mock NNTP server for tests (cargo feature `mock`).
//!
//! ```no_run
//! # async fn demo() {
//! use fenzbd_nntp::mock::MockServer;
//! use fenzbd_nntp::Connection;
//!
//! let server = MockServer::builder()
//!     .article("a@x", &b"hello\r\n.dotted\r\n"[..]) // stored un-stuffed
//!     .missing("gone@x")
//!     .auth("user", "pass")
//!     .max_connections(2)
//!     .build()
//!     .await;
//! let opts = server.options().with_credentials("user", "pass");
//! let _conn = Connection::connect(&opts).await.unwrap();
//! assert_eq!(server.stats().active_connections, 1);
//! # }
//! ```
//!
//! Behaviour:
//!
//! * Bodies are stored **un-stuffed**; the server dot-stuffs on send and appends the
//!   terminator. A missing trailing CRLF is added.
//! * Commands: `CAPABILITIES`, `MODE READER`, `AUTHINFO USER/PASS`, `GROUP`, `BODY`,
//!   `ARTICLE` (with minimal headers), `HEAD`, `STAT`, `DATE`, `QUIT`; anything else
//!   gets `500`.
//! * Pipelined commands are handled: every complete line in the receive buffer is
//!   answered in order.
//! * Unknown/[`missing`](MockServerBuilder::missing) ids give `430`; going over
//!   [`max_connections`](MockServerBuilder::max_connections) gives
//!   `502 Too many connections` as the greeting; commands needing auth before login give
//!   `480`.
//! * Fault injection: greeting delay, per-command latency, tiny write chunks (to split
//!   packets inside terminators), and dropping the connection after N bytes sent.
//! * Dropping the [`MockServer`] shuts down the listener and all connections.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::{Bytes, BytesMut};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

use crate::options::{ConnectOptions, TlsMode, Verify};

#[derive(Debug, Clone, Default)]
struct Config {
    missing: HashSet<String>,
    auth: Option<(String, String)>,
    max_connections: Option<usize>,
    greeting_delay: Duration,
    latency: Duration,
    fail_after: Option<usize>,
    groups: Vec<String>,
    write_chunk: Option<usize>,
}

#[derive(Debug, Default)]
struct Counters {
    commands: Mutex<HashMap<String, u64>>,
    /// `BODY`/`ARTICLE`/`HEAD`/`STAT` requests per message id (found or not).
    requests: Mutex<HashMap<String, u64>>,
    active: AtomicUsize,
    total: AtomicU64,
    rejected: AtomicU64,
    articles_served: AtomicU64,
    bytes_sent: AtomicU64,
    max_batch: AtomicUsize,
}

#[derive(Debug)]
struct Shared {
    cfg: Config,
    articles: Mutex<HashMap<String, Bytes>>,
    counters: Counters,
}

/// Point-in-time copy of the server's statistics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MockStats {
    /// Upper-cased command verb (`BODY`, `AUTHINFO`, ...) to number received.
    pub commands: HashMap<String, u64>,
    /// Connections currently open (rejected ones excluded).
    pub active_connections: usize,
    /// Connections accepted since start, including rejected ones.
    pub total_connections: u64,
    /// Connections refused with 502 because of `max_connections`.
    pub rejected_connections: u64,
    /// Successful `BODY`/`ARTICLE` responses.
    pub articles_served: u64,
    /// Bytes written to clients.
    pub bytes_sent: u64,
    /// Largest number of complete command lines found in a single socket read:
    /// 1 means the client never had more than one request outstanding.
    pub max_pipeline_batch: usize,
}

impl MockStats {
    /// Number of times `verb` (any case) was received.
    #[must_use]
    pub fn count(&self, verb: &str) -> u64 {
        self.commands
            .get(&verb.to_ascii_uppercase())
            .copied()
            .unwrap_or(0)
    }
}

/// Builder for [`MockServer`].
#[derive(Debug, Default)]
pub struct MockServerBuilder {
    cfg: Config,
    articles: HashMap<String, Bytes>,
    /// `Some` = serve TLS with a certificate for these names.
    tls_names: Option<Vec<String>>,
}

impl MockServerBuilder {
    /// Serve `body` (un-stuffed, as the original article text) for `message_id`.
    #[must_use]
    pub fn article(mut self, message_id: impl AsRef<str>, body: impl Into<Bytes>) -> Self {
        self.articles
            .insert(norm_id(message_id.as_ref()), body.into());
        self
    }

    /// Always answer 430 for this id (the default for every unknown id; useful to
    /// make intent explicit and to override a later-added article).
    #[must_use]
    pub fn missing(mut self, message_id: impl AsRef<str>) -> Self {
        self.cfg.missing.insert(norm_id(message_id.as_ref()));
        self
    }

    /// Require `AUTHINFO` with these credentials before article commands.
    #[must_use]
    pub fn auth(mut self, user: impl Into<String>, pass: impl Into<String>) -> Self {
        self.cfg.auth = Some((user.into(), pass.into()));
        self
    }

    /// Refuse connections beyond `n` with `502 Too many connections`.
    #[must_use]
    pub fn max_connections(mut self, n: usize) -> Self {
        self.cfg.max_connections = Some(n);
        self
    }

    /// Wait this long before sending the greeting.
    #[must_use]
    pub fn greeting_delay(mut self, d: Duration) -> Self {
        self.cfg.greeting_delay = d;
        self
    }

    /// Wait this long before answering each command.
    #[must_use]
    pub fn latency(mut self, d: Duration) -> Self {
        self.cfg.latency = d;
        self
    }

    /// Drop each connection after it has been sent `bytes` bytes in total (the last
    /// write is cut short), simulating a server dying mid-body.
    #[must_use]
    pub fn fail_after(mut self, bytes: usize) -> Self {
        self.cfg.fail_after = Some(bytes);
        self
    }

    /// Serve over implicit TLS with a fresh self-signed certificate for
    /// `localhost`/`127.0.0.1`.
    #[must_use]
    pub fn tls(mut self) -> Self {
        self.tls_names = Some(vec!["localhost".to_owned(), "127.0.0.1".to_owned()]);
        self
    }

    /// Like [`tls`](Self::tls) but with the certificate issued for these DNS names or IP
    /// literals only (to test host name verification).
    #[must_use]
    pub fn tls_names<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.tls_names = Some(names.into_iter().map(Into::into).collect());
        self
    }

    /// Newsgroups that exist (`GROUP` of anything else gives 411). Default: all exist.
    #[must_use]
    pub fn groups<I, S>(mut self, groups: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.cfg.groups = groups.into_iter().map(Into::into).collect();
        self
    }

    /// Send responses in writes of at most `n` bytes, flushing and pausing briefly
    /// between them, so that the client sees many small TCP reads.
    #[must_use]
    pub fn write_chunk(mut self, n: usize) -> Self {
        self.cfg.write_chunk = Some(n.max(1));
        self
    }

    /// Bind to an ephemeral port on 127.0.0.1 and start serving.
    ///
    /// # Panics
    /// If binding or certificate generation fails (this is test support code).
    #[allow(clippy::expect_used)] // test-support code: failing loudly is the point
    pub async fn build(self) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock server");
        let addr = listener.local_addr().expect("local addr");
        let (acceptor, cert) = if let Some(names) = self.tls_names {
            let (a, c) = make_tls(names);
            (Some(a), Some(c))
        } else {
            (None, None)
        };
        let shared = Arc::new(Shared {
            cfg: self.cfg,
            articles: Mutex::new(self.articles),
            counters: Counters::default(),
        });
        let (tx, rx) = watch::channel(false);
        let accept = tokio::spawn(accept_loop(listener, shared.clone(), acceptor, rx));
        MockServer {
            addr,
            shared,
            shutdown: tx,
            accept,
            cert,
        }
    }
}

/// A running mock NNTP server. Shuts down when dropped.
#[derive(Debug)]
pub struct MockServer {
    addr: SocketAddr,
    shared: Arc<Shared>,
    shutdown: watch::Sender<bool>,
    accept: JoinHandle<()>,
    cert: Option<CertificateDer<'static>>,
}

impl MockServer {
    /// Start configuring a server.
    #[must_use]
    pub fn builder() -> MockServerBuilder {
        MockServerBuilder::default()
    }

    /// The listening address (127.0.0.1, ephemeral port).
    #[must_use]
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Connect options pointing at this server: no credentials, short timeout, and for
    /// a TLS server `Verify::None`.
    #[must_use]
    pub fn options(&self) -> ConnectOptions {
        let mut o =
            ConnectOptions::new("127.0.0.1", self.addr.port()).with_timeout(Duration::from_secs(5));
        if self.cert.is_some() {
            o = o.with_tls(TlsMode::Tls {
                verify: Verify::None,
            });
        }
        o
    }

    /// The self-signed certificate (DER) of a TLS server, to be trusted via
    /// [`ConnectOptions::with_extra_root`]. Its names are `localhost` and `127.0.0.1`.
    #[must_use]
    pub fn certificate(&self) -> Option<CertificateDer<'static>> {
        self.cert.clone()
    }

    /// Add or replace an article at runtime.
    #[allow(clippy::expect_used)] // poisoned only if a test already panicked
    pub fn insert_article(&self, message_id: impl AsRef<str>, body: impl Into<Bytes>) {
        self.shared
            .articles
            .lock()
            .expect("articles lock")
            .insert(norm_id(message_id.as_ref()), body.into());
    }

    /// How often `message_id` was asked for (`BODY`/`ARTICLE`/`HEAD`/`STAT`), whether or
    /// not the server had it.
    #[must_use]
    #[allow(clippy::expect_used)] // poisoned only if a test already panicked
    pub fn requests(&self, message_id: impl AsRef<str>) -> u64 {
        self.shared
            .counters
            .requests
            .lock()
            .expect("requests lock")
            .get(&norm_id(message_id.as_ref()))
            .copied()
            .unwrap_or(0)
    }

    /// Snapshot of the statistics.
    #[must_use]
    #[allow(clippy::expect_used)] // poisoned only if a test already panicked
    pub fn stats(&self) -> MockStats {
        let c = &self.shared.counters;
        MockStats {
            commands: c.commands.lock().expect("stats lock").clone(),
            active_connections: c.active.load(Ordering::SeqCst),
            total_connections: c.total.load(Ordering::SeqCst),
            rejected_connections: c.rejected.load(Ordering::SeqCst),
            articles_served: c.articles_served.load(Ordering::SeqCst),
            bytes_sent: c.bytes_sent.load(Ordering::SeqCst),
            max_pipeline_batch: c.max_batch.load(Ordering::SeqCst),
        }
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        let _ = self.shutdown.send(true);
        self.accept.abort();
    }
}

fn norm_id(id: &str) -> String {
    id.strip_prefix('<')
        .and_then(|r| r.strip_suffix('>'))
        .unwrap_or(id)
        .to_owned()
}

#[allow(clippy::expect_used, deprecated)] // test-support code
fn make_tls(names: Vec<String>) -> (TlsAcceptor, CertificateDer<'static>) {
    let ck = rcgen::generate_simple_self_signed(names).expect("generate certificate");
    let cert = ck.cert.der().clone();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(ck.signing_key.serialize_der()));
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("protocol versions")
        .with_no_client_auth()
        .with_single_cert(vec![cert.clone()], key)
        .expect("server config");
    (TlsAcceptor::from(Arc::new(config)), cert)
}

async fn accept_loop(
    listener: TcpListener,
    shared: Arc<Shared>,
    tls: Option<TlsAcceptor>,
    shutdown: watch::Receiver<bool>,
) {
    loop {
        let Ok((tcp, _)) = listener.accept().await else {
            return;
        };
        let _ = tcp.set_nodelay(true);
        shared.counters.total.fetch_add(1, Ordering::SeqCst);
        let prev = shared.counters.active.fetch_add(1, Ordering::SeqCst);
        let over_limit = shared.cfg.max_connections.is_some_and(|m| prev >= m);
        if over_limit {
            // Rejected connections are not "active".
            shared.counters.active.fetch_sub(1, Ordering::SeqCst);
            shared.counters.rejected.fetch_add(1, Ordering::SeqCst);
        }
        let guard = (!over_limit).then(|| ActiveGuard(shared.clone()));
        let shared = shared.clone();
        let tls = tls.clone();
        let mut rx = shutdown.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let work = async {
                if let Some(acceptor) = tls {
                    if let Ok(s) = acceptor.accept(tcp).await {
                        serve(s, shared, over_limit).await;
                    }
                } else {
                    serve(tcp, shared, over_limit).await;
                }
            };
            tokio::select! {
                () = work => {}
                _ = rx.wait_for(|stop| *stop) => {}
            }
        });
    }
}

struct ActiveGuard(Arc<Shared>);
impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.counters.active.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Writer applying chunking and fail-after.
struct Out<S> {
    s: S,
    shared: Arc<Shared>,
    sent: usize,
}

impl<S: AsyncWrite + Unpin> Out<S> {
    async fn send(&mut self, data: &[u8]) -> std::io::Result<()> {
        let cfg = &self.shared.cfg;
        let mut data = data;
        let mut cut = false;
        if let Some(limit) = cfg.fail_after {
            let room = limit.saturating_sub(self.sent);
            if data.len() > room {
                data = &data[..room];
                cut = true;
            }
        }
        let chunk = cfg.write_chunk.unwrap_or(usize::MAX);
        for piece in data.chunks(chunk.min(data.len().max(1))) {
            self.s.write_all(piece).await?;
            self.s.flush().await?;
            self.sent += piece.len();
            self.shared
                .counters
                .bytes_sent
                .fetch_add(piece.len() as u64, Ordering::SeqCst);
            if cfg.write_chunk.is_some() {
                tokio::time::sleep(Duration::from_micros(300)).await;
            }
        }
        if cut {
            return Err(std::io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }
}

async fn serve<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    shared: Arc<Shared>,
    over_limit: bool,
) {
    let mut out = Out {
        s: stream,
        shared: shared.clone(),
        sent: 0,
    };
    if over_limit {
        if !shared.cfg.latency.is_zero() {
            tokio::time::sleep(shared.cfg.latency).await;
        }
        let _ = out.send(b"502 Too many connections\r\n").await;
        return;
    }
    let _ = run_session(&mut out, &shared).await;
}

async fn run_session<S: AsyncRead + AsyncWrite + Unpin>(
    out: &mut Out<S>,
    shared: &Arc<Shared>,
) -> std::io::Result<()> {
    let cfg = &shared.cfg;
    if !cfg.greeting_delay.is_zero() {
        tokio::time::sleep(cfg.greeting_delay).await;
    }
    out.send(b"200 Mock NNTP server ready (posting allowed)\r\n")
        .await?;

    let mut authed = cfg.auth.is_none();
    let mut user: Option<String> = None;
    let mut buf = BytesMut::with_capacity(4096);
    loop {
        if out.s.read_buf(&mut buf).await? == 0 {
            return Ok(());
        }
        let mut lines = Vec::new();
        while let Some(p) = memchr::memchr(b'\n', &buf) {
            let line = buf.split_to(p + 1);
            lines.push(String::from_utf8_lossy(&line).trim_end().to_owned());
        }
        shared
            .counters
            .max_batch
            .fetch_max(lines.len(), Ordering::SeqCst);
        for line in lines {
            if !cfg.latency.is_zero() {
                tokio::time::sleep(cfg.latency).await;
            }
            let (verb, arg) = match line.split_once(' ') {
                Some((v, a)) => (v.to_ascii_uppercase(), a.trim().to_owned()),
                None => (line.to_ascii_uppercase(), String::new()),
            };
            #[allow(clippy::expect_used)]
            {
                *shared
                    .counters
                    .commands
                    .lock()
                    .expect("stats lock")
                    .entry(verb.clone())
                    .or_default() += 1;
            }
            let needs_auth = matches!(
                verb.as_str(),
                "GROUP" | "BODY" | "ARTICLE" | "HEAD" | "STAT"
            );
            if needs_auth && !authed {
                out.send(b"480 Authentication required\r\n").await?;
                continue;
            }
            match verb.as_str() {
                "CAPABILITIES" => {
                    out.send(
                        b"101 Capability list:\r\nVERSION 2\r\nREADER\r\nAUTHINFO USER\r\n.\r\n",
                    )
                    .await?;
                }
                "MODE" => out.send(b"200 Reader mode, posting allowed\r\n").await?,
                "DATE" => out.send(b"111 20240101000000\r\n").await?,
                "QUIT" => {
                    out.send(b"205 Goodbye\r\n").await?;
                    return Ok(());
                }
                "AUTHINFO" => {
                    let (sub, val) = arg.split_once(' ').unwrap_or((arg.as_str(), ""));
                    match (sub.to_ascii_uppercase().as_str(), &cfg.auth) {
                        ("USER", Some(_)) => {
                            user = Some(val.to_owned());
                            out.send(b"381 Password required\r\n").await?;
                        }
                        ("USER", None) => out.send(b"281 Authentication accepted\r\n").await?,
                        ("PASS", Some((u, p))) => {
                            if user.as_deref() == Some(u.as_str()) && val == p {
                                authed = true;
                                out.send(b"281 Authentication accepted\r\n").await?;
                            } else {
                                out.send(b"481 Authentication failed\r\n").await?;
                            }
                        }
                        ("PASS", None) => out.send(b"281 Authentication accepted\r\n").await?,
                        _ => out.send(b"501 Syntax error\r\n").await?,
                    }
                }
                "GROUP" => {
                    if cfg.groups.is_empty() || cfg.groups.contains(&arg) {
                        out.send(format!("211 1000 1 1000 {arg}\r\n").as_bytes())
                            .await?;
                    } else {
                        out.send(b"411 No such newsgroup\r\n").await?;
                    }
                }
                "BODY" | "ARTICLE" | "HEAD" | "STAT" => {
                    let id = norm_id(&arg);
                    #[allow(clippy::expect_used)]
                    {
                        *shared
                            .counters
                            .requests
                            .lock()
                            .expect("requests lock")
                            .entry(id.clone())
                            .or_default() += 1;
                    }
                    #[allow(clippy::expect_used)]
                    let body = if cfg.missing.contains(&id) {
                        None
                    } else {
                        shared
                            .articles
                            .lock()
                            .expect("articles lock")
                            .get(&id)
                            .cloned()
                    };
                    let Some(body) = body else {
                        out.send(b"430 No such article\r\n").await?;
                        continue;
                    };
                    let reply = render(&verb, &id, &body);
                    if matches!(verb.as_str(), "BODY" | "ARTICLE") {
                        shared
                            .counters
                            .articles_served
                            .fetch_add(1, Ordering::SeqCst);
                    }
                    out.send(&reply).await?;
                }
                _ => out.send(b"500 Unknown command\r\n").await?,
            }
        }
    }
}

fn headers(id: &str) -> String {
    format!(
        "Message-ID: <{id}>\r\nNewsgroups: alt.binaries.test\r\nSubject: mock article\r\nFrom: mock@example.invalid\r\n"
    )
}

fn render(verb: &str, id: &str, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 256);
    match verb {
        "STAT" => out.extend_from_slice(format!("223 0 <{id}>\r\n").as_bytes()),
        "HEAD" => {
            out.extend_from_slice(format!("221 0 <{id}>\r\n{}.\r\n", headers(id)).as_bytes());
        }
        "BODY" => {
            out.extend_from_slice(format!("222 0 <{id}>\r\n").as_bytes());
            dot_stuff_into(body, &mut out);
            out.extend_from_slice(b".\r\n");
        }
        _ => {
            out.extend_from_slice(format!("220 0 <{id}>\r\n{}\r\n", headers(id)).as_bytes());
            dot_stuff_into(body, &mut out);
            out.extend_from_slice(b".\r\n");
        }
    }
    out
}

/// Dot-stuff `body` (prefix every line that starts with `.`), normalise bare LF to
/// CRLF, and make sure it ends with CRLF.
pub fn dot_stuff_into(body: &[u8], out: &mut Vec<u8>) {
    let mut at_line_start = true;
    let mut prev = 0u8;
    for &b in body {
        if at_line_start && b == b'.' {
            out.push(b'.');
        }
        if b == b'\n' && prev != b'\r' {
            out.push(b'\r'); // normalise bare LF to CRLF
        }
        out.push(b);
        at_line_start = b == b'\n';
        prev = b;
    }
    if !body.is_empty() && !at_line_start {
        out.extend_from_slice(b"\r\n");
    }
}
