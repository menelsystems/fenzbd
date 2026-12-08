//! The narrow interface between the ancillary services and the engine.
//!
//! Everything the scheduler, URL grabber, directory scanner and RSS reader need from the queue
//! is a method on [`QueueControl`]. The `fenzbd` binary implements it over the `EngineHandle`;
//! tests use [`crate::testing::RecordingControl`].

use async_trait::async_trait;
use bytes::Bytes;
use fenzbd_core::{NzoId, PostProcessing, Priority};

/// Why the engine did not accept an NZB. Mirrors sabnzbd's `add_nzbfile` result codes, which the
/// URL grabber and the directory scanner react to differently.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ControlError {
    /// Transient problem (archive unreadable, incomplete NZB): try again later.
    #[error("{0}")]
    Retry(String),
    /// Silently dropped (pre-queue script rejected the job, duplicate policy "ignore").
    #[error("rejected")]
    Rejected,
    /// The input held no NZB (empty file, archive without `.nzb` members).
    #[error("no NZB files found")]
    NoFiles,
    /// Permanent failure with a user facing reason.
    #[error("{0}")]
    Failed(String),
    /// The engine is gone (shutting down).
    #[error("engine unavailable: {0}")]
    Unavailable(String),
}

/// Extra facts about a job that end up in the history "stage log" (`nzo_info` in sabnzbd).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NzoInfo {
    /// Name of the RSS feed the job came from (`RSS` stage).
    pub rss: Option<String>,
    /// `X-DNZB-MoreInfo`.
    pub more_info: Option<String>,
    /// `X-DNZB-ProperName`.
    pub propername: Option<String>,
    /// `X-DNZB-EpisodeName`.
    pub episodename: Option<String>,
    /// `X-DNZB-Year`.
    pub year: Option<String>,
    /// `X-DNZB-Failure`.
    pub failure: Option<String>,
    /// `X-DNZB-Details`.
    pub details: Option<String>,
}

/// Per-job options shared by URL jobs and uploaded NZBs. `None` means "use the default"
/// (category, then the `*` category).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobOptions {
    /// Display name (`nzbname`); `None` derives it from the file name.
    pub nzbname: Option<String>,
    /// Archive password.
    pub password: Option<String>,
    /// Category.
    pub cat: Option<String>,
    /// Post-processing level.
    pub pp: Option<PostProcessing>,
    /// Post-processing script.
    pub script: Option<String>,
    /// Priority.
    pub priority: Option<Priority>,
    /// Extra job information.
    pub info: NzoInfo,
    /// Reject the job when it duplicates an existing one (subject to the duplicate settings).
    pub dup_check: bool,
}

/// A request to add NZB data to the queue.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AddRequest {
    /// File name of the data (extension decides plain/gz/bz2/zip/rar/7z handling).
    pub filename: String,
    /// Source URL when the data came from the URL grabber.
    pub url: Option<String>,
    /// Placeholder job this data fulfils.
    pub replaces: Option<NzoId>,
    /// Job options.
    pub options: JobOptions,
}

/// An NZB fetched for a placeholder job (see [`QueueControl::fulfil_url_job`]).
#[derive(Debug, Clone, PartialEq)]
pub struct FetchedNzb {
    /// Downloaded body (already decompressed from HTTP `Content-Encoding`).
    pub data: Bytes,
    /// File name to use (includes the extension).
    pub filename: String,
    /// Options, updated with whatever the server's headers said (`X-DNZB-*`).
    pub options: JobOptions,
    /// URL the data came from.
    pub url: String,
}

/// State of a URL placeholder job as seen by the grabber.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UrlJobState {
    /// Removed by the user; forget it.
    Gone,
    /// Paused by the user; leave it for later.
    Paused,
    /// Waiting to be fetched.
    Active,
}

/// A placeholder job persisted across restarts.
#[derive(Debug, Clone, PartialEq)]
pub struct PendingUrl {
    /// Job id.
    pub id: NzoId,
    /// URL to fetch.
    pub url: String,
    /// Job options.
    pub options: JobOptions,
}

/// History cleanup selected by the `remove_failed` / `remove_completed` schedule actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryRemoval {
    /// Failed jobs, including their files.
    Failed,
    /// Completed jobs (no archive).
    Completed,
}

/// Periodic jobs the scheduler triggers on behalf of other components.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Housekeeping {
    /// Midnight: apply history retention (`history_retention`).
    HistoryPurge,
    /// Midnight: roll the bandwidth meter over to the new day.
    BpsRollover,
    /// Midnight: disable servers whose account expired.
    ServerExpiration,
    /// Every 10 minutes: pause/resume servers on quota.
    ServerQuotaCheck,
}

/// Everything the ancillary services ask of the engine.
///
/// Implementations must be cheap and non-blocking (send a command and await the reply); they
/// are called from timer tasks.
#[async_trait]
pub trait QueueControl: Send + Sync + 'static {
    // ---- adding jobs -------------------------------------------------------------------

    /// Add NZB data (plain, gz, bz2, or an archive holding NZBs; the engine decides from
    /// `req.filename` and the magic bytes). Returns the ids of the created jobs (archives can
    /// yield several).
    async fn add_nzb(&self, data: Bytes, req: AddRequest) -> Result<Vec<NzoId>, ControlError>;

    /// Create a `Grabbing` placeholder job for `url`. The caller later resolves it with
    /// [`fulfil_url_job`](Self::fulfil_url_job) or [`fail_url_job`](Self::fail_url_job).
    async fn add_url_placeholder(
        &self,
        url: &str,
        options: JobOptions,
    ) -> Result<NzoId, ControlError>;

    /// Placeholder jobs that survived a restart.
    async fn pending_url_jobs(&self) -> Vec<PendingUrl>;

    /// Is the placeholder still wanted?
    async fn url_job_state(&self, id: &NzoId) -> UrlJobState;

    /// Replace the placeholder with the fetched NZB.
    async fn fulfil_url_job(&self, id: &NzoId, nzb: FetchedNzb)
    -> Result<Vec<NzoId>, ControlError>;

    /// Move the placeholder to history as failed (`URL Fetching failed; <reason>`).
    async fn fail_url_job(&self, id: &NzoId, reason: &str);

    // ---- pause / resume ----------------------------------------------------------------

    /// Pause the downloader.
    async fn pause(&self);
    /// Pause the downloader and post-processing (`pause_all`).
    async fn pause_all(&self);
    /// Resume everything (`unpause_all`: downloader and post-processing).
    async fn resume(&self);
    /// `true` while paused with `pause_all` (RSS and the directory scanner stand still).
    async fn is_paused_all(&self) -> bool;
    /// Pause post-processing only.
    async fn pause_post(&self);
    /// Resume post-processing only.
    async fn resume_post(&self);
    /// Pause every job of `priority` (Low, Normal or High).
    async fn pause_priority(&self, priority: Priority);
    /// Resume every job of `priority`.
    async fn resume_priority(&self, priority: Priority);
    /// Pause every job in a category.
    async fn pause_category(&self, category: &str);
    /// Resume every job in a category.
    async fn resume_category(&self, category: &str);

    // ---- settings ----------------------------------------------------------------------

    /// Set the speed limit (`50`, `50%`, `1M`, `0` = unlimited), same syntax as the API.
    async fn set_speed_limit(&self, value: &str);
    /// Enable or disable a configured server (and save the configuration).
    async fn set_server_enabled(&self, name: &str, enabled: bool);
    /// Switch quota enforcement on or off.
    async fn set_quota_enabled(&self, enabled: bool);

    // ---- one-shot actions --------------------------------------------------------------

    /// Run the watched-folder scanner now.
    async fn scan_folder(&self);
    /// Run the RSS reader now (the `rss_scan` schedule action).
    async fn rss_now(&self);
    /// Write a configuration backup.
    async fn create_backup(&self);
    /// Clean the history.
    async fn remove_history(&self, which: HistoryRemoval);
    /// A periodic maintenance job came due.
    async fn housekeeping(&self, task: Housekeeping);
    /// Shut the program down.
    async fn shutdown(&self);
    /// Restart the program.
    async fn restart(&self);
}
