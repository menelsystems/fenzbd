//! The engine ⇄ downloader contract.
//!
//! The engine owns all article bookkeeping; the downloader owns connections. Connection tasks
//! pull batches of [`ArticleRequest`]s from a [`WorkSource`], fetch + decode + write them, and
//! report an [`ArticleOutcome`] per request. The downloader never decides whether an article is
//! "missing" — it only reports what happened on one server; the engine applies the server
//! priority / try-set rules (see `docs/design/core.md`).

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use crate::{ArticleKey, JobKey, Secret, ServerIdx};

/// Where decoded article data goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileTarget {
    /// Owning job.
    pub job: JobKey,
    /// File index within the job.
    pub file: u32,
    /// Path of the sparse working file decoded parts are written into
    /// (`<job_dir>/__ADMIN__/<file>.part`). The engine renames it when the file completes.
    pub part_path: PathBuf,
    /// Final size of the file when known (from the NZB or par2). When set, the downloader
    /// rejects articles whose range extends past it. The yEnc `=ybegin size` is always
    /// checked as well.
    pub expected_size: Option<u64>,
}

/// What a connection should fetch.
#[derive(Debug, Clone)]
pub struct ArticleRequest {
    /// Article identity, echoed back in the outcome.
    pub key: ArticleKey,
    /// Message-id without angle brackets.
    pub message_id: Arc<str>,
    /// Size from the NZB (encoded bytes), used for accounting only.
    pub nzb_bytes: u32,
    /// Destination of the decoded data.
    pub target: Arc<FileTarget>,
    /// Whether this is the file's first article: the downloader then also reports the yEnc
    /// name, total file size and the MD5 of the first 16 KiB of decoded data.
    pub first_of_file: bool,
    /// Pre-check mode: only verify existence (`STAT`), don't download.
    pub stat_only: bool,
}

/// Facts learned from a successfully decoded first article of a file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FirstArticleInfo {
    /// Filename from the yEnc/UU header, if any.
    pub encoded_name: Option<String>,
    /// Total file size from `=ybegin size=`.
    pub file_size: Option<u64>,
    /// MD5 of the first 16 KiB of decoded data (used to match par2 file descriptions).
    pub md5_16k: Option<[u8; 16]>,
}

/// Result of attempting one article on one server.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ArticleResult {
    /// Fetched, decoded and written at `offset`.
    Written {
        /// Byte offset in the file where data was written.
        offset: u64,
        /// Number of decoded bytes written.
        len: u32,
        /// Whether the yEnc CRC32 matched (data is written either way; a bad CRC is
        /// also reported so par2 can account for it).
        crc_ok: bool,
        /// CRC32 of the decoded data.
        crc32: u32,
        /// Present when the request had `first_of_file` set.
        first: Option<Box<FirstArticleInfo>>,
    },
    /// `STAT` succeeded (pre-check mode).
    Exists,
    /// The server says the article does not exist (430/423/…), or it is outside retention.
    NotFound,
    /// The server returned data that could not be decoded at all.
    Undecodable,
    /// Connection-level failure (timeout, reset, protocol error). Not the article's fault:
    /// the engine re-queues it without marking the server as tried, up to a retry limit.
    ConnectionFailed,
    /// The request was abandoned (job removed/paused, shutdown, server reconfigured).
    Cancelled,
    /// Writing the decoded data failed (disk full, permissions). The engine pauses downloads.
    WriteFailed {
        /// Human-readable cause.
        reason: String,
        /// Whether the cause is "no space left on device".
        disk_full: bool,
    },
}

/// One outcome report from the downloader.
#[derive(Debug, Clone)]
pub struct ArticleOutcome {
    /// Which article.
    pub key: ArticleKey,
    /// Which server served (or failed) it.
    pub server: ServerIdx,
    /// What happened.
    pub result: ArticleResult,
    /// Bytes received on the wire for this article (for speed and per-server stats).
    pub wire_bytes: u64,
}

/// Source of work for connection tasks. Implemented by the engine.
pub trait WorkSource: Send + Sync + 'static {
    /// Returns up to `max` articles that `server` may fetch now. An empty vec means nothing is
    /// currently eligible for this server; callers should then await [`Self::wait_for_work`].
    fn next_batch(
        &self,
        server: ServerIdx,
        max: usize,
    ) -> impl Future<Output = Vec<ArticleRequest>> + Send;

    /// Reports outcomes. Must not block (implementations use an unbounded or large channel).
    fn report(&self, outcomes: Vec<ArticleOutcome>);

    /// Reports a server-level state change observed by the downloader (login failure,
    /// unreachable, penalty, recovery). The engine uses it to maintain the set of *active*
    /// servers that dispatch eligibility depends on. Must not block.
    fn server_event(&self, server: ServerIdx, event: ServerEvent);

    /// Resolves when work availability may have changed (job added/resumed, pause lifted,
    /// articles returned to the pool, server table changed).
    ///
    /// Implementations must not lose wakeups: a change that happens after a `next_batch` call
    /// started must make the next `wait_for_work` resolve immediately (e.g. a generation
    /// counter in a `watch` channel, or `Notify` permit semantics).
    fn wait_for_work(&self) -> impl Future<Output = ()> + Send;
}

/// Server-level state changes reported by the downloader.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ServerEvent {
    /// The server accepted a connection and login; it is usable.
    Active,
    /// The server is unusable until `retry_after` elapses (penalty per sabnzbd's
    /// login-failure matrix: bad credentials, too many connections, DNS/connect failure, …).
    /// Required servers are never reported inactive; the downloader pauses instead.
    Inactive {
        /// Human-readable reason (shown in `server_stats`/`status` `serverid` errors).
        reason: String,
        /// Penalty duration.
        retry_after: Duration,
    },
    /// A required server failed: the engine should pause downloading for `resume_after`.
    RequiredServerDown {
        /// Human-readable reason.
        reason: String,
        /// Pause duration (sabnzbd: 5 minutes).
        resume_after: Duration,
    },
    /// Informational warning (e.g. certificate problem, `STAT` unsupported).
    Warning(String),
}

/// TLS verification level (`ssl_verify` in `sabnzbd.ini`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TlsVerify {
    /// `0`: no verification.
    None,
    /// `1`: verify chain, skip hostname.
    Minimal,
    /// `2`: verify chain and hostname, allow partial chains.
    Medium,
    /// `3`: strict (default).
    #[default]
    Strict,
}

/// Everything the downloader needs to know about one server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSpec {
    /// Index used in requests/outcomes.
    pub idx: ServerIdx,
    /// Config section name (`[[name]]`), stable id for stats.
    pub name: String,
    /// Display name.
    pub display_name: String,
    /// Hostname.
    pub host: String,
    /// Port.
    pub port: u16,
    /// Implicit TLS.
    pub tls: bool,
    /// Certificate verification level.
    pub tls_verify: TlsVerify,
    /// Login.
    pub username: Option<Secret>,
    /// Password.
    pub password: Option<Secret>,
    /// Number of connections.
    pub connections: u16,
    /// Lower = preferred.
    pub priority: u8,
    /// Connect/read timeout.
    pub timeout: Duration,
    /// Requests kept in flight per connection.
    pub pipelining: u8,
    /// Retention: articles of jobs older than this are treated as not found on this server
    /// without asking (applied by the engine's dispatcher). `None` = unlimited.
    pub retention: Option<Duration>,
    /// Custom TLS cipher list from the config (informational; rustls picks its own suites).
    pub ssl_ciphers: Option<String>,
    /// Server is required: failures pause instead of skipping it.
    pub required: bool,
    /// Server is optional: deactivate on too many bad connections.
    pub optional: bool,
    /// Bind outgoing connections to this local address, if set.
    pub bind_ip: Option<std::net::IpAddr>,
}
