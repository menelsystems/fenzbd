//! URL grabber: fetches NZBs for `addurl` and RSS jobs.
//!
//! The engine owns the job; the grabber owns the HTTP side. For every URL job the engine
//! creates a `Grabbing` placeholder ([`QueueControl::add_url_placeholder`]); this service
//! fetches the document and resolves the placeholder with
//! [`QueueControl::fulfil_url_job`] or [`QueueControl::fail_url_job`].
//!
//! Behaviour kept from sabnzbd's `urlgrabber.py`:
//! * one request at a time, redirects followed, `User-Agent: SABnzbd/<ver>`,
//!   `Accept-Encoding: gzip`, URL credentials sent as Basic auth only when both parts exist;
//! * `X-DNZB-*` headers feed the job info (`Name`, `Category` (when the job has none, via the
//!   category `newzbin` tags), `Password`, `MoreInfo`, `ProperName`, `EpisodeName`, `Year`,
//!   `Failure`, `Details`), `Content-Disposition` names the file when the server gave no name;
//! * `401` / `404` / DNS / certificate problems fail the job at once; `Retry-After` and every
//!   other failure retry (`60 s x (tries + 1)`), at most `max_url_retries` times;
//! * body: gzip `Content-Encoding` is undone (a broken gzip body is used as-is), names are
//!   derived from the URL, `<nzb` in the body forces a `.nzb` extension, unknown extensions
//!   retry after 30 s, incomplete NZBs after 5 minutes.
//!
//! Divergences: downloads are capped at [`MAX_BODY_BYTES`]; a response that is clearly HTML
//! (login or error page) with no usable extension fails immediately with "Unusable NZB file"
//! rather than retrying ten times; the body is handed to the engine in memory instead of via a
//! `future/` temp file.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use base64::Engine as _;
use bytes::Bytes;
use fenzbd_core::NzoId;
use fenzbd_nzb::{FsRules, sanitize_filename};
use tokio::sync::mpsc;

use crate::TaskHandle;
use crate::config::ConfigSource;
use crate::control::{ControlError, FetchedNzb, JobOptions, QueueControl, UrlJobState};
use crate::notify::{Notifier, NotifyKind};
use crate::rss::filter::CategoryTable;
use crate::util;

/// Largest NZB body the grabber accepts.
pub const MAX_BODY_BYTES: usize = 64 * 1024 * 1024;

const VALID_EXTENSIONS: [&str; 6] = [".nzb", ".gz", ".bz2", ".zip", ".rar", ".7z"];

/// Something that can queue a URL for fetching (implemented by [`UrlGrabber`]; the RSS reader
/// depends on this trait only).
#[async_trait]
pub trait UrlSubmit: Send + Sync + 'static {
    /// Queue `url` as a new job; returns the placeholder's id.
    async fn add_url(&self, url: &str, options: JobOptions) -> Result<NzoId, ControlError>;
}

/// Delays used by the grabber (configurable so tests do not wait minutes).
#[derive(Debug, Clone, Copy)]
pub struct Timings {
    /// Base of the linear back-off for failed requests (`base x (tries + 1)`).
    pub retry_base: Duration,
    /// Wait after the engine says the NZB was incomplete.
    pub incomplete_wait: Duration,
    /// Wait after a body of unknown type.
    pub unknown_type_wait: Duration,
    /// Poll gap for paused placeholders.
    pub paused_poll: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            retry_base: Duration::from_secs(60),
            incomplete_wait: Duration::from_secs(300),
            unknown_type_wait: Duration::from_secs(30),
            paused_poll: Duration::from_secs(1),
        }
    }
}

#[derive(Debug)]
struct Job {
    id: NzoId,
    url: String,
    options: JobOptions,
    tries: u32,
}

struct Inner {
    control: Arc<dyn QueueControl>,
    config: ConfigSource,
    verified: reqwest::Client,
    unverified: reqwest::Client,
    notifier: Option<Arc<Notifier>>,
    timings: Timings,
    tx: mpsc::UnboundedSender<Job>,
    rx: Mutex<Option<mpsc::UnboundedReceiver<Job>>>,
    /// Retry timers; aborted when the worker stops.
    delayed: Mutex<tokio::task::JoinSet<()>>,
}

/// The URL grabber service. Cheap to clone; call [`UrlGrabber::spawn`] once to start the
/// worker.
#[derive(Clone)]
pub struct UrlGrabber {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for UrlGrabber {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("UrlGrabber")
    }
}

/// Builder-style options for [`UrlGrabber::new`].
#[derive(Debug, Default)]
pub struct UrlGrabberOptions {
    /// Where failure notifications go.
    pub notifier: Option<Arc<Notifier>>,
    /// Back-off timings.
    pub timings: Timings,
}

impl UrlGrabber {
    /// Create the grabber (not yet running).
    pub fn new(
        control: Arc<dyn QueueControl>,
        config: ConfigSource,
        options: UrlGrabberOptions,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            inner: Arc::new(Inner {
                control,
                config,
                verified: util::http_client(true),
                unverified: util::http_client(false),
                notifier: options.notifier,
                timings: options.timings,
                tx,
                rx: Mutex::new(Some(rx)),
                delayed: Mutex::new(tokio::task::JoinSet::new()),
            }),
        }
    }

    /// Start the worker. Placeholders left over from a previous run are picked up first.
    /// Returns `None` if the worker was already started.
    pub fn spawn(&self) -> Option<TaskHandle> {
        let rx = self.inner.rx.lock().ok()?.take()?;
        let me = self.clone();
        Some(TaskHandle::spawn(|mut stop| async move {
            for p in me.inner.control.pending_url_jobs().await {
                let _ = me.inner.tx.send(Job {
                    id: p.id,
                    url: p.url,
                    options: p.options,
                    tries: 0,
                });
            }
            let mut rx = rx;
            loop {
                tokio::select! {
                    () = stop.stopped() => break,
                    job = rx.recv() => match job {
                        Some(job) => me.handle(job).await,
                        None => break,
                    },
                }
            }
            // Stopping drops the pending retry timers with the worker.
            if let Ok(mut set) = me.inner.delayed.lock() {
                set.abort_all();
            }
        }))
    }

    fn requeue(&self, job: Job, after: Duration) {
        let tx = self.inner.tx.clone();
        let deadline = tokio::time::Instant::now() + after;
        if let Ok(mut set) = self.inner.delayed.lock() {
            while set.try_join_next().is_some() {}
            set.spawn(async move {
                tokio::time::sleep_until(deadline).await;
                let _ = tx.send(job);
            });
        }
    }

    /// Count a retry; fails the job when `max_url_retries` is exceeded.
    async fn retry_later(&self, mut job: Job, after: Duration) {
        job.tries += 1;
        let max = self.inner.config.get().misc.max_url_retries;
        if i64::from(job.tries) > max {
            self.fail(&job, "Maximum retries").await;
            return;
        }
        tracing::info!("Retry URL {} in {:?}", redact_url(&job.url), after);
        self.requeue(job, after);
    }

    async fn fail(&self, job: &Job, msg: &str) {
        tracing::warn!("URL fetching failed for {}: {msg}", redact_url(&job.url));
        self.inner.control.fail_url_job(&job.id, msg).await;
        if let Some(n) = &self.inner.notifier {
            n.notify(
                NotifyKind::Failed,
                "URL Fetching failed; ",
                &format!("{msg}\n{}", job.url),
                job.options.cat.as_deref(),
            )
            .await;
            if self.inner.config.get().misc.email_endjob > 0 {
                n.badfetch_mail(msg, &job.url).await;
            }
        }
    }

    async fn handle(&self, mut job: Job) {
        match self.inner.control.url_job_state(&job.id).await {
            UrlJobState::Gone => {
                tracing::debug!("Dropping URL {}, job entry missing", redact_url(&job.url));
                return;
            }
            UrlJobState::Paused => {
                self.requeue(job, self.inner.timings.paused_poll);
                return;
            }
            UrlJobState::Active => {}
        }

        let cfg = self.inner.config.get();
        let client = if cfg.misc.enable_https_verification {
            &self.inner.verified
        } else {
            &self.inner.unverified
        };
        let cats = CategoryTable::from_config(&cfg);
        let url = job.url.replace(' ', "");
        tracing::info!("Grabbing URL {}", redact_url(&url));

        let outcome = fetch(
            client,
            &url,
            job.tries,
            &self.inner.timings,
            &cats,
            &mut job.options,
        )
        .await;
        match outcome {
            Fetch::Retry(wait) => self.retry_later(job, wait).await,
            Fetch::Fail(msg) => self.fail(&job, &msg).await,
            Fetch::Body { data, filename } => {
                let ext = ext_of(&filename);
                if !VALID_EXTENSIONS.contains(&ext.as_str()) {
                    if looks_like_html(&data) {
                        self.fail(&job, "Unusable NZB file").await;
                    } else {
                        tracing::info!(
                            "Unknown filetype when fetching NZB, retry {}",
                            redact_url(&url)
                        );
                        let wait = self.inner.timings.unknown_type_wait;
                        self.retry_later(job, wait).await;
                    }
                    return;
                }
                let nzb = FetchedNzb {
                    data,
                    filename: filename.clone(),
                    options: job.options.clone(),
                    url: job.url.clone(),
                };
                match self.inner.control.fulfil_url_job(&job.id, nzb).await {
                    Ok(_) => {}
                    Err(ControlError::Retry(_)) => {
                        tracing::info!("Incomplete NZB, retry {}", redact_url(&url));
                        let wait = self.inner.timings.incomplete_wait;
                        self.retry_later(job, wait).await;
                    }
                    Err(ControlError::Rejected) => {
                        tracing::info!(
                            "NZB from {} rejected by pre-queue script",
                            redact_url(&url)
                        );
                    }
                    Err(ControlError::NoFiles) => {
                        self.fail(&job, &format!("Empty NZB file {filename}")).await;
                    }
                    Err(ControlError::Failed(msg)) => self.fail(&job, &msg).await,
                    Err(ControlError::Unavailable(e)) => {
                        tracing::debug!("engine gone while adding {}: {e}", redact_url(&url));
                    }
                }
            }
        }
    }
}

#[async_trait]
impl UrlSubmit for UrlGrabber {
    async fn add_url(&self, url: &str, options: JobOptions) -> Result<NzoId, ControlError> {
        if !url.to_lowercase().starts_with("http") {
            return Err(ControlError::NoFiles);
        }
        let id = self
            .inner
            .control
            .add_url_placeholder(url, options.clone())
            .await?;
        let _ = self.inner.tx.send(Job {
            id: id.clone(),
            url: url.to_owned(),
            options,
            tries: 0,
        });
        Ok(id)
    }
}

/// Result of one HTTP attempt.
#[derive(Debug)]
pub(crate) enum Fetch {
    /// Got a body and a file name.
    Body { data: Bytes, filename: String },
    /// Try again after this long.
    Retry(Duration),
    /// Give up with this reason.
    Fail(String),
}

fn ext_of(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    match base.rfind('.') {
        Some(i) if i > 0 => base[i..].to_lowercase(),
        _ => String::new(),
    }
}

fn basename(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn unquote(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

fn looks_like_html(data: &[u8]) -> bool {
    let head: Vec<u8> = data.iter().take(2048).map(u8::to_ascii_lowercase).collect();
    let has = |needle: &[u8]| head.windows(needle.len()).any(|w| w == needle);
    !has(b"<nzb") && (has(b"<html") || has(b"<!doctype html") || has(b"<body"))
}

/// Extract a file name from a `Content-Disposition` header value (RFC 6266 / 5987), keeping
/// only the final path component.
pub fn filename_from_content_disposition(value: &str) -> Option<String> {
    let mut plain = None;
    let mut extended = None;
    for part in split_params(value) {
        let Some((k, v)) = part.split_once('=') else {
            continue;
        };
        let k = k.trim().to_lowercase();
        let v = v.trim();
        if k == "filename*" {
            // charset'lang'percent-encoded
            let enc = v.splitn(3, '\'').nth(2).unwrap_or(v);
            extended = Some(unquote(enc));
        } else if k == "filename" {
            let v = v
                .strip_prefix('"')
                .map_or(v, |s| s.strip_suffix('"').unwrap_or(s));
            plain = Some(v.replace("\\\"", "\"").replace("\\\\", "\\"));
        }
    }
    let name = extended.or(plain)?;
    let name = basename(&name.replace('\\', "/"))
        .trim_start_matches('.')
        .trim()
        .to_owned();
    (!name.is_empty()).then_some(name)
}

fn split_params(value: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut escaped = false;
    for c in value.chars() {
        match c {
            '\\' if quoted && !escaped => {
                escaped = true;
                cur.push(c);
                continue;
            }
            '"' if !escaped => {
                quoted = !quoted;
                cur.push(c);
            }
            ';' if !quoted => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
        escaped = false;
    }
    out.push(cur);
    out
}

/// Split `user:pass@` off a URL, returning the clean URL and the Basic credentials when both
/// parts exist.
fn split_credentials(url: &str) -> (String, Option<String>) {
    let Ok(mut u) = url::Url::parse(url) else {
        return (url.to_owned(), None);
    };
    let creds = if u.username().is_empty() {
        None
    } else {
        u.password()
            .map(|p| format!("{}:{}", unquote(u.username()), unquote(p)))
    };
    let _ = u.set_username("");
    let _ = u.set_password(None);
    (u.to_string(), creds)
}

fn describe(e: &reqwest::Error) -> String {
    let mut s = e.to_string();
    let mut src = std::error::Error::source(e);
    while let Some(inner) = src {
        s.push_str(": ");
        s.push_str(&inner.to_string());
        src = inner.source();
    }
    s
}

/// One attempt to download `url`. Updates `options` with what the response headers say.
pub(crate) async fn fetch(
    client: &reqwest::Client,
    url: &str,
    tries: u32,
    timings: &Timings,
    cats: &CategoryTable,
    options: &mut JobOptions,
) -> Fetch {
    let backoff = timings.retry_base * (tries + 1);
    let (clean, creds) = split_credentials(url);
    let mut req = client
        .get(&clean)
        .header(reqwest::header::ACCEPT_ENCODING, "gzip");
    if let Some(c) = creds {
        let token = base64::engine::general_purpose::STANDARD.encode(c);
        req = req.header(reqwest::header::AUTHORIZATION, format!("Basic {token}"));
    }
    let mut resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            let msg = describe(&e).to_lowercase();
            tracing::debug!("error \"{msg}\" trying to get the url {}", redact_url(url));
            return if msg.contains("certificate") {
                Fetch::Fail(format!(
                    "Server {} uses an untrusted HTTPS certificate - https://sabnzbd.org/certificate-errors",
                    util::base_url(url)
                ))
            } else if msg.contains("dns error")
                || msg.contains("failed to lookup")
                || msg.contains("nodename nor servname")
                || msg.contains("name or service not known")
            {
                Fetch::Fail("Server name does not resolve".into())
            } else {
                Fetch::Retry(backoff)
            };
        }
    };

    let status = resp.status();
    let retry_after = resp
        .headers()
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|s| *s > 0);

    if status.as_u16() == 401 {
        return Fetch::Fail("Unauthorized access".into());
    }
    if status.as_u16() == 404 {
        return Fetch::Fail("File not on server".into());
    }
    if let Some(wait) = retry_after {
        return Fetch::Retry(Duration::from_secs(wait));
    }
    if status.as_u16() != 200 {
        return Fetch::Retry(backoff);
    }

    // Headers
    let mut filename: Option<String> = None;
    let mut gzipped = false;
    let mut disposition: Option<String> = None;
    for (name, value) in resp.headers() {
        let Ok(value) = value.to_str() else { continue };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match name.as_str() {
            "content-encoding" if value.contains("gzip") => gzipped = true,
            "category_id" | "x-dnzb-category" => {
                if options.cat.as_deref().is_none_or(|c| c == "*")
                    && let Some(c) = cats.convert(value)
                {
                    options.cat = Some(c);
                }
            }
            "x-dnzb-moreinfo" => options.info.more_info = Some(value.to_owned()),
            "x-dnzb-name" => {
                let mut f = value.to_owned();
                if !f.ends_with(".nzb") {
                    f.push_str(".nzb");
                }
                filename = Some(f);
            }
            "x-dnzb-propername" => options.info.propername = Some(value.to_owned()),
            "x-dnzb-episodename" => options.info.episodename = Some(value.to_owned()),
            "x-dnzb-year" => options.info.year = Some(value.to_owned()),
            "x-dnzb-failure" => options.info.failure = Some(value.to_owned()),
            "x-dnzb-details" => options.info.details = Some(value.to_owned()),
            "x-dnzb-password" => {
                if options.password.is_none() {
                    options.password = Some(value.to_owned());
                }
            }
            "content-disposition" if value.contains("filename") => {
                disposition = Some(value.to_owned());
            }
            _ => {}
        }
    }
    // Content-Disposition only names the file when X-DNZB-Name did not.
    if filename.is_none() {
        filename = disposition
            .as_deref()
            .and_then(filename_from_content_disposition);
    }
    let final_url = resp.url().to_string();

    // Body (decompressed while streaming, capped)
    let data = match util::read_body(&mut resp, gzipped, MAX_BODY_BYTES).await {
        Ok(d) => d,
        Err(util::BodyError::TooLarge) => return Fetch::Fail("NZB file too large".into()),
        Err(_) => return Fetch::Fail("Server could not complete request".into()),
    };

    let mut filename = match filename {
        None => {
            let mut f = basename(&unquote(url)).to_owned();
            if url != final_url && !VALID_EXTENSIONS.contains(&ext_of(&f).as_str()) {
                f = basename(&unquote(&final_url)).to_owned();
            }
            f
        }
        Some(f) => match f.find("&nzbname=") {
            Some(i) => f[i + 9..].to_owned(),
            None => f,
        },
    };
    if data.windows(4).any(|w| w == b"<nzb") && ext_of(&filename) != ".nzb" {
        filename.push_str(".nzb");
    }
    filename = sanitize_filename(&filename, &FsRules::default());
    if filename.is_empty() {
        filename = format!("url{}", chrono::Utc::now().timestamp_millis());
    }
    Fetch::Body {
        data: Bytes::from(data),
        filename,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition() {
        let f = filename_from_content_disposition;
        assert_eq!(
            f("attachment; filename=jakub-httpie-0.4.1.tar.gz").as_deref(),
            Some("jakub-httpie-0.4.1.tar.gz")
        );
        assert_eq!(
            f("attachment; filename=\"a b.nzb\"").as_deref(),
            Some("a b.nzb")
        );
        assert_eq!(
            f("filename=\"semi;colon.nzb\"").as_deref(),
            Some("semi;colon.nzb")
        );
        assert_eq!(
            f("attachment; filename*=UTF-8''caf%C3%A9.nzb").as_deref(),
            Some("caf\u{e9}.nzb")
        );
        assert_eq!(
            f("attachment; filename=\"../../etc/passwd\"").as_deref(),
            Some("passwd")
        );
        assert_eq!(
            f("attachment; filename=\".hidden.nzb\"").as_deref(),
            Some("hidden.nzb")
        );
        assert_eq!(f("attachment"), None);
        assert_eq!(f("attachment; filename=\"\""), None);
    }

    #[test]
    fn credentials() {
        let (u, c) = split_credentials("http://user:p%40ss@host:81/get?x=1");
        assert_eq!(u, "http://host:81/get?x=1");
        assert_eq!(c.as_deref(), Some("user:p@ss"));
        let (u, c) = split_credentials("http://onlyuser@host/x");
        assert_eq!(u, "http://host/x");
        assert_eq!(c, None);
        let (u, c) = split_credentials("http://host/x");
        assert_eq!((u.as_str(), c), ("http://host/x", None));
    }

    #[test]
    fn extensions() {
        assert_eq!(ext_of("a.NZB"), ".nzb");
        assert_eq!(ext_of("noext"), "");
        assert_eq!(ext_of(".hidden"), "");
        assert_eq!(ext_of("dir.d/file"), "");
    }

    #[test]
    fn html_detection() {
        assert!(looks_like_html(
            b"<!DOCTYPE html><html><body>login</body></html>"
        ));
        assert!(!looks_like_html(b"<?xml version=\"1.0\"?><nzb></nzb>"));
        assert!(!looks_like_html(b"\x00\x01binary"));
    }
}

/// A URL for logs: the query string (indexer API keys) is replaced by `?...`.
fn redact_url(url: &str) -> String {
    match url.split_once('?') {
        Some((base, _)) => format!("{base}?..."),
        None => url.to_owned(),
    }
}

#[cfg(test)]
mod redact_tests {
    use super::redact_url;

    #[test]
    fn query_is_hidden() {
        assert_eq!(
            redact_url("https://indexer/api?t=get&apikey=secret"),
            "https://indexer/api?..."
        );
        assert_eq!(redact_url("https://x/a.nzb"), "https://x/a.nzb");
    }
}
