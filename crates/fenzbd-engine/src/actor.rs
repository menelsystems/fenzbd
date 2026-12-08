//! The engine actor: one task owning all queue state.
//!
//! Inputs: [`Cmd`]s from [`EngineHandle`](crate::EngineHandle)s, [`WorkMsg`]s from
//! [`EngineWork`](crate::EngineWork), and [`Internal`] completions from tasks the actor
//! spawned (file finalisation, post-processing). A 250 ms tick drives timers, persistence of
//! progress, statistics and snapshot publication. Nothing here blocks: filesystem work runs
//! in spawned tasks on blocking threads, the store is written by [`crate::persist`].

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use fenzbd_core::post::{PostOutcome, PostProgress, RetryRequest};
use fenzbd_core::work::{
    ArticleOutcome, ArticleRequest, ArticleResult, FileTarget, ServerEvent, ServerSpec,
};
use fenzbd_core::{Event, JobKey, JobStatus, NzoId, PostProcessing, Priority, ServerIdx};
use fenzbd_store::kv::keys;
use fenzbd_store::{ArticleState, JobProgress, Store};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::clock::Clock;
use crate::config::{EngineConfig, SortDirection, SortField, cat_to_opts, stateless_priority};
use crate::deps::{DiskSpace, DownloaderControl, PostProcessor};
use crate::dispatch::{self, ServerTable};
use crate::ingest::{Prepared, QueueDupes};
use crate::job::{self, HOPELESS_MSG, Settled};
use crate::meter::{Quota, QuotaEvent, StatsAccum};
use crate::model::{ArtState, DuplicateStatus, FilePhase, Job};
use crate::naming::{nzf_id, parse_nzf_id, splitext, unique_name};
use crate::persist::StoreOp;
use crate::queue::{self, FileMove, SwitchTarget};
use crate::records;
use crate::snapshot::{self, Globals};
use crate::types::{FileSlot, FileStatus, PpSlot, QueueSnapshot, ServerSlot, SpeedLimit, Warning};
use crate::work::WorkMsg;

const TICK: Duration = Duration::from_millis(250);
const MAX_WARNINGS: usize = 20;
const PROSPECTIVE_INTERVAL: Duration = Duration::from_secs(1);
const STATS_FLUSH: Duration = Duration::from_secs(10);
const META_FLUSH: Duration = Duration::from_secs(2);
/// How often post-processing may send a job back for more par2 blocks.
const MAX_REFETCHES: u32 = 3;

/// State shared between handles and the actor (read-mostly).
pub(crate) struct Shared {
    pub config: RwLock<Arc<EngineConfig>>,
    pub store: Store,
    pub clock: Arc<dyn Clock>,
    pub pre_queue: Option<Arc<dyn crate::deps::PreQueueHook>>,
    pub duplicate_key: Option<crate::deps::DuplicateKeyFn>,
    pub snapshot: watch::Receiver<Arc<QueueSnapshot>>,
    pub events: broadcast::Sender<Event>,
    pub paused_priorities: RwLock<Vec<Priority>>,
}

impl Shared {
    pub(crate) fn config(&self) -> Arc<EngineConfig> {
        Arc::clone(
            &self
                .config
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }
}

/// Target of a switch request.
#[derive(Debug, Clone)]
pub enum SwitchWith {
    /// Another job.
    Job(NzoId),
    /// A queue index.
    Index(usize),
}

/// Commands from handles.
pub(crate) enum Cmd {
    QueueDupes {
        name: String,
        md5: Option<String>,
        key: Option<String>,
        reply: oneshot::Sender<QueueDupes>,
    },
    Insert {
        prepared: Vec<Prepared>,
        replace: Option<NzoId>,
        history_delete: Option<NzoId>,
        reply: oneshot::Sender<Vec<NzoId>>,
    },
    Placeholder {
        job: Box<Job>,
        reply: oneshot::Sender<NzoId>,
    },
    PlaceholderInfo {
        nzo: NzoId,
        reply: oneshot::Sender<Option<crate::types::AddOptions>>,
    },
    FailUrl {
        nzo: NzoId,
        message: String,
        reply: oneshot::Sender<bool>,
    },
    Pause,
    Resume,
    PauseFor(Duration),
    PauseJobs {
        ids: Vec<NzoId>,
        pause: bool,
        reply: oneshot::Sender<Vec<NzoId>>,
    },
    PauseCategory {
        category: String,
        pause: bool,
    },
    PausePriority {
        priority: Priority,
        pause: bool,
    },
    Delete {
        ids: Option<Vec<NzoId>>,
        search: Option<String>,
        delete_files: bool,
        reply: oneshot::Sender<Vec<NzoId>>,
    },
    Move {
        id: NzoId,
        index: usize,
        reply: oneshot::Sender<Option<usize>>,
    },
    Switch {
        id: NzoId,
        with: SwitchWith,
        reply: oneshot::Sender<Option<(usize, Priority)>>,
    },
    Sort {
        field: SortField,
        dir: SortDirection,
    },
    SetPriority {
        ids: Vec<NzoId>,
        priority: Priority,
        reply: oneshot::Sender<Option<usize>>,
    },
    ChangeCategory {
        ids: Vec<NzoId>,
        category: String,
        reply: oneshot::Sender<usize>,
    },
    ChangeScript {
        ids: Vec<NzoId>,
        script: Option<String>,
        reply: oneshot::Sender<usize>,
    },
    ChangePp {
        ids: Vec<NzoId>,
        pp: PostProcessing,
        reply: oneshot::Sender<usize>,
    },
    Rename {
        id: NzoId,
        name: String,
        password: Option<String>,
        reply: oneshot::Sender<bool>,
    },
    Files {
        id: NzoId,
        reply: oneshot::Sender<Option<Vec<FileSlot>>>,
    },
    DeleteFiles {
        id: NzoId,
        nzf_ids: Vec<String>,
        reply: oneshot::Sender<Vec<String>>,
    },
    MoveFiles {
        id: NzoId,
        nzf_ids: Vec<String>,
        how: FileMove,
        reply: oneshot::Sender<bool>,
    },
    SpeedLimit(SpeedLimit),
    Servers(Vec<ServerSpec>),
    Config(Box<EngineConfig>),
    ResetQuota,
    Disconnect,
    ClearWarnings,
    Warn(String),
    CancelPp {
        ids: Vec<NzoId>,
        reply: oneshot::Sender<Vec<NzoId>>,
    },
    PausePp(bool),
    Flush(oneshot::Sender<()>),
    Shutdown(oneshot::Sender<()>),
}

/// Completions from tasks the actor spawned.
pub(crate) enum Internal {
    FileFinalized {
        key: JobKey,
        file: usize,
        result: Result<Finalized, String>,
    },
    PpProgress(PostProgress),
    PpDone(Box<PostOutcome>),
    Removed,
}

/// Result of closing and renaming a completed file.
#[derive(Debug)]
pub(crate) struct Finalized {
    pub name: String,
    pub size: u64,
    pub is_par2: bool,
    pub par2: Option<Result<crate::par2::Par2Info, String>>,
    pub free_space: Option<u64>,
}

struct PpState {
    status: JobStatus,
    action_line: String,
    progress: Option<f32>,
}

pub(crate) struct Actor {
    shared: Arc<Shared>,
    config: Arc<EngineConfig>,
    store_tx: mpsc::UnboundedSender<StoreOp>,
    writer: Option<tokio::task::JoinHandle<()>>,
    downloader: Arc<dyn DownloaderControl>,
    post: Arc<dyn PostProcessor>,
    clock: Arc<dyn Clock>,
    disk: Arc<dyn DiskSpace>,
    internal_tx: mpsc::UnboundedSender<Internal>,
    cmd_weak: mpsc::WeakSender<Cmd>,
    jobs: HashMap<JobKey, Job>,
    by_id: HashMap<NzoId, JobKey>,
    next_key: u64,
    queue: Vec<JobKey>,
    pp_queue: Vec<JobKey>,
    pp_state: HashMap<JobKey, PpState>,
    pp_running: Option<JobKey>,
    pp_cancel: Option<crate::deps::CancellationToken>,
    pp_paused: bool,
    servers: ServerTable,
    paused: bool,
    pause_until: Option<Instant>,
    speed_limit: SpeedLimit,
    paused_priorities: Vec<Priority>,
    quota: Quota,
    stats: StatsAccum,
    warnings: VecDeque<Warning>,
    work_gen: watch::Sender<u64>,
    snapshot_tx: watch::Sender<Arc<QueueSnapshot>>,
    events: broadcast::Sender<Event>,
    dirty_progress: HashSet<JobKey>,
    dirty_meta: HashSet<JobKey>,
    queue_active: bool,
    last_tick: Instant,
    last_stats_flush: Instant,
    last_meta_flush: Instant,
    last_minute: i64,
}

/// Construction inputs for [`Actor::new`].
pub(crate) struct ActorInit {
    pub shared: Arc<Shared>,
    pub config: Arc<EngineConfig>,
    pub store_tx: mpsc::UnboundedSender<StoreOp>,
    pub writer: tokio::task::JoinHandle<()>,
    pub downloader: Arc<dyn DownloaderControl>,
    pub post: Arc<dyn PostProcessor>,
    pub clock: Arc<dyn Clock>,
    pub disk: Arc<dyn DiskSpace>,
    pub internal_tx: mpsc::UnboundedSender<Internal>,
    pub cmd_weak: mpsc::WeakSender<Cmd>,
    pub servers: Vec<ServerSpec>,
    pub paused: bool,
    pub quota: Quota,
    pub work_gen: watch::Sender<u64>,
    pub snapshot_tx: watch::Sender<Arc<QueueSnapshot>>,
    pub events: broadcast::Sender<Event>,
    pub jobs: Vec<Job>,
}

impl Actor {
    pub(crate) fn new(init: ActorInit) -> Self {
        let mut a = Self {
            shared: init.shared,
            config: init.config,
            store_tx: init.store_tx,
            writer: Some(init.writer),
            downloader: init.downloader,
            post: init.post,
            clock: init.clock,
            disk: init.disk,
            internal_tx: init.internal_tx,
            cmd_weak: init.cmd_weak,
            jobs: HashMap::new(),
            by_id: HashMap::new(),
            next_key: 1,
            queue: Vec::new(),
            pp_queue: Vec::new(),
            pp_state: HashMap::new(),
            pp_running: None,
            pp_cancel: None,
            pp_paused: false,
            servers: ServerTable::new(init.servers),
            paused: init.paused,
            pause_until: None,
            speed_limit: SpeedLimit::Default,
            paused_priorities: Vec::new(),
            quota: init.quota,
            stats: StatsAccum::default(),
            warnings: VecDeque::new(),
            work_gen: init.work_gen,
            snapshot_tx: init.snapshot_tx,
            events: init.events,
            dirty_progress: HashSet::new(),
            dirty_meta: HashSet::new(),
            queue_active: false,
            last_tick: Instant::now(),
            last_stats_flush: Instant::now(),
            last_meta_flush: Instant::now(),
            last_minute: 0,
        };
        let now = a.clock.now();
        for mut job in init.jobs {
            let key = a.alloc_key();
            job.key = key;
            for f in &mut job.files {
                f.target = Arc::new(FileTarget {
                    job: key,
                    ..(*f.target).clone()
                });
            }
            job.retention_excluded = a.servers.retention_excluded(job.avg_stamp, now);
            a.by_id.insert(job.nzo_id.clone(), key);
            if job.status.is_post_processing() {
                a.pp_queue.push(key);
                a.pp_state.insert(
                    key,
                    PpState {
                        status: JobStatus::Queued,
                        action_line: String::new(),
                        progress: None,
                    },
                );
            } else {
                a.queue.push(key);
            }
            a.jobs.insert(key, job);
        }
        a.apply_speed_limit();
        a
    }

    fn alloc_key(&mut self) -> JobKey {
        let k = JobKey(self.next_key);
        self.next_key += 1;
        k
    }

    pub(crate) async fn run(
        mut self,
        mut cmd_rx: mpsc::Receiver<Cmd>,
        mut work_rx: mpsc::UnboundedReceiver<WorkMsg>,
        mut internal_rx: mpsc::UnboundedReceiver<Internal>,
    ) {
        self.startup();
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                Some(msg) = internal_rx.recv() => self.on_internal(msg),
                Some(msg) = work_rx.recv() => {
                    self.on_work(msg);
                    // Drain what's queued so bursts of reports are handled together.
                    while let Ok(msg) = work_rx.try_recv() {
                        self.on_work(msg);
                    }
                }
                cmd = cmd_rx.recv() => match cmd {
                    Some(Cmd::Shutdown(reply)) => {
                        self.shutdown().await;
                        let _ = reply.send(());
                        break;
                    }
                    Some(Cmd::Flush(reply)) => {
                        self.flush_all();
                        let (tx, rx) = oneshot::channel();
                        let _ = self.store_tx.send(StoreOp::Flush(tx));
                        let _ = rx.await;
                        let _ = reply.send(());
                    }
                    Some(cmd) => self.on_cmd(cmd),
                    None => {
                        self.shutdown().await;
                        break;
                    }
                },
                _ = tick.tick() => self.tick(),
            }
        }
    }

    fn startup(&mut self) {
        let _ = self.events.send(Event::Startup);
        // Files whose articles all reported before the restart still need finalising, and
        // jobs left in post-processing are resumed.
        let keys: Vec<JobKey> = self.queue.clone();
        for key in keys {
            let pending: Vec<usize> = self.jobs.get(&key).map_or_else(Vec::new, |j| {
                j.files
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| {
                        !f.removed
                            && !f.postponed
                            && f.phase == FilePhase::Downloading
                            && f.unsettled == 0
                    })
                    .map(|(i, _)| i)
                    .collect()
            });
            for fi in pending {
                self.start_finalize(key, fi);
            }
            self.check_job_done(key);
        }
        self.start_pp_if_idle();
        self.publish(true);
    }

    // ----- small helpers -------------------------------------------------------------

    fn store(&self, op: StoreOp) {
        let _ = self.store_tx.send(op);
    }

    fn wake(&self) {
        self.work_gen.send_modify(|g| *g = g.wrapping_add(1));
    }

    fn warn(&mut self, text: impl Into<String>) {
        let text = text.into();
        tracing::warn!("{text}");
        let _ = self.events.send(Event::Warning(text.clone()));
        self.warnings.push_back(Warning {
            level: "WARNING",
            text,
            time: self.clock.now(),
        });
        while self.warnings.len() > MAX_WARNINGS {
            self.warnings.pop_front();
        }
    }

    fn key_of(&self, id: &NzoId) -> Option<JobKey> {
        self.by_id.get(id).copied()
    }

    fn queued_key(&self, id: &NzoId) -> Option<JobKey> {
        self.key_of(id).filter(|k| self.queue.contains(k))
    }

    fn persist_meta(&self, key: JobKey) {
        if let Some(job) = self.jobs.get(&key) {
            self.store(StoreOp::UpdateJob(Box::new(records::job_record(
                job, false,
            ))));
        }
    }

    fn persist_order(&self) {
        let order: Vec<NzoId> = self
            .queue
            .iter()
            .chain(self.pp_queue.iter())
            .filter_map(|k| self.jobs.get(k).map(|j| j.nzo_id.clone()))
            .collect();
        self.store(StoreOp::SetOrder(order));
    }

    fn set_paused(&mut self, paused: bool) {
        if paused == self.paused {
            return;
        }
        self.paused = paused;
        if !paused {
            self.pause_until = None;
            self.quota.paused_by_quota = false;
        }
        let _ = self.events.send(Event::PauseChanged { paused });
        if self.config.preserve_paused_state {
            self.store(StoreOp::KvSet(
                keys::PAUSED,
                if paused { "1" } else { "0" }.to_owned(),
            ));
        }
        if paused && self.config.autodisconnect && !self.has_forced_jobs() {
            self.downloader.disconnect_all();
        }
        self.wake();
    }

    fn has_forced_jobs(&self) -> bool {
        self.queue.iter().any(|k| {
            self.jobs.get(k).is_some_and(|j| {
                j.priority == Priority::Force
                    && !matches!(j.status, JobStatus::Paused | JobStatus::Grabbing)
            })
        })
    }

    fn apply_speed_limit(&mut self) {
        let (abs, _) = self.effective_limit();
        self.downloader.set_speed_limit((abs > 0).then_some(abs));
    }

    /// `(bytes/s, percent)` of the current limit; 0 = none.
    fn effective_limit(&self) -> (u64, u8) {
        let max = self.config.bandwidth_max;
        match self.speed_limit {
            SpeedLimit::Default => {
                let perc = self.config.bandwidth_perc;
                if max > 0 && perc > 0 && perc < 100 {
                    (max * u64::from(perc) / 100, perc)
                } else {
                    (0, 0)
                }
            }
            SpeedLimit::Percent(p) => {
                if max > 0 {
                    (max * u64::from(p) / 100, p)
                } else {
                    (0, 0)
                }
            }
            SpeedLimit::Bytes(b) => {
                let pct = b
                    .saturating_mul(100)
                    .checked_div(max)
                    .map_or(100, |p| p.min(100) as u8);
                (b, pct)
            }
        }
    }

    // ----- work source -----------------------------------------------------------------

    fn on_work(&mut self, msg: WorkMsg) {
        match msg {
            WorkMsg::NextBatch { server, max, reply } => {
                let batch = self.next_batch(server, max);
                if let Err(batch) = reply.send(batch) {
                    // The connection went away: put the articles back.
                    self.return_requests(&batch);
                }
            }
            WorkMsg::Report(outcomes) => self.apply_outcomes(&outcomes),
            WorkMsg::Server(idx, ev) => self.on_server_event(idx, ev),
        }
    }

    fn next_batch(&mut self, server: ServerIdx, max: usize) -> Vec<ArticleRequest> {
        let mut out = Vec::new();
        if max == 0 || !self.servers.is_active(server) {
            return out;
        }
        let now = self.clock.now();
        let paused = self.paused;
        let top_only = self.config.top_only;
        for i in 0..self.queue.len() {
            let key = self.queue[i];
            let Some(job) = self.jobs.get_mut(&key) else {
                continue;
            };
            if !job.servable(paused, now) {
                continue;
            }
            dispatch::collect(job, server, &self.servers, max, &mut out);
            if top_only || out.len() >= max {
                break;
            }
        }
        out
    }

    fn return_requests(&mut self, batch: &[ArticleRequest]) {
        for r in batch {
            if let Some(job) = self.jobs.get_mut(&r.key.job)
                && let Some(f) = job.files.get_mut(r.key.file as usize)
                && let Some(a) = f.articles.get_mut(r.key.index as usize)
                && matches!(a.state, ArtState::InFlight(_))
            {
                a.state = ArtState::Pending;
                f.in_flight -= 1;
                job.in_flight -= 1;
                job.invalidate(Some(r.key.file as usize), None);
            }
        }
        self.wake();
    }

    fn on_server_event(&mut self, idx: ServerIdx, ev: ServerEvent) {
        let now = self.clock.now();
        match ev {
            ServerEvent::Active => {
                if let Some(s) = self.servers.get_mut(idx) {
                    s.error = None;
                }
                if self.servers.set_active(idx, true) {
                    self.server_table_changed();
                }
            }
            ServerEvent::Inactive {
                reason,
                retry_after,
            } => {
                if let Some(s) = self.servers.get_mut(idx) {
                    s.error = Some(reason);
                    s.inactive_until =
                        Some(now + i64::try_from(retry_after.as_secs()).unwrap_or(i64::MAX / 2));
                }
                if self.servers.set_active(idx, false) {
                    self.server_table_changed();
                }
            }
            ServerEvent::RequiredServerDown {
                reason,
                resume_after,
            } => {
                if let Some(s) = self.servers.get_mut(idx) {
                    s.error = Some(reason.clone());
                }
                self.warn(format!("Required server unavailable: {reason}"));
                self.pause_for(resume_after);
            }
            ServerEvent::Warning(text) => {
                if let Some(s) = self.servers.get_mut(idx) {
                    s.warning = Some(text.clone());
                }
                self.warn(text);
            }
            other => tracing::debug!(?other, "unhandled server event"),
        }
    }

    fn server_table_changed(&mut self) {
        let now = self.clock.now();
        for job in self.jobs.values_mut() {
            job.retention_excluded = self.servers.retention_excluded(job.avg_stamp, now);
            job.invalidate_all();
        }
        self.wake();
    }

    // ----- outcomes ------------------------------------------------------------------

    fn apply_outcomes(&mut self, outcomes: &[ArticleOutcome]) {
        let now = self.clock.now();
        let day = self.clock.local_day(now);
        let max_tries = self.config.max_art_tries();
        let mut wake = false;
        let mut finished_files: Vec<(JobKey, usize)> = Vec::new();
        let mut first_phase_done: Vec<JobKey> = Vec::new();
        let mut failed_jobs: HashSet<JobKey> = HashSet::new();
        let mut write_errors: Vec<(String, bool)> = Vec::new();
        let mut quota_events = Vec::new();
        for o in outcomes {
            let server_name = self.servers.name(o.server).map(str::to_owned);
            let answered = matches!(
                o.result,
                ArticleResult::Written { .. }
                    | ArticleResult::Exists
                    | ArticleResult::NotFound
                    | ArticleResult::Undecodable
            );
            if let Some(ev) = self.quota.consume(o.wire_bytes) {
                quota_events.push(ev);
            }
            let key = o.key.job;
            let downloading = self.jobs.get(&key).is_some_and(|j| {
                !j.status.is_post_processing()
                    && !j.ending
                    && j.files
                        .get(o.key.file as usize)
                        .is_some_and(|f| !f.removed && f.phase == FilePhase::Downloading)
            });
            let Some(job) = self.jobs.get_mut(&key).filter(|_| downloading) else {
                if let Some(name) = &server_name {
                    self.stats.record(name, &day, o.wire_bytes, answered, false);
                }
                continue;
            };
            let ap = job::apply_outcome(job, o, &self.servers, max_tries);
            if let Some(name) = &server_name {
                self.stats.record(
                    name,
                    &day,
                    o.wire_bytes,
                    answered && !ap.stale,
                    ap.server_failed,
                );
                if o.wire_bytes > 0 {
                    *job.server_bytes.entry(name.clone()).or_default() += o.wire_bytes;
                }
            }
            if ap.stale {
                continue;
            }
            let nzo = job.nzo_id.clone();
            if let Some((fi, number, how)) = ap.settled {
                let state = match how {
                    Settled::Done => ArticleState::Done,
                    Settled::Failed => ArticleState::Failed,
                };
                let left = job.files[fi].bytes_left;
                let _ = self.store_tx.send(StoreOp::Article {
                    nzo: nzo.clone(),
                    file: fi as u32,
                    number,
                    state,
                });
                let _ = self.store_tx.send(StoreOp::FileLeft {
                    nzo: nzo.clone(),
                    file: fi as u32,
                    left,
                });
            }
            if let Some((fi, number, tried)) = ap.tried {
                let _ = self.store_tx.send(StoreOp::Tried {
                    nzo: nzo.clone(),
                    file: fi as u32,
                    number,
                    tried,
                });
            }
            if let Some(fi) = ap.first_info {
                let f = &mut job.files[fi];
                let expected = f.yenc_size;
                if expected.is_some() && f.target.expected_size.is_none() {
                    f.target = Arc::new(FileTarget {
                        expected_size: expected,
                        ..(*f.target).clone()
                    });
                }
                let _ = self.store_tx.send(StoreOp::UpdateFile {
                    nzo: nzo.clone(),
                    file: fi as u32,
                    record: Box::new(records::file_record(&job.files[fi], false)),
                });
                self.dirty_meta.insert(key);
            }
            if ap.first_phase_complete {
                first_phase_done.push(key);
            }
            if ap.failed {
                failed_jobs.insert(key);
            }
            if let Some(fi) = ap.file_done {
                finished_files.push((key, fi));
            }
            if let Some(e) = ap.write_error {
                write_errors.push(e);
            }
            wake |= ap.requeued;
            self.dirty_progress.insert(key);
        }

        for (reason, disk_full) in write_errors.into_iter().take(1) {
            if disk_full {
                self.warn("Disk full! Forcing Pause");
                let _ = self.events.send(Event::DiskFull);
            } else {
                self.warn(format!("Disk error on creating file: {reason}"));
            }
            self.set_paused(true);
        }
        for ev in quota_events {
            match ev {
                QuotaEvent::Warn(level) => self.warn(format!("Quota {level}% used")),
                QuotaEvent::Exhausted => {
                    self.warn("Quota spent, pausing downloading");
                    self.set_paused(true);
                    self.quota.paused_by_quota = true;
                }
            }
            self.store(StoreOp::Quota(self.quota.state.clone()));
        }
        for key in first_phase_done {
            let hopeless = self.jobs.get(&key).is_some_and(|j| {
                self.config.fail_hopeless && self.config.fast_fail && job::fast_fail_hopeless(j)
            });
            if hopeless {
                self.end_job_now(key, Some(HOPELESS_MSG.to_owned()));
            }
        }
        for key in failed_jobs {
            let Some(job) = self.jobs.get_mut(&key) else {
                continue;
            };
            if job.ending || job.precheck {
                continue;
            }
            if self.config.fail_hopeless
                && job::availability_hopeless(job, self.config.req_completion_rate)
            {
                self.end_job_now(key, Some(HOPELESS_MSG.to_owned()));
                continue;
            }
            let due = job
                .last_prospective
                .is_none_or(|t| t.elapsed() >= PROSPECTIVE_INTERVAL);
            if due {
                job.last_prospective = Some(Instant::now());
                if !job::prospective_add(job).is_empty() {
                    self.dirty_meta.insert(key);
                    wake = true;
                }
            }
        }
        for (key, fi) in finished_files {
            self.start_finalize(key, fi);
        }
        if wake {
            self.wake();
        }
    }

    // ----- file completion -----------------------------------------------------------

    fn start_finalize(&mut self, key: JobKey, fi: usize) {
        let rules = self.config.fs_rules.clone();
        let Some(job) = self.jobs.get_mut(&key) else {
            return;
        };
        let Some(f) = job.files.get_mut(fi) else {
            return;
        };
        if f.phase != FilePhase::Downloading || f.unsettled != 0 {
            return;
        }
        f.phase = FilePhase::Finalizing;
        f.crc32 = f.combined_crc32();
        job.finalizing += 1;
        let name = job::reserve_final_name(job, fi, &rules);
        let f = &job.files[fi];
        let target = Arc::clone(&f.target);
        let expected = f
            .yenc_size
            .or_else(|| job.par2.files.get(&name.to_lowercase()).map(|(_, s)| *s));
        let work_dir = job.work_dir.clone();
        let precheck = job.precheck;
        let downloader = Arc::clone(&self.downloader);
        let disk = Arc::clone(&self.disk);
        let tx = self.internal_tx.clone();
        let incomplete = self.config.incomplete_dir.clone();
        let check_free = self.config.download_free > 0;
        let taken: HashSet<String> = job
            .used_names
            .iter()
            .filter(|n| **n != name)
            .cloned()
            .collect();
        tokio::spawn(async move {
            let result = if precheck {
                Ok(Finalized {
                    name,
                    size: 0,
                    is_par2: false,
                    par2: None,
                    free_space: None,
                })
            } else {
                match downloader.close_file(&target).await {
                    Err(e) => Err(format!("closing {}: {e}", target.part_path.display())),
                    Ok(()) => tokio::task::spawn_blocking(move || {
                        let mut r =
                            finalize_fs(&target.part_path, &work_dir, &name, expected, &taken);
                        if let Ok(fin) = &mut r
                            && check_free
                        {
                            fin.free_space = disk.available(&incomplete).ok();
                        }
                        r
                    })
                    .await
                    .unwrap_or_else(|e| Err(e.to_string())),
                }
            };
            let _ = tx.send(Internal::FileFinalized {
                key,
                file: fi,
                result,
            });
        });
    }

    fn on_finalized(&mut self, key: JobKey, fi: usize, result: Result<Finalized, String>) {
        let Some(job) = self.jobs.get_mut(&key) else {
            return;
        };
        job.finalizing = job.finalizing.saturating_sub(1);
        let Some(f) = job.files.get_mut(fi) else {
            return;
        };
        let mut warning = None;
        let mut low_space = false;
        let fin = match result {
            Ok(fin) => fin,
            Err(e) => {
                warning = Some(format!("Could not finish file {}: {e}", f.subject_name));
                Finalized {
                    name: f.subject_name.clone(),
                    size: 0,
                    is_par2: false,
                    par2: None,
                    free_space: None,
                }
            }
        };
        f.phase = FilePhase::Complete;
        f.final_size = fin.size;
        if f.final_name.is_none() {
            f.final_name = Some(fin.name.clone());
        }
        if fin.name != f.subject_name {
            job.renames.insert(fin.name.clone(), f.subject_name.clone());
        }
        job.used_names.insert(fin.name.clone());
        let nzo = job.nzo_id.clone();
        let crc = f.crc32;
        let md5 = f.md5_16k;
        let damaged = f.failed_articles > 0;
        let is_par2_name = f.is_par2();
        if fin.is_par2 && f.par2.is_none() {
            // An obfuscated par2 file: treat it as the index of a set named after it.
            let (stem, _) = splitext(&fin.name);
            f.par2 = Some(crate::model::Par2Name {
                set: stem.to_lowercase(),
                blocks: None,
            });
        }
        let set = f.par2.as_ref().map(|p| p.set.clone()).unwrap_or_else(|| {
            let (stem, _) = splitext(&fin.name);
            stem.to_lowercase()
        });
        let _ = self.store_tx.send(StoreOp::FinishFile {
            nzo: nzo.clone(),
            file: fi as u32,
            crc32: crc,
            md5,
        });
        let _ = self.store_tx.send(StoreOp::UpdateFile {
            nzo,
            file: fi as u32,
            record: Box::new(records::file_record(&job.files[fi], false)),
        });
        let mut wake = false;
        if let Some(par2) = fin.par2 {
            match par2 {
                Ok(info) => {
                    job::apply_par2_info(job, &set, &info);
                    // Better file sizes for files still downloading.
                    for g in job
                        .files
                        .iter_mut()
                        .filter(|g| g.phase == FilePhase::Downloading)
                    {
                        if let Some((_, size)) = job.par2.files.get(&g.subject_name.to_lowercase())
                            && g.target.expected_size != Some(*size)
                            && g.yenc_size.is_none()
                        {
                            g.target = Arc::new(FileTarget {
                                expected_size: Some(*size),
                                ..(*g.target).clone()
                            });
                        }
                    }
                }
                Err(e) => {
                    tracing::info!("par2 file {} unreadable: {e}", fin.name);
                    if job.pp.repair() && job::promote_next_volume(job, &set).is_some() {
                        wake = true;
                    }
                }
            }
        } else if damaged
            && is_par2_name
            && job.pp.repair()
            && job::promote_next_volume(job, &set).is_some()
        {
            wake = true;
        }
        if damaged && !is_par2_name && !job.precheck && !job.ending {
            if !job::prospective_add(job).is_empty() {
                wake = true;
            }
            if self.config.fail_hopeless && job::blocks_beyond_recovery(job) {
                self.dirty_meta.insert(key);
                self.end_job_now(key, Some(HOPELESS_MSG.to_owned()));
            }
        }
        if let Some(free) = fin.free_space
            && free < self.config.download_free
        {
            low_space = true;
        }
        self.dirty_meta.insert(key);
        if let Some(w) = warning {
            self.warn(w);
        }
        if low_space && !self.paused {
            self.warn("Too little diskspace forcing PAUSE");
            let _ = self.events.send(Event::DiskFull);
            self.set_paused(true);
        }
        if wake {
            self.wake();
        }
        self.check_job_done(key);
    }

    fn check_job_done(&mut self, key: JobKey) {
        let Some(job) = self.jobs.get(&key) else {
            return;
        };
        if job.status.is_post_processing()
            || matches!(job.status, JobStatus::Grabbing | JobStatus::Fetching)
        {
            return;
        }
        if job.files.is_empty() || !job.download_finished() {
            return;
        }
        self.finish_download(key);
    }

    /// Ends a job early (Stop priority, hopeless): completes files that have data, drops the
    /// rest, then hands it to post-processing.
    fn end_job_now(&mut self, key: JobKey, fail: Option<String>) {
        let Some(job) = self.jobs.get_mut(&key) else {
            return;
        };
        if job.ending || job.status.is_post_processing() {
            return;
        }
        job.ending = true;
        if let Some(msg) = fail {
            job.fail_message = msg;
        }
        let mut to_finalize = Vec::new();
        for (fi, f) in job.files.iter_mut().enumerate() {
            if f.removed || f.postponed || f.phase != FilePhase::Downloading {
                continue;
            }
            let has_data = f.articles.iter().any(|a| a.state == ArtState::Done);
            // Abandon what's not in flight; in-flight reports arrive as stale later.
            for a in &mut f.articles {
                if a.state == ArtState::Pending {
                    a.state = ArtState::Failed;
                }
            }
            f.unsettled = 0;
            f.in_flight = 0;
            if has_data {
                to_finalize.push(fi);
            }
        }
        job.in_flight = 0;
        for fi in to_finalize {
            self.start_finalize(key, fi);
        }
        self.dirty_meta.insert(key);
        self.check_job_done(key);
    }

    fn finish_download(&mut self, key: JobKey) {
        let now = self.clock.now();
        let Some(job) = self.jobs.get_mut(&key) else {
            return;
        };
        if job.precheck && job.fail_message.is_empty() {
            job::reset_after_precheck(job);
            job.status = JobStatus::Queued;
            self.persist_meta(key);
            self.wake();
            return;
        }
        job.status = JobStatus::QuickCheck;
        job.ending = false;
        let name = job.name.clone();
        let nzo = job.nzo_id.clone();
        self.queue.retain(|k| *k != key);
        self.pp_queue.push(key);
        self.pp_state.insert(
            key,
            PpState {
                status: JobStatus::Queued,
                action_line: String::new(),
                progress: None,
            },
        );
        self.persist_meta(key);
        self.persist_order();
        let _ = now;
        let _ = self
            .events
            .send(Event::PostProcessingStarted { nzo_id: nzo, name });
        self.check_queue_finished();
        self.start_pp_if_idle();
        self.publish(true);
    }

    fn check_queue_finished(&mut self) {
        let active = self.queue.iter().any(|k| {
            self.jobs
                .get(k)
                .is_some_and(|j| matches!(j.status, JobStatus::Queued | JobStatus::Checking))
        });
        if self.queue_active && !active {
            let _ = self.events.send(Event::QueueFinished);
            if self.config.autodisconnect {
                self.downloader.disconnect_all();
            }
        }
        self.queue_active = active;
    }

    // ----- post-processing -----------------------------------------------------------

    fn start_pp_if_idle(&mut self) {
        if self.pp_running.is_some() || self.pp_paused {
            return;
        }
        let Some(&key) = self.pp_queue.first() else {
            return;
        };
        let Some(job) = self.jobs.get(&key) else {
            self.pp_queue.remove(0);
            return;
        };
        let post_job = records::post_job(job, self.clock.now());
        self.pp_running = Some(key);
        let cancel = crate::deps::CancellationToken::new();
        self.pp_cancel = Some(cancel.clone());
        if let Some(st) = self.pp_state.get_mut(&key) {
            st.status = JobStatus::QuickCheck;
        }
        let post = Arc::clone(&self.post);
        let tx = self.internal_tx.clone();
        tokio::spawn(async move {
            let (ptx, mut prx) = mpsc::channel::<PostProgress>(16);
            let fwd_tx = tx.clone();
            let forward = tokio::spawn(async move {
                while let Some(p) = prx.recv().await {
                    let _ = fwd_tx.send(Internal::PpProgress(p));
                }
            });
            let outcome = post.process(post_job, ptx, cancel).await;
            let _ = forward.await;
            let _ = tx.send(Internal::PpDone(Box::new(outcome)));
        });
    }

    fn on_pp_done(&mut self, outcome: &PostOutcome) {
        let Some(key) = self.key_of(&outcome.nzo_id) else {
            self.pp_running = None;
            self.start_pp_if_idle();
            return;
        };
        if self.pp_running == Some(key) {
            self.pp_running = None;
            self.pp_cancel = None;
        }
        self.pp_state.remove(&key);
        self.pp_queue.retain(|k| *k != key);
        // More par2 blocks requested: back to the queue.
        if let Some(RetryRequest::FetchMoreBlocks { set, blocks }) = &outcome.retry
            && let Some(job) = self.jobs.get_mut(&key)
            && job.refetches < MAX_REFETCHES
            && job::promote_blocks(job, set, *blocks) > 0
        {
            job.refetches += 1;
            job.status = JobStatus::Queued;
            job.fail_message.clear();
            let p = job.priority;
            queue::insert(
                &mut self.queue,
                key,
                |k| self.jobs.get(&k).map_or(Priority::Normal, |j| j.priority),
                p,
            );
            self.persist_meta(key);
            self.persist_order();
            self.queue_active = true;
            self.wake();
            self.start_pp_if_idle();
            self.publish(true);
            return;
        }
        let now = self.clock.now();
        let Some(job) = self.jobs.remove(&key) else {
            return;
        };
        self.by_id.remove(&job.nzo_id);
        let record = records::history_record(&job, Some(outcome), now);
        self.store(StoreOp::FinishJob {
            nzo: job.nzo_id.clone(),
            record: Box::new(record),
            script_log: outcome.script_log.clone(),
        });
        let success = outcome.status == JobStatus::Completed;
        let _ = self.events.send(Event::JobFinished {
            nzo_id: job.nzo_id.clone(),
            name: if outcome.final_name.is_empty() {
                job.name.clone()
            } else {
                outcome.final_name.clone()
            },
            category: job.category.clone(),
            status: outcome.status,
            fail_message: outcome.fail_message.clone(),
        });
        self.handle_duplicate_alternatives(&job, success);
        for path in &outcome.new_nzbs {
            self.spawn_add_file(path.clone(), &job);
        }
        self.start_pp_if_idle();
        self.publish(true);
    }

    fn spawn_add_file(&self, path: PathBuf, parent: &Job) {
        let Some(tx) = self.cmd_weak.upgrade() else {
            return;
        };
        let handle = crate::handle::EngineHandle::from_parts(tx, Arc::clone(&self.shared));
        let opts = crate::types::AddOptions {
            category: Some(parent.category.clone()),
            pp: Some(parent.pp),
            script: parent.script.clone(),
            priority: parent.priority,
            ..Default::default()
        };
        tokio::spawn(async move {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            match tokio::fs::read(&path).await {
                Ok(data) => {
                    if let Err(e) = handle.add_nzb(data, name, opts).await {
                        tracing::warn!("adding NZB {} from download failed: {e}", path.display());
                    }
                }
                Err(e) => tracing::warn!("reading NZB {} failed: {e}", path.display()),
            }
        });
    }

    /// sabnzbd `handle_duplicate_alternatives` (simplified): when a job fails, resume the next
    /// paused alternative with the same name, md5 or smart key; on success, alternatives are
    /// relabelled as duplicates.
    fn handle_duplicate_alternatives(&mut self, done: &Job, success: bool) {
        let matches = |j: &Job| {
            matches!(
                j.duplicate,
                Some(
                    DuplicateStatus::DuplicateAlternative
                        | DuplicateStatus::SmartDuplicateAlternative
                )
            ) && (j.name.eq_ignore_ascii_case(&done.name)
                || (j.md5sum.is_some() && j.md5sum == done.md5sum)
                || (j.duplicate_key.is_some() && j.duplicate_key == done.duplicate_key))
        };
        let candidates: Vec<JobKey> = self
            .queue
            .iter()
            .copied()
            .filter(|k| self.jobs.get(k).is_some_and(matches))
            .collect();
        if success {
            for k in candidates {
                if let Some(j) = self.jobs.get_mut(&k) {
                    j.duplicate = Some(match j.duplicate {
                        Some(DuplicateStatus::SmartDuplicateAlternative) => {
                            DuplicateStatus::SmartDuplicate
                        }
                        _ => DuplicateStatus::Duplicate,
                    });
                    self.dirty_meta.insert(k);
                }
            }
        } else if let Some(k) = candidates.first().copied()
            && let Some(j) = self.jobs.get_mut(&k)
        {
            j.duplicate = None;
            if j.status == JobStatus::Paused {
                j.status = JobStatus::Queued;
            }
            self.persist_meta(k);
            self.wake();
        }
    }

    // ----- internal ------------------------------------------------------------------

    fn on_internal(&mut self, msg: Internal) {
        match msg {
            Internal::FileFinalized { key, file, result } => self.on_finalized(key, file, result),
            Internal::PpProgress(p) => {
                if let Some(key) = self.key_of(&p.nzo_id)
                    && let Some(st) = self.pp_state.get_mut(&key)
                {
                    st.status = p.status;
                    st.action_line = p.action_line;
                    st.progress = p.progress;
                }
            }
            Internal::PpDone(o) => self.on_pp_done(&o),
            Internal::Removed => {}
        }
    }

    // ----- commands ------------------------------------------------------------------

    fn on_cmd(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::QueueDupes {
                name,
                md5,
                key,
                reply,
            } => {
                let mut d = QueueDupes::default();
                for k in self.queue.iter().chain(self.pp_queue.iter()) {
                    let Some(j) = self.jobs.get(k) else { continue };
                    if matches!(
                        j.duplicate,
                        Some(
                            DuplicateStatus::DuplicateAlternative
                                | DuplicateStatus::SmartDuplicateAlternative
                        )
                    ) {
                        continue;
                    }
                    if j.name.eq_ignore_ascii_case(&name) || (md5.is_some() && j.md5sum == md5) {
                        d.name_or_md5 = true;
                    }
                    if key.is_some() && j.duplicate_key == key {
                        d.smart = true;
                    }
                }
                let _ = reply.send(d);
            }
            Cmd::Insert {
                prepared,
                replace,
                history_delete,
                reply,
            } => {
                if let Some(id) = history_delete {
                    self.store(StoreOp::HistoryDelete(vec![id]));
                }
                let mut ids = Vec::new();
                let mut replace = replace;
                for p in prepared {
                    ids.push(self.insert(p, replace.take()));
                }
                let _ = reply.send(ids);
            }
            Cmd::Placeholder { job, reply } => {
                let id = job.nzo_id.clone();
                let mut job = *job;
                let key = self.alloc_key();
                job.key = key;
                self.store(StoreOp::InsertJob {
                    record: Box::new(records::job_record(&job, true)),
                    at: fenzbd_store::InsertAt::Bottom,
                });
                let p = job.priority;
                self.by_id.insert(id.clone(), key);
                self.jobs.insert(key, job);
                queue::insert(
                    &mut self.queue,
                    key,
                    |k| self.jobs.get(&k).map_or(Priority::Normal, |j| j.priority),
                    p,
                );
                self.persist_order();
                self.publish(true);
                let _ = reply.send(id);
            }
            Cmd::PlaceholderInfo { nzo, reply } => {
                let info = self
                    .queued_key(&nzo)
                    .and_then(|k| self.jobs.get(&k))
                    .filter(|j| j.status == JobStatus::Grabbing)
                    .map(|j| crate::types::AddOptions {
                        name: (j.name != j.url.clone().unwrap_or_default()).then(|| j.name.clone()),
                        password: j.password.clone(),
                        category: Some(j.category.clone()),
                        pp: Some(j.pp),
                        script: j.script.clone(),
                        priority: j.priority,
                        url: j.url.clone(),
                        nzo_id: Some(j.nzo_id.clone()),
                        skip_dupe_check: false,
                    });
                let _ = reply.send(info);
            }
            Cmd::FailUrl {
                nzo,
                message,
                reply,
            } => {
                let ok = if let Some(key) = self.queued_key(&nzo) {
                    self.queue.retain(|k| *k != key);
                    if let Some(job) = self.jobs.remove(&key) {
                        self.by_id.remove(&job.nzo_id);
                        let mut record = records::history_record(&job, None, self.clock.now());
                        record.fail_message.clone_from(&message);
                        record.report = "future".to_owned();
                        self.store(StoreOp::FinishJob {
                            nzo: job.nzo_id.clone(),
                            record: Box::new(record),
                            script_log: None,
                        });
                        let _ = self.events.send(Event::JobFinished {
                            nzo_id: job.nzo_id.clone(),
                            name: job.name.clone(),
                            category: job.category.clone(),
                            status: JobStatus::Failed,
                            fail_message: message,
                        });
                    }
                    true
                } else {
                    false
                };
                self.publish(true);
                let _ = reply.send(ok);
            }
            Cmd::Pause => {
                self.pause_until = None;
                self.set_paused(true);
            }
            Cmd::Resume => {
                self.pause_until = None;
                self.set_paused(false);
            }
            Cmd::PauseFor(d) => self.pause_for(d),
            Cmd::PauseJobs { ids, pause, reply } => {
                for id in &ids {
                    if let Some(key) = self.queued_key(id) {
                        self.pause_job(key, pause);
                    }
                }
                let _ = reply.send(ids);
            }
            Cmd::PauseCategory { category, pause } => {
                let keys: Vec<JobKey> = self
                    .queue
                    .iter()
                    .copied()
                    .filter(|k| {
                        self.jobs
                            .get(k)
                            .is_some_and(|j| j.category.eq_ignore_ascii_case(&category))
                    })
                    .collect();
                for k in keys {
                    self.pause_job_raw(k, pause);
                }
            }
            Cmd::PausePriority { priority, pause } => {
                if pause {
                    if !self.paused_priorities.contains(&priority) {
                        self.paused_priorities.push(priority);
                    }
                } else {
                    self.paused_priorities.retain(|p| *p != priority);
                }
                *self
                    .shared
                    .paused_priorities
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) =
                    self.paused_priorities.clone();
                let keys: Vec<JobKey> = self
                    .queue
                    .iter()
                    .copied()
                    .filter(|k| self.jobs.get(k).is_some_and(|j| j.priority == priority))
                    .collect();
                for k in keys {
                    self.pause_job_raw(k, pause);
                }
            }
            Cmd::Delete {
                ids,
                search,
                delete_files,
                reply,
            } => {
                let keys: Vec<JobKey> = match ids {
                    Some(ids) => ids.iter().filter_map(|id| self.queued_key(id)).collect(),
                    None => {
                        let s = search.map(|s| s.to_lowercase());
                        self.queue
                            .iter()
                            .copied()
                            .filter(|k| {
                                self.jobs.get(k).is_some_and(|j| {
                                    s.as_ref()
                                        .is_none_or(|s| j.name.to_lowercase().contains(s.as_str()))
                                })
                            })
                            .collect()
                    }
                };
                let mut removed = Vec::new();
                for k in keys {
                    if let Some(id) = self.remove_job(k, delete_files) {
                        removed.push(id);
                    }
                }
                self.check_queue_finished();
                self.publish(true);
                let _ = reply.send(removed);
            }
            Cmd::Move { id, index, reply } => {
                let r = self
                    .queued_key(&id)
                    .and_then(|k| queue::move_to(&mut self.queue, k, index));
                if r.is_some() {
                    self.persist_order();
                    self.wake();
                }
                let _ = reply.send(r);
            }
            Cmd::Switch { id, with, reply } => {
                let r = self.switch(&id, with);
                let _ = reply.send(r);
            }
            Cmd::Sort { field, dir } => {
                self.sort(field, dir);
            }
            Cmd::SetPriority {
                ids,
                priority,
                reply,
            } => {
                let mut pos = None;
                for id in &ids {
                    pos = self
                        .queued_key(id)
                        .and_then(|k| self.set_priority(k, priority));
                }
                let _ = reply.send(pos);
            }
            Cmd::ChangeCategory {
                ids,
                category,
                reply,
            } => {
                let mut n = 0;
                for id in &ids {
                    let Some(k) = self.key_of(id) else { continue };
                    let r =
                        cat_to_opts(&self.config, Some(&category), None, None, Priority::Default);
                    if let Some(j) = self.jobs.get_mut(&k) {
                        j.category = r.category;
                        j.script = r.script;
                        j.pp = r.pp;
                        n += 1;
                    }
                    self.persist_meta(k);
                    if self.queue.contains(&k) {
                        self.set_priority(k, r.priority);
                    }
                }
                self.publish(true);
                let _ = reply.send(n);
            }
            Cmd::ChangeScript { ids, script, reply } => {
                let n = self.update_jobs(&ids, |j| j.script.clone_from(&script));
                let _ = reply.send(n);
            }
            Cmd::ChangePp { ids, pp, reply } => {
                let n = self.update_jobs(&ids, |j| j.pp = pp);
                let _ = reply.send(n);
            }
            Cmd::Rename {
                id,
                name,
                password,
                reply,
            } => {
                let rules = self.config.fs_rules.clone();
                let n = self.update_jobs(std::slice::from_ref(&id), |j| {
                    let parsed = fenzbd_nzb::JobName::from_job_name_with(&name, &rules);
                    j.name = parsed.name;
                    if let Some(p) = password.clone().or(parsed.password) {
                        j.password = Some(p).filter(|p| !p.is_empty());
                    }
                });
                let _ = reply.send(n > 0);
            }
            Cmd::Files { id, reply } => {
                let _ = reply.send(
                    self.key_of(&id)
                        .and_then(|k| self.jobs.get(&k))
                        .map(file_slots),
                );
            }
            Cmd::DeleteFiles { id, nzf_ids, reply } => {
                let r = self.delete_files(&id, &nzf_ids);
                let _ = reply.send(r);
            }
            Cmd::MoveFiles {
                id,
                nzf_ids,
                how,
                reply,
            } => {
                let ok = if let Some(k) = self.queued_key(&id)
                    && let Some(j) = self.jobs.get_mut(&k)
                {
                    let sel: Vec<u32> = nzf_ids.iter().filter_map(|s| parse_nzf_id(s)).collect();
                    queue::move_bulk(&mut j.order, &sel, how);
                    j.invalidate_all();
                    self.dirty_meta.insert(k);
                    true
                } else {
                    false
                };
                let _ = reply.send(ok);
            }
            Cmd::SpeedLimit(l) => {
                self.speed_limit = l;
                self.apply_speed_limit();
                self.publish(true);
            }
            Cmd::Servers(specs) => {
                self.servers = ServerTable::new(specs.clone());
                self.downloader.reconfigure(specs);
                // Indices may have been reassigned: forget per-article server history.
                for job in self.jobs.values_mut() {
                    for f in &mut job.files {
                        for a in &mut f.articles {
                            a.tried.clear();
                            a.conn_failures = 0;
                        }
                    }
                    self.store_tx
                        .send(StoreOp::ResetTried(job.nzo_id.clone()))
                        .ok();
                }
                self.server_table_changed();
                self.publish(true);
            }
            Cmd::Config(cfg) => {
                let cfg: Arc<EngineConfig> = Arc::from(cfg);
                self.quota
                    .reconfigure(cfg.quota.clone(), self.clock.as_ref());
                *self
                    .shared
                    .config
                    .write()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::clone(&cfg);
                self.config = cfg;
                self.apply_speed_limit();
                let now = self.clock.now();
                let delay = i64::try_from(self.config.propagation_delay.as_secs()).unwrap_or(0);
                for job in self.jobs.values_mut() {
                    job.propagate_until =
                        (delay > 0 && job.avg_stamp + delay > now).then_some(job.avg_stamp + delay);
                    job.invalidate_all();
                }
                self.wake();
                self.publish(true);
            }
            Cmd::ResetQuota => {
                let now = self.clock.now();
                if self.quota.maybe_reset(now, true, self.clock.as_ref()) {
                    self.after_quota_reset();
                }
            }
            Cmd::Disconnect => self.downloader.disconnect_all(),
            Cmd::ClearWarnings => {
                self.warnings.clear();
                self.publish(true);
            }
            Cmd::Warn(text) => self.warn(text),
            Cmd::CancelPp { ids, reply } => {
                let mut done = Vec::new();
                for id in ids {
                    let Some(k) = self.key_of(&id) else { continue };
                    if !self.pp_queue.contains(&k) {
                        continue;
                    }
                    if self.pp_running == Some(k) {
                        if let Some(c) = &self.pp_cancel {
                            c.cancel();
                        }
                        done.push(id);
                        continue;
                    }
                    self.pp_queue.retain(|x| *x != k);
                    self.pp_state.remove(&k);
                    if let Some(mut job) = self.jobs.remove(&k) {
                        self.by_id.remove(&job.nzo_id);
                        job.fail_message = "PostProcessing was aborted".to_owned();
                        let record = records::history_record(&job, None, self.clock.now());
                        self.store(StoreOp::FinishJob {
                            nzo: job.nzo_id.clone(),
                            record: Box::new(record),
                            script_log: None,
                        });
                    }
                    done.push(id);
                }
                self.publish(true);
                let _ = reply.send(done);
            }
            Cmd::PausePp(p) => {
                self.pp_paused = p;
                if !p {
                    self.start_pp_if_idle();
                }
                self.publish(true);
            }
            Cmd::Flush(_) | Cmd::Shutdown(_) => {}
        }
    }

    fn update_jobs(&mut self, ids: &[NzoId], f: impl Fn(&mut Job)) -> usize {
        let mut n = 0;
        for id in ids {
            if let Some(k) = self.key_of(id)
                && let Some(j) = self.jobs.get_mut(&k)
            {
                f(j);
                n += 1;
                self.persist_meta(k);
            }
        }
        self.publish(true);
        n
    }

    fn pause_for(&mut self, d: Duration) {
        if d.is_zero() {
            self.pause_until = None;
            self.set_paused(false);
            return;
        }
        self.set_paused(true);
        self.pause_until = Some(Instant::now() + d);
    }

    fn pause_job(&mut self, key: JobKey, pause: bool) {
        let Some(j) = self.jobs.get_mut(&key) else {
            return;
        };
        if pause {
            if matches!(j.status, JobStatus::Queued | JobStatus::Checking) {
                j.status = JobStatus::Paused;
            }
        } else if j.status == JobStatus::Paused {
            j.status = if j.precheck {
                JobStatus::Checking
            } else {
                JobStatus::Queued
            };
            j.oversized = false;
            j.unwanted = false;
            if j.duplicate.is_some() {
                j.duplicate = Some(DuplicateStatus::Ignored);
            }
            self.queue_active = true;
        }
        self.persist_meta(key);
        self.wake();
        self.publish(true);
    }

    /// Mass pause/resume (status only, without the per-job flag resets).
    fn pause_job_raw(&mut self, key: JobKey, pause: bool) {
        let Some(j) = self.jobs.get_mut(&key) else {
            return;
        };
        if pause && matches!(j.status, JobStatus::Queued | JobStatus::Checking) {
            j.status = JobStatus::Paused;
        } else if !pause && j.status == JobStatus::Paused {
            j.status = if j.precheck {
                JobStatus::Checking
            } else {
                JobStatus::Queued
            };
            self.queue_active = true;
        }
        self.persist_meta(key);
        self.wake();
        self.publish(true);
    }

    fn set_priority(&mut self, key: JobKey, priority: Priority) -> Option<usize> {
        if priority == Priority::Stop {
            self.end_job_now(key, None);
            return None;
        }
        let pos = self.queue.iter().position(|k| *k == key)?;
        let config = Arc::clone(&self.config);
        let paused_prios = self.paused_priorities.clone();
        let j = self.jobs.get_mut(&key)?;
        let mut priority = priority;
        if priority == Priority::Default {
            priority =
                cat_to_opts(&config, Some(&j.category), None, None, Priority::Default).priority;
        }
        let mut pause = false;
        if priority == Priority::Paused {
            // Divergence: Paused pauses the job and keeps a stateless priority (as at add time).
            priority = stateless_priority(&config, &j.category);
            pause = true;
        }
        if priority == j.priority && !pause {
            return Some(pos);
        }
        j.priority = priority;
        if pause
            || (paused_prios.contains(&priority)
                && matches!(j.status, JobStatus::Queued | JobStatus::Checking))
        {
            j.status = JobStatus::Paused;
        } else if j.status == JobStatus::Paused {
            j.status = if j.precheck {
                JobStatus::Checking
            } else {
                JobStatus::Queued
            };
        }
        let new = queue::reposition(
            &mut self.queue,
            key,
            |k| self.jobs.get(&k).map_or(Priority::Normal, |j| j.priority),
            priority,
        );
        self.persist_meta(key);
        self.persist_order();
        self.wake();
        self.publish(true);
        new
    }

    fn switch(&mut self, id: &NzoId, with: SwitchWith) -> Option<(usize, Priority)> {
        let key = self.queued_key(id)?;
        let target = match with {
            SwitchWith::Job(other) => SwitchTarget::Job(self.queued_key(&other)?),
            SwitchWith::Index(i) => SwitchTarget::Index(i),
        };
        let prios: HashMap<JobKey, Priority> = self
            .queue
            .iter()
            .filter_map(|k| self.jobs.get(k).map(|j| (*k, j.priority)))
            .collect();
        let (pos, p) = queue::switch(&mut self.queue, key, target, |k| {
            prios.get(&k).copied().unwrap_or(Priority::Normal)
        })?;
        if let Some(j) = self.jobs.get_mut(&key) {
            j.priority = p;
        }
        self.persist_meta(key);
        self.persist_order();
        self.wake();
        self.publish(true);
        Some((pos, p))
    }

    fn sort(&mut self, field: SortField, dir: SortDirection) {
        let jobs = &self.jobs;
        queue::sort(&mut self.queue, field, dir, |k| {
            let j = &jobs[&k];
            queue::SortKeys {
                name_lower: j.name.to_lowercase(),
                bytes: j.active_bytes(),
                avg_stamp: j.avg_stamp,
                remaining: j.remaining(),
                priority: j.priority,
            }
        });
        self.persist_order();
        self.wake();
        self.publish(true);
    }

    fn insert(&mut self, p: Prepared, replace: Option<NzoId>) -> NzoId {
        let Prepared {
            mut job,
            to_history,
            position,
        } = p;
        let key = self.alloc_key();
        job.key = key;
        for f in &mut job.files {
            f.target = Arc::new(FileTarget {
                job: key,
                ..(*f.target).clone()
            });
        }
        job.retention_excluded = self
            .servers
            .retention_excluded(job.avg_stamp, self.clock.now());
        let id = job.nzo_id.clone();
        // A placeholder (URL) or an older job with the same id is replaced in place.
        let mut at = position;
        if let Some(old) = replace
            .and_then(|r| self.key_of(&r))
            .or_else(|| self.key_of(&id))
        {
            at = at.or_else(|| self.queue.iter().position(|k| *k == old));
            self.queue.retain(|k| *k != old);
            if let Some(o) = self.jobs.remove(&old) {
                self.by_id.remove(&o.nzo_id);
                self.store(StoreOp::RemoveJob(o.nzo_id));
            }
        }
        self.store(StoreOp::InsertJob {
            record: Box::new(records::job_record(&job, true)),
            at: fenzbd_store::InsertAt::Bottom,
        });
        let _ = self.events.send(Event::JobAdded {
            nzo_id: id.clone(),
            name: job.name.clone(),
            category: job.category.clone(),
        });
        let fail = to_history;
        let priority = job.priority;
        self.by_id.insert(id.clone(), key);
        self.jobs.insert(key, job);
        match at {
            Some(i) => self.queue.insert(i.min(self.queue.len()), key),
            None => {
                queue::insert(
                    &mut self.queue,
                    key,
                    |k| self.jobs.get(&k).map_or(Priority::Normal, |j| j.priority),
                    priority,
                );
            }
        }
        if let Some(msg) = fail {
            if let Some(j) = self.jobs.get_mut(&key) {
                j.fail_message = msg;
            }
            self.finish_download(key);
        } else {
            if let Some((field, dir)) = self.config.auto_sort {
                self.sort(field, dir);
            }
            self.queue_active |= self
                .jobs
                .get(&key)
                .is_some_and(|j| matches!(j.status, JobStatus::Queued | JobStatus::Checking));
            // Re-used work dirs may already hold every file.
            let pending: Vec<usize> = self.jobs.get(&key).map_or_else(Vec::new, |j| {
                j.files
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| {
                        f.phase == FilePhase::Downloading && f.unsettled == 0 && !f.postponed
                    })
                    .map(|(i, _)| i)
                    .collect()
            });
            for fi in pending {
                self.start_finalize(key, fi);
            }
            self.check_job_done(key);
        }
        self.persist_order();
        self.wake();
        self.publish(true);
        id
    }

    fn remove_job(&mut self, key: JobKey, delete_files: bool) -> Option<NzoId> {
        self.queue.retain(|k| *k != key);
        let job = self.jobs.remove(&key)?;
        self.by_id.remove(&job.nzo_id);
        self.dirty_meta.remove(&key);
        self.dirty_progress.remove(&key);
        self.store(StoreOp::RemoveJob(job.nzo_id.clone()));
        let dir = job.work_dir.clone();
        let tx = self.internal_tx.clone();
        let is_placeholder = job.files.is_empty();
        if !is_placeholder {
            tokio::task::spawn_blocking(move || {
                let target = if delete_files {
                    dir.clone()
                } else {
                    dir.join(fenzbd_nzb::JOB_ADMIN)
                };
                if let Err(e) = std::fs::remove_dir_all(&target)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    tracing::warn!("removing {} failed: {e}", target.display());
                }
                if !delete_files {
                    // Drop the folder too if nothing was downloaded into it.
                    let _ = std::fs::remove_dir(&dir);
                }
                let _ = tx.send(Internal::Removed);
            });
        }
        self.handle_duplicate_alternatives(&job, false);
        if self.queue.is_empty() && self.config.autodisconnect {
            self.downloader.disconnect_all();
        }
        Some(job.nzo_id)
    }

    fn delete_files(&mut self, id: &NzoId, nzf_ids: &[String]) -> Vec<String> {
        let Some(key) = self.queued_key(id) else {
            return Vec::new();
        };
        let Some(job) = self.jobs.get_mut(&key) else {
            return Vec::new();
        };
        let mut removed = Vec::new();
        for s in nzf_ids {
            let Some(fi) = parse_nzf_id(s).map(|i| i as usize) else {
                continue;
            };
            let Some(f) = job.files.get_mut(fi) else {
                continue;
            };
            if f.removed || f.phase != FilePhase::Downloading {
                continue;
            }
            f.removed = true;
            job.in_flight -= f.in_flight;
            f.in_flight = 0;
            job.bytes = job.bytes.saturating_sub(f.bytes);
            if f.is_par2() {
                job.bytes_par2 = job.bytes_par2.saturating_sub(f.bytes);
            }
            if !f.first_settled {
                f.first_settled = true;
                job.first_pending = job.first_pending.saturating_sub(1);
            }
            job.order.retain(|i| *i as usize != fi);
            removed.push(s.clone());
        }
        if removed.is_empty() {
            return removed;
        }
        let any_left = job
            .files
            .iter()
            .any(|f| !f.removed && !f.postponed && f.phase != FilePhase::Complete);
        let any_done = job
            .files
            .iter()
            .any(|f| !f.removed && f.phase == FilePhase::Complete);
        self.persist_meta(key);
        if !any_left {
            if any_done {
                self.check_job_done(key);
            } else {
                self.remove_job(key, true);
            }
        }
        self.publish(true);
        removed
    }

    fn after_quota_reset(&mut self) {
        self.store(StoreOp::Quota(self.quota.state.clone()));
        let resume = self.quota.config.as_ref().is_some_and(|c| c.resume);
        if self.quota.paused_by_quota && resume {
            self.warn("Downloading resumed after quota reset");
            self.set_paused(false);
        }
        self.quota.paused_by_quota = false;
        self.publish(true);
    }

    // ----- timers --------------------------------------------------------------------

    fn tick(&mut self) {
        let elapsed = self.last_tick.elapsed();
        self.last_tick = Instant::now();
        let now = self.clock.now();
        let ms = u64::try_from(elapsed.as_millis()).unwrap_or(0);
        for k in &self.queue {
            if let Some(j) = self.jobs.get_mut(k)
                && j.in_flight > 0
            {
                j.download_ms += ms;
            }
        }
        self.stats.tick(elapsed.as_secs_f64());
        if let Some(until) = self.pause_until
            && Instant::now() >= until
        {
            self.pause_until = None;
            self.set_paused(false);
        }
        // Servers whose penalty expired.
        let expired: Vec<ServerIdx> = self
            .servers
            .servers()
            .iter()
            .filter(|s| !s.active && s.inactive_until.is_some_and(|t| t <= now))
            .map(|s| s.spec.idx)
            .collect();
        if !expired.is_empty() {
            for idx in expired {
                self.servers.set_active(idx, true);
            }
            self.server_table_changed();
        }
        // Propagation delays ending and retention, once per minute-ish.
        let mut wake = false;
        for job in self.jobs.values_mut() {
            if let Some(t) = job.propagate_until
                && t <= now
            {
                job.propagate_until = None;
                wake = true;
            }
        }
        if now / 60 != self.last_minute {
            self.last_minute = now / 60;
            for job in self.jobs.values_mut() {
                let ex = self.servers.retention_excluded(job.avg_stamp, now);
                if ex != job.retention_excluded {
                    job.retention_excluded = ex;
                    job.invalidate_all();
                    wake = true;
                }
            }
            if self.quota.maybe_reset(now, false, self.clock.as_ref()) {
                self.after_quota_reset();
            }
        }
        self.fail_stalled();
        if wake {
            self.wake();
        }
        // Persistence.
        for key in std::mem::take(&mut self.dirty_progress) {
            if let Some(j) = self.jobs.get(&key) {
                self.store(StoreOp::Progress(JobProgress {
                    nzo_id: j.nzo_id.clone(),
                    bytes_downloaded: j.bytes_downloaded,
                    bytes_tried: j.bytes.saturating_sub(j.remaining()),
                    bytes_missing: j.bytes_missing,
                }));
            }
        }
        if self.last_meta_flush.elapsed() >= META_FLUSH {
            self.last_meta_flush = Instant::now();
            for key in std::mem::take(&mut self.dirty_meta) {
                self.persist_meta(key);
            }
        }
        if self.last_stats_flush.elapsed() >= STATS_FLUSH {
            self.last_stats_flush = Instant::now();
            self.flush_stats();
        }
        self.publish(false);
    }

    /// sabnzbd `stop_idle_jobs`: articles no active server can fetch any more are failed.
    fn fail_stalled(&mut self) {
        let candidates: Vec<JobKey> = self
            .queue
            .iter()
            .copied()
            .filter(|k| {
                self.jobs.get(k).is_some_and(|j| {
                    j.in_flight == 0
                        && !j.ending
                        && matches!(j.status, JobStatus::Queued | JobStatus::Checking)
                        && self
                            .servers
                            .servers()
                            .iter()
                            .filter(|s| s.active)
                            .all(|s| j.exhausted.contains(s.spec.idx))
                })
            })
            .collect();
        if self.servers.servers().iter().all(|s| !s.active) {
            return;
        }
        for key in candidates {
            let Some(job) = self.jobs.get(&key) else {
                continue;
            };
            let stalled = dispatch::stalled_articles(job, &self.servers);
            if stalled.is_empty() {
                continue;
            }
            let outcomes: Vec<ArticleOutcome> = Vec::new();
            let _ = outcomes;
            let Some(job) = self.jobs.get_mut(&key) else {
                continue;
            };
            let mut done_files = Vec::new();
            for (fi, ai) in stalled {
                // Mark as in flight on a pseudo-outcome path: settle as missing directly.
                let f = &mut job.files[fi];
                let a = &mut f.articles[ai];
                if a.state != ArtState::Pending {
                    continue;
                }
                a.state = ArtState::Failed;
                let bytes = u64::from(a.bytes);
                let number = a.number;
                f.unsettled -= 1;
                f.bytes_left = f.bytes_left.saturating_sub(bytes);
                f.failed_articles += 1;
                f.failed_bytes += bytes;
                if !f.is_par2() {
                    job.bytes_missing += bytes;
                }
                if ai == 0 && !f.first_settled {
                    f.first_settled = true;
                    job.first_pending = job.first_pending.saturating_sub(1);
                }
                job.bad_articles += 1;
                job.missing_articles += 1;
                let left = f.bytes_left;
                if f.unsettled == 0 {
                    done_files.push(fi);
                }
                let nzo = job.nzo_id.clone();
                let _ = self.store_tx.send(StoreOp::Article {
                    nzo: nzo.clone(),
                    file: fi as u32,
                    number,
                    state: ArticleState::Failed,
                });
                let _ = self.store_tx.send(StoreOp::FileLeft {
                    nzo,
                    file: fi as u32,
                    left,
                });
            }
            job.invalidate_all();
            self.dirty_progress.insert(key);
            for fi in done_files {
                self.start_finalize(key, fi);
            }
        }
    }

    fn flush_stats(&mut self) {
        let deltas = self.stats.take();
        if !deltas.is_empty() {
            self.store(StoreOp::Stats(deltas));
        }
    }

    fn flush_all(&mut self) {
        for key in std::mem::take(&mut self.dirty_progress) {
            if let Some(j) = self.jobs.get(&key) {
                self.store(StoreOp::Progress(JobProgress {
                    nzo_id: j.nzo_id.clone(),
                    bytes_downloaded: j.bytes_downloaded,
                    bytes_tried: j.bytes.saturating_sub(j.remaining()),
                    bytes_missing: j.bytes_missing,
                }));
            }
        }
        for key in std::mem::take(&mut self.dirty_meta) {
            self.persist_meta(key);
        }
        self.flush_stats();
    }

    async fn shutdown(&mut self) {
        let _ = self.events.send(Event::Shutdown);
        for key in self.jobs.keys().copied().collect::<Vec<_>>() {
            self.dirty_meta.insert(key);
        }
        self.flush_all();
        if self.quota.config.is_some() {
            self.store(StoreOp::Quota(self.quota.state.clone()));
        }
        let (tx, rx) = oneshot::channel();
        self.store(StoreOp::Flush(tx));
        let _ = rx.await;
        let (dead_tx, _) = mpsc::unbounded_channel();
        self.store_tx = dead_tx;
        if let Some(w) = self.writer.take() {
            let _ = w.await;
        }
    }

    // ----- snapshot ------------------------------------------------------------------

    fn publish(&mut self, _force: bool) {
        let now = self.clock.now();
        let conns: HashMap<ServerIdx, usize> = self
            .downloader
            .server_stats()
            .into_iter()
            .map(|s| (s.idx, s.active_connections))
            .collect();
        let mut in_flight: HashMap<ServerIdx, u32> = HashMap::new();
        for j in self.jobs.values() {
            if j.in_flight == 0 {
                continue;
            }
            for f in &j.files {
                if f.in_flight == 0 {
                    continue;
                }
                for a in &f.articles {
                    if let ArtState::InFlight(s) = a.state {
                        *in_flight.entry(s).or_default() += 1;
                    }
                }
            }
        }
        let servers: Vec<ServerSlot> = self
            .servers
            .servers()
            .iter()
            .map(|s| ServerSlot {
                idx: s.spec.idx,
                name: s.spec.name.clone(),
                display_name: s.spec.display_name.clone(),
                active: s.active,
                connections: s.spec.connections,
                active_connections: conns.get(&s.spec.idx).copied().unwrap_or(0),
                in_flight: in_flight.get(&s.spec.idx).copied().unwrap_or(0),
                priority: s.spec.priority,
                optional: s.spec.optional,
                ssl: s.spec.tls,
                error: s.error.clone(),
                warning: s.warning.clone(),
                bps: self.stats.bps(&s.spec.name),
            })
            .collect();
        let (abs, pct) = self.effective_limit();
        let pause_remaining = self
            .pause_until
            .map(|t| t.saturating_duration_since(Instant::now()));
        let g = Globals {
            paused: self.paused,
            pp_paused: self.pp_paused,
            pause_remaining,
            speed_bps: self.downloader.speed(),
            speed_limit_abs: abs,
            speed_limit_pct: pct,
            quota: self.quota.config.as_ref().map(|c| c.size),
            quota_left: self.quota.state.left,
            servers,
            warnings: self.warnings.iter().cloned().collect(),
            now,
        };
        let queue: Vec<&Job> = self.queue.iter().filter_map(|k| self.jobs.get(k)).collect();
        let pp: Vec<PpSlot> = self
            .pp_queue
            .iter()
            .filter_map(|k| {
                let j = self.jobs.get(k)?;
                let st = self.pp_state.get(k);
                Some(PpSlot {
                    nzo_id: j.nzo_id.clone(),
                    name: j.name.clone(),
                    nzb_name: j.nzb_name.clone(),
                    category: j.category.clone(),
                    pp: j.pp,
                    script: j.script.clone(),
                    status: st.map_or(JobStatus::Queued, |s| s.status),
                    action_line: st.map(|s| s.action_line.clone()).unwrap_or_default(),
                    progress: st.and_then(|s| s.progress),
                    work_dir: j.work_dir.clone(),
                    bytes: j.bytes,
                    downloaded: j.bytes_downloaded,
                    time_added: j.time_added,
                    download_time: j.download_ms / 1000,
                    url: j.url.clone(),
                    fail_message: j.fail_message.clone(),
                    md5sum: j.md5sum.clone(),
                    password: j.password.clone(),
                    duplicate_key: j.duplicate_key.clone(),
                    active: self.pp_running == Some(*k),
                })
            })
            .collect();
        let snap = snapshot::build(&queue, pp, g);
        self.snapshot_tx.send_if_modified(|cur| {
            if **cur == snap {
                false
            } else {
                *cur = Arc::new(snap);
                true
            }
        });
    }
}

/// `get_files` rows: files in download order, then postponed par2 volumes.
fn file_slots(job: &Job) -> Vec<FileSlot> {
    let mut idx: Vec<usize> = job.order.iter().map(|i| *i as usize).collect();
    for (i, f) in job.files.iter().enumerate() {
        if !idx.contains(&i) && (f.postponed || f.phase == FilePhase::Complete) {
            idx.push(i);
        }
    }
    idx.into_iter()
        .filter_map(|i| {
            let f = job.files.get(i)?;
            if f.removed {
                return None;
            }
            let status = if f.phase == FilePhase::Complete {
                FileStatus::Finished
            } else if f.bytes_left < f.bytes {
                FileStatus::Active
            } else {
                FileStatus::Queued
            };
            Some(FileSlot {
                nzf_id: nzf_id(i as u32),
                filename: f.display_name().to_owned(),
                bytes: f.bytes,
                bytes_left: if f.phase == FilePhase::Complete {
                    0
                } else {
                    f.bytes_left
                },
                date: f.date,
                status,
                set: f
                    .postponed
                    .then(|| f.par2.as_ref().map(|p| p.set.clone()))
                    .flatten(),
            })
        })
        .collect()
}

/// Closes over the filesystem: renames the part file to its final name (de-collided against
/// existing files), pads it to the expected size, and reads par2 metadata if it is one.
fn finalize_fs(
    part: &std::path::Path,
    work_dir: &std::path::Path,
    name: &str,
    expected: Option<u64>,
    taken: &HashSet<String>,
) -> Result<Finalized, String> {
    use std::io::Read;
    // Renamed before a crash or shutdown, but not recorded: adopt the existing file.
    let adopted = !part.exists() && work_dir.join(name).is_file();
    let name = if adopted {
        name.to_owned()
    } else {
        unique_name(name, taken, |n| work_dir.join(n).exists())
    };
    let dest = work_dir.join(&name);
    if !adopted {
        rename_part(part, &dest, expected)?;
    }
    let size = std::fs::metadata(&dest).map_err(|e| e.to_string())?.len();
    let mut head = [0u8; 8];
    let is_par2 = std::fs::File::open(&dest)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && crate::par2::has_par2_signature(&head);
    let par2 = is_par2.then(|| crate::par2::inspect(&dest).map_err(|e| e.to_string()));
    Ok(Finalized {
        name,
        size,
        is_par2,
        par2,
        free_space: None,
    })
}

fn rename_part(
    part: &std::path::Path,
    dest: &std::path::Path,
    expected: Option<u64>,
) -> Result<(), String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("creating {}: {e}", parent.display()))?;
    }
    if !part.exists() {
        // Nothing was written (every article failed): an empty file of the known size.
        std::fs::File::create(part).map_err(|e| format!("creating {}: {e}", part.display()))?;
    }
    if let Some(size) = expected {
        let f = std::fs::OpenOptions::new()
            .write(true)
            .open(part)
            .map_err(|e| e.to_string())?;
        let len = f.metadata().map_err(|e| e.to_string())?.len();
        if len < size {
            f.set_len(size).map_err(|e| e.to_string())?;
        }
    }
    std::fs::rename(part, dest).map_err(|e| format!("renaming to {}: {e}", dest.display()))
}
