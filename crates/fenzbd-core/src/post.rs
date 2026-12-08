//! The engine ⇄ post-processor contract.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

use crate::{JobStatus, NzoId, PostProcessing, Priority, Secret};

/// What the engine learned about one downloaded file, handed to post-processing so it can
/// quick-check and repair without re-deriving it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileInfo {
    /// Path inside `work_dir` (final name after par2/yEnc renaming).
    pub path: PathBuf,
    /// Name the NZB/subject gave the file before renaming (for `renames` and deobfuscation).
    pub original_name: String,
    /// Size in bytes as written.
    pub size: u64,
    /// CRC32 of the whole file, if every article decoded with a valid CRC (enables quick-check).
    pub crc32: Option<u32>,
    /// MD5 of the first 16 KiB, if known.
    pub md5_16k: Option<[u8; 16]>,
    /// Number of articles that failed on every server.
    pub missing_articles: u32,
    /// Whether this is a par2 file.
    pub is_par2: bool,
}

/// Stage names used in history `stage_log`.
pub mod stage {
    /// Download statistics.
    pub const DOWNLOAD: &str = "Download";
    /// Fetching extra par2 blocks.
    pub const SERVERS: &str = "Servers";
    /// par2 verify/repair.
    pub const REPAIR: &str = "Repair";
    /// Archive extraction.
    pub const UNPACK: &str = "Unpack";
    /// File joining.
    pub const FILEJOIN: &str = "Filejoin";
    /// User script.
    pub const SCRIPT: &str = "Script";
    /// Source (indexer) info.
    pub const SOURCE: &str = "Source";
}

/// Exit status passed to scripts and recorded in history (`SAB_PP_STATUS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PpStatus {
    /// `0`: OK.
    #[default]
    Ok,
    /// `1`: failed verification/repair.
    RepairFailed,
    /// `2`: failed unpack.
    UnpackFailed,
    /// `3`: both repair and unpack failed.
    RepairAndUnpackFailed,
    /// `-1`: download failed (failed URL fetch, hopeless, aborted).
    DownloadFailed,
}

impl PpStatus {
    /// Numeric value as sabnzbd passes it to scripts.
    pub const fn code(self) -> i8 {
        match self {
            Self::Ok => 0,
            Self::RepairFailed => 1,
            Self::UnpackFailed => 2,
            Self::RepairAndUnpackFailed => 3,
            Self::DownloadFailed => -1,
        }
    }
}

/// A request from post-processing back to the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RetryRequest {
    /// Repair needs more recovery blocks than were downloaded: re-queue the job and fetch at
    /// least `blocks` more blocks from the named par2 set's postponed volumes.
    FetchMoreBlocks {
        /// par2 set name.
        set: String,
        /// Blocks still needed.
        blocks: u32,
    },
}

/// A finished download handed to the post-processor.
#[derive(Debug, Clone)]
pub struct PostJob {
    /// Job id.
    pub nzo_id: NzoId,
    /// Final job name (after password stripping and sanitising).
    pub name: String,
    /// Original NZB filename.
    pub nzb_name: String,
    /// Directory holding the downloaded files (`<incomplete>/<name>`), contains `__ADMIN__`.
    pub work_dir: PathBuf,
    /// Category (`"*"` when none).
    pub category: String,
    /// Post-processing level.
    pub pp: PostProcessing,
    /// Priority (for script environment).
    pub priority: Priority,
    /// User script name (relative to the script dir), if any.
    pub script: Option<String>,
    /// Candidate archive passwords, in the order to try them (job password first).
    pub passwords: Vec<Secret>,
    /// Path of the stored (gzip-compressed) copy of the NZB in the admin dir.
    pub nzb_path: Option<PathBuf>,
    /// Per-file facts collected during download, in download order.
    pub files: Vec<FileInfo>,
    /// NZB `<meta>` values (`type` → values), e.g. `password`, `category`, `propername`.
    pub meta: BTreeMap<String, Vec<String>>,
    /// Archive sets already extracted by direct unpack during download (set names).
    pub direct_unpacked: Vec<String>,
    /// Set when the download itself failed (hopeless, aborted, encryption) — the
    /// post-processor then only runs the failure path (script with failure status, move to
    /// `_FAILED_` handling per config).
    pub download_failure: Option<String>,
    /// Download-phase stage log lines (e.g. `"Downloaded in 3 minutes at an average of 12 MB/s"`).
    pub download_log: Vec<String>,
    /// Total bytes downloaded.
    pub bytes_downloaded: u64,
    /// Seconds spent downloading.
    pub download_time: Duration,
    /// Indexer-provided URL, if the job came from one.
    pub url: Option<String>,
    /// Number of articles missing at the end of the download.
    pub missing_articles: u64,
    /// Whether the job was a pre-check run (no data).
    pub precheck: bool,
    /// The user chose to keep unwanted extensions for this job (`unwanted_ext == 2`): skip
    /// removing them after unpacking.
    pub unwanted_ext_override: bool,
}

/// One stage of the history `stage_log`, e.g. `{"name": "Repair", "actions": ["..."]}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    /// Stage name as shown in the API (`Download`, `Repair`, `Unpack`, `Script`, `Source`, …).
    pub name: String,
    /// Human-readable lines.
    pub actions: Vec<String>,
}

/// Progress update emitted while post-processing runs.
#[derive(Debug, Clone, PartialEq)]
pub struct PostProgress {
    /// Job id.
    pub nzo_id: NzoId,
    /// Current stage status (`Verifying`, `Repairing`, `Extracting`, `Moving`, `Running`).
    pub status: JobStatus,
    /// `action_line` shown in the history slot for jobs in post-processing.
    pub action_line: String,
    /// Fraction done in `0.0..=1.0`, if known.
    pub progress: Option<f32>,
}

/// Result of post-processing.
#[derive(Debug, Clone)]
pub struct PostOutcome {
    /// Job id.
    pub nzo_id: NzoId,
    /// `Completed` or `Failed`.
    pub status: JobStatus,
    /// Failure message for the history `fail_message` field (empty on success).
    pub fail_message: String,
    /// Final location of the job (`storage` field).
    pub storage: PathBuf,
    /// Stage log (includes the download stage lines passed in).
    pub stages: Vec<Stage>,
    /// Time spent post-processing.
    pub post_proc_time: Duration,
    /// Last line of the user script's output, if one ran (`script_line`).
    pub script_line: Option<String>,
    /// Full user script output, if one ran (`script_log`).
    pub script_log: Option<String>,
    /// Final (possibly sorted/renamed) name.
    pub final_name: String,
    /// Status code for scripts/notifications.
    pub pp_status: PpStatus,
    /// Set when the job should go back to the queue instead of history.
    pub retry: Option<RetryRequest>,
    /// NZB files found inside the download, to be added as new jobs (sabnzbd does this for
    /// "NZB-only" downloads).
    pub new_nzbs: Vec<PathBuf>,
}
