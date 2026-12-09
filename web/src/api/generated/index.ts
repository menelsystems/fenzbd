// Generated from crates/fenzbd-api/src/v1.rs by `FENZBD_UPDATE_TS=1 cargo test -p fenzbd-api --test ts_export`.
// Do not edit by hand: the test `ts_export` fails when this file is stale.

export type VersionInfo = { 
/**
 * Application version.
 */
version: string, 
/**
 * Version of the `/fenzbd/v1` contract (always 1).
 */
api_version: number, };

export type Overview = { 
/**
 * Current total download speed.
 */
speed_bps: number, 
/**
 * Bytes left over all non-paused queue jobs.
 */
remaining_bytes: number, 
/**
 * Seconds until the queue is done; null when idle or paused.
 */
timeleft_secs: number | null, 
/**
 * Downloaded since local midnight, all servers.
 */
today_bytes: number, 
/**
 * Free disk space.
 */
free_bytes: FreeBytes, 
/**
 * Downloading is paused.
 */
paused: boolean, 
/**
 * Unix ms; set when paused for a duration.
 */
paused_until: number | null, 
/**
 * Speed limit; null = no limit.
 */
speed_limit_bps: number | null, 
/**
 * Per-server throughput of the last ten minutes.
 */
speed_history: SpeedHistory, 
/**
 * Servers in configuration order.
 */
servers: Array<ServerLive>, 
/**
 * The first job currently downloading.
 */
current_job: CurrentJob | null, 
/**
 * Jobs grouped by stage.
 */
pipeline: Pipeline, 
/**
 * Finished today.
 */
done_today: DoneToday, 
/**
 * The last five finished jobs, newest first.
 */
recent: Array<HistoryItem>, };

export type FreeBytes = { 
/**
 * Incomplete folder.
 */
incomplete: number, 
/**
 * Complete folder.
 */
complete: number, };

export type DoneToday = { 
/**
 * Completed.
 */
completed: number, 
/**
 * Failed.
 */
failed: number, 
/**
 * Completed after a repair.
 */
repaired: number, };

export type SpeedHistory = { 
/**
 * Sampling interval (5000).
 */
interval_ms: number, 
/**
 * Column order of `samples[].bps`.
 */
servers: Array<SpeedServer>, 
/**
 * Oldest first, at most 120.
 */
samples: Array<SpeedSample>, };

export type SpeedServer = { 
/**
 * Config section name.
 */
id: string, 
/**
 * Display name.
 */
display_name: string, };

export type SpeedSample = { 
/**
 * Unix ms.
 */
t: number, 
/**
 * Bytes per second per server, in `speed_history.servers` order.
 */
bps: Array<number>, };

export type ServerLiveState = "active" | "idle" | "penalised" | "disabled";

export type ServerLive = { 
/**
 * Config section name.
 */
id: string, 
/**
 * Display name.
 */
display_name: string, 
/**
 * Priority (0 = best).
 */
priority: number, 
/**
 * Optional server.
 */
optional: boolean, 
/**
 * Required server.
 */
required: boolean, 
/**
 * Enabled in the configuration.
 */
enabled: boolean, 
/**
 * Current state.
 */
state: ServerLiveState, 
/**
 * E.g. "481 too many connections"; set when penalised.
 */
reason: string | null, 
/**
 * Unix ms; set when penalised.
 */
retry_at: number | null, 
/**
 * Connections working on a batch.
 */
connections_busy: number, 
/**
 * Connections configured.
 */
connections_total: number, 
/**
 * Current speed.
 */
bps: number, 
/**
 * Bytes downloaded today.
 */
bytes_today: number, 
/**
 * Articles tried today.
 */
articles_today: number, 
/**
 * Of those, not found on this server.
 */
missing_today: number, };

export type CurrentJob = { 
/**
 * Job id.
 */
nzo_id: string, 
/**
 * Name.
 */
name: string, 
/**
 * Category.
 */
category: string, 
/**
 * Size.
 */
size_bytes: number, 
/**
 * Number of files.
 */
file_count: number, 
/**
 * Number of articles.
 */
article_count: number, 
/**
 * Written or missing everywhere.
 */
articles_done: number, 
/**
 * Unix ms.
 */
added_at: number, };

export type JobPriority = "Force" | "Repair" | "High" | "Normal" | "Low" | "Paused";

export type JobCard = { 
/**
 * Job id.
 */
nzo_id: string, 
/**
 * Name.
 */
name: string, 
/**
 * Category.
 */
category: string, 
/**
 * Size.
 */
size_bytes: number, 
/**
 * Priority.
 */
priority: JobPriority, 
/**
 * 0..1.
 */
progress: number | null, 
/**
 * Seconds left.
 */
eta_secs: number | null, 
/**
 * Terse stage detail: "rebuilding 38 blocks", "7z · 14/17 files".
 */
detail: string | null, 
/**
 * Unix ms; propagation delay.
 */
waiting_until: number | null, 
/**
 * The job is paused (it waits in `queued` until resumed).
 */
paused: boolean, };

export type Pipeline = { 
/**
 * The first three waiting jobs.
 */
queued: Array<JobCard>, 
/**
 * All waiting jobs.
 */
queued_total: number, 
/**
 * Downloading.
 */
downloading: Array<JobCard>, 
/**
 * QuickCheck, Verifying, Repairing.
 */
repair: Array<JobCard>, 
/**
 * Extracting.
 */
unpack: Array<JobCard>, 
/**
 * Moving, Running.
 */
finishing: Array<JobCard>, };

export type HistoryStatus = "Completed" | "Failed";

export type HistoryItem = { 
/**
 * Job id.
 */
nzo_id: string, 
/**
 * Name.
 */
name: string, 
/**
 * Category.
 */
category: string, 
/**
 * Size.
 */
size_bytes: number, 
/**
 * Final status.
 */
status: HistoryStatus, 
/**
 * Empty when completed.
 */
fail_message: string, 
/**
 * From the Repair stage log, when repair happened.
 */
repaired_blocks: number | null, 
/**
 * Relative to complete_dir when inside it, else absolute.
 */
storage: string, 
/**
 * Unix ms.
 */
completed_at: number, };

export type ArticleMap = { 
/**
 * Job id.
 */
nzo_id: string, 
/**
 * Total number of articles in `states`.
 */
article_count: number, 
/**
 * Servers addressed by the state codes.
 */
servers: Array<ArticleServer>, 
/**
 * Base64 of one byte per article, in download order: 0 waiting, 1 in flight, 2 missing on
 * every server, 3 done (server unknown), `4 + idx` delivered by `servers[idx]`.
 */
states: string, 
/**
 * Counts per state.
 */
counts: ArticleCounts, 
/**
 * Repair outlook.
 */
repair: RepairOutlook, 
/**
 * What happens after the download.
 */
next: NextSteps, };

export type ArticleServer = { 
/**
 * Index used in the state codes.
 */
idx: number, 
/**
 * Config section name.
 */
id: string, 
/**
 * Display name.
 */
display_name: string, };

export type ArticleCounts = { 
/**
 * Waiting.
 */
waiting: number, 
/**
 * In flight.
 */
in_flight: number, 
/**
 * Missing on every server.
 */
missing: number, 
/**
 * Done.
 */
done: number, 
/**
 * Done per server, in `servers` order.
 */
by_server: Array<number>, };

export type RepairOutlook = { 
/**
 * Missing articles.
 */
missing_articles: number, 
/**
 * Engine estimate (3 per missing article).
 */
blocks_needed: number, 
/**
 * Recovery blocks in postponed par2 volumes.
 */
blocks_available: number, 
/**
 * Number of postponed par2 volumes.
 */
volumes_postponed: number, };

export type ArchiveKind = "rar" | "7z" | "zip";

export type NextSteps = { 
/**
 * Archive type detected from the file names.
 */
archive: ArchiveKind | null, 
/**
 * Number of archive volumes.
 */
archive_volumes: number, 
/**
 * Evaluation of the matching sorter, relative to complete_dir.
 */
sort_target: string | null, 
/**
 * The job's script.
 */
script: string | null, };
