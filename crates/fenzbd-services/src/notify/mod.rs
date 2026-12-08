//! Notifications: route engine [`Event`]s (and direct calls) to the configured notifiers.
//!
//! The [`Notifier`] subscribes to the engine's `broadcast::Receiver<Event>` and, for every
//! event, asks each enabled notifier whether it wants that kind of message (per-notifier
//! `*_prio_<type>` option, category filter `*_cats`) and sends it:
//!
//! | notifier | transport |
//! |---|---|
//! | email | SMTP via lettre (STARTTLS when offered, implicit TLS on port 465, AUTH when account and password are set); sabnzbd's Cheetah templates (shipped English ones, or `email_dir`) |
//! | apprise | HTTP: `apprise(s)://host/token` (Apprise API server), `json(s)://` webhooks, plain `http(s)://` Apprise API URLs; other Apprise schemes are not supported |
//! | webhook | the `json(s)://` URLs above; no separate option exists in the config schema |
//! | pushover / pushbullet / prowl | their HTTP APIs |
//! | nscript | runs the script with `SAB_NOTIFICATION_*` variables |
//! | ncenter / acenter / ntfosd | desktop-only: accepted, logged, nothing shown |
//!
//! Email that carries job details is sent with the dedicated methods
//! ([`Notifier::endjob_mail`], [`Notifier::rss_mail`], [`Notifier::badfetch_mail`],
//! [`Notifier::diskfull_mail`]), because [`Event`] does not carry stage logs or script output.
//! [`Notifier::test`] backs the API's `test_*` modes.

mod email;
mod senders;
pub mod template;

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};

use fenzbd_config::Config;
use fenzbd_core::{Event, JobStatus};
use serde_json::Value as Json;
use tokio::sync::broadcast;

pub use senders::Endpoints;

use crate::TaskHandle;
use crate::clock::Clock;
use crate::config::ConfigSource;
use crate::error::{Error, Result};
use crate::util;
use email::{Smtp, Templates};
use template::{Value, Vars};

/// Kinds of notification (sabnzbd's `NOTIFICATION_TYPES`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum NotifyKind {
    /// Startup / shutdown.
    Startup,
    /// Paused / resumed.
    PauseResume,
    /// NZB added.
    Download,
    /// Post-processing started.
    Pp,
    /// Job finished.
    Complete,
    /// Job failed.
    Failed,
    /// Warning logged.
    Warning,
    /// Error logged.
    Error,
    /// Disk full.
    DiskFull,
    /// Quota.
    Quota,
    /// Queue finished.
    QueueDone,
    /// Web login.
    NewLogin,
    /// Anything else.
    Other,
}

impl NotifyKind {
    /// All kinds.
    pub const ALL: [NotifyKind; 13] = [
        Self::Startup,
        Self::PauseResume,
        Self::Download,
        Self::Pp,
        Self::Complete,
        Self::Failed,
        Self::Warning,
        Self::Error,
        Self::DiskFull,
        Self::Quota,
        Self::QueueDone,
        Self::NewLogin,
        Self::Other,
    ];

    /// The option key suffix (`pause_resume`, `queue_done`, ...).
    pub fn key(self) -> &'static str {
        match self {
            Self::Startup => "startup",
            Self::PauseResume => "pause_resume",
            Self::Download => "download",
            Self::Pp => "pp",
            Self::Complete => "complete",
            Self::Failed => "failed",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::DiskFull => "disk_full",
            Self::Quota => "quota",
            Self::QueueDone => "queue_done",
            Self::NewLogin => "new_login",
            Self::Other => "other",
        }
    }

    /// Human label shown as the notification title of push services.
    pub fn label(self) -> &'static str {
        match self {
            Self::Startup => "Startup/Shutdown",
            Self::PauseResume => "Pause/Resume",
            Self::Download => "Added NZB",
            Self::Pp => "Post-processing started",
            Self::Complete => "Job finished",
            Self::Failed => "Job failed",
            Self::Warning => "Warning",
            Self::Error => "Error",
            Self::DiskFull => "Disk full",
            Self::Quota => "Quota",
            Self::QueueDone => "Queue finished",
            Self::NewLogin => "User logged in",
            Self::Other => "Other Messages",
        }
    }
}

/// The API's `test_*` modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum TestKind {
    /// `test_email`.
    Email,
    /// `test_windows`.
    Windows,
    /// `test_notif` (macOS notification center).
    NotificationCenter,
    /// `test_osd` (Linux notify-osd).
    Osd,
    /// `test_prowl`.
    Prowl,
    /// `test_pushover`.
    Pushover,
    /// `test_pushbullet`.
    Pushbullet,
    /// `test_apprise`.
    Apprise,
    /// `test_nscript`.
    Nscript,
}

impl TestKind {
    /// Map an API mode name (`test_email`, ...) to the kind.
    pub fn from_mode(mode: &str) -> Option<Self> {
        Some(match mode {
            "test_email" => Self::Email,
            "test_windows" => Self::Windows,
            "test_notif" => Self::NotificationCenter,
            "test_osd" => Self::Osd,
            "test_prowl" => Self::Prowl,
            "test_pushover" => Self::Pushover,
            "test_pushbullet" => Self::Pushbullet,
            "test_apprise" => Self::Apprise,
            "test_nscript" => Self::Nscript,
            _ => return None,
        })
    }
}

/// Everything the end-of-job email reports.
#[derive(Debug, Clone, Default)]
pub struct EndJobReport {
    /// Job name.
    pub name: String,
    /// Category (for the `email_cats` filter).
    pub cat: Option<String>,
    /// Finished successfully?
    pub ok: bool,
    /// Something went wrong along the way (unpack/par/script) even if the job completed;
    /// `email_endjob = 2` mails only on errors.
    pub had_errors: bool,
    /// Final folder.
    pub path: String,
    /// Bytes downloaded.
    pub bytes: u64,
    /// Failure reason, shown as a "Failed" stage.
    pub fail_msg: Option<String>,
    /// Stage name and its log lines, in display order (lines may contain `<br/>` or newlines).
    pub stages: Vec<(String, Vec<String>)>,
    /// Post-processing script name (empty if none).
    pub script: String,
    /// Script output.
    pub script_output: String,
    /// Script exit code.
    pub script_ret: i64,
}

struct Inner {
    config: ConfigSource,
    clock: Arc<dyn Clock>,
    endpoints: Endpoints,
    verified: reqwest::Client,
    unverified: reqwest::Client,
    recent: Mutex<HashMap<String, i64>>,
    allow_plaintext_auth: bool,
}

/// The notification service.
pub struct Notifier {
    inner: Inner,
}

impl std::fmt::Debug for Notifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Notifier")
    }
}

fn json_int(v: &Json) -> Option<i64> {
    v.as_i64().or_else(|| v.as_bool().map(i64::from))
}

/// Read an integer/boolean option through the typed JSON view of the configuration.
fn opt_int(cfg: &Config, section: &str, key: &str) -> Option<i64> {
    cfg.get_config_json(Some(section), Some(key), false)
        .get(section)?
        .get(key)
        .and_then(json_int)
}

fn opt_str(cfg: &Config, section: &str, key: &str) -> String {
    cfg.get_config_json(Some(section), Some(key), false)
        .get(section)
        .and_then(|s| s.get(key))
        .and_then(Json::as_str)
        .unwrap_or_default()
        .to_owned()
}

/// `check_cat`: no job category, or the section's list is `["*"]` or contains it.
fn check_cat(cats: &[String], job_cat: Option<&str>) -> bool {
    match job_cat {
        None | Some("") => true,
        Some(c) => cats.len() == 1 && cats[0] == "*" || cats.iter().any(|x| x == c),
    }
}

impl Notifier {
    /// Create a notifier talking to the real services.
    pub fn new(config: ConfigSource, clock: Arc<dyn Clock>) -> Self {
        Self::with_endpoints(config, clock, Endpoints::default())
    }

    /// Create a notifier with custom push-service URLs.
    pub fn with_endpoints(
        config: ConfigSource,
        clock: Arc<dyn Clock>,
        endpoints: Endpoints,
    ) -> Self {
        Self {
            inner: Inner {
                config,
                clock,
                endpoints,
                verified: util::http_client(true),
                unverified: util::http_client(false),
                recent: Mutex::new(HashMap::new()),
                allow_plaintext_auth: false,
            },
        }
    }

    /// Test hook: permit SMTP AUTH on unencrypted connections. Never use outside tests.
    #[doc(hidden)]
    #[must_use]
    pub fn danger_allow_plaintext_smtp_auth(mut self) -> Self {
        self.inner.allow_plaintext_auth = true;
        self
    }

    fn http(&self, cfg: &Config) -> &reqwest::Client {
        if cfg.misc.enable_https_verification {
            &self.inner.verified
        } else {
            &self.inner.unverified
        }
    }

    // ---- event loop --------------------------------------------------------------------

    /// Consume engine events until `rx` closes or the task is stopped.
    pub fn spawn(self: &Arc<Self>, mut rx: broadcast::Receiver<Event>) -> TaskHandle {
        let me = Arc::clone(self);
        TaskHandle::spawn(|mut stop| async move {
            loop {
                tokio::select! {
                    () = stop.stopped() => break,
                    ev = rx.recv() => match ev {
                        Ok(ev) => me.handle_event(&ev).await,
                        Err(broadcast::error::RecvError::Lagged(n)) => {
                            tracing::debug!("notifier lagged, skipped {n} events");
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    },
                }
            }
        })
    }

    /// Turn one engine event into notifications.
    pub async fn handle_event(&self, event: &Event) {
        match event {
            Event::Startup => {
                let msg = format!("SABnzbd {} started", util::SAB_VERSION);
                self.notify(NotifyKind::Startup, "SABnzbd", &msg, None)
                    .await;
            }
            Event::Shutdown => {
                self.notify(NotifyKind::Startup, "SABnzbd", "Shutting down", None)
                    .await;
            }
            Event::JobAdded { name, category, .. } => {
                self.notify(
                    NotifyKind::Download,
                    "NZB added to queue",
                    name,
                    Some(category),
                )
                .await;
            }
            Event::PostProcessingStarted { name, .. } => {
                self.notify(NotifyKind::Pp, "Post-processing", name, None)
                    .await;
            }
            Event::JobFinished {
                name,
                category,
                status,
                ..
            } => {
                let (kind, title) = if *status == JobStatus::Completed {
                    (NotifyKind::Complete, "Download Completed")
                } else {
                    (NotifyKind::Failed, "Download Failed")
                };
                self.notify(kind, title, name, Some(category)).await;
            }
            Event::QueueFinished => {
                self.notify(NotifyKind::QueueDone, "SABnzbd", "Queue finished", None)
                    .await;
            }
            Event::DiskFull => {
                self.notify(
                    NotifyKind::DiskFull,
                    "SABnzbd",
                    "Too little diskspace forcing PAUSE",
                    None,
                )
                .await;
                self.diskfull_mail().await;
            }
            Event::PauseChanged { paused } => {
                let msg = if *paused { "Paused" } else { "Resuming" };
                self.notify(NotifyKind::PauseResume, "SABnzbd", msg, None)
                    .await;
            }
            Event::Warning(m) => {
                if self.not_recent(NotifyKind::Warning, m) {
                    self.notify(NotifyKind::Warning, "Warning", m, None).await;
                }
            }
            Event::Error(m) => {
                if self.not_recent(NotifyKind::Error, m) {
                    self.notify(NotifyKind::Error, "Error", m, None).await;
                }
            }
            Event::Login { remote } => {
                let msg = if remote.is_empty() {
                    "User logged in".to_owned()
                } else {
                    format!("User logged in from {remote}")
                };
                self.notify(NotifyKind::NewLogin, "SABnzbd", &msg, None)
                    .await;
            }
            _ => {}
        }
    }

    /// Warnings and errors repeat in bursts: the same text is notified once per minute.
    fn not_recent(&self, kind: NotifyKind, msg: &str) -> bool {
        let now = self.inner.clock.unix();
        let Ok(mut recent) = self.inner.recent.lock() else {
            return true;
        };
        recent.retain(|_, t| now - *t < 60);
        let key = format!("{}:{msg}", kind.key());
        match recent.entry(key) {
            std::collections::hash_map::Entry::Occupied(_) => false,
            std::collections::hash_map::Entry::Vacant(v) => {
                v.insert(now);
                true
            }
        }
    }

    // ---- dispatch ----------------------------------------------------------------------

    /// Send a notification to every enabled notifier that wants this kind and category.
    /// Failures are logged, never returned.
    pub async fn notify(&self, kind: NotifyKind, title: &str, msg: &str, cat: Option<&str>) {
        let cfg = self.inner.config.get();
        tracing::info!(
            "Sending notification: {title} - {msg} (type={}, job_cat={cat:?})",
            kind.key()
        );
        for r in self.dispatch(&cfg, kind, title, msg, cat, false).await {
            if let Err(e) = r {
                tracing::warn!("Notification failed: {e}");
            }
        }
    }

    /// Run all notifiers; `force` ignores enable flags, priorities and categories (test mode).
    async fn dispatch(
        &self,
        cfg: &Config,
        kind: NotifyKind,
        title: &str,
        msg: &str,
        cat: Option<&str>,
        force: bool,
    ) -> Vec<Result<()>> {
        let mut out = Vec::new();
        let key = kind.key();
        let http = self.http(cfg);
        let ep = &self.inner.endpoints;

        // Desktop notifiers: nothing to show on a server.
        if cfg.ncenter.ncenter_enable
            && check_cat(&cfg.ncenter.ncenter_cats, cat)
            && opt_int(cfg, "ncenter", &format!("ncenter_prio_{key}")).unwrap_or(0) > 0
        {
            tracing::info!("macOS notification center is not available: {title} / {msg}");
        }
        if cfg.acenter.acenter_enable
            && check_cat(&cfg.acenter.acenter_cats, cat)
            && opt_int(cfg, "acenter", &format!("acenter_prio_{key}")).unwrap_or(0) > 0
        {
            tracing::info!("Windows toast notifications are not available: {title} / {msg}");
        }
        if cfg.ntfosd.ntfosd_enable
            && check_cat(&cfg.ntfosd.ntfosd_cats, cat)
            && opt_int(cfg, "ntfosd", &format!("ntfosd_prio_{key}")).unwrap_or(0) > 0
        {
            tracing::info!("NotifyOSD is not available: {title} / {msg}");
        }

        // Prowl
        let p = &cfg.prowl;
        if (force || (p.prowl_enable && check_cat(&p.prowl_cats, cat)))
            && !p.prowl_apikey.is_empty()
        {
            let prio = if force {
                0
            } else {
                opt_int(cfg, "prowl", &format!("prowl_prio_{key}")).unwrap_or(-1000)
            };
            if prio > -3 {
                out.push(
                    senders::prowl(http, &ep.prowl, p.prowl_apikey.expose(), kind, msg, prio)
                        .await
                        .map_err(Error::Notify),
                );
            }
        }

        // Pushover
        let po = &cfg.pushover;
        if (force || (po.pushover_enable && check_cat(&po.pushover_cats, cat)))
            && !po.pushover_token.is_empty()
            && !po.pushover_userkey.is_empty()
        {
            let prio = if force {
                1
            } else {
                opt_int(cfg, "pushover", &format!("pushover_prio_{key}")).unwrap_or(-1000)
            };
            if (-3 < prio && prio < 2) || prio == 2 {
                let m = senders::PushoverMsg {
                    token: po.pushover_token.expose(),
                    user: po.pushover_userkey.expose(),
                    device: &po.pushover_device,
                    priority: prio,
                    retry: po.pushover_emergency_retry,
                    expire: po.pushover_emergency_expire,
                };
                out.push(
                    senders::pushover(http, &ep.pushover, &m, kind, msg)
                        .await
                        .map_err(Error::Notify),
                );
            }
        }

        // Pushbullet
        let pb = &cfg.pushbullet;
        if (force || (pb.pushbullet_enable && check_cat(&pb.pushbullet_cats, cat)))
            && !pb.pushbullet_apikey.is_empty()
            && (force
                || opt_int(cfg, "pushbullet", &format!("pushbullet_prio_{key}")).unwrap_or(0) > 0)
        {
            out.push(
                senders::pushbullet(
                    http,
                    &ep.pushbullet,
                    pb.pushbullet_apikey.expose(),
                    &pb.pushbullet_device,
                    kind,
                    msg,
                )
                .await
                .map_err(Error::Notify),
            );
        }

        // Apprise / webhook
        let ap = &cfg.apprise;
        if force || (ap.apprise_enable && check_cat(&ap.apprise_cats, cat)) {
            let enabled = force
                || opt_int(cfg, "apprise", &format!("apprise_target_{key}_enable")).unwrap_or(0)
                    != 0;
            if enabled {
                let target = if force {
                    String::new()
                } else {
                    opt_str(cfg, "apprise", &format!("apprise_target_{key}"))
                };
                let urls = if target.trim().is_empty() {
                    senders::split_urls(ap.apprise_urls.expose())
                } else {
                    senders::split_urls(&target)
                };
                if urls.is_empty() {
                    tracing::warn!("Failed to send Apprise message - no URLs defined");
                } else {
                    out.push(
                        senders::apprise(http, &urls, kind, title, msg)
                            .await
                            .map_err(Error::Notify),
                    );
                }
            }
        }

        // Notification script
        let ns = &cfg.nscript;
        if (force || (ns.nscript_enable && check_cat(&ns.nscript_cats, cat)))
            && !ns.nscript_script.is_empty()
            && (force || opt_int(cfg, "nscript", &format!("nscript_prio_{key}")).unwrap_or(0) > 0)
        {
            let mut env = BTreeMap::new();
            env.insert("notification_type".to_owned(), key.to_owned());
            env.insert(
                "notification_title".to_owned(),
                format!("SABnzbd: {}", kind.label()),
            );
            env.insert("notification_message".to_owned(), msg.to_owned());
            env.insert(
                "notification_parameters".to_owned(),
                ns.nscript_parameters.clone(),
            );
            env.insert("api_key".to_owned(), cfg.misc.api_key.expose().to_owned());
            env.insert(
                "api_url".to_owned(),
                format!("http://{}:{}/api", cfg.misc.host, cfg.misc.port),
            );
            env.insert("version".to_owned(), util::SAB_VERSION.to_owned());
            out.push(
                senders::nscript(&cfg.misc.script_dir, &ns.nscript_script, env)
                    .await
                    .map_err(Error::Notify),
            );
        }
        out
    }

    // ---- email -------------------------------------------------------------------------

    fn smtp(&self, cfg: &Config) -> Smtp {
        Smtp {
            allow_plaintext_auth: self.inner.allow_plaintext_auth,
            server: cfg.misc.email_server.clone(),
            from: cfg.misc.email_from.clone(),
            account: cfg.misc.email_account.clone(),
            password: cfg.misc.email_pwd.expose().to_owned(),
        }
    }

    async fn mail(
        &self,
        cfg: &Config,
        prefix: &str,
        vars: Vars,
    ) -> std::result::Result<String, String> {
        let dir = cfg.misc.email_dir.as_path();
        let templates = if !dir.as_os_str().is_empty() && Path::new(dir).exists() {
            Templates::Dir(dir)
        } else {
            Templates::Builtin
        };
        email::send_with_template(
            prefix,
            vars,
            &templates,
            &self.smtp(cfg),
            &cfg.misc.email_to,
            chrono::DateTime::from_timestamp(self.inner.clock.unix(), 0).unwrap_or_default(),
        )
        .await
    }

    /// End-of-job mail. Honours `email_endjob` (0 off, 1 always, 2 only after errors) and
    /// `email_cats`. Returns the SMTP result text when a mail was attempted.
    pub async fn endjob_mail(&self, report: &EndJobReport) -> Option<String> {
        let cfg = self.inner.config.get();
        let mode = cfg.misc.email_endjob;
        let wanted = mode == 1 || (mode == 2 && (!report.ok || report.had_errors));
        if !wanted || !check_cat(&cfg.misc.email_cats, report.cat.as_deref()) {
            return None;
        }
        let local = chrono::DateTime::from_timestamp(self.inner.clock.unix(), 0)
            .unwrap_or_default()
            .with_timezone(&chrono::Local);
        let res = self
            .mail(
                &cfg,
                "email",
                endjob_vars(report, &local.format("%Y-%m-%d %H:%M:%S").to_string()),
            )
            .await;
        Some(res.unwrap_or_else(|e| {
            tracing::error!("{e}");
            e
        }))
    }

    /// "SABnzbd has added N jobs to the queue" (honours nothing but the template settings;
    /// the caller checks `email_rss`).
    pub async fn rss_mail(&self, feed: &str, titles: &[String]) {
        let cfg = self.inner.config.get();
        let mut v = Vars::new();
        v.insert(
            "amount".into(),
            Value::Int(i64::try_from(titles.len()).unwrap_or(0)),
        );
        v.insert("feed".into(), feed.into());
        v.insert("jobs".into(), Value::List(titles.to_vec()));
        if let Err(e) = self.mail(&cfg, "rss", v).await {
            tracing::warn!("RSS email failed: {e}");
        }
    }

    /// "SABnzbd failed to fetch an NZB".
    pub async fn badfetch_mail(&self, msg: &str, url: &str) {
        let cfg = self.inner.config.get();
        let mut v = Vars::new();
        v.insert("url".into(), url.into());
        v.insert("msg".into(), msg.into());
        if let Err(e) = self.mail(&cfg, "badfetch", v).await {
            tracing::warn!("Bad-fetch email failed: {e}");
        }
    }

    /// "SABnzbd reports Disk Full" (only when `email_full` is on).
    pub async fn diskfull_mail(&self) {
        let cfg = self.inner.config.get();
        if !cfg.misc.email_full {
            return;
        }
        let date = chrono::DateTime::from_timestamp(self.inner.clock.unix(), 0)
            .unwrap_or_default()
            .format("%a, %-d %b %Y %H:%M:%S +0000")
            .to_string();
        let smtp = self.smtp(&cfg);
        for to in &cfg.misc.email_to {
            let text = format!(
                "To: {}\nFrom: {}\nDate: {date}\nSubject: SABnzbd reports Disk Full\n\nHi,\n\nSABnzbd has stopped downloading, because the disk is almost full.\nPlease make room and resume SABnzbd manually.\n\n",
                cfg.misc.email_to.join(", ").replace(['\r', '\n'], " "),
                cfg.misc.email_from.replace(['\r', '\n'], " "),
            );
            if let Err(e) = email::send_email(&smtp, to, &text).await {
                tracing::warn!("Disk-full email failed: {e}");
            }
        }
    }

    // ---- test mode ---------------------------------------------------------------------

    /// Send a test notification using `overrides` (the posted form fields, e.g. `email_server`,
    /// `prowl_apikey`) on top of the stored configuration. `Ok` holds the status text (`Email
    /// succeeded` for email, empty otherwise); `Err` carries sabnzbd's message.
    ///
    /// # Errors
    /// [`Error::Notify`] with the user-facing reason.
    pub async fn test(
        &self,
        kind: TestKind,
        overrides: &BTreeMap<String, String>,
    ) -> Result<String> {
        let stored = self.inner.config.get();
        let mut cfg = (*stored).clone();
        for (k, v) in overrides {
            // A password shown as stars means "keep the stored one".
            if k == "email_pwd" && !v.is_empty() && v.chars().all(|c| c == '*') {
                continue;
            }
            let section = if k.starts_with("email_") {
                "misc"
            } else {
                k.split('_').next().unwrap_or("misc")
            };
            let _ = cfg.set_option(section, k, v);
        }
        let cfg = &cfg;
        let (title, msg) = ("SABnzbd", "Test Notification");
        let fail = |m: &str| Err(Error::Notify(m.to_owned()));

        match kind {
            TestKind::Email => {
                let report = EndJobReport {
                    name: "I had a d\u{e9}ja vu".into(),
                    cat: Some("unknown".into()),
                    ok: true,
                    path: "/unknown/I had a d\u{e9}ja vu".into(),
                    bytes: 123 * 1024 * 1024,
                    stages: vec![
                        ("Download".into(), vec!["Download all ok".into()]),
                        ("Repair".into(), vec!["All files correct".into()]),
                        (
                            "Unpack".into(),
                            vec!["Unpacked 1 files/folders in 1 sec".into()],
                        ),
                    ],
                    script: "my_script".into(),
                    script_output: "Line 1\nLine 2\nLine 3\n".into(),
                    script_ret: 0,
                    ..EndJobReport::default()
                };
                let local = chrono::DateTime::from_timestamp(self.inner.clock.unix(), 0)
                    .unwrap_or_default()
                    .with_timezone(&chrono::Local);
                self.mail(
                    cfg,
                    "email",
                    endjob_vars(&report, &local.format("%Y-%m-%d %H:%M:%S").to_string()),
                )
                .await
                .map_err(Error::Notify)
            }
            TestKind::Windows | TestKind::NotificationCenter | TestKind::Osd => {
                tracing::info!("Desktop notifications are not available on this build");
                Ok(String::new())
            }
            TestKind::Prowl if cfg.prowl.prowl_apikey.is_empty() => {
                fail("Cannot send, missing required data")
            }
            TestKind::Pushover
                if cfg.pushover.pushover_token.is_empty()
                    || cfg.pushover.pushover_userkey.is_empty() =>
            {
                fail("Cannot send, missing required data")
            }
            TestKind::Pushbullet if cfg.pushbullet.pushbullet_apikey.is_empty() => {
                fail("Cannot send, missing required data")
            }
            TestKind::Apprise if cfg.apprise.apprise_urls.is_empty() => {
                fail("Cannot send, missing required data")
            }
            TestKind::Nscript if cfg.nscript.nscript_script.is_empty() => {
                fail("Cannot send, missing required data")
            }
            TestKind::Prowl
            | TestKind::Pushover
            | TestKind::Pushbullet
            | TestKind::Apprise
            | TestKind::Nscript => {
                // Only the notifier under test must fire: build a config where the others
                // have no credentials, then force-send.
                let mut only = cfg.clone();
                if kind != TestKind::Prowl {
                    only.prowl.prowl_apikey = "".into();
                }
                if kind != TestKind::Pushover {
                    only.pushover.pushover_token = "".into();
                }
                if kind != TestKind::Pushbullet {
                    only.pushbullet.pushbullet_apikey = "".into();
                }
                if kind != TestKind::Apprise {
                    only.apprise.apprise_urls = "".into();
                }
                if kind != TestKind::Nscript {
                    only.nscript.nscript_script = String::new();
                }
                let results = self
                    .dispatch(&only, NotifyKind::Other, title, msg, None, true)
                    .await;
                match results.into_iter().find_map(std::result::Result::err) {
                    Some(e) => Err(e),
                    None => Ok(String::new()),
                }
            }
        }
    }
}

fn endjob_vars(r: &EndJobReport, end_time: &str) -> Vars {
    let mut stages: Vec<(String, Vec<String>)> = Vec::new();
    if !r.ok
        && let Some(f) = &r.fail_msg
    {
        stages.push(("Failed".to_owned(), vec![f.clone()]));
    }
    for (name, lines) in &r.stages {
        let mut out = Vec::new();
        for line in lines {
            if line.contains('\n') || line.contains("<br/>") {
                out.extend(line.replace("<br/>", "\n").split('\n').map(str::to_owned));
            } else {
                out.push(line.clone());
            }
        }
        stages.push((name.clone(), out));
    }
    let mut v = Vars::new();
    v.insert("status".into(), r.ok.into());
    v.insert("name".into(), r.name.clone().into());
    v.insert("path".into(), r.path.clone().into());
    v.insert("msgid".into(), "".into());
    v.insert("stages".into(), Value::Map(stages));
    v.insert("script".into(), r.script.clone().into());
    v.insert("script_output".into(), r.script_output.clone().into());
    v.insert("script_ret".into(), Value::Int(r.script_ret));
    v.insert("cat".into(), r.cat.clone().unwrap_or_default().into());
    v.insert(
        "size".into(),
        format!("{}B", util::to_units(r.bytes)).into(),
    );
    v.insert("end_time".into(), end_time.into());
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(NotifyKind::ALL.len(), 13);
        assert_eq!(NotifyKind::PauseResume.key(), "pause_resume");
        assert_eq!(NotifyKind::QueueDone.label(), "Queue finished");
        assert_eq!(TestKind::from_mode("test_osd"), Some(TestKind::Osd));
        assert_eq!(TestKind::from_mode("test_nope"), None);
    }

    #[test]
    fn category_filter() {
        let star = vec!["*".to_owned()];
        assert!(check_cat(&star, Some("tv")));
        assert!(check_cat(&[], None));
        assert!(check_cat(&["tv".into()], Some("")));
        assert!(check_cat(&["tv".into(), "movies".into()], Some("tv")));
        assert!(!check_cat(&["tv".into()], Some("movies")));
        assert!(!check_cat(&["*".into(), "tv".into()], Some("movies")));
    }

    #[test]
    fn endjob_stage_lines_are_split() {
        let r = EndJobReport {
            ok: false,
            fail_msg: Some("Unpacking failed".into()),
            stages: vec![("Unpack".into(), vec!["a<br/>b\nc".into(), "d".into()])],
            ..EndJobReport::default()
        };
        let v = endjob_vars(&r, "now");
        let Some(Value::Map(m)) = v.get("stages") else {
            panic!("stages");
        };
        assert_eq!(m[0].0, "Failed");
        assert_eq!(m[1].1, ["a", "b", "c", "d"]);
    }
}
