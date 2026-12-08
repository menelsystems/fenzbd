//! Connection options.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;
use std::time::Duration;

use rustls::pki_types::CertificateDer;

use crate::rate::RateLimiter;

/// Certificate verification level (sabnzbd's `ssl_verify` 2 / 1 / 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Verify {
    /// Verify the chain against the trust roots **and** that the certificate matches
    /// the host name.
    #[default]
    Strict,
    /// Verify the chain, but accept a certificate issued for a different host name
    /// (sabnzbd's "medium").
    Medium,
    /// Accept any certificate.
    None,
}

/// Transport security.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TlsMode {
    /// Plain TCP.
    #[default]
    None,
    /// Implicit TLS (the connection starts with a handshake, port 563 style).
    /// STARTTLS is not supported.
    Tls {
        /// How strictly to verify the server certificate.
        verify: Verify,
    },
}

/// Which IP families to use when resolving the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum IpPreference {
    /// Try addresses in resolver order.
    #[default]
    Any,
    /// Only IPv4.
    V4Only,
    /// Only IPv6.
    V6Only,
    /// Try IPv4 addresses first, then IPv6.
    PreferV4,
    /// Try IPv6 addresses first, then IPv4.
    PreferV6,
}

/// Everything needed to open and log in to one NNTP connection.
///
/// Construct with [`ConnectOptions::new`] and the `with_*` methods; fields are public
/// for reading and for in-place modification.
#[derive(Clone)]
#[non_exhaustive]
pub struct ConnectOptions {
    /// Host name or IP literal. Also used for SNI and certificate verification.
    pub host: String,
    /// TCP port.
    pub port: u16,
    /// Transport security.
    pub tls: TlsMode,
    /// `AUTHINFO USER` value. Authentication is attempted only when this is set.
    pub username: Option<String>,
    /// `AUTHINFO PASS` value (empty if `None`).
    pub password: Option<String>,
    /// Applied to the whole TCP connect (DNS plus all addresses), the TLS handshake,
    /// every read and every write (an idle timeout; see `article_timeout` for the
    /// overall article deadline). Default 60 s as in sabnzbd.
    pub timeout: Duration,
    /// Overall deadline for reading one `BODY` reply (status line plus body), on top
    /// of the per-read `timeout`. Guards against servers that trickle data. Default 120 s.
    pub article_timeout: Duration,
    /// Largest accepted article body in bytes (before the connection is failed with
    /// a protocol error). Default 8 MiB.
    pub max_body_size: usize,
    /// IP family preference.
    pub ip: IpPreference,
    /// Send `GROUP <name>` after login (sabnzbd's `send_group` option).
    pub group: Option<String>,
    /// Extra trust anchors (DER) used in addition to the built-in webpki roots.
    pub extra_roots: Vec<CertificateDer<'static>>,
    /// OpenSSL-style cipher string from sabnzbd's `ssl_ciphers`. **Ignored**: rustls
    /// only offers a fixed set of modern suites. Kept so config can be passed through.
    pub ciphers: Option<String>,
    /// Counter incremented with every byte read from the socket. If `None`, the
    /// connection creates its own; get it with [`Connection::byte_counter`](crate::Connection::byte_counter).
    pub byte_counter: Option<Arc<AtomicU64>>,
    /// Optional bandwidth limiter, see [`RateLimiter`].
    pub rate_limiter: Option<Arc<dyn RateLimiter>>,
}

impl ConnectOptions {
    /// Plain-text, anonymous connection to `host:port`.
    #[must_use]
    pub fn new(host: impl Into<String>, port: u16) -> Self {
        ConnectOptions {
            host: host.into(),
            port,
            tls: TlsMode::None,
            username: None,
            password: None,
            timeout: Duration::from_secs(60),
            article_timeout: Duration::from_secs(120),
            max_body_size: crate::reader::DEFAULT_MAX_BLOCK,
            ip: IpPreference::Any,
            group: None,
            extra_roots: Vec::new(),
            ciphers: None,
            byte_counter: None,
            rate_limiter: None,
        }
    }

    /// Set the TLS mode.
    #[must_use]
    pub fn with_tls(mut self, tls: TlsMode) -> Self {
        self.tls = tls;
        self
    }

    /// Set credentials.
    #[must_use]
    pub fn with_credentials(
        mut self,
        username: impl Into<String>,
        password: impl Into<String>,
    ) -> Self {
        self.username = Some(username.into());
        self.password = Some(password.into());
        self
    }

    /// Set the idle/connect timeout.
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Set the overall per-article deadline.
    #[must_use]
    pub fn with_article_timeout(mut self, timeout: Duration) -> Self {
        self.article_timeout = timeout;
        self
    }

    /// Set the maximum accepted body size.
    #[must_use]
    pub fn with_max_body_size(mut self, bytes: usize) -> Self {
        self.max_body_size = bytes;
        self
    }

    /// Set the IP family preference.
    #[must_use]
    pub fn with_ip(mut self, ip: IpPreference) -> Self {
        self.ip = ip;
        self
    }

    /// Send `GROUP` after login.
    #[must_use]
    pub fn with_group(mut self, group: impl Into<String>) -> Self {
        self.group = Some(group.into());
        self
    }

    /// Trust an extra DER certificate (e.g. a private CA or a self-signed server).
    #[must_use]
    pub fn with_extra_root(mut self, cert: CertificateDer<'static>) -> Self {
        self.extra_roots.push(cert);
        self
    }

    /// Share a received-bytes counter (e.g. one per server for the speed meter).
    #[must_use]
    pub fn with_byte_counter(mut self, counter: Arc<AtomicU64>) -> Self {
        self.byte_counter = Some(counter);
        self
    }

    /// Attach a bandwidth limiter.
    #[must_use]
    pub fn with_rate_limiter(mut self, limiter: Arc<dyn RateLimiter>) -> Self {
        self.rate_limiter = Some(limiter);
        self
    }
}

impl fmt::Debug for ConnectOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectOptions")
            .field("host", &self.host)
            .field("port", &self.port)
            .field("tls", &self.tls)
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "<redacted>"))
            .field("timeout", &self.timeout)
            .field("ip", &self.ip)
            .field("group", &self.group)
            .field("extra_roots", &self.extra_roots.len())
            .field("rate_limiter", &self.rate_limiter.is_some())
            .finish_non_exhaustive()
    }
}
