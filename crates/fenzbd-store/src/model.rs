//! Shared domain types.
//!
//! The API-visible enums ([`Priority`], [`PostProcessing`], [`JobStatus`]) and [`NzoId`] are
//! owned by `fenzbd-core` and re-exported here; this module adds store-specific records and
//! enums ([`ArticleState`], [`FileState`], [`RssState`]).

use std::collections::BTreeMap;
use std::path::PathBuf;

use fenzbd_core::{JobStatus, NzoId, PostProcessing, Priority};
use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// Generate a fresh random [`NzoId`] (`SABnzbd_nzo_` + 8 random alphanumerics).
pub fn new_nzo_id() -> NzoId {
    let mut raw = [0u8; 8];
    if getrandom::fill(&mut raw).is_err() {
        // Extremely unlikely; fall back to time-derived bytes rather than panic.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        for (i, b) in raw.iter_mut().enumerate() {
            *b = nanos.to_le_bytes()[i % 4].wrapping_add((i as u8).wrapping_mul(31));
        }
    }
    NzoId::from_random(raw)
}

/// Store-assigned identifier of a job file row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub i64);

/// Address of one article row: its file and part number. (Distinct from the engine-side
/// `fenzbd_core::ArticleKey`, which addresses by in-memory indexes.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ArticleRef {
    /// Owning file.
    pub file: FileId,
    /// Part number inside the file (as in the NZB `number` attribute).
    pub number: u32,
}

/// Download state of one article.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ArticleState {
    /// Not yet downloaded and written.
    Pending = 0,
    /// Downloaded, decoded and written to disk.
    Done = 1,
    /// Given up on (missing on all servers).
    Failed = 2,
}

/// State of a job file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum FileState {
    /// Still being downloaded.
    Active = 0,
    /// Fully assembled; its article rows have been dropped.
    Done = 1,
}

impl FileState {
    pub(crate) fn from_code(v: i64) -> Result<Self> {
        match v {
            0 => Ok(Self::Active),
            1 => Ok(Self::Done),
            _ => Err(Error::Corrupt(format!("unknown file state {v}"))),
        }
    }
}

/// One article row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArticleRecord {
    /// Part number (1-based).
    pub number: u32,
    /// Message-id without angle brackets.
    pub message_id: String,
    /// Encoded size from the NZB.
    pub bytes: u32,
    /// Current state.
    pub state: ArticleState,
    /// Bitset of server indexes (0..64) that already failed to deliver this article.
    pub tried_servers: u64,
}

impl ArticleRecord {
    /// A fresh pending article.
    pub fn new(number: u32, message_id: impl Into<String>, bytes: u32) -> Self {
        Self {
            number,
            message_id: message_id.into(),
            bytes,
            state: ArticleState::Pending,
            tried_servers: 0,
        }
    }

    /// Whether server `index` (< 64) has been tried.
    pub fn tried(&self, server_index: u8) -> bool {
        server_index < 64 && self.tried_servers & (1u64 << server_index) != 0
    }
}

/// One file of a job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRecord {
    /// Store-assigned id; ignored on insert (use `FileId(0)`).
    pub id: FileId,
    /// Display/target file name.
    pub filename: String,
    /// Raw NZB subject.
    pub subject: String,
    /// NZB posting date (unix seconds).
    pub date: i64,
    /// Total encoded bytes.
    pub bytes: u64,
    /// Bytes still to download.
    pub bytes_left: u64,
    /// Whether this is a par2 file.
    pub is_par2: bool,
    /// par2 set name, if a par2 file.
    pub par2_set: Option<String>,
    /// par2 volume start block, if a volume file.
    pub par2_vol: Option<u32>,
    /// par2 recovery block count, if a volume file.
    pub par2_blocks: Option<u32>,
    /// Active or finished.
    pub state: FileState,
    /// CRC32 of the assembled file once done.
    pub crc32: Option<u32>,
    /// MD5 of the first 16 KiB once known.
    pub md5_16k: Option<Vec<u8>>,
    /// Name found by de-obfuscation / yEnc header, if different from `filename`.
    pub obfuscated_name: Option<String>,
    /// Whether `filename` has been verified against yEnc/par2 info.
    pub filename_checked: bool,
    /// Articles. On insert: all of them. From [`crate::Store::load_queue`]: pending only.
    pub articles: Vec<ArticleRecord>,
}

impl FileRecord {
    /// A new active file with the given articles; `bytes`/`bytes_left` are summed from them.
    pub fn new(filename: impl Into<String>, articles: Vec<ArticleRecord>) -> Self {
        let bytes: u64 = articles.iter().map(|a| u64::from(a.bytes)).sum();
        Self {
            id: FileId(0),
            filename: filename.into(),
            subject: String::new(),
            date: 0,
            bytes,
            bytes_left: bytes,
            is_par2: false,
            par2_set: None,
            par2_vol: None,
            par2_blocks: None,
            state: FileState::Active,
            crc32: None,
            md5_16k: None,
            obfuscated_name: None,
            filename_checked: false,
            articles,
        }
    }
}

/// A queued job.
#[derive(Debug, Clone, PartialEq)]
pub struct JobRecord {
    /// Job id.
    pub nzo_id: NzoId,
    /// Final job name.
    pub name: String,
    /// Original NZB file name.
    pub filename: String,
    /// Archive password, if any.
    pub password: Option<String>,
    /// Category (`*` = default).
    pub category: Option<String>,
    /// Post-processing script name.
    pub script: Option<String>,
    /// Priority.
    pub priority: Priority,
    /// Post-processing level.
    pub pp: PostProcessing,
    /// Status.
    pub status: JobStatus,
    /// Time added (unix seconds).
    pub time_added: i64,
    /// Total bytes.
    pub bytes: u64,
    /// Bytes downloaded (and decoded).
    pub bytes_downloaded: u64,
    /// Bytes attempted (downloaded or failed).
    pub bytes_tried: u64,
    /// Bytes known to be missing.
    pub bytes_missing: u64,
    /// Bytes of par2 files.
    pub bytes_par2: u64,
    /// Mean article posting time (unix seconds), for the `avg_age` slot field.
    pub avg_age: i64,
    /// Source URL for URL-added jobs.
    pub url: Option<String>,
    /// Smart-duplicate key.
    pub duplicate_key: Option<String>,
    /// MD5 of the NZB (duplicate detection).
    pub md5sum: Option<String>,
    /// Failure message.
    pub fail_message: String,
    /// Incomplete download directory.
    pub download_path: Option<PathBuf>,
    /// NZB `<meta>` entries (name -> values).
    pub meta: BTreeMap<String, Vec<String>>,
    /// Engine-private JSON (labels, renames, per-server byte counts, ...).
    pub extra: serde_json::Value,
    /// The original NZB bytes, if the engine keeps them (needed for re-queue/precheck).
    pub nzb: Option<Vec<u8>>,
    /// Files (populated by [`crate::Store::load_queue`] and consumed by insert).
    pub files: Vec<FileRecord>,
}

impl JobRecord {
    /// A queued job with defaults and a fresh id.
    pub fn new(name: impl Into<String>, time_added: i64) -> Self {
        let name = name.into();
        Self {
            nzo_id: new_nzo_id(),
            filename: name.clone(),
            name,
            password: None,
            category: None,
            script: None,
            priority: Priority::Normal,
            pp: PostProcessing::Delete,
            status: JobStatus::Queued,
            time_added,
            bytes: 0,
            bytes_downloaded: 0,
            bytes_tried: 0,
            bytes_missing: 0,
            bytes_par2: 0,
            avg_age: 0,
            url: None,
            duplicate_key: None,
            md5sum: None,
            fail_message: String::new(),
            download_path: None,
            meta: BTreeMap::new(),
            extra: serde_json::Value::Object(serde_json::Map::new()),
            nzb: None,
            files: Vec::new(),
        }
    }
}

/// One stage of the post-processing log shown in history (`Download`, `Repair`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageLog {
    /// Stage name.
    pub name: String,
    /// Log lines.
    pub actions: Vec<String>,
}

impl StageLog {
    /// sabnzbd's display order of stages; unknown stages sort last (100).
    pub fn stage_order(name: &str) -> u32 {
        match name {
            "RSS" => 0,
            "Source" => 1,
            "Download" => 2,
            "Servers" => 3,
            "Repair" => 4,
            "Filejoin" => 5,
            "Unpack" => 6,
            "Deobfuscate" => 7,
            "Script" => 8,
            _ => 100,
        }
    }

    /// Sort stages into display order (stable).
    pub fn sort(stages: &mut [Self]) {
        stages.sort_by_key(|s| Self::stage_order(&s.name));
    }
}

/// A finished job as shown in history (all API slot fields).
#[derive(Debug, Clone, PartialEq)]
pub struct HistoryRecord {
    /// Completion time (unix seconds).
    pub completed: i64,
    /// Job name.
    pub name: String,
    /// Original NZB name.
    pub nzb_name: String,
    /// Category (`*` = default).
    pub category: Option<String>,
    /// Post-processing level.
    pub pp: PostProcessing,
    /// Script name.
    pub script: Option<String>,
    /// `"future"` for a failed URL fetch, else empty.
    pub report: String,
    /// Source URL.
    pub url: Option<String>,
    /// Final status (`Completed` / `Failed`).
    pub status: JobStatus,
    /// Job id (unique in history).
    pub nzo_id: NzoId,
    /// Final (complete) folder.
    pub storage: String,
    /// Incomplete folder.
    pub path: String,
    /// Last line of script output.
    pub script_line: String,
    /// Download duration in seconds.
    pub download_time: i64,
    /// Post-processing duration in seconds.
    pub postproc_time: i64,
    /// Stage log.
    pub stage_log: Vec<StageLog>,
    /// Bytes downloaded.
    pub downloaded: u64,
    /// Completeness (unused by sabnzbd; kept for the column).
    pub completeness: Option<i64>,
    /// Failure message.
    pub fail_message: String,
    /// URL info / details.
    pub url_info: String,
    /// Job size in bytes.
    pub bytes: u64,
    /// Free-form meta (unused by sabnzbd).
    pub meta: Option<String>,
    /// Legacy `series` column (unused).
    pub series: Option<String>,
    /// NZB MD5.
    pub md5sum: Option<String>,
    /// Password that worked.
    pub password: Option<String>,
    /// Smart-duplicate key.
    pub duplicate_key: Option<String>,
    /// Archived (hidden from the default history view).
    pub archive: bool,
    /// Time the job was added to the queue.
    pub time_added: i64,
}

impl HistoryRecord {
    /// A record with defaults for everything but the identifying fields.
    pub fn new(nzo_id: NzoId, name: impl Into<String>, status: JobStatus, completed: i64) -> Self {
        let name = name.into();
        Self {
            completed,
            nzb_name: name.clone(),
            name,
            category: None,
            pp: PostProcessing::Nothing,
            script: None,
            report: String::new(),
            url: None,
            status,
            nzo_id,
            storage: String::new(),
            path: String::new(),
            script_line: String::new(),
            download_time: 0,
            postproc_time: 0,
            stage_log: Vec::new(),
            downloaded: 0,
            completeness: None,
            fail_message: String::new(),
            url_info: String::new(),
            bytes: 0,
            meta: None,
            series: None,
            md5sum: None,
            password: None,
            duplicate_key: None,
            archive: false,
            time_added: 0,
        }
    }
}

/// State of an RSS item in the dedupe store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RssState {
    /// Matched the filters (`G`).
    Good,
    /// Did not match (`B`).
    Bad,
    /// Handed to the URL grabber (`D`).
    Downloaded,
    /// No longer in the feed (`X`).
    Expired,
}

impl RssState {
    /// The one-letter code stored in the database and shown in the UI.
    pub fn code(self) -> &'static str {
        match self {
            Self::Good => "G",
            Self::Bad => "B",
            Self::Downloaded => "D",
            Self::Expired => "X",
        }
    }

    /// Parse the one-letter code.
    pub fn from_code(s: &str) -> Option<Self> {
        Some(match s {
            "G" => Self::Good,
            "B" => Self::Bad,
            "D" => Self::Downloaded,
            "X" => Self::Expired,
            _ => return None,
        })
    }
}

/// One RSS item row, unique per `(feed, url)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RssItem {
    /// Feed name.
    pub feed: String,
    /// State.
    pub state: RssState,
    /// Item title.
    pub title: String,
    /// NZB link.
    pub url: String,
    /// Info page link.
    pub infourl: Option<String>,
    /// Indexer category text.
    pub category: Option<String>,
    /// Resolved user category.
    pub cat: Option<String>,
    /// Resolved pp.
    pub pp: Option<i8>,
    /// Resolved script.
    pub script: Option<String>,
    /// Resolved priority.
    pub priority: Option<i8>,
    /// Season number (0 if unknown).
    pub season: i64,
    /// Episode number (0 if unknown).
    pub episode: i64,
    /// Size in bytes (0 if unknown).
    pub size: u64,
    /// Index of the matching filter rule.
    pub rule: Option<i64>,
    /// Age (posting time, unix seconds); falls back to `seen_at`.
    pub age: i64,
    /// Seen during the very first scan of the feed (starred; never auto-downloaded).
    pub initial_scan: bool,
    /// Last time the item was seen in the feed.
    pub seen_at: i64,
    /// When it was sent to the downloader.
    pub downloaded_at: Option<i64>,
    /// When it was hidden from the UI list.
    pub archived_at: Option<i64>,
}

impl RssItem {
    /// A new item with defaults.
    pub fn new(
        feed: impl Into<String>,
        url: impl Into<String>,
        title: impl Into<String>,
        state: RssState,
        seen_at: i64,
    ) -> Self {
        Self {
            feed: feed.into(),
            state,
            title: title.into(),
            url: url.into(),
            infourl: None,
            category: None,
            cat: None,
            pp: None,
            script: None,
            priority: None,
            season: 0,
            episode: 0,
            size: 0,
            rule: None,
            age: seen_at,
            initial_scan: false,
            seen_at,
            downloaded_at: None,
            archived_at: None,
        }
    }
}
