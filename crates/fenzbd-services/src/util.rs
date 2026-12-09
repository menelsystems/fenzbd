//! Small helpers shared by the services.

use std::time::Duration;

/// Program version used in `User-Agent` headers (`SABnzbd/<version>` keeps indexers that
/// whitelist the string working).
pub const SAB_VERSION: &str = "5.2.0";

/// The `User-Agent` sent with every outgoing request.
pub fn user_agent() -> String {
    format!("SABnzbd/{SAB_VERSION}")
}

/// A `reqwest` client configured like sabnzbd's urllib usage: our user agent, redirects
/// followed, no automatic decompression (callers decode `Content-Encoding` themselves so a
/// broken gzip body can fall back to being used as-is), certificate verification optional.
pub(crate) fn http_client(verify_certs: bool) -> reqwest::Client {
    build_client(verify_certs, true).0
}

/// Builds the client; the flag says whether the bundled-roots fallback was used.
/// `native_roots == false` skips the OS trust store (tests use it to exercise the fallback).
fn build_client(verify_certs: bool, native_roots: bool) -> (reqwest::Client, bool) {
    fenzbd_nntp::install_crypto_provider();
    let builder = || {
        reqwest::Client::builder()
            .user_agent(user_agent())
            .timeout(Duration::from_secs(60))
            .danger_accept_invalid_certs(!verify_certs)
    };
    // The default verifier reads the OS trust store. On hosts without one (a `FROM scratch`
    // container, a minimal chroot) that fails to build, so fall back to the bundled Mozilla
    // roots.
    if native_roots {
        match builder().build() {
            Ok(client) => return (client, false),
            Err(e) => tracing::warn!("OS trust store unavailable ({e}); using bundled CA roots"),
        }
    }
    match builder().tls_certs_only(bundled_roots()).build() {
        Ok(client) => (client, true),
        // Only reachable if the TLS stack itself cannot initialise (no crypto provider);
        // no HTTP client can be built at all then, so fail loudly with the cause.
        Err(e) => {
            tracing::error!("cannot build an HTTP client even with bundled CA roots: {e}");
            panic!("cannot build an HTTP client even with bundled CA roots: {e}")
        }
    }
}

fn bundled_roots() -> Vec<reqwest::Certificate> {
    webpki_root_certs::TLS_SERVER_ROOT_CERTS
        .iter()
        .filter_map(|c| reqwest::Certificate::from_der(c).ok())
        .collect()
}

/// Why [`read_body`] gave up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BodyError {
    /// The (decompressed) body exceeds the cap.
    TooLarge,
    /// The connection broke while reading.
    Transport,
    /// `Content-Encoding: gzip` body that cannot be decoded (and was too big to fall back to).
    BadGzip,
}

/// Raw bytes kept to fall back on when a gzip body turns out not to be gzip.
const GZIP_FALLBACK_KEEP: usize = 1024 * 1024;

struct Capped {
    buf: Vec<u8>,
    cap: usize,
    overflow: bool,
}

impl std::io::Write for Capped {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.buf.len() + data.len() > self.cap {
            self.overflow = true;
            return Err(std::io::Error::other("decompressed body too large"));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Read a response body in chunks, never holding more than `cap` bytes. With `gzip` the
/// chunks are decompressed as they arrive (the compressed data is not buffered, except a
/// small prefix kept so a body that is not really gzip is used as-is, like sabnzbd). Both the
/// compressed and the decompressed size are limited by `cap`.
pub(crate) async fn read_body(
    resp: &mut reqwest::Response,
    gzip: bool,
    cap: usize,
) -> Result<Vec<u8>, BodyError> {
    use std::io::Write as _;
    if !gzip {
        let mut body = Vec::new();
        loop {
            match resp.chunk().await {
                Ok(Some(c)) => {
                    if body.len() + c.len() > cap {
                        return Err(BodyError::TooLarge);
                    }
                    body.extend_from_slice(&c);
                }
                Ok(None) => return Ok(body),
                Err(_) => return Err(BodyError::Transport),
            }
        }
    }
    let mut dec = flate2::write::GzDecoder::new(Capped {
        buf: Vec::new(),
        cap,
        overflow: false,
    });
    let mut raw: Option<Vec<u8>> = Some(Vec::new());
    let mut compressed = 0usize;
    let mut failed = false;
    loop {
        let chunk = match resp.chunk().await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(_) => return Err(BodyError::Transport),
        };
        compressed += chunk.len();
        if compressed > cap {
            return Err(BodyError::TooLarge);
        }
        if let Some(r) = raw.as_mut() {
            if r.len() + chunk.len() <= GZIP_FALLBACK_KEEP {
                r.extend_from_slice(&chunk);
            } else {
                raw = None;
            }
        }
        if !failed && dec.write_all(&chunk).is_err() {
            if dec.get_ref().overflow {
                return Err(BodyError::TooLarge);
            }
            failed = true;
        }
    }
    if !failed {
        match dec.finish() {
            Ok(w) => return Ok(w.buf),
            Err(_) => failed = true,
        }
    }
    debug_assert!(failed);
    tracing::info!("Unable to decompress response");
    raw.ok_or(BodyError::BadGzip)
}

/// Format a byte count like sabnzbd's `to_units`: `1.5 G`, `12 K`, `100`.
pub fn to_units(value: u64) -> String {
    const TAB: [&str; 6] = ["", "K", "M", "G", "T", "P"];
    #[allow(clippy::cast_precision_loss)]
    let v = value as f64;
    let mut n = if v < 1024.0 {
        0
    } else {
        ((v.log2() / 10.0).trunc() as usize).min(5)
    };
    let mut decimals = usize::from(n > 1);
    let round = |x: f64, d: usize| {
        let p = 10f64.powi(i32::try_from(d).unwrap_or(0));
        (x * p).round() / p
    };
    let mut scaled = round(v / 2f64.powi(10 * i32::try_from(n).unwrap_or(0)), decimals);
    if n < 5 && scaled >= 1024.0 {
        n += 1;
        decimals = usize::from(n > 1);
        scaled = round(scaled / 1024.0, decimals);
    }
    if n == 0 {
        format!("{scaled:.decimals$}")
    } else {
        format!("{scaled:.decimals$} {}", TAB[n])
    }
}

/// Short human age (`3d`, `5h`, `12m`) between `then` and `now` (unix seconds).
pub fn calc_age(then: i64, now: i64) -> String {
    let diff = (now - then).max(0);
    let (days, secs) = (diff / 86_400, diff % 86_400);
    if days > 0 {
        format!("{days}d")
    } else if secs >= 3600 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}m", secs / 60)
    }
}

/// The registrable-ish host of a URL (`api.example.co.uk` gives `example.co.uk`), as shown in
/// the RSS UI. Never fails: unparseable input gives an empty string.
pub fn base_url(url: &str) -> String {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .or_else(|| {
            (!url.contains("://") && !url.starts_with("//"))
                .then(|| url::Url::parse(&format!("http://{url}")).ok())
                .flatten()
                .and_then(|u| u.host_str().map(str::to_owned))
        });
    let Some(host) = host else {
        return String::new();
    };
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() < 3 {
        return host;
    }
    let n = parts.len();
    if parts[n - 2].len() < 4 {
        parts[n - 3..].join(".")
    } else {
        parts[n - 2..].join(".")
    }
}

/// Case-insensitive "does `text` contain any of `needles`" (sabnzbd `match_str`).
pub(crate) fn contains_any(text: &str, needles: &[String]) -> bool {
    let t = text.to_lowercase();
    needles
        .iter()
        .any(|n| !n.is_empty() && t.contains(&n.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_roots_parse_and_build_a_client() {
        assert!(bundled_roots().len() > 100);
        let (_client, fallback) = build_client(true, false);
        assert!(fallback);
    }

    /// With the OS trust store unusable (empty `SSL_CERT_FILE`/`SSL_CERT_DIR`), the default
    /// client cannot be built and `http_client` takes the bundled-roots fallback. Runs in a
    /// child process because it changes the process environment.
    #[cfg(target_os = "linux")]
    #[test]
    fn falls_back_to_bundled_roots_without_a_trust_store() {
        const CHILD: &str = "FENZBD_TEST_NO_TRUST_STORE";
        if std::env::var_os(CHILD).is_some() {
            fenzbd_nntp::install_crypto_provider();
            assert!(
                reqwest::Client::builder().build().is_err(),
                "precondition: native roots must be unusable here"
            );
            let (_c, fallback) = build_client(true, true);
            assert!(fallback, "fallback to bundled roots was not taken");
            let _ = http_client(false);
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("empty.pem");
        std::fs::write(&empty, "").unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "util::tests::falls_back_to_bundled_roots_without_a_trust_store",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .env("SSL_CERT_FILE", &empty)
            .env("SSL_CERT_DIR", dir.path())
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "child failed:\n{}\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
    #[test]
    fn units() {
        assert_eq!(to_units(0), "0");
        assert_eq!(to_units(1023), "1023");
        assert_eq!(to_units(1024), "1 K");
        assert_eq!(to_units(1_209_464_000), "1.1 G");
        assert_eq!(to_units(1_048_575), "1.0 M");
        assert_eq!(to_units(5 * 1024 * 1024), "5.0 M");
    }

    #[test]
    fn age() {
        assert_eq!(calc_age(0, 3 * 86_400 + 5), "3d");
        assert_eq!(calc_age(0, 5 * 3600 + 5), "5h");
        assert_eq!(calc_age(0, 12 * 60 + 5), "12m");
    }

    #[test]
    fn base() {
        assert_eq!(base_url("https://api.example.com/x"), "example.com");
        assert_eq!(base_url("https://api.example.co.uk/x"), "example.co.uk");
        assert_eq!(base_url("http://localhost:8080/x"), "localhost");
        assert_eq!(base_url("example.org"), "example.org");
        assert_eq!(base_url(""), "");
    }
}
