//! The settings schema. Every field's `title` is its label in the UI, and its doc comment,
//! when it has one, is the note shown under it. Notes are only for settings that aren't
//! self-explanatory, and say what the setting does in a few words.
//!
//! Units come from the name: `_bytes`, `_bps` (bytes per second), `_secs`, `_mins`, `_days`,
//! `_percent`. Sizes accept units (`100M`) in the file and the environment.
//!
//! Defaults equal SABnzbd's, through [`super::legacy`], so imported setups behave the same.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::size::Size;

/// Everything fenzbd can be configured with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    #[schema(extensions(("x-label" = json!("Web"))))]
    pub web: Web,
    #[schema(extensions(("x-label" = json!("Folders"))))]
    pub paths: Paths,
    #[schema(extensions(("x-label" = json!("Downloads"))))]
    pub downloads: Downloads,
    #[schema(extensions(("x-label" = json!("Quota"))))]
    pub quota: Quota,
    #[schema(extensions(("x-label" = json!("Post-processing"))))]
    pub post_processing: PostProcessing,
    #[schema(extensions(("x-label" = json!("History"))))]
    pub history: History,
    #[schema(extensions(("x-label" = json!("RSS"))))]
    pub rss: Rss,
    #[schema(extensions(("x-label" = json!("Logging"))))]
    pub logging: Logging,
    #[schema(extensions(("x-label" = json!("Email"))))]
    pub email: Email,
    #[schema(extensions(("x-label" = json!("Notifications"))))]
    pub notifications: Notifications,
    /// News servers, by name.
    #[schema(extensions(("x-label" = json!("Servers"))))]
    pub servers: BTreeMap<String, Server>,
    /// Categories, by name. `*` is the default category.
    #[schema(extensions(("x-label" = json!("Categories"))))]
    pub categories: BTreeMap<String, Category>,
    /// RSS feeds, by name.
    #[schema(extensions(("x-label" = json!("Feeds"))))]
    pub feeds: BTreeMap<String, Feed>,
    /// Scheduled actions, by name.
    #[schema(extensions(("x-label" = json!("Schedules"))))]
    pub schedules: BTreeMap<String, Schedule>,
    /// Sorting rules, by name.
    #[schema(extensions(("x-label" = json!("Sorting"))))]
    pub sorters: BTreeMap<String, Sorter>,
    /// Newznab indexers, by name.
    #[schema(extensions(("x-label" = json!("Indexers"))))]
    pub indexers: BTreeMap<String, Indexer>,
}

// ---- web -------------------------------------------------------------------------------

/// The listener, credentials and who may connect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Web {
    #[schema(extensions(("x-label" = json!("Host"))))]
    pub host: String,
    #[schema(extensions(("x-label" = json!("Port"))))]
    pub port: u16,
    /// Path prefix when served behind a reverse proxy, e.g. `/fenzbd`.
    #[schema(extensions(("x-label" = json!("URL base"))))]
    pub url_base: String,
    #[schema(extensions(("x-label" = json!("HTTPS"))))]
    pub tls: Tls,
    /// Full access to the API. Sonarr, Radarr and others need it.
    #[schema(extensions(("x-label" = json!("API key"))))]
    pub api_key: String,
    /// Only allows adding NZBs.
    #[schema(extensions(("x-label" = json!("NZB key"))))]
    pub nzb_key: String,
    /// Empty disables login.
    #[schema(extensions(("x-label" = json!("Username"))))]
    pub username: String,
    #[schema(extensions(("x-label" = json!("Password"))))]
    pub password: String,
    /// What clients outside the local ranges may do.
    #[schema(extensions(("x-label" = json!("External access"))))]
    pub external_access: ExternalAccess,
    /// Networks counted as local. Empty: private and loopback ranges.
    #[schema(extensions(("x-label" = json!("Local ranges"))))]
    pub local_ranges: Vec<String>,
    /// Host names the UI answers to besides IP addresses. Guards against DNS rebinding.
    #[schema(extensions(("x-label" = json!("Allowed host names"))))]
    pub allowed_hosts: Vec<String>,
    /// Use `X-Forwarded-For` from local proxies to find the client.
    #[schema(extensions(("x-label" = json!("Trust X-Forwarded-For"))))]
    pub trust_forwarded_for: bool,
    /// Send `X-Frame-Options`, so other sites can't embed the UI.
    #[schema(extensions(("x-label" = json!("Block framing"))))]
    pub block_framing: bool,
    /// Show a warning for rejected API calls.
    #[schema(extensions(("x-label" = json!("Warn on API errors"))))]
    pub api_warnings: bool,
}

/// HTTPS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Tls {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    /// A second port for HTTPS. Empty: HTTPS on the main port.
    #[schema(extensions(("x-label" = json!("HTTPS port"))))]
    pub port: Option<u16>,
    /// Generated (self-signed) when missing.
    #[schema(extensions(("x-label" = json!("Certificate"))))]
    pub cert: String,
    #[schema(extensions(("x-label" = json!("Key"))))]
    pub key: String,
}

/// What clients outside the local ranges may do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExternalAccess {
    /// Nothing.
    #[default]
    None,
    /// Add NZBs.
    Add,
    /// Use the API, except settings.
    Queue,
    /// Use the whole API.
    Api,
    /// Use the API and the web interface.
    Web,
    /// Like `web`, without a login (another layer authenticates).
    WebNoLogin,
}

// ---- paths -----------------------------------------------------------------------------

/// Folders. Relative paths are relative to the settings file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Paths {
    /// Downloads in progress.
    #[schema(extensions(("x-label" = json!("Incomplete"))))]
    pub incomplete: String,
    /// Finished jobs, in their category's folder.
    #[schema(extensions(("x-label" = json!("Complete"))))]
    pub complete: String,
    /// NZBs dropped here are added. Empty: off.
    #[schema(extensions(("x-label" = json!("Watched folder"))))]
    pub watch: String,
    /// Post-processing and notification scripts.
    #[schema(extensions(("x-label" = json!("Scripts"))))]
    pub scripts: String,
    /// Copies of added NZBs. Empty: off.
    #[schema(extensions(("x-label" = json!("NZB backups"))))]
    pub nzb_backups: String,
    /// Internal state (database, queue).
    #[schema(extensions(("x-label" = json!("Data"))))]
    pub data: String,
    #[schema(extensions(("x-label" = json!("Logs"))))]
    pub logs: String,
    /// Custom email templates.
    #[schema(extensions(("x-label" = json!("Email templates"))))]
    pub email_templates: String,
    /// Octal mode for created files and folders, e.g. `775`. Empty: system default.
    #[schema(extensions(("x-label" = json!("Permissions"))))]
    pub permissions: String,
}

// ---- downloads -------------------------------------------------------------------------

/// Downloading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Downloads {
    /// Your connection's maximum. Percentage speed limits are of this.
    #[schema(extensions(("x-label" = json!("Line speed"))), value_type = u64)]
    pub line_speed_bps: Size,
    /// Limit as a share of the line speed; 100 is no limit.
    #[schema(extensions(("x-label" = json!("Speed limit"))), minimum = 1, maximum = 100)]
    pub speed_limit_percent: u8,
    /// Pause when the incomplete folder has less free space.
    #[schema(extensions(("x-label" = json!("Minimum free space"))), value_type = u64)]
    pub min_free_bytes: Size,
    /// Larger jobs are added paused. 0: no limit.
    #[schema(extensions(("x-label" = json!("Maximum job size"))), value_type = u64)]
    pub max_job_bytes: Size,
    /// Wait this long after posting before downloading.
    #[schema(extensions(("x-label" = json!("Propagation delay"))))]
    pub propagation_delay_mins: u32,
    /// Check that articles exist before downloading. Slower.
    #[schema(extensions(("x-label" = json!("Check before download"))))]
    pub pre_check: bool,
    /// Download one job at a time, in order.
    #[schema(extensions(("x-label" = json!("One job at a time"))))]
    pub top_only: bool,
    /// Re-sort the queue when jobs are added, e.g. `avg_age desc`. Empty: off.
    #[schema(extensions(("x-label" = json!("Automatic sort"))))]
    pub auto_sort: String,
    /// Tries per article across all servers.
    #[schema(extensions(("x-label" = json!("Article tries"))), minimum = 2)]
    pub max_article_tries: u8,
    /// Fail a job early when it can no longer be completed.
    #[schema(extensions(("x-label" = json!("Fail hopeless jobs"))))]
    pub fail_hopeless: bool,
    /// Fail a job when more than this share of articles is missing, counting par2.
    #[schema(extensions(("x-label" = json!("Required completion"))), minimum = 100.0, maximum = 200.0)]
    pub required_completion_percent: f64,
    /// Judge completion from the first articles, before downloading everything.
    #[schema(extensions(("x-label" = json!("Fail fast"))))]
    pub fast_fail: bool,
    /// Close server connections when the queue is idle.
    #[schema(extensions(("x-label" = json!("Disconnect when idle"))))]
    pub disconnect_when_idle: bool,
    /// Restart paused if paused when stopped.
    #[schema(extensions(("x-label" = json!("Keep pause across restarts"))))]
    pub keep_paused_on_restart: bool,
    /// How often the watched folder is checked.
    #[schema(extensions(("x-label" = json!("Watch interval"))))]
    pub watch_interval_secs: u32,
    /// Tries to fetch an NZB from a URL.
    #[schema(extensions(("x-label" = json!("URL tries"))), minimum = 1)]
    pub url_tries: u32,
    /// When an archive turns out to be encrypted.
    #[schema(extensions(("x-label" = json!("Encrypted archives"))))]
    pub encrypted: EncryptedAction,
    #[schema(extensions(("x-label" = json!("Duplicates"))))]
    pub duplicates: Duplicates,
    #[schema(extensions(("x-label" = json!("Unwanted files"))))]
    pub unwanted: Unwanted,
}

/// What to do with an encrypted archive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EncryptedAction {
    /// Pause the job.
    #[default]
    Pause,
    /// Fail it.
    Abort,
}

/// Duplicate detection.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Duplicates {
    /// An NZB with the same name as one in history.
    #[schema(extensions(("x-label" = json!("Same NZB"))))]
    pub nzb: DuplicateAction,
    /// The same show episode or movie, recognised from the name.
    #[schema(extensions(("x-label" = json!("Same release"))))]
    pub smart: DuplicateAction,
    /// A PROPER of a downloaded release isn't a duplicate.
    #[schema(extensions(("x-label" = json!("PROPER is new"))))]
    pub proper_is_new: bool,
}

/// What to do with a duplicate.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DuplicateAction {
    /// Nothing.
    #[default]
    Off,
    /// Don't add it.
    Discard,
    /// Add it paused.
    Pause,
    /// Add it to history as failed.
    Fail,
    /// Add it with a label.
    Tag,
}

/// Unwanted file types.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Unwanted {
    /// Extensions, without the dot.
    #[schema(extensions(("x-label" = json!("Extensions"))))]
    pub extensions: Vec<String>,
    /// Whether the list names unwanted types or the only wanted ones.
    #[schema(extensions(("x-label" = json!("List is"))))]
    pub mode: UnwantedMode,
    #[schema(extensions(("x-label" = json!("Action"))))]
    pub action: UnwantedAction,
}

/// How the unwanted list is read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnwantedMode {
    /// These are unwanted.
    #[default]
    Block,
    /// Only these are wanted.
    Allow,
}

/// What to do with a job containing unwanted files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnwantedAction {
    /// Nothing.
    #[default]
    Off,
    /// Pause it.
    Pause,
    /// Fail it.
    Abort,
}

// ---- quota -----------------------------------------------------------------------------

/// Download quota.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Quota {
    /// Per period. 0: no quota.
    #[schema(extensions(("x-label" = json!("Size"))), value_type = u64)]
    pub size_bytes: Size,
    #[schema(extensions(("x-label" = json!("Period"))))]
    pub period: QuotaPeriod,
    /// When the period starts: day of the week (1–7) or month (1–31), and time, e.g. `1 00:00`.
    #[schema(extensions(("x-label" = json!("Resets at"))))]
    pub reset: String,
    /// Resume downloading when a new period starts.
    #[schema(extensions(("x-label" = json!("Resume on reset"))))]
    pub resume: bool,
}

/// Quota period.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuotaPeriod {
    Day,
    Week,
    #[default]
    Month,
}

// ---- post-processing -------------------------------------------------------------------

/// Repairing, unpacking and cleaning up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct PostProcessing {
    #[schema(extensions(("x-label" = json!("Unpack RAR"))))]
    pub unrar: bool,
    #[schema(extensions(("x-label" = json!("Unpack 7z"))))]
    pub sevenzip: bool,
    /// Join `.001`, `.002`… split files.
    #[schema(extensions(("x-label" = json!("Join split files"))))]
    pub join_files: bool,
    /// Join `.ts` split files.
    #[schema(extensions(("x-label" = json!("Join TS files"))))]
    pub join_ts: bool,
    /// Unpack archives found inside archives.
    #[schema(extensions(("x-label" = json!("Unpack nested archives"))))]
    pub recursive_unpack: bool,
    /// Unpack into one folder, without the archive's folders.
    #[schema(extensions(("x-label" = json!("Flatten folders"))))]
    pub flat_unpack: bool,
    /// Extensions deleted after a successful job.
    #[schema(extensions(("x-label" = json!("Delete after unpack"))))]
    pub cleanup_extensions: Vec<String>,
    /// Delete sample files.
    #[schema(extensions(("x-label" = json!("Delete samples"))))]
    pub ignore_samples: bool,
    /// Rename obfuscated files to the job name.
    #[schema(extensions(("x-label" = json!("Deobfuscate names"))))]
    pub deobfuscate: bool,
    /// Work in `_UNPACK_` folders, renamed when done.
    #[schema(extensions(("x-label" = json!("Rename folder when done"))))]
    pub rename_folder: bool,
    #[schema(extensions(("x-label" = json!("Overwrite files"))))]
    pub overwrite_files: bool,
    /// Post-process only jobs that verified or repaired.
    #[schema(extensions(("x-label" = json!("Only verified jobs"))))]
    pub safe: bool,
    /// Check SFV files when there is no par2.
    #[schema(extensions(("x-label" = json!("SFV check"))))]
    pub sfv_check: bool,
    /// A failing script doesn't fail the job.
    #[schema(extensions(("x-label" = json!("Script failure is fine"))))]
    pub script_can_fail: bool,
    /// Download all par2 files up front instead of as needed.
    #[schema(extensions(("x-label" = json!("All par2 up front"))))]
    pub all_par2: bool,
    /// Delete par2 files after a successful repair.
    #[schema(extensions(("x-label" = json!("Delete par2"))))]
    pub par2_cleanup: bool,
    /// Repair with par2 files found after unpacking.
    #[schema(extensions(("x-label" = json!("Use unpacked par2"))))]
    pub unpacked_par2: bool,
    /// Threads for repair. 0: one per core.
    #[schema(extensions(("x-label" = json!("Repair threads"))))]
    pub par2_threads: u32,
    /// Files verified at once. 0: automatic.
    #[schema(extensions(("x-label" = json!("Verify threads"))))]
    pub par2_file_threads: u32,
    /// Extensions skipped by the quick check.
    #[schema(extensions(("x-label" = json!("Quick check ignores"))))]
    pub quick_check_ignore: Vec<String>,
    /// Extensions never renamed by deobfuscation.
    #[schema(extensions(("x-label" = json!("Never rename"))))]
    pub rename_ignore: Vec<String>,
    /// Write this file into finished folders, e.g. `.nomedia`. Empty: off.
    #[schema(extensions(("x-label" = json!("Marker file"))))]
    pub marker_file: String,
    /// `nice` arguments for repair and unpack, e.g. `-n 10`.
    #[schema(extensions(("x-label" = json!("nice"))))]
    pub nice: String,
    /// `ionice` arguments, e.g. `-c2 -n7`.
    #[schema(extensions(("x-label" = json!("ionice"))))]
    pub ionice: String,
    #[schema(extensions(("x-label" = json!("Spaces to underscores"))))]
    pub replace_spaces: bool,
    #[schema(extensions(("x-label" = json!("Dots to spaces"))))]
    pub replace_dots: bool,
    #[schema(extensions(("x-label" = json!("Underscores to spaces"))))]
    pub replace_underscores: bool,
    /// Avoid characters Windows doesn't allow, even elsewhere.
    #[schema(extensions(("x-label" = json!("Windows-safe names"))))]
    pub windows_safe_names: bool,
    #[schema(extensions(("x-label" = json!("Longest folder name"))), minimum = 20)]
    pub max_folder_length: u32,
}

// ---- history ---------------------------------------------------------------------------

/// History.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct History {
    /// Which finished jobs stay in history.
    #[schema(extensions(("x-label" = json!("Keep"))))]
    pub keep: HistoryKeep,
    /// The number of jobs or days for `number` and `days`.
    #[schema(extensions(("x-label" = json!("Keep how many"))), minimum = 1)]
    pub keep_count: u32,
    /// Hide removed jobs instead of deleting them, so Sonarr and Radarr still find them.
    #[schema(extensions(("x-label" = json!("Archive"))))]
    pub archive: bool,
}

/// Which finished jobs stay in history.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum HistoryKeep {
    /// All of them.
    #[default]
    All,
    /// The last `keep_count`.
    Number,
    /// Those of the last `keep_count` days.
    Days,
    /// Failed ones only.
    Failed,
}

// ---- rss -------------------------------------------------------------------------------

/// RSS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Rss {
    #[schema(extensions(("x-label" = json!("Check every"))), minimum = 15, maximum = 1440)]
    pub interval_mins: u32,
    /// Name jobs after the NZB file instead of the feed item.
    #[schema(extensions(("x-label" = json!("Use NZB file names"))))]
    pub use_filenames: bool,
    /// Feeds whose item titles aren't release names.
    #[schema(extensions(("x-label" = json!("Odd titles"))))]
    pub odd_titles: Vec<String>,
}

// ---- logging ---------------------------------------------------------------------------

/// Logging.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Logging {
    #[schema(extensions(("x-label" = json!("Level"))))]
    pub level: LogLevel,
    /// Size of a log file before it rotates.
    #[schema(extensions(("x-label" = json!("File size"))), value_type = u64)]
    pub max_bytes: Size,
    #[schema(extensions(("x-label" = json!("Files kept"))), minimum = 1)]
    pub backups: u32,
}

/// Log level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Off,
    Warning,
    #[default]
    Info,
    Debug,
}

// ---- email -----------------------------------------------------------------------------

/// Email.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Email {
    /// `host:port`. Empty: no email.
    #[schema(extensions(("x-label" = json!("Server"))))]
    pub server: String,
    #[schema(extensions(("x-label" = json!("From"))))]
    pub from: String,
    #[schema(extensions(("x-label" = json!("To"))))]
    pub to: Vec<String>,
    #[schema(extensions(("x-label" = json!("Username"))))]
    pub username: String,
    #[schema(extensions(("x-label" = json!("Password"))))]
    pub password: String,
    #[schema(extensions(("x-label" = json!("When a job ends"))))]
    pub on_job: EmailOnJob,
    /// Mail when RSS adds a job.
    #[schema(extensions(("x-label" = json!("On RSS"))))]
    pub on_rss: bool,
    /// Mail when the disk is full or the quota is reached.
    #[schema(extensions(("x-label" = json!("On problems"))))]
    pub on_problems: bool,
    /// Categories mailed about. `*`: all.
    #[schema(extensions(("x-label" = json!("Categories"))))]
    pub categories: Vec<String>,
}

/// When to mail about a finished job.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmailOnJob {
    #[default]
    Never,
    Always,
    Failed,
}

// ---- notifications ---------------------------------------------------------------------

/// Push notifications.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Notifications {
    #[schema(extensions(("x-label" = json!("Prowl"))))]
    pub prowl: Prowl,
    #[schema(extensions(("x-label" = json!("Pushover"))))]
    pub pushover: Pushover,
    #[schema(extensions(("x-label" = json!("Pushbullet"))))]
    pub pushbullet: Pushbullet,
    /// Apprise API servers and JSON webhooks.
    #[schema(extensions(("x-label" = json!("Webhooks"))))]
    pub webhook: Webhook,
    /// A script run for each notification.
    #[schema(extensions(("x-label" = json!("Script"))))]
    pub script: NotifyScript,
}

/// A notification event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum NotifyEvent {
    Startup,
    Download,
    PauseResume,
    PostProcessing,
    Complete,
    Failed,
    DiskFull,
    Quota,
    NewLogin,
    Warning,
    Error,
    QueueDone,
    Other,
}

impl NotifyEvent {
    /// Every event, in display order.
    pub const ALL: [Self; 13] = [
        Self::Startup,
        Self::Download,
        Self::PauseResume,
        Self::PostProcessing,
        Self::Complete,
        Self::Failed,
        Self::DiskFull,
        Self::Quota,
        Self::NewLogin,
        Self::Warning,
        Self::Error,
        Self::QueueDone,
        Self::Other,
    ];
}

/// Prowl.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Prowl {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    #[schema(extensions(("x-label" = json!("API key"))))]
    pub api_key: String,
    /// Categories notified about. `*`: all.
    #[schema(extensions(("x-label" = json!("Categories"))))]
    pub categories: Vec<String>,
    /// Priority per event, -2 to 2. Events left out aren't sent.
    #[schema(extensions(("x-label" = json!("Events"))))]
    pub events: BTreeMap<NotifyEvent, i8>,
}

/// Pushover.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Pushover {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    #[schema(extensions(("x-label" = json!("App token"))))]
    pub token: String,
    #[schema(extensions(("x-label" = json!("User key"))))]
    pub user_key: String,
    /// Empty: all devices.
    #[schema(extensions(("x-label" = json!("Device"))))]
    pub device: String,
    /// Categories notified about. `*`: all.
    #[schema(extensions(("x-label" = json!("Categories"))))]
    pub categories: Vec<String>,
    /// Priority per event, -2 to 2. Events left out aren't sent.
    #[schema(extensions(("x-label" = json!("Events"))))]
    pub events: BTreeMap<NotifyEvent, i8>,
    /// How long emergency (2) notifications repeat.
    #[schema(extensions(("x-label" = json!("Emergency expiry"))))]
    pub emergency_expire_secs: u32,
    /// How often emergency notifications repeat.
    #[schema(extensions(("x-label" = json!("Emergency retry"))))]
    pub emergency_retry_secs: u32,
}

/// Pushbullet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Pushbullet {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    #[schema(extensions(("x-label" = json!("API key"))))]
    pub api_key: String,
    /// Empty: all devices.
    #[schema(extensions(("x-label" = json!("Device"))))]
    pub device: String,
    /// Categories notified about. `*`: all.
    #[schema(extensions(("x-label" = json!("Categories"))))]
    pub categories: Vec<String>,
    #[schema(extensions(("x-label" = json!("Events"))))]
    pub events: Vec<NotifyEvent>,
}

/// Apprise API servers and JSON webhooks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Webhook {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    /// `apprise(s)://host/token`, `json(s)://host/path` or `http(s)://…`.
    #[schema(extensions(("x-label" = json!("URLs"))))]
    pub urls: Vec<String>,
    /// Categories notified about. `*`: all.
    #[schema(extensions(("x-label" = json!("Categories"))))]
    pub categories: Vec<String>,
    #[schema(extensions(("x-label" = json!("Events"))))]
    pub events: Vec<NotifyEvent>,
    /// Other URLs for some events, instead of the ones above.
    #[schema(extensions(("x-label" = json!("Per-event URLs"))))]
    pub event_urls: BTreeMap<NotifyEvent, Vec<String>>,
}

/// A notification script.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct NotifyScript {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    /// In the scripts folder.
    #[schema(extensions(("x-label" = json!("Script"))))]
    pub script: String,
    #[schema(extensions(("x-label" = json!("Arguments"))))]
    pub arguments: String,
    /// Categories notified about. `*`: all.
    #[schema(extensions(("x-label" = json!("Categories"))))]
    pub categories: Vec<String>,
    #[schema(extensions(("x-label" = json!("Events"))))]
    pub events: Vec<NotifyEvent>,
}

// ---- named collections -----------------------------------------------------------------

/// A news server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// Shown instead of the name.
    #[schema(extensions(("x-label" = json!("Display name"))))]
    pub display_name: String,
    #[schema(extensions(("x-label" = json!("Host"))))]
    pub host: String,
    #[schema(extensions(("x-label" = json!("Port"))))]
    pub port: u16,
    #[schema(extensions(("x-label" = json!("TLS"))))]
    pub tls: bool,
    #[schema(extensions(("x-label" = json!("Certificate check"))))]
    pub tls_verify: TlsVerify,
    /// OpenSSL cipher list. Empty: default.
    #[schema(extensions(("x-label" = json!("Ciphers"))))]
    pub tls_ciphers: String,
    #[schema(extensions(("x-label" = json!("Username"))))]
    pub username: String,
    #[schema(extensions(("x-label" = json!("Password"))))]
    pub password: String,
    #[schema(extensions(("x-label" = json!("Connections"))), minimum = 1)]
    pub connections: u16,
    /// 0 is tried first. Higher numbers are tried when lower ones lack an article.
    #[schema(extensions(("x-label" = json!("Priority"))), maximum = 99)]
    pub priority: u8,
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    /// Jobs wait while it is unavailable.
    #[schema(extensions(("x-label" = json!("Required"))))]
    pub required: bool,
    /// Skipped for a while after errors, instead of retried.
    #[schema(extensions(("x-label" = json!("Optional"))))]
    pub optional: bool,
    #[schema(extensions(("x-label" = json!("Timeout"))))]
    pub timeout_secs: u32,
    /// Requests sent ahead on each connection.
    #[schema(extensions(("x-label" = json!("Pipelining"))), minimum = 1, maximum = 20)]
    pub pipelining: u8,
    /// Articles older than this aren't requested here. 0: unlimited.
    #[schema(extensions(("x-label" = json!("Retention"))))]
    pub retention_days: u32,
    /// For your records, e.g. a block account's expiry.
    #[schema(extensions(("x-label" = json!("Notes"))))]
    pub notes: String,
}

/// How strictly a server's certificate is checked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum TlsVerify {
    /// Not at all.
    None,
    /// Any valid certificate.
    Minimal,
    /// Valid and for this host name.
    Medium,
    /// Like `medium`, with current TLS versions only.
    #[default]
    Strict,
}

/// Job priority.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    /// The category's.
    #[default]
    Default,
    Paused,
    Low,
    Normal,
    High,
    Force,
}

/// Post-processing level.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum PostProcessingLevel {
    /// The category's.
    #[default]
    Default,
    None,
    Repair,
    Unpack,
    /// Repair, unpack and delete the archives.
    Delete,
}

/// A category.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Category {
    /// Inside the complete folder unless absolute. Empty: the category's name.
    #[schema(extensions(("x-label" = json!("Folder"))))]
    pub dir: String,
    #[schema(extensions(("x-label" = json!("Priority"))))]
    pub priority: Priority,
    #[schema(extensions(("x-label" = json!("Post-processing"))))]
    pub post_processing: PostProcessingLevel,
    /// Run after post-processing. Empty: none.
    #[schema(extensions(("x-label" = json!("Script"))))]
    pub script: String,
    /// Indexer categories that map here, e.g. `TV*`.
    #[schema(extensions(("x-label" = json!("Indexer categories"))))]
    pub aliases: Vec<String>,
    /// Position in lists.
    #[schema(extensions(("x-label" = json!("Order"))))]
    pub order: u32,
}

/// An RSS feed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Feed {
    #[schema(extensions(("x-label" = json!("URLs"))))]
    pub urls: Vec<String>,
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    #[schema(extensions(("x-label" = json!("Category"))))]
    pub category: String,
    #[schema(extensions(("x-label" = json!("Priority"))))]
    pub priority: Priority,
    #[schema(extensions(("x-label" = json!("Post-processing"))))]
    pub post_processing: PostProcessingLevel,
    #[schema(extensions(("x-label" = json!("Script"))))]
    pub script: String,
    /// Add items that are duplicates anyway.
    #[schema(extensions(("x-label" = json!("Fetch duplicates"))))]
    pub fetch_duplicates: bool,
    /// Applied in order; the first that decides wins.
    #[schema(extensions(("x-label" = json!("Filters"))))]
    pub filters: Vec<FeedFilter>,
}

/// A feed filter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FeedFilter {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    #[schema(extensions(("x-label" = json!("Type"))))]
    pub kind: FilterKind,
    /// Text, `*` wildcards or `re:` regex; a size for `at_most`/`at_least`.
    #[schema(extensions(("x-label" = json!("Value"))))]
    pub value: String,
    #[schema(extensions(("x-label" = json!("Category"))))]
    pub category: String,
    #[schema(extensions(("x-label" = json!("Priority"))))]
    pub priority: Priority,
    #[schema(extensions(("x-label" = json!("Post-processing"))))]
    pub post_processing: PostProcessingLevel,
    #[schema(extensions(("x-label" = json!("Script"))))]
    pub script: String,
}

/// What a feed filter does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FilterKind {
    #[default]
    Accept,
    MustMatch,
    Reject,
    /// Match the feed's category.
    Category,
    AtMost,
    AtLeast,
    /// Only from this poster.
    From,
    /// Only episodes after this one (`S01E05`).
    FromShow,
}

/// A scheduled action.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Schedule {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    /// Days of the week, 1 (Monday) to 7. Empty: every day.
    #[schema(extensions(("x-label" = json!("Days"))))]
    pub days: Vec<u8>,
    /// `HH:MM`.
    #[schema(extensions(("x-label" = json!("Time"))))]
    pub time: String,
    /// E.g. `pause`, `resume`, `speedlimit`, `pause_post`, `rss_scan`.
    #[schema(extensions(("x-label" = json!("Action"))))]
    pub action: String,
    /// E.g. the limit for `speedlimit`.
    #[schema(extensions(("x-label" = json!("Argument"))))]
    pub argument: String,
}

/// A sorting rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Sorter {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    /// Folder and file pattern, e.g. `%sn/Season %s/%sn - %sx%0e - %en.%ext`.
    #[schema(extensions(("x-label" = json!("Pattern"))))]
    pub pattern: String,
    /// Categories it applies to.
    #[schema(extensions(("x-label" = json!("Categories"))))]
    pub categories: Vec<String>,
    /// Media types it applies to. Empty: all.
    #[schema(extensions(("x-label" = json!("Media"))))]
    pub media: Vec<SortMedia>,
    /// Smaller files are left out. Takes units.
    #[schema(extensions(("x-label" = json!("Minimum size"))))]
    pub min_size: String,
    /// Label for multi-part files, e.g. `CD%1`.
    #[schema(extensions(("x-label" = json!("Part label"))))]
    pub part_label: String,
    /// Position; lower runs first.
    #[schema(extensions(("x-label" = json!("Order"))))]
    pub order: u32,
}

/// Media a sorting rule applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SortMedia {
    Tv,
    Date,
    Movie,
    Unknown,
}

/// A Newznab indexer, for search.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Indexer {
    #[schema(extensions(("x-label" = json!("Enabled"))))]
    pub enabled: bool,
    #[schema(extensions(("x-label" = json!("URL"))))]
    pub host: String,
    #[schema(extensions(("x-label" = json!("API key"))))]
    pub api_key: String,
    /// Usually `/api`.
    #[schema(extensions(("x-label" = json!("API path"))))]
    pub api_path: String,
    #[schema(extensions(("x-label" = json!("Notes"))))]
    pub notes: String,
}
