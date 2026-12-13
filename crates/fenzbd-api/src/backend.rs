//! The seam between the HTTP layer and the engine.
//!
//! [`Backend`] is everything the `/api` modes need from the running application. The binary
//! implements it over the engine handle; `testing::FakeBackend` implements it with
//! canned data for contract tests and UI development.
//!
//! The trait is `async` and used as `Arc<dyn Backend>`, so it uses `async-trait`: the boxed
//! future per call is irrelevant next to an HTTP request, and it keeps the object-safe seam
//! simple compared with an enum of backends or generic router state.
//!
//! The data types here are *semantic* (bytes, enums, unix times). All sabnzbd string
//! formatting (`"1.2 GB"`, `"0:05:12"`, ...) happens in this crate so every backend renders
//! identically.

use std::path::PathBuf;

use async_trait::async_trait;
use bytes::Bytes;
use fenzbd_config::ConfigStore;
use fenzbd_core::{JobStatus, NzoId, PostProcessing, Priority};
use fenzbd_store::{HistoryRecord, Periods, PurgeScope, Store};

/// Version string reported by `mode=version` and in headers (sabnzbd 4.x compatible).
pub const COMPAT_VERSION: &str = "4.5.0";

/// A user-visible failure; rendered as `{"status": false, "error": <message>}`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ApiError(pub String);

impl ApiError {
    /// Creates an error from any message.
    pub fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

/// Free/total space of one directory, in GiB.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct DiskSpace {
    /// Free GiB.
    pub free_gib: f64,
    /// Total GiB.
    pub total_gib: f64,
}

/// State shared by the `queue` and `status` responses (sabnzbd's `build_header`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    /// Downloader paused (user pause or paused for post-processing).
    pub paused: bool,
    /// Seconds until a timed pause ends (negative when overdue); `None` when no timer.
    pub pause_remaining_secs: Option<i64>,
    /// "Pause all" (downloads and post-processing).
    pub paused_all: bool,
    /// Incomplete directory space.
    pub download_disk: DiskSpace,
    /// Complete directory space.
    pub complete_disk: DiskSpace,
    /// Speed limit in percent of `bandwidth_max` (0 = unset).
    pub speedlimit_pct: u32,
    /// Absolute speed limit in bytes/s (0 = unset).
    pub speedlimit_abs: u64,
    /// Number of warnings/errors held for the UI.
    pub have_warnings: usize,
    /// Queue-complete action (`shutdown_pc`, a script name, ...).
    pub finish_action: Option<String>,
    /// Quota in bytes (0 = none).
    pub quota: u64,
    /// Quota left in bytes.
    pub quota_left: i64,
    /// Articles held in the write cache.
    pub cache_articles: u64,
    /// Bytes held in the write cache.
    pub cache_bytes: u64,
}

/// One job in the download queue.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueJob {
    /// Job id.
    pub nzo_id: NzoId,
    /// Display name (`final_name`).
    pub name: String,
    /// Priority.
    pub priority: Priority,
    /// Post-processing script (`None` = none).
    pub script: Option<String>,
    /// Post-processing level.
    pub pp: PostProcessing,
    /// Labels such as `DUPLICATE`, `ENCRYPTED`.
    pub labels: Vec<String>,
    /// Archive password.
    pub password: Option<String>,
    /// Category (`*` = default, `None` = none).
    pub category: Option<String>,
    /// Total bytes.
    pub bytes: u64,
    /// Bytes still to download.
    pub bytes_left: u64,
    /// Bytes known missing.
    pub bytes_missing: u64,
    /// Direct-unpack progress text while active.
    pub direct_unpack: Option<String>,
    /// Raw job status.
    pub status: JobStatus,
    /// Average article date (unix seconds; `0` = unknown).
    pub avg_date: i64,
    /// Time the job was added (unix seconds).
    pub time_added: i64,
    /// Waiting for the propagation delay.
    pub propagating: bool,
}

/// Snapshot of the queue plus global download state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueueSnapshot {
    /// Global state.
    pub header: Header,
    /// Current download speed in bytes/s.
    pub bps: u64,
    /// Jobs in queue order.
    pub jobs: Vec<QueueJob>,
}

/// One connection of a server in `status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConnection {
    /// Connection number.
    pub thread_num: u32,
    /// Article being fetched.
    pub art_name: String,
    /// File name.
    pub nzf_name: String,
    /// Job name.
    pub nzo_name: String,
}

/// One server in `status`.
#[derive(Debug, Clone, PartialEq)]
pub struct ServerStatus {
    /// Display name.
    pub name: String,
    /// Enabled and not blocked.
    pub active: bool,
    /// Connections currently active.
    pub active_connections: u32,
    /// Configured connections.
    pub total_connections: u32,
    /// Busy connections.
    pub connections: Vec<ServerConnection>,
    /// Uses TLS.
    pub ssl: bool,
    /// TLS description (cipher etc.).
    pub ssl_info: String,
    /// Connected IP address.
    pub ip_address: Option<String>,
    /// Canonical host name.
    pub canon_name: Option<String>,
    /// Warning text.
    pub warning: String,
    /// Last error text.
    pub error: String,
    /// Priority (0 best).
    pub priority: i64,
    /// Optional server.
    pub optional: bool,
    /// Current speed in bytes/s.
    pub bps: u64,
}

/// A warning/error retained for `mode=warnings` and `status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WarningEntry {
    /// `WARNING`, `ERROR` or `CRITICAL`.
    pub kind: String,
    /// Message.
    pub text: String,
    /// Unix time.
    pub time: i64,
    /// Origin (module/thread).
    pub origin: String,
}

/// Everything `mode=status` / `fullstatus` adds on top of [`Header`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StatusInfo {
    /// Global state.
    pub header: Header,
    /// Log file path.
    pub logfile: String,
    /// Web log file path.
    pub weblogfile: String,
    /// Web UI directory.
    pub webdir: String,
    /// Log level.
    pub loglevel: String,
    /// Orphaned job folders.
    pub orphan_folders: Vec<String>,
    /// Config file path.
    pub configfn: String,
    /// Retained warnings.
    pub warnings: Vec<WarningEntry>,
    /// Uptime text (`3d`, `5h`).
    pub uptime: String,
    /// UI colour scheme.
    pub color_scheme: String,
    /// Config help URI.
    pub confighelpuri: String,
    /// Process id.
    pub pid: u32,
    /// UI language.
    pub active_lang: String,
    /// Right-to-left language.
    pub rtl: bool,
    /// Local data directory.
    pub my_lcldata: String,
    /// Home directory.
    pub my_home: String,
    /// URL base.
    pub url_base: String,
    /// Running on Windows.
    pub windows: bool,
    /// Running on macOS.
    pub macos: bool,
    /// Power-off options available.
    pub power_options: bool,
    /// Post-processing pause event is set.
    pub pp_pause_event: bool,
    /// A newer release exists (version string or empty).
    pub new_release: String,
    /// URL of the newer release.
    pub new_rel_url: String,
    /// Cache buster string.
    pub cache_buster: String,
    /// Times the assembler was delayed.
    pub delayed_assembler: u64,
    /// Load average text.
    pub loadavg: String,
    /// Pystone score (always 0 here; kept for compatibility).
    pub pystone: u64,
    /// Download dir (clipped).
    pub downloaddir: String,
    /// Download dir write speed.
    pub downloaddirspeed: u64,
    /// Complete dir (clipped).
    pub completedir: String,
    /// Complete dir write speed.
    pub completedirspeed: u64,
    /// Measured internet bandwidth.
    pub internetbandwidth: u64,
    /// Active SOCKS5 proxy.
    pub active_socks5_proxy: String,
    /// Local IPv4.
    pub localipv4: String,
    /// Public IPv4.
    pub publicipv4: String,
    /// IPv6.
    pub ipv6: String,
    /// DNS lookup works.
    pub dnslookup: String,
    /// Servers.
    pub servers: Vec<ServerStatus>,
}

/// A job that is currently in post-processing, shown at the top of the history.
#[derive(Debug, Clone, PartialEq)]
pub struct PostprocItem {
    /// History-shaped record; `status` is the current stage.
    pub record: HistoryRecord,
    /// E.g. `Unpacking 3/5`.
    pub action_line: String,
    /// Whether post-processing is actively running on it (history `loaded`).
    pub active: bool,
}

/// One file of a job (`get_files`).
#[derive(Debug, Clone, PartialEq)]
pub struct JobFile {
    /// File name.
    pub filename: String,
    /// Bytes left.
    pub bytes_left: u64,
    /// Size.
    pub bytes: u64,
    /// Article date (unix seconds).
    pub date: i64,
    /// File id.
    pub nzf_id: String,
    /// `finished`, `active` or `queued`.
    pub status: &'static str,
    /// Par2 set name (only for queued extra pars).
    pub set: Option<String>,
}

/// Which jobs a queue delete touches.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobSelector {
    /// Every job, optionally filtered by a name search.
    All {
        /// Substring filter.
        search: Option<String>,
    },
    /// Specific jobs.
    Ids(Vec<NzoId>),
}

/// Sort key for `queue&name=sort`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    /// By name.
    Name,
    /// By total size.
    Size,
    /// By average age.
    AvgAge,
    /// By bytes remaining.
    Remaining,
}

/// Target of `mode=switch`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwitchTarget {
    /// Move before this job.
    Job(NzoId),
    /// Move to this queue index.
    Index(usize),
}

/// Operation of `mode=move_nzf_bulk`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveAction {
    /// To the top.
    Top,
    /// Up by `size`.
    Up,
    /// Down by `size`.
    Down,
    /// To the bottom.
    Bottom,
}

/// Download speed limit as given to `config&name=speedlimit`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedLimit {
    /// No limit.
    Unlimited,
    /// Percent of `bandwidth_max`.
    Percent(u32),
    /// Bytes per second.
    Bytes(u64),
}

/// Where a new job comes from.
#[derive(Debug, Clone)]
pub enum AddSource {
    /// An uploaded file (`.nzb`, `.gz`, `.bz2`, `.zip`, ...).
    File {
        /// Upload file name.
        filename: String,
        /// File content.
        data: Bytes,
    },
    /// A URL to fetch.
    Url(String),
    /// A large upload spooled to a temporary file that is deleted when the last clone of the
    /// handle is dropped; the backend must read (or copy) it before then.
    Spooled {
        /// Upload file name.
        filename: String,
        /// The temporary file.
        file: std::sync::Arc<tempfile::TempPath>,
    },
    /// A server-side path (kept on disk).
    LocalFile(PathBuf),
}

/// Options common to all `add*` modes. `None` = use the category default.
#[derive(Debug, Clone)]
pub struct AddRequest {
    /// Job source.
    pub source: AddSource,
    /// Override job name.
    pub nzbname: Option<String>,
    /// Archive password.
    pub password: Option<String>,
    /// Category.
    pub category: Option<String>,
    /// Post-processing script.
    pub script: Option<String>,
    /// Post-processing level.
    pub pp: Option<PostProcessing>,
    /// Priority (`Default` = category's).
    pub priority: Priority,
}

/// Which notifier a `test_*` mode exercises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    /// E-mail.
    Email,
    /// Windows toast.
    Windows,
    /// macOS notification center.
    Notif,
    /// Linux OSD.
    Osd,
    /// Pushover.
    Pushover,
    /// Pushbullet.
    Pushbullet,
    /// Apprise.
    Apprise,
    /// Prowl.
    Prowl,
    /// Notification script.
    Nscript,
}

impl NotifyKind {
    /// The API mode name.
    pub const fn mode(self) -> &'static str {
        match self {
            Self::Email => "test_email",
            Self::Windows => "test_windows",
            Self::Notif => "test_notif",
            Self::Osd => "test_osd",
            Self::Pushover => "test_pushover",
            Self::Pushbullet => "test_pushbullet",
            Self::Apprise => "test_apprise",
            Self::Prowl => "test_prowl",
            Self::Nscript => "test_nscript",
        }
    }
}

/// Result of `test_server` / `test_indexer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestResult {
    /// Success flag.
    pub result: bool,
    /// Message shown to the user.
    pub message: String,
}

/// A result of `mode=nzbsearch`.
#[derive(Debug, Clone, PartialEq)]
pub struct NzbSearchResults {
    /// Echo of the query.
    pub query: String,
    /// Result rows (already rendered; includes `age`).
    pub results: Vec<serde_json::Value>,
    /// Rows returned.
    pub total: usize,
    /// Rows the indexers had.
    pub total_available: usize,
}

/// What changed, for live updates (see [`Backend::changes`]). Several kinds can be set at
/// once; [`Change::merge`] combines them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Change {
    /// Jobs were added, removed, reordered or edited, or a job changed state.
    pub queue: bool,
    /// Bytes moved: job progress, speed, today's totals. Frequent while downloading.
    pub progress: bool,
    /// Global state: pause, speed limit, quota, servers, warnings, settings.
    pub status: bool,
    /// History or post-processing changed.
    pub history: bool,
}

impl Change {
    /// Only [`Change::queue`].
    pub const QUEUE: Self = Self {
        queue: true,
        progress: false,
        status: false,
        history: false,
    };
    /// Only [`Change::progress`].
    pub const PROGRESS: Self = Self {
        queue: false,
        progress: true,
        status: false,
        history: false,
    };
    /// Only [`Change::status`].
    pub const STATUS: Self = Self {
        queue: false,
        progress: false,
        status: true,
        history: false,
    };
    /// Only [`Change::history`].
    pub const HISTORY: Self = Self {
        queue: false,
        progress: false,
        status: false,
        history: true,
    };
    /// Everything (after missed notifications).
    pub const ALL: Self = Self {
        queue: true,
        progress: true,
        status: true,
        history: true,
    };

    /// Both sets of changes.
    #[must_use]
    pub const fn merge(self, other: Self) -> Self {
        Self {
            queue: self.queue || other.queue,
            progress: self.progress || other.progress,
            status: self.status || other.status,
            history: self.history || other.history,
        }
    }

    /// Anything at all.
    #[must_use]
    pub const fn any(self) -> bool {
        self.queue || self.progress || self.status || self.history
    }

    /// Worth sending right away: something the user did or will want to see at once.
    /// Progress and history are coalesced instead.
    #[must_use]
    pub const fn urgent(self) -> bool {
        self.queue || self.status
    }
}

/// A sender nobody sends on, for backends without change notifications.
static NO_CHANGES: std::sync::LazyLock<tokio::sync::broadcast::Sender<Change>> =
    std::sync::LazyLock::new(|| tokio::sync::broadcast::channel(1).0);

/// Everything the HTTP API needs from the application.
#[async_trait]
pub trait Backend: Send + Sync + 'static {
    /// Change notifications, which drive live updates (`GET /api/v1/events`). Send one
    /// whenever something a client shows changes, and nothing while nothing does: live
    /// updates do no work between notifications. The default never notifies.
    fn changes(&self) -> tokio::sync::broadcast::Receiver<Change> {
        NO_CHANGES.subscribe()
    }

    // ---- shared resources -------------------------------------------------------------

    /// The persistent store (history, stats).
    fn store(&self) -> &Store;
    /// The configuration store (shared, so writes can run on the blocking pool).
    fn config(&self) -> std::sync::Arc<ConfigStore>;
    /// Current unix time.
    fn now(&self) -> i64;
    /// Local day/week/month boundaries for statistics (the backend owns the clock and time zone).
    fn periods(&self) -> Periods;
    /// Version reported to clients.
    fn version(&self) -> String {
        COMPAT_VERSION.to_owned()
    }
    /// fenzbd's own version, reported by `/api/v1/version`.
    fn app_version(&self) -> String {
        env!("CARGO_PKG_VERSION").to_owned()
    }

    // ---- queries ----------------------------------------------------------------------

    /// Queue plus global state.
    async fn queue(&self) -> QueueSnapshot;
    /// Full status. `calculate_performance` asks for disk/CPU benchmarks.
    async fn status(&self, calculate_performance: bool, skip_dashboard: bool) -> StatusInfo;
    /// Jobs in post-processing (queued or active), newest first.
    async fn postproc_items(&self) -> Vec<PostprocItem>;
    /// Retained warnings.
    async fn warnings(&self) -> Vec<WarningEntry>;
    /// Forget retained warnings.
    async fn clear_warnings(&self);
    /// Files of a job; `None` when the job does not exist.
    async fn job_files(&self, id: &NzoId) -> Option<Vec<JobFile>>;
    /// Names of the scripts in the script directory (no `None` entry).
    async fn scripts(&self) -> Vec<String>;
    /// Increments whenever history changes (`last_history_update`).
    async fn history_revision(&self) -> i64;

    // ---- native API dashboard (`/api/v1`) --------------------------------------------------

    /// Everything the dashboard shows on one screen, except the speed history.
    async fn dashboard_overview(&self) -> crate::v1::Overview;
    /// Per-server throughput of the last ten minutes.
    async fn dashboard_speed(&self) -> crate::v1::SpeedHistory;
    /// The article map of a queued job; `None` when the job does not exist.
    async fn dashboard_articles(&self, id: &NzoId) -> Option<crate::v1::ArticleMap>;

    // ---- queue operations -------------------------------------------------------------

    /// Removes jobs from the queue; returns the removed ids.
    async fn queue_delete(&self, selector: JobSelector, delete_files: bool) -> Vec<NzoId>;
    /// Removes files from a job; returns the removed file ids.
    async fn queue_delete_files(&self, id: &NzoId, nzf_ids: &[String]) -> Vec<String>;
    /// Renames a job (optionally setting its password); false if unknown.
    async fn queue_rename(&self, id: &NzoId, name: &str, password: Option<&str>) -> bool;
    /// Pauses or resumes jobs.
    async fn queue_set_paused(&self, ids: &[NzoId], paused: bool);
    /// Sets a job's priority; returns the new queue position (`None` for stop/unknown).
    async fn queue_priority(&self, id: &NzoId, priority: Priority) -> Option<i64>;
    /// Sorts the queue.
    async fn queue_sort(&self, field: SortField, descending: bool);
    /// Sets or clears the queue-complete action.
    async fn set_complete_action(&self, action: Option<String>);
    /// Moves a job; returns `(position, priority)` or `None` if unknown.
    async fn queue_switch(&self, id: &NzoId, target: SwitchTarget) -> Option<(i64, i8)>;
    /// Changes category (`None` = default); returns jobs changed.
    async fn change_category(&self, ids: &[NzoId], category: Option<String>) -> usize;
    /// Changes script (`None` = none); returns whether anything changed.
    async fn change_script(&self, ids: &[NzoId], script: Option<String>) -> bool;
    /// Changes post-processing level; returns jobs changed.
    async fn change_opts(&self, ids: &[NzoId], pp: PostProcessing) -> usize;
    /// Reorders files within a job; returns the affected file ids.
    async fn move_files(
        &self,
        action: MoveAction,
        id: &NzoId,
        nzf_ids: &[String],
        size: Option<usize>,
    ) -> Vec<String>;
    /// Cancels post-processing of jobs; false if none was found.
    async fn cancel_pp(&self, ids: &[NzoId]) -> bool;

    // ---- global control ---------------------------------------------------------------

    /// Pauses downloading (and cancels any scheduled resume).
    async fn pause(&self);
    /// Resumes downloading.
    async fn resume(&self);
    /// Pauses for `minutes` (0 resumes).
    async fn pause_for(&self, minutes: i64);
    /// Applies a speed limit.
    async fn set_speed_limit(&self, limit: SpeedLimit);
    /// Pauses post-processing.
    async fn pause_pp(&self);
    /// Resumes post-processing.
    async fn resume_pp(&self);
    /// Resets the remaining quota.
    async fn reset_quota(&self);
    /// Closes all server connections.
    async fn disconnect(&self);
    /// Runs the RSS feeds now.
    async fn rss_now(&self);
    /// Scans the watched folder now.
    async fn watched_now(&self);
    /// Shuts the application down after the reply is sent.
    async fn shutdown(&self);
    /// Restarts the application (`repair` also repairs the queue).
    async fn restart(&self, repair: bool);

    // ---- adding and retrying ----------------------------------------------------------

    /// Adds a job; returns the created ids (empty on failure).
    async fn add(&self, request: AddRequest) -> Vec<NzoId>;
    /// Re-queues a failed history job; returns the new id.
    async fn retry(
        &self,
        id: &NzoId,
        new_nzb: Option<(String, Bytes)>,
        password: Option<String>,
    ) -> Option<NzoId>;
    /// Retries every retryable history job (`None` where a retry failed).
    async fn retry_all(&self) -> Vec<Option<NzoId>>;
    /// Deletes job folders from disk (history delete with `del_files`).
    async fn remove_paths(&self, paths: Vec<PathBuf>);

    // ---- history mutations (the engine may override to coordinate with post-processing;
    // the defaults go straight to the store) ---------------------------------------------

    /// Archives (`archive`) or permanently deletes history rows.
    async fn history_remove(&self, ids: &[NzoId], archive: bool) -> Result<(), ApiError> {
        let ids = ids.to_vec();
        run_store(self.store(), move |s| {
            if archive {
                s.history_archive(&ids).map(|_| ())
            } else {
                s.history_delete(&ids).map(|_| ())
            }
        })
        .await
    }
    /// Bulk archive/delete of `Failed` and/or `Completed` rows matching `search`.
    async fn history_purge(
        &self,
        scope: PurgeScope,
        search: Option<String>,
        archive: bool,
    ) -> Result<(), ApiError> {
        run_store(self.store(), move |s| {
            s.history_purge(scope, search.as_deref(), archive)
                .map(|_| ())
        })
        .await
    }
    /// Marks a history row `Completed`.
    async fn history_mark_completed(&self, id: &NzoId) -> Result<(), ApiError> {
        let id = id.clone();
        run_store(self.store(), move |s| {
            s.history_mark_completed(&id).map(|_| ())
        })
        .await
    }

    // ---- optional extras (defaults are "not supported") -------------------------------

    /// `mode=translate`.
    async fn translate(&self, value: &str) -> String {
        value.to_owned()
    }
    /// `mode=gc_stats`.
    async fn gc_stats(&self) -> Vec<String> {
        Vec::new()
    }
    /// `mode=eval_sort`.
    async fn eval_sort(
        &self,
        _sort_string: &str,
        _job_name: &str,
        _multipart_label: &str,
    ) -> Option<String> {
        None
    }
    /// `mode=showlog`: the (scrubbed) log file.
    async fn log_file(&self) -> Vec<u8> {
        Vec::new()
    }
    /// A `test_*` notification; `Err(message)` on failure.
    async fn test_notification(&self, _kind: NotifyKind) -> Result<(), String> {
        Ok(())
    }
    /// `config&name=test_server` with the raw request parameters.
    async fn test_server(&self, _params: &crate::params::Params) -> TestResult {
        TestResult {
            result: false,
            message: "Invalid server details".to_owned(),
        }
    }
    /// `config&name=test_indexer`.
    async fn test_indexer(&self, _params: &crate::params::Params) -> TestResult {
        TestResult {
            result: false,
            message: "Invalid server details".to_owned(),
        }
    }
    /// `config&name=regenerate_certs`.
    async fn regenerate_certs(&self) -> bool {
        false
    }
    /// `config&name=create_backup`: `(ok, path-or-error)`.
    async fn create_backup(&self) -> (bool, String) {
        (false, "not implemented".to_owned())
    }
    /// `config&name=purge_log_files`.
    async fn purge_log_files(&self) {}
    /// `mode=nzbsearch`.
    async fn nzb_search(
        &self,
        _search: &str,
        _category: &str,
    ) -> Result<NzbSearchResults, ApiError> {
        Err(ApiError::new("not implemented"))
    }
    /// `mode=nzbsearch&name=caps`: `(categories, indexers)`.
    async fn nzb_search_caps(&self) -> (Vec<String>, Vec<String>) {
        (Vec::new(), Vec::new())
    }
    /// `status&name=unblock_server`.
    async fn unblock_server(&self, _server: &str) {}
    /// `status&name=delete_orphan`.
    async fn delete_orphan(&self, _folder: &str) -> bool {
        false
    }
    /// `status&name=delete_all_orphan`.
    async fn delete_all_orphans(&self) {}
    /// `status&name=add_orphan`.
    async fn add_orphan(&self, _folder: &str) -> bool {
        false
    }
    /// `status&name=add_all_orphan`.
    async fn add_all_orphans(&self) {}
    /// Called when the UI login succeeds (fires the `new_login` notification).
    async fn login_notice(&self, _remote: &str) {}
}

/// Runs a synchronous store call on the blocking pool.
pub async fn run_store<T: Send + 'static>(
    store: &Store,
    f: impl FnOnce(&Store) -> fenzbd_store::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    let store = store.clone();
    tokio::task::spawn_blocking(move || f(&store))
        .await
        .map_err(|e| ApiError::new(e.to_string()))?
        .map_err(|e| ApiError::new(e.to_string()))
}
