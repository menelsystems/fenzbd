//! Request and response types of the native API (`<url_base>/api/v1`, see
//! `docs/design/api.md`).
//!
//! Every type derives [`utoipa::ToSchema`]; the native API routes put them in the
//! OpenAPI document ([`crate::openapi`]) that the web client is generated from. Bytes are integers, speeds bytes
//! per second, times Unix milliseconds, durations integer seconds.

use fenzbd_core::Priority;
use serde::Serialize;
use utoipa::ToSchema;

/// Version of this API, reported by `GET /api/v1/version`.
pub const API_VERSION: u32 = 1;

/// `GET /api/v1/version`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct VersionInfo {
    /// Application version.
    pub version: String,
    /// Version of the `/api/v1` contract (always 1).
    pub api_version: u32,
}

/// `GET /api/v1/overview`.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct Overview {
    /// Current total download speed.
    pub speed_bps: u64,
    /// Bytes left over all non-paused queue jobs.
    pub remaining_bytes: u64,
    /// Seconds until the queue is done; null when idle or paused.
    #[schema(required = true)]
    pub timeleft_secs: Option<u64>,
    /// Downloaded since local midnight, all servers.
    pub today_bytes: u64,
    /// Free disk space.
    pub free_bytes: FreeBytes,
    /// Downloading is paused.
    pub paused: bool,
    /// Unix ms; set when paused for a duration.
    #[schema(required = true)]
    pub paused_until: Option<i64>,
    /// Speed limit; null = no limit.
    #[schema(required = true)]
    pub speed_limit_bps: Option<u64>,
    /// Per-server throughput of the last ten minutes.
    pub speed_history: SpeedHistory,
    /// Servers in configuration order.
    pub servers: Vec<ServerLive>,
    /// The first job currently downloading.
    #[schema(required = true)]
    pub current_job: Option<CurrentJob>,
    /// Jobs grouped by stage.
    pub pipeline: Pipeline,
    /// Finished today.
    pub done_today: DoneToday,
    /// The last five finished jobs, newest first.
    pub recent: Vec<HistoryItem>,
}

/// Free space of the incomplete and complete folders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct FreeBytes {
    /// Incomplete folder.
    pub incomplete: u64,
    /// Complete folder.
    pub complete: u64,
}

/// Jobs finished since local midnight.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, ToSchema)]
pub struct DoneToday {
    /// Completed.
    pub completed: u64,
    /// Failed.
    pub failed: u64,
    /// Completed after a repair.
    pub repaired: u64,
}

/// Ring buffer of per-server speed samples.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct SpeedHistory {
    /// Sampling interval (5000).
    pub interval_ms: u64,
    /// Column order of `samples[].bps`.
    pub servers: Vec<SpeedServer>,
    /// Oldest first, at most 120.
    pub samples: Vec<SpeedSample>,
}

/// One column of the speed history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SpeedServer {
    /// Config section name.
    pub id: String,
    /// Display name.
    pub display_name: String,
}

/// One speed sample.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct SpeedSample {
    /// Unix ms.
    pub t: i64,
    /// Bytes per second per server, in `speed_history.servers` order.
    pub bps: Vec<u64>,
}

/// Live state of a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ServerLiveState {
    /// Transferring data.
    Active,
    /// Enabled, nothing to do.
    Idle,
    /// Temporarily blocked after errors.
    Penalised,
    /// Not in use.
    Disabled,
}

/// One server of the overview.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ServerLive {
    /// Config section name.
    pub id: String,
    /// Display name.
    pub display_name: String,
    /// Priority (0 = best).
    pub priority: u32,
    /// Optional server.
    pub optional: bool,
    /// Required server.
    pub required: bool,
    /// Enabled in the configuration.
    pub enabled: bool,
    /// Current state.
    pub state: ServerLiveState,
    /// E.g. "481 too many connections"; set when penalised.
    #[schema(required = true)]
    pub reason: Option<String>,
    /// Unix ms; set when penalised.
    #[schema(required = true)]
    pub retry_at: Option<i64>,
    /// Connections working on a batch.
    pub connections_busy: u64,
    /// Connections configured.
    pub connections_total: u64,
    /// Current speed.
    pub bps: u64,
    /// Bytes downloaded today.
    pub bytes_today: u64,
    /// Articles tried today.
    pub articles_today: u64,
    /// Of those, not found on this server.
    pub missing_today: u64,
}

/// The job currently downloading.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct CurrentJob {
    /// Job id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Category.
    pub category: String,
    /// Size.
    pub size_bytes: u64,
    /// Number of files.
    pub file_count: u64,
    /// Number of articles.
    pub article_count: u64,
    /// Written or missing everywhere.
    pub articles_done: u64,
    /// Unix ms.
    pub added_at: i64,
}

/// Queue priority as shown on a job card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum JobPriority {
    /// Force.
    Force,
    /// Repair.
    Repair,
    /// High.
    High,
    /// Normal.
    Normal,
    /// Low.
    Low,
    /// Paused.
    Paused,
}

impl From<Priority> for JobPriority {
    fn from(p: Priority) -> Self {
        match p {
            Priority::Force => Self::Force,
            Priority::Repair => Self::Repair,
            Priority::High => Self::High,
            Priority::Low => Self::Low,
            Priority::Paused | Priority::Stop => Self::Paused,
            Priority::Normal | Priority::Default => Self::Normal,
        }
    }
}

/// A job in the pipeline.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct JobCard {
    /// Job id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Category.
    pub category: String,
    /// Size.
    pub size_bytes: u64,
    /// Priority.
    pub priority: JobPriority,
    /// 0..1.
    #[schema(required = true)]
    pub progress: Option<f64>,
    /// Seconds left.
    #[schema(required = true)]
    pub eta_secs: Option<u64>,
    /// Terse stage detail: "rebuilding 38 blocks", "7z · 14/17 files".
    #[schema(required = true)]
    pub detail: Option<String>,
    /// Unix ms; propagation delay.
    #[schema(required = true)]
    pub waiting_until: Option<i64>,
    /// The job is paused (it waits in `queued` until resumed).
    pub paused: bool,
}

/// Jobs grouped by pipeline stage.
#[derive(Debug, Clone, Default, PartialEq, Serialize, ToSchema)]
pub struct Pipeline {
    /// The first three waiting jobs.
    pub queued: Vec<JobCard>,
    /// All waiting jobs.
    pub queued_total: u64,
    /// Downloading.
    pub downloading: Vec<JobCard>,
    /// QuickCheck, Verifying, Repairing.
    pub repair: Vec<JobCard>,
    /// Extracting.
    pub unpack: Vec<JobCard>,
    /// Moving, Running.
    pub finishing: Vec<JobCard>,
}

/// Final status of a history item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum HistoryStatus {
    /// Completed.
    Completed,
    /// Failed.
    Failed,
}

/// A finished job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct HistoryItem {
    /// Job id.
    pub id: String,
    /// Name.
    pub name: String,
    /// Category.
    pub category: String,
    /// Size.
    pub size_bytes: u64,
    /// Final status.
    pub status: HistoryStatus,
    /// Empty when completed.
    pub fail_message: String,
    /// From the Repair stage log, when repair happened.
    #[schema(required = true)]
    pub repaired_blocks: Option<u64>,
    /// Relative to complete_dir when inside it, else absolute.
    pub storage: String,
    /// Unix ms.
    pub completed_at: i64,
}

/// `GET /api/v1/queue/{id}/articles`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ArticleMap {
    /// Job id.
    pub id: String,
    /// Total number of articles in `states`.
    pub article_count: u64,
    /// Servers addressed by the state codes.
    pub servers: Vec<ArticleServer>,
    /// Base64 of one byte per article, in download order: 0 waiting, 1 in flight, 2 missing on
    /// every server, 3 done (server unknown), `4 + idx` delivered by `servers[idx]`.
    pub states: String,
    /// Counts per state.
    pub counts: ArticleCounts,
    /// Repair outlook.
    pub repair: RepairOutlook,
    /// What happens after the download.
    pub next: NextSteps,
}

/// A server in an [`ArticleMap`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ArticleServer {
    /// Index used in the state codes.
    pub idx: u64,
    /// Config section name.
    pub id: String,
    /// Display name.
    pub display_name: String,
}

/// Article counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct ArticleCounts {
    /// Waiting.
    pub waiting: u64,
    /// In flight.
    pub in_flight: u64,
    /// Missing on every server.
    pub missing: u64,
    /// Done.
    pub done: u64,
    /// Done per server, in `servers` order.
    pub by_server: Vec<u64>,
}

/// What repair would take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RepairOutlook {
    /// Missing articles.
    pub missing_articles: u64,
    /// Engine estimate (3 per missing article).
    pub blocks_needed: u64,
    /// Recovery blocks in postponed par2 volumes.
    pub blocks_available: u64,
    /// Number of postponed par2 volumes.
    pub volumes_postponed: u64,
}

/// Archive type of a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub enum ArchiveKind {
    /// RAR.
    #[serde(rename = "rar")]
    Rar,
    /// 7-Zip.
    #[serde(rename = "7z")]
    SevenZip,
    /// ZIP.
    #[serde(rename = "zip")]
    Zip,
}

/// Post-download expectations of a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct NextSteps {
    /// Archive type detected from the file names.
    #[schema(required = true)]
    pub archive: Option<ArchiveKind>,
    /// Number of archive volumes.
    pub archive_volumes: u64,
    /// Evaluation of the matching sorter, relative to complete_dir.
    #[schema(required = true)]
    pub sort_target: Option<String>,
    /// The job's script.
    #[schema(required = true)]
    pub script: Option<String>,
}

/// Standard base64 (with padding) of the article state codes.
pub fn encode_states(states: &[u8]) -> String {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD.encode(states)
}

/// Parses the repaired block count out of a history record's Repair stage lines.
///
/// Post-processing writes `[set] Repaired in 3s (38 blocks)` for every repaired set; the
/// counts of all sets are summed. `None` when no line carries a count (no repair happened,
/// or the record predates the count).
pub fn repaired_blocks<'a>(repair_lines: impl IntoIterator<Item = &'a str>) -> Option<u64> {
    let mut total = None;
    for line in repair_lines {
        let Some(at) = line.find("Repaired in ") else {
            continue;
        };
        let rest = &line[at..];
        let Some(open) = rest.rfind('(') else {
            continue;
        };
        let Some(blocks) = rest[open + 1..]
            .strip_suffix(" blocks)")
            .and_then(|n| n.trim().parse::<u64>().ok())
        else {
            continue;
        };
        *total.get_or_insert(0) += blocks;
    }
    total
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repaired_blocks_sums_sets() {
        assert_eq!(
            repaired_blocks([
                "[a] Verified in 1s, repair is required",
                "[a] Repaired in 2s (38 blocks)"
            ]),
            Some(38)
        );
        assert_eq!(
            repaired_blocks([
                "[a] Repaired in 2s (3 blocks)",
                "[b] Repaired in 1m 5s (4 blocks)"
            ]),
            Some(7)
        );
        assert_eq!(repaired_blocks(["[a] Repaired in 2s"]), None);
        assert_eq!(repaired_blocks(["[a] Quick Check OK"]), None);
    }

    #[test]
    fn states_are_base64() {
        assert_eq!(encode_states(&[0, 1, 2, 3, 4, 5]), "AAECAwQF");
    }

    #[test]
    fn enums_serialize_as_in_the_contract() {
        let j = |v: &dyn erased::Ser| v.to_json();
        assert_eq!(j(&ServerLiveState::Penalised), "\"penalised\"");
        assert_eq!(j(&ArchiveKind::SevenZip), "\"7z\"");
        assert_eq!(j(&JobPriority::Force), "\"force\"");
        assert_eq!(j(&HistoryStatus::Failed), "\"failed\"");
    }

    mod erased {
        pub(super) trait Ser {
            fn to_json(&self) -> String;
        }
        impl<T: serde::Serialize> Ser for T {
            fn to_json(&self) -> String {
                serde_json::to_string(self).unwrap_or_default()
            }
        }
    }
}
