//! Public value types exchanged through [`EngineHandle`](crate::EngineHandle).

use std::path::PathBuf;

use fenzbd_core::{JobStatus, NzoId, PostProcessing, Priority, ServerIdx};

/// Options for adding an NZB (API `addfile`/`addurl`/`addlocalfile` parameters).
#[derive(Debug, Clone, Default)]
pub struct AddOptions {
    /// Custom job name (`nzbname`); may carry `{{password}}` / `name / password`.
    pub name: Option<String>,
    /// Archive password (overrides one found in the name).
    pub password: Option<String>,
    /// Category; `None`, `""` or `none` = derive from the NZB / default.
    pub category: Option<String>,
    /// Post-processing; `None` = category default.
    pub pp: Option<PostProcessing>,
    /// Script; `None` / `Default` = category default.
    pub script: Option<String>,
    /// Priority; [`Priority::Default`] = category default.
    pub priority: Priority,
    /// Source URL (for URL-grabbed NZBs).
    pub url: Option<String>,
    /// Re-use this job id (URL fulfilment, retries).
    pub nzo_id: Option<NzoId>,
    /// Skip duplicate detection.
    pub skip_dupe_check: bool,
}

/// Why an add failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum AddError {
    /// The data contained no usable NZB.
    #[error("no files found: {0}")]
    NoFiles(String),
    /// Rejected as a duplicate (discard action).
    #[error("duplicate NZB rejected: {0}")]
    Duplicate(String),
    /// Rejected by the pre-queue script.
    #[error("rejected by pre-queue script")]
    PreQueueRejected,
    /// Creating the job directory or storing the NZB failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The engine is not running.
    #[error("engine stopped")]
    Stopped,
    /// The database failed.
    #[error("store error: {0}")]
    Store(String),
}

/// Errors returned by handle operations.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum EngineError {
    /// The engine is not running.
    #[error("engine stopped")]
    Stopped,
    /// No such job.
    #[error("item does not exist")]
    NotFound,
    /// Adding failed.
    #[error(transparent)]
    Add(#[from] AddError),
    /// I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The database failed.
    #[error("store error: {0}")]
    Store(String),
}

/// A speed limit request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpeedLimit {
    /// No limit (falls back to the configured `bandwidth_perc`).
    Default,
    /// Percentage of `bandwidth_max`.
    Percent(u8),
    /// Absolute bytes per second.
    Bytes(u64),
}

impl SpeedLimit {
    /// Parses the API value (sabnzbd `limit_speed`): empty/`0` → default; a `%` suffix or a
    /// bare number in `1..=100` → percent; otherwise bytes with optional `K/M/G/T` units.
    pub fn parse(value: &str) -> Option<Self> {
        let v = value.trim();
        if v.is_empty() {
            return Some(Self::Default);
        }
        if let Some(p) = v.strip_suffix('%') {
            let n: f64 = p.trim().parse().ok()?;
            return Some(Self::percent(n));
        }
        let (num, mult) = match v.chars().last().map(|c| c.to_ascii_uppercase()) {
            Some('K') => (&v[..v.len() - 1], 1024f64),
            Some('M') => (&v[..v.len() - 1], 1024f64 * 1024.0),
            Some('G') => (&v[..v.len() - 1], 1024f64.powi(3)),
            Some('T') => (&v[..v.len() - 1], 1024f64.powi(4)),
            _ => (v, 1f64),
        };
        let n: f64 = num.trim().parse().ok()?;
        if n <= 0.0 {
            return Some(Self::Default);
        }
        if mult == 1.0 && n < 101.0 {
            return Some(Self::percent(n));
        }
        Some(Self::Bytes((n * mult) as u64))
    }

    fn percent(n: f64) -> Self {
        if n <= 0.0 {
            Self::Default
        } else {
            Self::Percent(n.min(100.0) as u8)
        }
    }
}

/// Queue-level status (`queue.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueStatus {
    /// Paused.
    Paused,
    /// Downloading (speed > 0).
    Downloading,
    /// Nothing happening.
    Idle,
}

impl QueueStatus {
    /// API string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Paused => "Paused",
            Self::Downloading => "Downloading",
            Self::Idle => "Idle",
        }
    }
}

/// One queue slot (all fields of the API `queue.slots[]` in raw form).
#[derive(Debug, Clone, PartialEq)]
pub struct QueueSlot {
    /// Position.
    pub index: usize,
    /// Job id.
    pub nzo_id: NzoId,
    /// Post-processing (`unpackopts`).
    pub pp: PostProcessing,
    /// Priority.
    pub priority: Priority,
    /// Script (`None` → API `"None"`).
    pub script: Option<String>,
    /// Job name (`filename`).
    pub name: String,
    /// Original NZB file name.
    pub nzb_name: String,
    /// Labels (`DUPLICATE`, `TOO LARGE`, `PROPAGATING 5 min`, …).
    pub labels: Vec<String>,
    /// Password (`""` if none).
    pub password: String,
    /// Category (`*` = default).
    pub category: String,
    /// Total bytes (`mb`).
    pub bytes: u64,
    /// Bytes left (`mbleft`).
    pub bytes_left: u64,
    /// Missing bytes (`mbmissing`).
    pub bytes_missing: u64,
    /// Percentage done (`"0"`..`"100"`).
    pub percentage: u8,
    /// Display status (sabnzbd slot rules applied).
    pub status: JobStatus,
    /// Seconds left (`timeleft`), cumulative over earlier jobs; 0 when not downloading.
    pub timeleft_secs: u64,
    /// Average article posting time (unix seconds) for `avg_age`.
    pub avg_stamp: i64,
    /// Time added (unix seconds).
    pub time_added: i64,
    /// Source URL.
    pub url: Option<String>,
    /// Minutes of propagation delay left.
    pub propagation_left_min: Option<i64>,
    /// Direct-unpack progress text (always `None`: direct unpack is not implemented).
    pub direct_unpack: Option<String>,
    /// Number of files.
    pub file_count: usize,
    /// Articles of the files being downloaded (postponed par2 volumes excluded).
    pub article_count: u64,
    /// Of those, articles already settled (written, or missing on every server).
    pub articles_done: u64,
    /// Unix time before which the job is not served (propagation delay), while it waits.
    pub propagate_until: Option<i64>,
}

/// A job waiting for or in post-processing (history rows with a non-final status).
#[derive(Debug, Clone, PartialEq)]
pub struct PpSlot {
    /// Job id.
    pub nzo_id: NzoId,
    /// Job name.
    pub name: String,
    /// Original NZB name.
    pub nzb_name: String,
    /// Category.
    pub category: String,
    /// Post-processing level.
    pub pp: PostProcessing,
    /// Script.
    pub script: Option<String>,
    /// `Queued` while waiting, else the current stage status.
    pub status: JobStatus,
    /// Current action line.
    pub action_line: String,
    /// Progress fraction, if known.
    pub progress: Option<f32>,
    /// Work directory (`path`).
    pub work_dir: PathBuf,
    /// Total bytes.
    pub bytes: u64,
    /// Bytes downloaded.
    pub downloaded: u64,
    /// Time added.
    pub time_added: i64,
    /// Seconds downloading.
    pub download_time: u64,
    /// Source URL.
    pub url: Option<String>,
    /// Failure message so far.
    pub fail_message: String,
    /// NZB md5.
    pub md5sum: Option<String>,
    /// Password.
    pub password: Option<String>,
    /// Smart-duplicate key.
    pub duplicate_key: Option<String>,
    /// Whether this job is the one currently being processed (`loaded`).
    pub active: bool,
}

/// Per-server state for `status`/`fullstatus`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerSlot {
    /// Index.
    pub idx: ServerIdx,
    /// Config name.
    pub name: String,
    /// Display name.
    pub display_name: String,
    /// Whether dispatch considers it active.
    pub active: bool,
    /// Connections configured.
    pub connections: u16,
    /// Connections currently established (from the downloader).
    pub active_connections: usize,
    /// Articles currently in flight on it.
    pub in_flight: u32,
    /// Priority.
    pub priority: u8,
    /// Optional server.
    pub optional: bool,
    /// TLS.
    pub ssl: bool,
    /// Last error.
    pub error: Option<String>,
    /// Last warning.
    pub warning: Option<String>,
    /// Bytes/s over the last few seconds.
    pub bps: u64,
}

/// A warning for the API `warnings` mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// `WARNING` or `ERROR`.
    pub level: &'static str,
    /// Text.
    pub text: String,
    /// Unix time.
    pub time: i64,
}

/// Everything the API needs for `queue` / `status`, published on change (≤ 4 Hz).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QueueSnapshot {
    /// Downloads paused globally.
    pub paused: bool,
    /// Post-processing paused.
    pub pp_paused: bool,
    /// When a timed pause ends (Unix seconds), if any. A deadline rather than a countdown, so
    /// the snapshot doesn't change while time passes.
    pub paused_until: Option<i64>,
    /// Current speed (bytes/s).
    pub speed_bps: u64,
    /// Effective speed limit in bytes/s (`speedlimit_abs`), 0 = none.
    pub speed_limit_abs: u64,
    /// Speed limit as percent of `bandwidth_max` (`speedlimit`), 0 = none.
    pub speed_limit_pct: u8,
    /// Quota in bytes, if configured.
    pub quota: Option<u64>,
    /// Quota bytes left.
    pub quota_left: i64,
    /// Total bytes of counted jobs (`mb`).
    pub bytes_total: u64,
    /// Bytes left of counted jobs (`mbleft`).
    pub bytes_left: u64,
    /// Jobs counted in totals (`noofslots_total`).
    pub counted_jobs: usize,
    /// Queue status.
    pub status: Option<QueueStatus>,
    /// Seconds left for everything (`timeleft`).
    pub timeleft_secs: u64,
    /// Slots in queue order.
    pub slots: Vec<QueueSlot>,
    /// Servers.
    pub servers: Vec<ServerSlot>,
    /// Recent warnings (newest last, at most 20).
    pub warnings: Vec<Warning>,
    /// Jobs in or waiting for post-processing.
    pub post_processing: Vec<PpSlot>,
}

/// Status of a file in `get_files`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileStatus {
    /// Complete.
    Finished,
    /// Partially downloaded.
    Active,
    /// Nothing downloaded yet.
    Queued,
}

impl FileStatus {
    /// API string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Finished => "finished",
            Self::Active => "active",
            Self::Queued => "queued",
        }
    }
}

/// One file of a job (`get_files`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSlot {
    /// `SABnzbd_nzf_…` id.
    pub nzf_id: String,
    /// Current name.
    pub filename: String,
    /// Total bytes.
    pub bytes: u64,
    /// Bytes left.
    pub bytes_left: u64,
    /// Posting date (unix seconds) for `age`.
    pub date: i64,
    /// Status.
    pub status: FileStatus,
    /// par2 set name, for postponed par2 volumes only.
    pub set: Option<String>,
}

/// Result of retrying a history job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryResult {
    /// Back in the queue with this id.
    Queued(NzoId),
    /// A failed URL fetch: a `Grabbing` placeholder was queued; hand `url` to the grabber
    /// and complete it with [`EngineHandle::fulfil_url`](crate::EngineHandle::fulfil_url).
    Url {
        /// Placeholder id.
        nzo_id: NzoId,
        /// URL to fetch.
        url: String,
    },
}

/// Pre-queue script input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreQueueInput {
    /// Job name.
    pub name: String,
    /// Post-processing level.
    pub pp: PostProcessing,
    /// Category.
    pub category: String,
    /// Script.
    pub script: Option<String>,
    /// Priority.
    pub priority: Priority,
    /// Total bytes.
    pub bytes: u64,
    /// Newsgroups.
    pub groups: Vec<String>,
    /// Source URL.
    pub url: Option<String>,
    /// Password.
    pub password: Option<String>,
}

/// Pre-queue script verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreQueueVerdict {
    /// Accept, with optional overrides.
    Accept {
        /// New name.
        name: Option<String>,
        /// New pp.
        pp: Option<PostProcessing>,
        /// New category.
        category: Option<String>,
        /// New script.
        script: Option<String>,
        /// New priority.
        priority: Option<Priority>,
    },
    /// Reject (the add fails).
    Reject,
    /// Reject into history as failed.
    RejectToHistory,
}

impl PreQueueVerdict {
    /// Accept unchanged.
    pub fn accept() -> Self {
        Self::Accept {
            name: None,
            pp: None,
            category: None,
            script: None,
            priority: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_limit_parse() {
        assert_eq!(SpeedLimit::parse(""), Some(SpeedLimit::Default));
        assert_eq!(SpeedLimit::parse("0"), Some(SpeedLimit::Default));
        assert_eq!(SpeedLimit::parse("50"), Some(SpeedLimit::Percent(50)));
        assert_eq!(SpeedLimit::parse("50%"), Some(SpeedLimit::Percent(50)));
        assert_eq!(SpeedLimit::parse("500K"), Some(SpeedLimit::Bytes(512_000)));
        assert_eq!(
            SpeedLimit::parse("2m"),
            Some(SpeedLimit::Bytes(2 * 1024 * 1024))
        );
        assert_eq!(
            SpeedLimit::parse("1048576"),
            Some(SpeedLimit::Bytes(1_048_576))
        );
        assert_eq!(SpeedLimit::parse("abc"), None);
    }
}
