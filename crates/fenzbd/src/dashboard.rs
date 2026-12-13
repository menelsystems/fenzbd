//! Assembly of the dashboard responses (`/api/v1/overview`, `/api/v1/queue/{id}/articles`) from the engine snapshot, the downloader's live
//! statistics, the store and the configuration. Everything that does not need a running
//! application is a pure function so it can be unit tested.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use fenzbd_api::v1::{
    ArchiveKind, ArticleCounts, ArticleMap, ArticleServer, CurrentJob, HistoryItem, HistoryStatus,
    JobCard, JobPriority, NextSteps, Pipeline, RepairOutlook, ServerLive, ServerLiveState,
    SpeedHistory, SpeedSample, SpeedServer, encode_states, repaired_blocks,
};
use fenzbd_core::JobStatus;
use fenzbd_downloader::{ServerLiveStats, ServerState};
use fenzbd_engine::{ArchiveType, ArticleMapData, PpSlot, QueueSlot, QueueSnapshot};
use fenzbd_sorting::{SortOptions, Sorter, eval_sort, select};
use fenzbd_store::{HistoryRecord, ServerStats};

use crate::app::Core;

/// Sampling interval of the speed history.
pub(crate) const SAMPLE_INTERVAL: Duration = Duration::from_secs(5);
/// Samples kept (ten minutes).
const CAPACITY: usize = 120;
/// Waiting jobs listed in `pipeline.queued`.
const QUEUED_SHOWN: usize = 3;

// ---- speed history -------------------------------------------------------------------------

#[derive(Debug)]
struct Sample {
    /// Unix ms.
    t: i64,
    /// Server id → bytes per second.
    bps: Vec<(String, u64)>,
}

/// Ring buffer of per-server speed samples, fed from the downloader's cumulative byte counters.
#[derive(Debug, Default)]
pub(crate) struct SpeedRing {
    last: HashMap<String, u64>,
    last_at: Option<Instant>,
    samples: VecDeque<Sample>,
}

impl SpeedRing {
    /// Records the cumulative wire bytes per server at `at` (`now_ms` Unix ms). The first call
    /// only sets the baseline. A counter that went down (server restarted) counts from zero.
    /// Returns whether any server moved bytes.
    pub(crate) fn record(&mut self, now_ms: i64, at: Instant, totals: &[(String, u64)]) -> bool {
        let mut moving = false;
        if let Some(prev_at) = self.last_at {
            let secs = at
                .saturating_duration_since(prev_at)
                .as_secs_f64()
                .max(0.001);
            let bps: Vec<(String, u64)> = totals
                .iter()
                .map(|(name, total)| {
                    let before = self.last.get(name).copied().unwrap_or(*total);
                    let delta = if *total >= before {
                        *total - before
                    } else {
                        *total
                    };
                    (name.clone(), (delta as f64 / secs).round() as u64)
                })
                .collect();
            if self.samples.len() == CAPACITY {
                self.samples.pop_front();
            }
            moving = bps.iter().any(|(_, b)| *b > 0);
            self.samples.push_back(Sample { t: now_ms, bps });
        }
        self.last_at = Some(at);
        self.last = totals.iter().cloned().collect();
        moving
    }

    /// The history with one column per `(id, display_name)`; servers a sample did not know
    /// (added later, or removed) read as 0.
    pub(crate) fn history(&self, columns: &[(String, String)]) -> SpeedHistory {
        SpeedHistory {
            interval_ms: SAMPLE_INTERVAL.as_millis() as u64,
            servers: columns
                .iter()
                .map(|(id, display_name)| SpeedServer {
                    id: id.clone(),
                    display_name: display_name.clone(),
                })
                .collect(),
            samples: self
                .samples
                .iter()
                .map(|s| SpeedSample {
                    t: s.t,
                    bps: columns
                        .iter()
                        .map(|(id, _)| s.bps.iter().find(|(n, _)| n == id).map_or(0, |(_, b)| *b))
                        .collect(),
                })
                .collect(),
        }
    }
}

/// Samples still announced after a transfer stops (15 s, longer than the engine's 10 s stats
/// flush).
const SETTLE_SAMPLES: u32 = 3;

/// Samples the downloader every [`SAMPLE_INTERVAL`] until the process ends.
pub(crate) async fn sample_speed(core: Arc<Core>) {
    let mut tick = tokio::time::interval(SAMPLE_INTERVAL);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut quiet = u32::MAX;
    loop {
        tick.tick().await;
        let totals: Vec<(String, u64)> = core
            .downloader
            .live_stats()
            .into_iter()
            .map(|s| (s.name, s.bytes_total))
            .collect();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let moving = core
            .speed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .record(now_ms, Instant::now(), &totals);
        // Idle samples aren't announced: clients extend the chart with zeros themselves. A few
        // more after a transfer stops, so totals the engine flushes later (today's bytes, every
        // ~10 s) still reach clients.
        quiet = if moving { 0 } else { quiet.saturating_add(1) };
        if quiet <= SETTLE_SAMPLES {
            core.changed(fenzbd_api::backend::Change::PROGRESS);
        }
    }
}

// ---- servers -------------------------------------------------------------------------------

/// The configuration of one server, as far as the dashboard needs it.
#[derive(Debug, Clone)]
pub(crate) struct ServerCfg {
    pub(crate) id: String,
    pub(crate) display_name: String,
    pub(crate) priority: u32,
    pub(crate) optional: bool,
    pub(crate) required: bool,
    pub(crate) enabled: bool,
    pub(crate) connections: u64,
}

/// Live state of every configured server.
pub(crate) fn servers_live(
    cfg: &[ServerCfg],
    bps: &HashMap<String, u64>,
    live: &[ServerLiveStats],
    stats: &std::collections::BTreeMap<String, ServerStats>,
    today: &str,
    now_ms: i64,
    now: Instant,
) -> Vec<ServerLive> {
    cfg.iter()
        .map(|c| {
            let l = live.iter().find(|l| l.name == c.id);
            let speed = bps.get(&c.id).copied().unwrap_or(0);
            let busy = l.map_or(0, |l| l.busy_connections as u64);
            let (state, reason, retry_at) = if !c.enabled {
                (ServerLiveState::Disabled, None, None)
            } else {
                match l.map(|l| &l.state) {
                    Some(ServerState::Disabled) => (ServerLiveState::Disabled, None, None),
                    Some(ServerState::Inactive { until, reason }) => (
                        ServerLiveState::Penalised,
                        Some(reason.clone()).filter(|r| !r.is_empty()),
                        // Whole seconds: `until` is monotonic, so the wall-clock form would
                        // jitter between builds and look like a change.
                        Some(
                            (now_ms
                                + i64::try_from(until.saturating_duration_since(now).as_millis())
                                    .unwrap_or(0)
                                + 500)
                                / 1000
                                * 1000,
                        ),
                    ),
                    _ if busy > 0 || speed > 0 => (ServerLiveState::Active, None, None),
                    _ => (ServerLiveState::Idle, None, None),
                }
            };
            let s = stats.get(&c.id);
            ServerLive {
                id: c.id.clone(),
                display_name: c.display_name.clone(),
                priority: c.priority,
                optional: c.optional,
                required: c.required,
                enabled: c.enabled,
                state,
                reason,
                retry_at,
                connections_busy: busy,
                connections_total: c.connections,
                bps: speed,
                bytes_today: s.map_or(0, |s| s.day),
                articles_today: s
                    .and_then(|s| s.articles_tried.get(today))
                    .copied()
                    .unwrap_or(0),
                missing_today: s
                    .and_then(|s| s.articles_failed.get(today))
                    .copied()
                    .unwrap_or(0),
            }
        })
        .collect()
}

// ---- pipeline ------------------------------------------------------------------------------

fn fraction(done: u64, total: u64) -> Option<f64> {
    (total > 0).then(|| (done as f64 / total as f64).clamp(0.0, 1.0))
}

fn queue_card(s: &QueueSlot, speed_bps: u64, downloading: bool) -> JobCard {
    JobCard {
        id: s.nzo_id.to_string(),
        name: s.name.clone(),
        category: s.category.clone(),
        size_bytes: s.bytes,
        priority: JobPriority::from(s.priority),
        progress: fraction(s.bytes.saturating_sub(s.bytes_left), s.bytes),
        eta_secs: (downloading && speed_bps > 0 && s.bytes_left > 0)
            .then(|| s.bytes_left / speed_bps),
        detail: (s.status == JobStatus::Checking).then(|| "pre-check".to_owned()),
        waiting_until: s.propagate_until.map(|t| t * 1000),
        paused: s.status == JobStatus::Paused,
    }
}

fn pp_card(p: &PpSlot) -> JobCard {
    let detail = Some(p.action_line.trim().to_owned()).filter(|d| !d.is_empty());
    JobCard {
        id: p.nzo_id.to_string(),
        name: p.name.clone(),
        category: p.category.clone(),
        size_bytes: p.bytes,
        priority: JobPriority::Normal,
        progress: p.progress.map(|f| f64::from(f).clamp(0.0, 1.0)),
        eta_secs: None,
        detail: if p.status == JobStatus::Queued && !p.active {
            detail.or_else(|| Some("waiting".to_owned()))
        } else {
            detail
        },
        waiting_until: None,
        paused: false,
    }
}

/// Groups the queue and the post-processing list into the pipeline, and picks the job that is
/// currently downloading.
pub(crate) fn pipeline(snap: &QueueSnapshot) -> (Pipeline, Option<CurrentJob>) {
    let mut p = Pipeline::default();
    let mut current = None;
    for s in &snap.slots {
        match s.status {
            JobStatus::Downloading | JobStatus::Checking => {
                if current.is_none() {
                    current = Some(CurrentJob {
                        id: s.nzo_id.to_string(),
                        name: s.name.clone(),
                        category: s.category.clone(),
                        size_bytes: s.bytes,
                        file_count: s.file_count as u64,
                        article_count: s.article_count,
                        articles_done: s.articles_done,
                        added_at: s.time_added * 1000,
                    });
                }
                p.downloading.push(queue_card(s, snap.speed_bps, true));
            }
            // Everything else (queued, propagating, paused, grabbing, fetching, ...) waits.
            _ => {
                p.queued_total += 1;
                if p.queued.len() < QUEUED_SHOWN {
                    p.queued.push(queue_card(s, snap.speed_bps, false));
                }
            }
        }
    }
    for pp in &snap.post_processing {
        let card = pp_card(pp);
        match pp.status {
            JobStatus::Queued
            | JobStatus::QuickCheck
            | JobStatus::Verifying
            | JobStatus::Repairing => {
                p.repair.push(card);
            }
            JobStatus::Extracting => p.unpack.push(card),
            JobStatus::Moving | JobStatus::Running => p.finishing.push(card),
            _ => {}
        }
    }
    (p, current)
}

// ---- history -------------------------------------------------------------------------------

/// A history row as an overview item. `storage` is made relative to `complete_dir` when it
/// lies inside it.
pub(crate) fn history_item(r: &HistoryRecord, complete_dir: &std::path::Path) -> HistoryItem {
    let storage = std::path::Path::new(&r.storage)
        .strip_prefix(complete_dir)
        .ok()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| r.storage.clone(), |p| p.to_string_lossy().into_owned());
    let repair_lines = r
        .stage_log
        .iter()
        .filter(|s| s.name == "Repair")
        .flat_map(|s| s.actions.iter().map(String::as_str));
    HistoryItem {
        id: r.nzo_id.to_string(),
        name: r.name.clone(),
        category: r.category.clone().unwrap_or_else(|| "*".to_owned()),
        size_bytes: r.bytes,
        status: if r.status == JobStatus::Failed {
            HistoryStatus::Failed
        } else {
            HistoryStatus::Completed
        },
        fail_message: r.fail_message.clone(),
        repaired_blocks: repaired_blocks(repair_lines),
        storage,
        completed_at: r.completed * 1000,
    }
}

// ---- article map ---------------------------------------------------------------------------

/// The sorter-evaluated destination of a job, relative to the complete folder.
pub(crate) fn sort_target(
    sorters: &[Sorter],
    season_sorting: bool,
    name: &str,
    category: &str,
) -> Option<String> {
    if sorters.is_empty() {
        return None;
    }
    let opts = SortOptions {
        enable_season_sorting: season_sorting,
    };
    let sel = select(sorters, Some(category), name, &opts)?;
    eval_sort(&sel.sorter.sort_string, name, &sel.sorter.multipart_label)
        .map(|t| t.trim_matches('/').to_owned())
        .filter(|t| !t.is_empty())
}

/// The API form of the engine's article map.
pub(crate) fn article_map(
    id: &str,
    m: &ArticleMapData,
    sort_target: Option<String>,
    script: Option<String>,
) -> ArticleMap {
    ArticleMap {
        id: id.to_owned(),
        article_count: m.states.len() as u64,
        servers: m
            .servers
            .iter()
            .map(|s| ArticleServer {
                idx: u64::from(s.idx.0),
                id: s.name.clone(),
                display_name: s.display_name.clone(),
            })
            .collect(),
        states: encode_states(&m.states),
        counts: ArticleCounts {
            waiting: m.counts.waiting,
            in_flight: m.counts.in_flight,
            missing: m.counts.missing,
            done: m.counts.done,
            by_server: m.counts.by_server.clone(),
        },
        repair: RepairOutlook {
            missing_articles: m.repair.missing_articles,
            blocks_needed: m.repair.blocks_needed,
            blocks_available: m.repair.blocks_available,
            volumes_postponed: m.repair.volumes_postponed,
        },
        next: NextSteps {
            archive: m.archive.map(|a| match a {
                ArchiveType::Rar => ArchiveKind::Rar,
                ArchiveType::SevenZip => ArchiveKind::SevenZip,
                ArchiveType::Zip => ArchiveKind::Zip,
            }),
            archive_volumes: m.archive_volumes,
            sort_target,
            script: script.filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none")),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fenzbd_core::{NzoId, PostProcessing, Priority, ServerIdx};
    use fenzbd_engine::{ArticleCounts as EngCounts, MapServer, RepairOutlook as EngRepair};
    use fenzbd_store::StageLog;

    fn slot(id: &str, status: JobStatus, bytes: u64, left: u64) -> QueueSlot {
        QueueSlot {
            index: 0,
            nzo_id: NzoId::new(id),
            pp: PostProcessing::Delete,
            priority: Priority::Normal,
            script: None,
            name: id.to_owned(),
            nzb_name: String::new(),
            labels: Vec::new(),
            password: String::new(),
            category: "*".to_owned(),
            bytes,
            bytes_left: left,
            bytes_missing: 0,
            percentage: 0,
            status,
            timeleft_secs: 0,
            avg_stamp: 0,
            time_added: 100,
            url: None,
            propagation_left_min: None,
            direct_unpack: None,
            file_count: 3,
            article_count: 30,
            articles_done: 10,
            propagate_until: None,
        }
    }

    fn pp(id: &str, status: JobStatus, line: &str, progress: Option<f32>) -> PpSlot {
        PpSlot {
            nzo_id: NzoId::new(id),
            name: id.to_owned(),
            nzb_name: String::new(),
            category: "tv".to_owned(),
            pp: PostProcessing::Delete,
            script: None,
            status,
            action_line: line.to_owned(),
            progress,
            work_dir: std::path::PathBuf::new(),
            bytes: 500,
            downloaded: 500,
            time_added: 0,
            download_time: 0,
            url: None,
            fail_message: String::new(),
            md5sum: None,
            password: None,
            duplicate_key: None,
            active: true,
        }
    }

    #[test]
    fn ring_computes_rates_and_wraps() {
        let mut r = SpeedRing::default();
        let t0 = Instant::now();
        r.record(0, t0, &[("a".into(), 1000), ("b".into(), 0)]);
        assert!(
            r.history(&[]).samples.is_empty(),
            "first call is the baseline"
        );
        r.record(
            5000,
            t0 + Duration::from_secs(5),
            &[("a".into(), 6000), ("b".into(), 500)],
        );
        // `a` restarted: its counter went down, so the new value counts as the delta.
        r.record(
            10_000,
            t0 + Duration::from_secs(10),
            &[("a".into(), 250), ("b".into(), 500)],
        );
        let cols = [
            ("b".to_owned(), "B".to_owned()),
            ("a".to_owned(), "A".to_owned()),
            ("z".to_owned(), "Z".to_owned()),
        ];
        let h = r.history(&cols);
        assert_eq!(h.interval_ms, 5000);
        assert_eq!(h.servers.len(), 3);
        assert_eq!(h.samples[0].bps, vec![100, 1000, 0]);
        assert_eq!(
            (h.samples[1].t, h.samples[1].bps.clone()),
            (10_000, vec![0, 50, 0])
        );
        for i in 0..200 {
            r.record(i, t0 + Duration::from_secs(11 + i as u64), &[]);
        }
        assert_eq!(r.history(&[]).samples.len(), 120);
    }

    #[test]
    fn server_states() {
        let cfg = |id: &str, enabled: bool| ServerCfg {
            id: id.to_owned(),
            display_name: id.to_uppercase(),
            priority: 0,
            optional: false,
            required: false,
            enabled,
            connections: 8,
        };
        let now = Instant::now();
        let live = |name: &str, busy: usize, state: ServerState| ServerLiveStats {
            idx: ServerIdx(0),
            name: name.to_owned(),
            active_connections: busy,
            busy_connections: busy,
            bytes_total: 0,
            state,
        };
        let lives = [
            live("busy", 3, ServerState::Active),
            live("idle", 0, ServerState::Active),
            live(
                "bad",
                0,
                ServerState::Inactive {
                    until: now + Duration::from_secs(60),
                    reason: "481 too many connections".into(),
                },
            ),
        ];
        let mut stats = std::collections::BTreeMap::new();
        let mut s = ServerStats {
            day: 42,
            ..ServerStats::default()
        };
        s.articles_tried.insert("2024-01-02".into(), 10);
        s.articles_failed.insert("2024-01-02".into(), 3);
        s.articles_tried.insert("2024-01-01".into(), 99);
        stats.insert("busy".to_owned(), s);
        let out = servers_live(
            &[
                cfg("busy", true),
                cfg("idle", true),
                cfg("bad", true),
                cfg("off", false),
                cfg("new", true),
            ],
            &HashMap::from([("busy".to_owned(), 1234)]),
            &lives,
            &stats,
            "2024-01-02",
            1_000_000,
            now,
        );
        let st: Vec<_> = out.iter().map(|s| s.state).collect();
        assert_eq!(
            st,
            [
                ServerLiveState::Active,
                ServerLiveState::Idle,
                ServerLiveState::Penalised,
                ServerLiveState::Disabled,
                ServerLiveState::Idle,
            ]
        );
        assert_eq!(out[0].connections_busy, 3);
        assert_eq!((out[0].bps, out[0].bytes_today), (1234, 42));
        assert_eq!((out[0].articles_today, out[0].missing_today), (10, 3));
        assert_eq!(out[2].reason.as_deref(), Some("481 too many connections"));
        assert!(
            out[2]
                .retry_at
                .is_some_and(|t| (1_059_000..=1_060_000).contains(&t))
        );
        assert_eq!(out[0].retry_at, None);
        assert_eq!(out[1].connections_total, 8);
    }

    #[test]
    fn pipeline_groups_jobs() {
        let mut waiting = slot("w", JobStatus::Propagating, 100, 100);
        waiting.propagate_until = Some(1700);
        let snap = QueueSnapshot {
            speed_bps: 10,
            slots: vec![
                slot("d", JobStatus::Downloading, 1000, 400),
                slot("q1", JobStatus::Queued, 100, 100),
                waiting,
                slot("q3", JobStatus::Queued, 100, 100),
                slot("q4", JobStatus::Queued, 100, 100),
                slot("p", JobStatus::Paused, 100, 100),
            ],
            post_processing: vec![
                pp("r", JobStatus::Repairing, "Repairing 40%", Some(0.4)),
                pp("u", JobStatus::Extracting, "Unpacking 3/5", None),
                pp("m", JobStatus::Moving, "Moving", None),
                pp("w", JobStatus::Queued, "", None),
            ],
            ..QueueSnapshot::default()
        };
        let (p, cur) = pipeline(&snap);
        let cur = cur.unwrap();
        assert_eq!(
            (
                cur.id.as_str(),
                cur.article_count,
                cur.articles_done,
                cur.added_at
            ),
            ("d", 30, 10, 100_000)
        );
        assert_eq!(p.downloading.len(), 1);
        assert_eq!(p.downloading[0].progress, Some(0.6));
        assert_eq!(p.downloading[0].eta_secs, Some(40));
        assert_eq!(p.queued_total, 5, "the paused job counts too");
        assert!(!p.queued[0].paused);
        assert_eq!(p.queued.len(), 3);
        assert_eq!(p.queued[1].waiting_until, Some(1_700_000));
        assert_eq!(p.queued[0].eta_secs, None);
        assert_eq!(p.repair.len(), 2);
        assert_eq!(p.repair[0].detail.as_deref(), Some("Repairing 40%"));
        assert!((p.repair[0].progress.unwrap() - 0.4).abs() < 1e-6);
        assert_eq!(p.unpack[0].detail.as_deref(), Some("Unpacking 3/5"));
        assert_eq!(p.finishing.len(), 1);
    }

    #[test]
    fn paused_jobs_are_queued_and_counted() {
        let snap = QueueSnapshot {
            slots: vec![slot("p", JobStatus::Paused, 100, 100)],
            ..QueueSnapshot::default()
        };
        let (p, cur) = pipeline(&snap);
        assert!(cur.is_none());
        assert_eq!(
            (p.queued_total, p.queued.len(), p.queued[0].paused),
            (1, 1, true)
        );
    }

    #[test]
    fn history_item_fields() {
        let mut r = HistoryRecord::new(NzoId::new("x"), "n", JobStatus::Completed, 50);
        r.storage = "/complete/tv/Show".into();
        r.bytes = 7;
        r.stage_log = vec![StageLog {
            name: "Repair".into(),
            actions: vec!["[s] Repaired in 3s (38 blocks)".into()],
        }];
        let i = history_item(&r, std::path::Path::new("/complete"));
        assert_eq!(i.storage, "tv/Show");
        assert_eq!(i.repaired_blocks, Some(38));
        assert_eq!(
            (i.completed_at, i.category.as_str(), i.status),
            (50_000, "*", HistoryStatus::Completed)
        );
        r.storage = "/elsewhere/x".into();
        r.stage_log.clear();
        r.status = JobStatus::Failed;
        r.fail_message = "bad".into();
        let i = history_item(&r, std::path::Path::new("/complete"));
        assert_eq!(i.storage, "/elsewhere/x");
        assert_eq!(
            (i.status, i.fail_message.as_str(), i.repaired_blocks),
            (HistoryStatus::Failed, "bad", None)
        );
    }

    #[test]
    fn sort_target_uses_the_matching_sorter() {
        let sorters = [Sorter {
            name: "tv".into(),
            order: 0,
            min_size: 0,
            multipart_label: String::new(),
            sort_string: "%sn/Season %s/%sn - S%0sE%0e - %en.%ext".into(),
            sort_cats: vec!["tv".into()],
            sort_type: vec![fenzbd_sorting::SortType::Tv],
            is_active: true,
        }];
        let name = "Some.Show.S02E05.The.Title.720p.HDTV.x264-GRP";
        let t = sort_target(&sorters, true, name, "tv").unwrap();
        assert!(t.starts_with("Some Show/Season 2/"), "{t}");
        assert_eq!(sort_target(&sorters, true, name, "movies"), None);
        assert_eq!(sort_target(&[], true, name, "tv"), None);
    }

    #[test]
    fn article_map_encoding() {
        let m = ArticleMapData {
            name: "n".into(),
            category: "*".into(),
            script: None,
            states: vec![0, 4, 5],
            servers: vec![MapServer {
                idx: ServerIdx(0),
                name: "a".into(),
                display_name: "A".into(),
            }],
            counts: EngCounts {
                waiting: 1,
                in_flight: 0,
                missing: 0,
                done: 2,
                by_server: vec![2],
            },
            repair: EngRepair::default(),
            archive: Some(ArchiveType::SevenZip),
            archive_volumes: 4,
        };
        let a = article_map("id", &m, None, Some("None".into()));
        assert_eq!((a.article_count, a.states.as_str()), (3, "AAQF"));
        assert_eq!(a.next.archive, Some(ArchiveKind::SevenZip));
        assert_eq!(a.next.script, None);
    }
}
