//! The settings schema. A field's doc comment is its label (the first line) and, after a
//! blank line, an optional note shown under it. Notes are only for settings that aren't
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
    /// Web
    pub web: Web,
    /// Folders
    pub paths: Paths,
    /// Downloads
    pub downloads: Downloads,
    /// Quota
    pub quota: Quota,
    /// Post-processing
    pub post_processing: PostProcessing,
    /// History
    pub history: History,
    /// RSS
    pub rss: Rss,
    /// Logging
    pub logging: Logging,
    /// Email
    pub email: Email,
    /// Notifications
    pub notifications: Notifications,
    /// Servers
    ///
    /// News servers, by name.
    pub servers: BTreeMap<String, Server>,
    /// Categories
    ///
    /// Categories, by name. `default` is used when a job has none.
    pub categories: BTreeMap<String, Category>,
    /// Feeds
    ///
    /// RSS feeds, by name.
    pub feeds: BTreeMap<String, Feed>,
    /// Schedules
    ///
    /// Scheduled actions, by name.
    pub schedules: BTreeMap<String, Schedule>,
    /// Sorting
    ///
    /// Sorting rules, by name.
    pub sorters: BTreeMap<String, Sorter>,
    /// Indexers
    ///
    /// Newznab indexers, by name.
    pub indexers: BTreeMap<String, Indexer>,
}

// ---- web -------------------------------------------------------------------------------

/// The listener, credentials and who may connect.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Web {
    /// Host
    pub host: String,
    /// Port
    pub port: u16,
    /// URL base
    ///
    /// Path prefix when served behind a reverse proxy, e.g. `/fenzbd`.
    pub url_base: String,
    /// HTTPS
    pub tls: Tls,
    /// API key
    ///
    /// Full access to the API. Sonarr, Radarr and others need it.
    pub api_key: String,
    /// NZB key
    ///
    /// Only allows adding NZBs.
    pub nzb_key: String,
    /// Username
    ///
    /// Empty disables login.
    pub username: String,
    /// Password
    pub password: String,
    /// External access
    ///
    /// What clients outside the local ranges may do.
    pub external_access: ExternalAccess,
    /// Local ranges
    ///
    /// Networks counted as local. Empty: private and loopback ranges.
    pub local_ranges: Vec<String>,
    /// Allowed host names
    ///
    /// Host names the UI answers to besides IP addresses. Guards against DNS rebinding.
    pub allowed_hosts: Vec<String>,
    /// Trust X-Forwarded-For
    ///
    /// Use `X-Forwarded-For` from local proxies to find the client.
    pub trust_forwarded_for: bool,
    /// Block framing
    ///
    /// Send `X-Frame-Options`, so other sites can't embed the UI.
    pub block_framing: bool,
    /// Warn on API errors
    ///
    /// Show a warning for rejected API calls.
    pub api_warnings: bool,
}

/// HTTPS.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Tls {
    /// Enabled
    pub enabled: bool,
    /// HTTPS port
    ///
    /// A second port for HTTPS. Empty: HTTPS on the main port.
    pub port: Option<u16>,
    /// Certificate
    ///
    /// Generated (self-signed) when missing.
    pub cert: String,
    /// Key
    pub key: String,
    /// Chain
    ///
    /// Intermediate certificates, when the certificate file lacks them.
    pub chain: String,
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
    /// Incomplete
    ///
    /// Downloads in progress.
    pub incomplete: String,
    /// Complete
    ///
    /// Finished jobs, in their category's folder.
    pub complete: String,
    /// Watched folder
    ///
    /// NZBs dropped here are added. Empty: off.
    pub watch: String,
    /// Scripts
    ///
    /// Post-processing and notification scripts.
    pub scripts: String,
    /// NZB backups
    ///
    /// Copies of added NZBs. Empty: off.
    pub nzb_backups: String,
    /// Data
    ///
    /// Internal state (database, queue).
    pub data: String,
    /// Logs
    pub logs: String,
    /// Email templates
    ///
    /// Custom email templates.
    pub email_templates: String,
    /// RAR passwords
    ///
    /// A file with one password per line, tried on encrypted archives.
    pub passwords: String,
    /// Settings backups
    ///
    /// Empty: the complete folder.
    pub backups: String,
    /// Permissions
    ///
    /// Octal mode for created files and folders, e.g. `775`. Empty: system default.
    pub permissions: String,
}

// ---- downloads -------------------------------------------------------------------------

/// Downloading.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Downloads {
    /// Line speed
    ///
    /// Your connection's maximum. Percentage speed limits are of this.
    #[schema(value_type = u64)]
    pub line_speed_bps: Size,
    /// Speed limit
    ///
    /// Limit as a share of the line speed; 100 is no limit.
    #[schema(minimum = 1, maximum = 100)]
    pub speed_limit_percent: u8,
    /// Minimum free space
    ///
    /// Pause when the incomplete folder has less free space.
    #[schema(value_type = u64)]
    pub min_free_bytes: Size,
    /// Maximum job size
    ///
    /// Larger jobs are added paused. 0: no limit.
    #[schema(value_type = u64)]
    pub max_job_bytes: Size,
    /// Propagation delay
    ///
    /// Wait this long after posting before downloading.
    pub propagation_delay_mins: u32,
    /// Check before download
    ///
    /// Check that articles exist before downloading. Slower.
    pub pre_check: bool,
    /// One job at a time
    ///
    /// Download one job at a time, in order.
    pub top_only: bool,
    /// Automatic sort
    ///
    /// Re-sort the queue when jobs are added, e.g. `avg_age desc`. Empty: off.
    pub auto_sort: String,
    /// Article tries
    ///
    /// Tries per article across all servers.
    #[schema(minimum = 2)]
    pub max_article_tries: u8,
    /// Fail hopeless jobs
    ///
    /// Fail a job early when it can no longer be completed.
    pub fail_hopeless: bool,
    /// Required completion
    ///
    /// Fail a job when more than this share of articles is missing, counting par2.
    #[schema(minimum = 100.0, maximum = 200.0)]
    pub required_completion_percent: f64,
    /// Fail fast
    ///
    /// Judge completion from the first articles, before downloading everything.
    pub fast_fail: bool,
    /// Disconnect when idle
    ///
    /// Close server connections when the queue is idle.
    pub disconnect_when_idle: bool,
    /// Keep pause across restarts
    ///
    /// Restart paused if paused when stopped.
    pub keep_paused_on_restart: bool,
    /// Check HTTPS certificates
    ///
    /// Of feeds, NZB URLs and notification services.
    pub verify_https: bool,
    /// Watch interval
    ///
    /// How often the watched folder is checked.
    pub watch_interval_secs: u32,
    /// URL tries
    ///
    /// Tries to fetch an NZB from a URL.
    #[schema(minimum = 1)]
    pub url_tries: u32,
    /// Encrypted archives
    ///
    /// When an archive turns out to be encrypted.
    pub encrypted: EncryptedAction,
    /// Duplicates
    pub duplicates: Duplicates,
    /// Unwanted files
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
    /// Same NZB
    ///
    /// An NZB with the same name as one in history.
    pub nzb: DuplicateAction,
    /// Same release
    ///
    /// The same show episode or movie, recognised from the name.
    pub smart: DuplicateAction,
    /// PROPER is new
    ///
    /// A PROPER of a downloaded release isn't a duplicate.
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
    /// Extensions
    ///
    /// Extensions, without the dot.
    pub extensions: Vec<String>,
    /// List is
    ///
    /// Whether the list names unwanted types or the only wanted ones.
    pub mode: UnwantedMode,
    /// Action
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
    /// Size
    ///
    /// Per period. 0: no quota.
    #[schema(value_type = u64)]
    pub size_bytes: Size,
    /// Period
    pub period: QuotaPeriod,
    /// Resets at
    ///
    /// When the period starts: day of the week (1–7) or month (1–31), and time, e.g. `1 00:00`.
    pub reset: String,
    /// Resume on reset
    ///
    /// Resume downloading when a new period starts.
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
    /// Unpack RAR
    pub unrar: bool,
    /// Unpack 7z
    pub sevenzip: bool,
    /// Join split files
    ///
    /// Join `.001`, `.002`… split files.
    pub join_files: bool,
    /// Join TS files
    ///
    /// Join `.ts` split files.
    pub join_ts: bool,
    /// Unpack nested archives
    ///
    /// Unpack archives found inside archives.
    pub recursive_unpack: bool,
    /// Flatten folders
    ///
    /// Unpack into one folder, without the archive's folders.
    pub flat_unpack: bool,
    /// Delete after unpack
    ///
    /// Extensions deleted after a successful job.
    pub cleanup_extensions: Vec<String>,
    /// Delete samples
    ///
    /// Delete sample files.
    pub ignore_samples: bool,
    /// Deobfuscate names
    ///
    /// Rename obfuscated files to the job name.
    pub deobfuscate: bool,
    /// Rename folder when done
    ///
    /// Work in `_UNPACK_` folders, renamed when done.
    pub rename_folder: bool,
    /// Overwrite files
    pub overwrite_files: bool,
    /// Only verified jobs
    ///
    /// Post-process only jobs that verified or repaired.
    pub safe: bool,
    /// SFV check
    ///
    /// Check SFV files when there is no par2.
    pub sfv_check: bool,
    /// Script failure is fine
    ///
    /// A failing script doesn't fail the job.
    pub script_can_fail: bool,
    /// All par2 up front
    ///
    /// Download all par2 files up front instead of as needed.
    pub all_par2: bool,
    /// Delete par2
    ///
    /// Delete par2 files after a successful repair.
    pub par2_cleanup: bool,
    /// Use unpacked par2
    ///
    /// Repair with par2 files found after unpacking.
    pub unpacked_par2: bool,
    /// Repair threads
    ///
    /// Threads for repair. 0: one per core.
    pub par2_threads: u32,
    /// Verify threads
    ///
    /// Files verified at once. 0: automatic.
    pub par2_file_threads: u32,
    /// Quick check ignores
    ///
    /// Extensions skipped by the quick check.
    pub quick_check_ignore: Vec<String>,
    /// Never rename
    ///
    /// Extensions never renamed by deobfuscation.
    pub rename_ignore: Vec<String>,
    /// Marker file
    ///
    /// Write this file into finished folders, e.g. `.nomedia`. Empty: off.
    pub marker_file: String,
    /// nice
    ///
    /// `nice` arguments for repair and unpack, e.g. `-n 10`.
    pub nice: String,
    /// ionice
    ///
    /// `ionice` arguments, e.g. `-c2 -n7`.
    pub ionice: String,
    /// Spaces to underscores
    pub replace_spaces: bool,
    /// Dots to spaces
    pub replace_dots: bool,
    /// Underscores to spaces
    pub replace_underscores: bool,
    /// Windows-safe names
    ///
    /// Avoid characters Windows doesn't allow, even elsewhere.
    pub windows_safe_names: bool,
    /// Season packs
    ///
    /// Sort TV season packs as seasons, not single episodes.
    pub season_sorting: bool,
    /// Longest folder name
    #[schema(minimum = 20)]
    pub max_folder_length: u32,
}

// ---- history ---------------------------------------------------------------------------

/// History.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct History {
    /// Keep
    ///
    /// Which finished jobs stay in history.
    pub keep: HistoryKeep,
    /// Keep how many
    ///
    /// The number of jobs or days for `number` and `days`.
    #[schema(minimum = 1)]
    pub keep_count: u32,
    /// Archive
    ///
    /// Hide removed jobs instead of deleting them, so Sonarr and Radarr still find them.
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
    /// Check every
    #[schema(minimum = 15, maximum = 1440)]
    pub interval_mins: u32,
    /// Use NZB file names
    ///
    /// Name jobs after the NZB file instead of the feed item.
    pub use_filenames: bool,
    /// Odd titles
    ///
    /// Feeds whose item titles aren't release names.
    pub odd_titles: Vec<String>,
}

// ---- logging ---------------------------------------------------------------------------

/// Logging.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Logging {
    /// Level
    pub level: LogLevel,
    /// File size
    ///
    /// Size of a log file before it rotates.
    #[schema(value_type = u64)]
    pub max_bytes: Size,
    /// Files kept
    #[schema(minimum = 1)]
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
    /// Server
    ///
    /// `host:port`. Empty: no email.
    pub server: String,
    /// From
    pub from: String,
    /// To
    pub to: Vec<String>,
    /// Username
    pub username: String,
    /// Password
    pub password: String,
    /// When a job ends
    pub on_job: EmailOnJob,
    /// On RSS
    ///
    /// Mail when RSS adds a job.
    pub on_rss: bool,
    /// On problems
    ///
    /// Mail when the disk is full or the quota is reached.
    pub on_problems: bool,
    /// Categories
    ///
    /// Categories mailed about. `*`: all.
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
    /// Prowl
    pub prowl: Prowl,
    /// Pushover
    pub pushover: Pushover,
    /// Pushbullet
    pub pushbullet: Pushbullet,
    /// Webhooks
    ///
    /// Apprise API servers and JSON webhooks.
    pub webhook: Webhook,
    /// Script
    ///
    /// A script run for each notification.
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
    /// Enabled
    pub enabled: bool,
    /// API key
    pub api_key: String,
    /// Categories
    ///
    /// Categories notified about. `*`: all.
    pub categories: Vec<String>,
    /// Events
    ///
    /// Priority per event, -2 to 2. Events left out aren't sent.
    pub events: BTreeMap<NotifyEvent, i8>,
}

/// Pushover.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Pushover {
    /// Enabled
    pub enabled: bool,
    /// App token
    pub token: String,
    /// User key
    pub user_key: String,
    /// Device
    ///
    /// Empty: all devices.
    pub device: String,
    /// Categories
    ///
    /// Categories notified about. `*`: all.
    pub categories: Vec<String>,
    /// Events
    ///
    /// Priority per event, -2 to 2. Events left out aren't sent.
    pub events: BTreeMap<NotifyEvent, i8>,
    /// Emergency expiry
    ///
    /// How long emergency (2) notifications repeat.
    pub emergency_expire_secs: u32,
    /// Emergency retry
    ///
    /// How often emergency notifications repeat.
    pub emergency_retry_secs: u32,
}

/// Pushbullet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Pushbullet {
    /// Enabled
    pub enabled: bool,
    /// API key
    pub api_key: String,
    /// Device
    ///
    /// Empty: all devices.
    pub device: String,
    /// Categories
    ///
    /// Categories notified about. `*`: all.
    pub categories: Vec<String>,
    /// Events
    pub events: Vec<NotifyEvent>,
}

/// Apprise API servers and JSON webhooks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Webhook {
    /// Enabled
    pub enabled: bool,
    /// URLs
    ///
    /// `apprise(s)://host/token`, `json(s)://host/path` or `http(s)://…`.
    pub urls: Vec<String>,
    /// Categories
    ///
    /// Categories notified about. `*`: all.
    pub categories: Vec<String>,
    /// Events
    pub events: Vec<NotifyEvent>,
    /// Per-event URLs
    ///
    /// Other URLs for some events, instead of the ones above.
    pub event_urls: BTreeMap<NotifyEvent, Vec<String>>,
}

/// A notification script.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct NotifyScript {
    /// Enabled
    pub enabled: bool,
    /// Script
    ///
    /// In the scripts folder.
    pub script: String,
    /// Arguments
    pub arguments: String,
    /// Categories
    ///
    /// Categories notified about. `*`: all.
    pub categories: Vec<String>,
    /// Events
    pub events: Vec<NotifyEvent>,
}

// ---- named collections -----------------------------------------------------------------

/// A news server.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Server {
    /// Display name
    ///
    /// Shown instead of the name.
    pub display_name: String,
    /// Host
    pub host: String,
    /// Port
    pub port: u16,
    /// TLS
    pub tls: bool,
    /// Certificate check
    pub tls_verify: TlsVerify,
    /// Ciphers
    ///
    /// OpenSSL cipher list. Empty: default.
    pub tls_ciphers: String,
    /// Username
    pub username: String,
    /// Password
    pub password: String,
    /// Connections
    #[schema(minimum = 1)]
    pub connections: u16,
    /// Priority
    ///
    /// 0 is tried first. Higher numbers are tried when lower ones lack an article.
    #[schema(maximum = 99)]
    pub priority: u8,
    /// Enabled
    pub enabled: bool,
    /// Required
    ///
    /// Jobs wait while it is unavailable.
    pub required: bool,
    /// Optional
    ///
    /// Skipped for a while after errors, instead of retried.
    pub optional: bool,
    /// Timeout
    pub timeout_secs: u32,
    /// Pipelining
    ///
    /// Requests sent ahead on each connection.
    #[schema(minimum = 1, maximum = 20)]
    pub pipelining: u8,
    /// Retention
    ///
    /// Articles older than this aren't requested here. 0: unlimited.
    pub retention_days: u32,
    /// Notes
    ///
    /// For your records, e.g. a block account's expiry.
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
    /// Folder
    ///
    /// Inside the complete folder unless absolute. Empty: the category's name.
    pub dir: String,
    /// Priority
    pub priority: Priority,
    /// Post-processing
    pub post_processing: PostProcessingLevel,
    /// Script
    ///
    /// Run after post-processing. Empty: none.
    pub script: String,
    /// Indexer categories
    ///
    /// Indexer categories that map here, e.g. `TV*`.
    pub aliases: Vec<String>,
    /// Order
    ///
    /// Position in lists.
    pub order: u32,
}

/// An RSS feed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Feed {
    /// URLs
    pub urls: Vec<String>,
    /// Enabled
    pub enabled: bool,
    /// Category
    pub category: String,
    /// Priority
    pub priority: Priority,
    /// Post-processing
    pub post_processing: PostProcessingLevel,
    /// Script
    pub script: String,
    /// Fetch duplicates
    ///
    /// Add items that are duplicates anyway.
    pub fetch_duplicates: bool,
    /// Filters
    ///
    /// Applied in order; the first that decides wins.
    pub filters: Vec<FeedFilter>,
}

/// A feed filter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct FeedFilter {
    /// Enabled
    pub enabled: bool,
    /// Type
    pub kind: FilterKind,
    /// Value
    ///
    /// Text, `*` wildcards or `re:` regex; a size for `at_most`/`at_least`.
    pub value: String,
    /// Category
    pub category: String,
    /// Priority
    pub priority: Priority,
    /// Post-processing
    pub post_processing: PostProcessingLevel,
    /// Script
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
    /// Enabled
    pub enabled: bool,
    /// Days
    ///
    /// Days of the week, 1 (Monday) to 7. Empty: every day.
    pub days: Vec<u8>,
    /// Time
    ///
    /// `HH:MM`.
    pub time: String,
    /// Action
    ///
    /// E.g. `pause`, `resume`, `speedlimit`, `pause_post`, `rss_scan`.
    pub action: String,
    /// Argument
    ///
    /// E.g. the limit for `speedlimit`.
    pub argument: String,
}

/// A sorting rule.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, ToSchema)]
#[serde(default, deny_unknown_fields)]
pub struct Sorter {
    /// Enabled
    pub enabled: bool,
    /// Pattern
    ///
    /// Folder and file pattern, e.g. `%sn/Season %s/%sn - %sx%0e - %en.%ext`.
    pub pattern: String,
    /// Categories
    ///
    /// Categories it applies to.
    pub categories: Vec<String>,
    /// Media
    ///
    /// Media types it applies to. Empty: all.
    pub media: Vec<SortMedia>,
    /// Minimum size
    ///
    /// Smaller files are left out. Takes units.
    pub min_size: String,
    /// Part label
    ///
    /// Label for multi-part files, e.g. `CD%1`.
    pub part_label: String,
    /// Order
    ///
    /// Position; lower runs first.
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
    /// Enabled
    pub enabled: bool,
    /// URL
    pub host: String,
    /// API key
    pub api_key: String,
    /// API path
    ///
    /// Usually `/api`.
    pub api_path: String,
    /// Notes
    pub notes: String,
}
