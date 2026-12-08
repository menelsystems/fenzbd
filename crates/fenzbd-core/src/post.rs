//! The engine ⇄ post-processor contract.

use std::path::PathBuf;
use std::time::Duration;

use crate::{JobStatus, NzoId, PostProcessing};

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
    /// User script name (relative to the script dir), if any.
    pub script: Option<String>,
    /// Candidate archive passwords, in the order to try them (job password first).
    pub passwords: Vec<String>,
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
}
