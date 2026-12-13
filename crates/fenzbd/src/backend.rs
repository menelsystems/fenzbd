//! [`fenzbd_api::Backend`] over the engine, store, configuration and services.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, PoisonError};

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{Datelike, Duration as ChronoDuration, Local};
use fenzbd_api::backend::run_store;
use fenzbd_api::backend::{
    AddRequest, AddSource, DiskSpace, Header, JobFile, JobSelector, MoveAction, NotifyKind,
    PostprocItem, QueueJob, QueueSnapshot, ServerStatus, SortField, SpeedLimit, StatusInfo,
    SwitchTarget, TestResult, WarningEntry,
};
use fenzbd_api::{ApiError, Backend};
use fenzbd_config::ConfigStore;
use fenzbd_core::{NzoId, PostProcessing, Priority};
use fenzbd_engine::{AddOptions, FileMove, RetryResult, SortDirection, SwitchWith};
use fenzbd_services::JobOptions;
use fenzbd_services::urlgrab::UrlSubmit;
use fenzbd_store::{HistoryRecord, Periods, PurgeScope, Store};

use crate::app::{Core, ExitReason, write_repair_marker};
use crate::dashboard::{self, ServerCfg};

/// The API's view of the application.
pub(crate) struct ApiBackend {
    core: Arc<Core>,
    /// Article maps built in the last [`ARTICLE_MAP_TTL`], per job.
    article_maps: std::sync::Mutex<
        std::collections::HashMap<NzoId, (std::time::Instant, fenzbd_api::v1::ArticleMap)>,
    >,
}

/// How long a built article map is reused (a map is O(articles) to build and encode).
const ARTICLE_MAP_TTL: std::time::Duration = std::time::Duration::from_millis(500);

impl ApiBackend {
    pub(crate) fn new(core: Arc<Core>) -> Self {
        Self {
            core,
            article_maps: std::sync::Mutex::default(),
        }
    }

    async fn header(&self, snap: &fenzbd_engine::QueueSnapshot) -> Header {
        let paths = self.core.paths();
        let (dl, cp) = (paths.download_dir.clone(), paths.complete_dir.clone());
        let (download_disk, complete_disk) =
            tokio::task::spawn_blocking(move || (disk(&dl), disk(&cp)))
                .await
                .unwrap_or_default();
        let pause_remaining_secs = self
            .core
            .services()
            .and_then(|s| s.scheduler.pause_remaining())
            .or_else(|| snap.paused_until.map(|t| (t - self.now()).max(0)));
        Header {
            paused: snap.paused,
            pause_remaining_secs,
            paused_all: self.core.paused_all.load(Ordering::Relaxed),
            download_disk,
            complete_disk,
            speedlimit_pct: u32::from(snap.speed_limit_pct),
            speedlimit_abs: snap.speed_limit_abs,
            have_warnings: snap.warnings.len(),
            finish_action: self
                .core
                .complete_action
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone(),
            quota: snap.quota.unwrap_or(0),
            quota_left: snap.quota_left,
            cache_articles: 0,
            cache_bytes: 0,
        }
    }

    fn snapshot(&self) -> Arc<fenzbd_engine::QueueSnapshot> {
        self.core.engine.snapshot().borrow().clone()
    }
}

/// A store read for the dashboard: errors are logged and replaced by an empty value.
fn logged<T: Default>(r: fenzbd_store::Result<T>, what: &str) -> T {
    r.unwrap_or_else(|e| {
        tracing::warn!("dashboard: cannot read {what}: {e}");
        T::default()
    })
}

fn gib(b: u64) -> f64 {
    b as f64 / 1024f64.powi(3)
}

fn disk(path: &Path) -> DiskSpace {
    DiskSpace {
        free_gib: fs4::available_space(path).map(gib).unwrap_or(0.0),
        total_gib: fs4::total_space(path).map(gib).unwrap_or(0.0),
    }
}

fn uptime(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs / 3_600, secs / 60);
    if d > 0 {
        format!("{d}d")
    } else if h > 0 {
        format!("{h}h")
    } else {
        format!("{m}m")
    }
}

/// Copies the settings file into the backup folder (complete dir when unset); returns the file.
pub(crate) fn create_backup(core: &Core) -> std::io::Result<PathBuf> {
    let paths = core.paths();
    let dir = paths.backup_dir.unwrap_or(paths.complete_dir);
    std::fs::create_dir_all(&dir)?;
    let name = format!(
        "fenzbd_settings_{}.toml",
        Local::now().format("%Y.%m.%d_%H.%M.%S")
    );
    let dest = dir.join(name);
    std::fs::copy(core.config.path(), &dest)?;
    Ok(dest)
}

fn queue_job(s: &fenzbd_engine::QueueSlot) -> QueueJob {
    QueueJob {
        nzo_id: s.nzo_id.clone(),
        name: s.name.clone(),
        priority: s.priority,
        script: s.script.clone(),
        pp: s.pp,
        labels: s.labels.clone(),
        password: Some(s.password.clone()).filter(|p| !p.is_empty()),
        category: Some(s.category.clone()),
        bytes: s.bytes,
        bytes_left: s.bytes_left,
        bytes_missing: s.bytes_missing,
        direct_unpack: s.direct_unpack.clone(),
        status: s.status,
        avg_date: s.avg_stamp,
        time_added: s.time_added,
        propagating: s.propagation_left_min.is_some(),
    }
}

fn pp_item(p: &fenzbd_engine::PpSlot) -> PostprocItem {
    let mut r = HistoryRecord::new(p.nzo_id.clone(), p.name.clone(), p.status, 0);
    r.nzb_name.clone_from(&p.nzb_name);
    r.category = Some(p.category.clone());
    r.pp = p.pp;
    r.script.clone_from(&p.script);
    r.url.clone_from(&p.url);
    r.path = p.work_dir.to_string_lossy().into_owned();
    r.storage.clone_from(&r.path);
    r.bytes = p.bytes;
    r.downloaded = p.downloaded;
    r.download_time = i64::try_from(p.download_time).unwrap_or(0);
    r.fail_message.clone_from(&p.fail_message);
    r.md5sum.clone_from(&p.md5sum);
    r.password.clone_from(&p.password);
    r.duplicate_key.clone_from(&p.duplicate_key);
    r.time_added = p.time_added;
    PostprocItem {
        record: r,
        action_line: p.action_line.clone(),
        active: p.active,
    }
}

fn add_opts(r: &AddRequest) -> AddOptions {
    AddOptions {
        name: r.nzbname.clone().filter(|n| !n.trim().is_empty()),
        password: r.password.clone().filter(|p| !p.is_empty()),
        category: r.category.clone(),
        pp: r.pp,
        script: r.script.clone(),
        priority: r.priority,
        ..AddOptions::default()
    }
}

fn job_options(r: &AddRequest) -> JobOptions {
    JobOptions {
        nzbname: r.nzbname.clone().filter(|n| !n.trim().is_empty()),
        password: r.password.clone(),
        cat: r.category.clone(),
        pp: r.pp,
        script: r.script.clone(),
        priority: (r.priority != Priority::Default).then_some(r.priority),
        dup_check: true,
        ..JobOptions::default()
    }
}

#[async_trait]
impl Backend for ApiBackend {
    fn store(&self) -> &Store {
        &self.core.store
    }

    fn config(&self) -> Arc<ConfigStore> {
        Arc::clone(&self.core.config)
    }

    fn changes(&self) -> tokio::sync::broadcast::Receiver<fenzbd_api::backend::Change> {
        self.core.changes.subscribe()
    }

    fn now(&self) -> i64 {
        chrono::Utc::now().timestamp()
    }

    fn periods(&self) -> Periods {
        let today = Local::now().date_naive();
        let week_start =
            today - ChronoDuration::days(i64::from(today.weekday().num_days_from_monday()));
        let month_start = today.with_day(1).unwrap_or(today);
        Periods {
            today: today.format("%Y-%m-%d").to_string(),
            week_start: week_start.format("%Y-%m-%d").to_string(),
            month_start: month_start.format("%Y-%m-%d").to_string(),
        }
    }

    async fn dashboard_speed(&self) -> fenzbd_api::v1::SpeedHistory {
        let cfg = self.core.config.get();
        let columns: Vec<(String, String)> = cfg
            .servers
            .iter()
            .map(|s| (s.name.clone(), s.display_name().to_owned()))
            .collect();
        self.core
            .speed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .history(&columns)
    }

    async fn dashboard_overview(&self) -> fenzbd_api::v1::Overview {
        use fenzbd_api::v1::{DoneToday, FreeBytes, Overview};
        let snap = self.snapshot();
        let cfg = self.core.config.get();
        let paths = self.core.paths();
        let periods = self.periods();
        let today = periods.today.clone();
        let now_ms = chrono::Utc::now().timestamp_millis();
        let midnight = Local::now()
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .and_then(|t| t.and_local_timezone(Local).earliest())
            // A DST gap swallowing midnight: fall back to 24 h ago.
            .map_or_else(
                || chrono::Utc::now().timestamp() - 86_400,
                |t| t.timestamp(),
            );
        let (store, complete) = (self.core.store.clone(), paths.complete_dir.clone());
        let (download_dir, complete_dir) = (paths.download_dir.clone(), paths.complete_dir.clone());
        let (stats, done, recent, free) = tokio::task::spawn_blocking(move || {
            let stats = logged(store.server_stats(&periods), "server statistics");
            let done = logged(store.history_done_since(midnight), "today's history counts");
            let query = fenzbd_store::HistoryQuery {
                limit: Some(5),
                statuses: vec![
                    fenzbd_core::JobStatus::Completed,
                    fenzbd_core::JobStatus::Failed,
                ],
                ..fenzbd_store::HistoryQuery::default()
            };
            let recent: Vec<_> = logged(
                store.history(&query).map(|(rows, _)| rows),
                "recent history",
            )
            .iter()
            .map(|r| dashboard::history_item(r, &complete))
            .collect();
            let free = FreeBytes {
                incomplete: fs4::available_space(&download_dir).unwrap_or(0),
                complete: fs4::available_space(&complete_dir).unwrap_or(0),
            };
            (stats, done, recent, free)
        })
        .await
        .unwrap_or_default();

        let servers_cfg: Vec<ServerCfg> = cfg
            .servers
            .iter()
            .map(|s| ServerCfg {
                id: s.name.clone(),
                display_name: s.display_name().to_owned(),
                priority: u32::try_from(s.priority.max(0)).unwrap_or(0),
                optional: s.optional,
                required: s.required,
                enabled: s.enable && !s.host.trim().is_empty() && s.connections > 0,
                connections: u64::try_from(s.connections.max(0)).unwrap_or(0),
            })
            .collect();
        let bps: std::collections::HashMap<String, u64> = snap
            .servers
            .iter()
            .map(|s| (s.name.clone(), s.bps))
            .collect();
        let servers = dashboard::servers_live(
            &servers_cfg,
            &bps,
            &self.core.downloader.live_stats(),
            &stats.servers,
            &today,
            now_ms,
            std::time::Instant::now(),
        );
        let (pipeline, current_job) = dashboard::pipeline(&snap);
        // A deadline, not a countdown: the overview only changes when the pause does.
        let paused_until = self
            .core
            .services()
            .and_then(|s| s.scheduler.pause_until())
            .or(snap.paused_until)
            .filter(|_| snap.paused)
            .map(|t| t.saturating_mul(1000));
        Overview {
            speed_bps: snap.speed_bps,
            remaining_bytes: snap.bytes_left,
            timeleft_secs: (!snap.paused && snap.speed_bps > 0 && snap.timeleft_secs > 0)
                .then_some(snap.timeleft_secs),
            today_bytes: stats.day,
            free_bytes: free,
            paused: snap.paused,
            paused_until,
            speed_limit_bps: Some(snap.speed_limit_abs).filter(|l| *l > 0),
            servers,
            current_job,
            pipeline,
            done_today: DoneToday {
                completed: done.completed,
                failed: done.failed,
                repaired: done.repaired,
            },
            recent,
        }
    }

    async fn dashboard_articles(&self, id: &NzoId) -> Option<fenzbd_api::v1::ArticleMap> {
        let cached = {
            let mut c = self
                .article_maps
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            c.retain(|_, (at, _)| at.elapsed() < ARTICLE_MAP_TTL);
            c.get(id).map(|(_, m)| m.clone())
        };
        if cached.is_some() {
            return cached;
        }
        let map = self.core.engine.article_map(id).await?;
        let (name, category, script) = (map.name.clone(), map.category.clone(), map.script.clone());
        let cfg = self.core.config.get();
        let roots = self.core.roots.clone();
        let target = tokio::task::spawn_blocking(move || {
            let post = fenzbd_postproc::PostConfig::from_config(&cfg, &roots);
            dashboard::sort_target(&post.sorters, post.enable_season_sorting, &name, &category)
        })
        .await
        .unwrap_or_default();
        let built = dashboard::article_map(id.as_str(), &map, target, script);
        self.article_maps
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id.clone(), (std::time::Instant::now(), built.clone()));
        Some(built)
    }

    async fn queue(&self) -> QueueSnapshot {
        let snap = self.snapshot();
        QueueSnapshot {
            header: self.header(&snap).await,
            bps: snap.speed_bps,
            jobs: snap.slots.iter().map(queue_job).collect(),
        }
    }

    async fn status(&self, _calculate_performance: bool, _skip_dashboard: bool) -> StatusInfo {
        let snap = self.snapshot();
        let cfg = self.core.config.get();
        let paths = self.core.paths();
        let live = self.core.downloader.live_stats();
        let servers = snap
            .servers
            .iter()
            .map(|s| {
                let l = live.iter().find(|l| l.idx == s.idx);
                ServerStatus {
                    name: s.display_name.clone(),
                    active: s.active,
                    active_connections: u32::try_from(
                        l.map_or(s.active_connections, |l| l.active_connections),
                    )
                    .unwrap_or(0),
                    total_connections: u32::from(s.connections),
                    connections: Vec::new(),
                    ssl: s.ssl,
                    ssl_info: String::new(),
                    ip_address: None,
                    canon_name: None,
                    warning: s.warning.clone().unwrap_or_default(),
                    error: s.error.clone().unwrap_or_default(),
                    priority: i64::from(s.priority),
                    optional: s.optional,
                    bps: s.bps,
                }
            })
            .collect();
        StatusInfo {
            header: self.header(&snap).await,
            logfile: self
                .core
                .log_file
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            loglevel: cfg.logging.log_level.to_string(),
            configfn: self.core.config.path().to_string_lossy().into_owned(),
            warnings: self.warnings().await,
            uptime: uptime(self.core.started.elapsed().as_secs()),
            color_scheme: cfg.misc.web_color.clone(),
            pid: std::process::id(),
            active_lang: cfg.misc.language.clone(),
            my_lcldata: self.core.roots.lcldata.to_string_lossy().into_owned(),
            my_home: self.core.roots.home.to_string_lossy().into_owned(),
            url_base: cfg.misc.url_base.clone(),
            windows: cfg!(windows),
            macos: cfg!(target_os = "macos"),
            pp_pause_event: snap.pp_paused,
            downloaddir: paths.download_dir.to_string_lossy().into_owned(),
            completedir: paths.complete_dir.to_string_lossy().into_owned(),
            servers,
            ..StatusInfo::default()
        }
    }

    async fn postproc_items(&self) -> Vec<PostprocItem> {
        let mut items: Vec<PostprocItem> = self
            .snapshot()
            .post_processing
            .iter()
            .map(pp_item)
            .collect();
        items.sort_by_key(|i| std::cmp::Reverse(i.record.time_added));
        items
    }

    async fn warnings(&self) -> Vec<WarningEntry> {
        self.snapshot()
            .warnings
            .iter()
            .map(|w| WarningEntry {
                kind: w.level.to_owned(),
                text: w.text.clone(),
                time: w.time,
                origin: String::new(),
            })
            .collect()
    }

    async fn clear_warnings(&self) {
        let _ = self.core.engine.clear_warnings().await;
    }

    async fn job_files(&self, id: &NzoId) -> Option<Vec<JobFile>> {
        let files = self.core.engine.files(id.clone()).await.ok()??;
        Some(
            files
                .into_iter()
                .map(|f| JobFile {
                    filename: f.filename,
                    bytes_left: f.bytes_left,
                    bytes: f.bytes,
                    date: f.date,
                    nzf_id: f.nzf_id,
                    status: f.status.as_str(),
                    set: f.set,
                })
                .collect(),
        )
    }

    async fn scripts(&self) -> Vec<String> {
        let Some(dir) = self.core.paths().script_dir else {
            return Vec::new();
        };
        tokio::task::spawn_blocking(move || list_scripts(&dir))
            .await
            .unwrap_or_default()
    }

    async fn history_revision(&self) -> i64 {
        self.core.history_rev.load(Ordering::Relaxed)
    }

    async fn queue_delete(&self, selector: JobSelector, delete_files: bool) -> Vec<NzoId> {
        let r = match selector {
            JobSelector::All { search } => self.core.engine.delete_all(search, delete_files).await,
            JobSelector::Ids(ids) => self.core.engine.delete_jobs(ids, delete_files).await,
        };
        r.unwrap_or_default()
    }

    async fn queue_delete_files(&self, id: &NzoId, nzf_ids: &[String]) -> Vec<String> {
        self.core
            .engine
            .delete_files(id.clone(), nzf_ids.to_vec())
            .await
            .unwrap_or_default()
    }

    async fn queue_rename(&self, id: &NzoId, name: &str, password: Option<&str>) -> bool {
        self.core
            .engine
            .rename(id.clone(), name, password.map(str::to_owned))
            .await
            .unwrap_or(false)
    }

    async fn queue_set_paused(&self, ids: &[NzoId], paused: bool) {
        let ids = ids.to_vec();
        let _ = if paused {
            self.core.engine.pause_jobs(ids).await
        } else {
            self.core.engine.resume_jobs(ids).await
        };
    }

    async fn queue_priority(&self, id: &NzoId, priority: Priority) -> Option<i64> {
        self.core
            .engine
            .set_priority(vec![id.clone()], priority)
            .await
            .ok()
            .flatten()
            .and_then(|p| i64::try_from(p).ok())
    }

    async fn queue_sort(&self, field: SortField, descending: bool) {
        let f = match field {
            SortField::Name => fenzbd_engine::SortField::Name,
            SortField::Size => fenzbd_engine::SortField::Size,
            SortField::AvgAge => fenzbd_engine::SortField::AvgAge,
            SortField::Remaining => fenzbd_engine::SortField::Remaining,
        };
        let dir = if descending {
            SortDirection::Desc
        } else {
            SortDirection::Asc
        };
        let _ = self.core.engine.sort(f, dir).await;
    }

    async fn set_complete_action(&self, action: Option<String>) {
        *self
            .core
            .complete_action
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = action;
    }

    async fn queue_switch(&self, id: &NzoId, target: SwitchTarget) -> Option<(i64, i8)> {
        let with = match target {
            SwitchTarget::Job(j) => SwitchWith::Job(j),
            SwitchTarget::Index(i) => SwitchWith::Index(i),
        };
        let (pos, prio) = self.core.engine.switch(id.clone(), with).await.ok()??;
        Some((i64::try_from(pos).unwrap_or(0), prio.as_i8()))
    }

    async fn change_category(&self, ids: &[NzoId], category: Option<String>) -> usize {
        self.core
            .engine
            .change_category(ids.to_vec(), category.unwrap_or_else(|| "*".to_owned()))
            .await
            .unwrap_or(0)
    }

    async fn change_script(&self, ids: &[NzoId], script: Option<String>) -> bool {
        self.core
            .engine
            .change_script(ids.to_vec(), script)
            .await
            .is_ok_and(|n| n > 0)
    }

    async fn change_opts(&self, ids: &[NzoId], pp: PostProcessing) -> usize {
        self.core
            .engine
            .change_pp(ids.to_vec(), pp)
            .await
            .unwrap_or(0)
    }

    async fn move_files(
        &self,
        action: MoveAction,
        id: &NzoId,
        nzf_ids: &[String],
        size: Option<usize>,
    ) -> Vec<String> {
        let n = size.unwrap_or(1).max(1);
        let how = match action {
            MoveAction::Top => FileMove::Top,
            MoveAction::Up => FileMove::Up(n),
            MoveAction::Down => FileMove::Down(n),
            MoveAction::Bottom => FileMove::Bottom,
        };
        match self
            .core
            .engine
            .move_files(id.clone(), nzf_ids.to_vec(), how)
            .await
        {
            Ok(true) => nzf_ids.to_vec(),
            _ => Vec::new(),
        }
    }

    async fn cancel_pp(&self, ids: &[NzoId]) -> bool {
        self.core
            .engine
            .cancel_pp(ids.to_vec())
            .await
            .is_ok_and(|v| !v.is_empty())
    }

    async fn pause(&self) {
        if let Some(s) = self.core.services() {
            s.scheduler.cancel_timed_pause();
        }
        let _ = self.core.engine.pause().await;
    }

    async fn resume(&self) {
        if let Some(s) = self.core.services() {
            s.scheduler.cancel_timed_pause();
        }
        self.core.paused_all.store(false, Ordering::Relaxed);
        let _ = self.core.engine.resume().await;
    }

    async fn pause_for(&self, minutes: i64) {
        match self.core.services() {
            Some(s) => s.scheduler.pause_for(minutes).await,
            None => {
                let _ = self
                    .core
                    .engine
                    .pause_for(std::time::Duration::from_secs(
                        u64::try_from(minutes).unwrap_or(0) * 60,
                    ))
                    .await;
            }
        }
    }

    async fn set_speed_limit(&self, limit: SpeedLimit) {
        let l = match limit {
            SpeedLimit::Unlimited => fenzbd_engine::SpeedLimit::Default,
            SpeedLimit::Percent(p) => {
                fenzbd_engine::SpeedLimit::Percent(u8::try_from(p.min(100)).unwrap_or(100))
            }
            SpeedLimit::Bytes(b) => fenzbd_engine::SpeedLimit::Bytes(b),
        };
        let _ = self.core.engine.set_speed_limit(l).await;
    }

    async fn pause_pp(&self) {
        let _ = self.core.engine.pause_pp(true).await;
    }

    async fn resume_pp(&self) {
        let _ = self.core.engine.pause_pp(false).await;
    }

    async fn reset_quota(&self) {
        let _ = self.core.engine.reset_quota().await;
    }

    async fn disconnect(&self) {
        let _ = self.core.engine.disconnect().await;
    }

    async fn rss_now(&self) {
        if let Some(s) = self.core.services() {
            s.rss.run_now(None);
        }
    }

    async fn watched_now(&self) {
        if let Some(s) = self.core.services() {
            s.dirscan.trigger();
        }
    }

    async fn shutdown(&self) {
        self.core.request_exit(ExitReason::Shutdown);
    }

    async fn restart(&self, repair: bool) {
        if repair {
            write_repair_marker(&self.core);
        }
        self.core.request_exit(ExitReason::Restart { repair });
    }

    async fn add(&self, request: AddRequest) -> Vec<NzoId> {
        let (data, filename) = match &request.source {
            AddSource::File { filename, data } => (data.to_vec(), filename.clone()),
            AddSource::Spooled { filename, file } => {
                match tokio::fs::read(file.to_path_buf()).await {
                    Ok(d) => (d, filename.clone()),
                    Err(e) => {
                        tracing::warn!("Cannot read upload {filename}: {e}");
                        return Vec::new();
                    }
                }
            }
            AddSource::LocalFile(path) => match tokio::fs::read(path).await {
                Ok(d) => (
                    d,
                    path.file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned()),
                ),
                Err(e) => {
                    tracing::warn!("Cannot read {}: {e}", path.display());
                    return Vec::new();
                }
            },
            AddSource::Url(url) => {
                let Some(s) = self.core.services() else {
                    return Vec::new();
                };
                return match s.grabber.add_url(url, job_options(&request)).await {
                    Ok(id) => vec![id],
                    Err(e) => {
                        tracing::warn!("Cannot add URL {url}: {e}");
                        Vec::new()
                    }
                };
            }
        };
        match self
            .core
            .engine
            .add_nzb(data, filename.clone(), add_opts(&request))
            .await
        {
            Ok(ids) => ids,
            Err(e) => {
                tracing::warn!("Cannot add {filename}: {e}");
                Vec::new()
            }
        }
    }

    async fn retry(
        &self,
        id: &NzoId,
        new_nzb: Option<(String, Bytes)>,
        password: Option<String>,
    ) -> Option<NzoId> {
        let nzb = new_nzb.map(|(name, data)| (data.to_vec(), name));
        let r = self.core.engine.retry(id, nzb, password).await;
        self.core.bump_history();
        match r {
            Ok(RetryResult::Queued(id)) => Some(id),
            Ok(RetryResult::Url { nzo_id, url }) => {
                // Hand the URL to the grabber as a fresh placeholder.
                let _ = self.core.engine.delete_jobs(vec![nzo_id], false).await;
                let s = self.core.services()?;
                s.grabber.add_url(&url, JobOptions::default()).await.ok()
            }
            Err(e) => {
                tracing::warn!("Retry of {id} failed: {e}");
                None
            }
        }
    }

    async fn retry_all(&self) -> Vec<Option<NzoId>> {
        let store = self.core.store.clone();
        let recs = tokio::task::spawn_blocking(move || store.history_retryable())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let mut out = Vec::with_capacity(recs.len());
        for r in recs {
            out.push(self.retry(&r.nzo_id, None, None).await);
        }
        out
    }

    async fn remove_paths(&self, paths: Vec<PathBuf>) {
        let roots = {
            let p = self.core.paths();
            vec![p.download_dir, p.complete_dir]
        };
        for p in paths {
            // Only ever delete strictly inside our own folders (symlinks and `..` resolved).
            let (check, r) = (p.clone(), roots.clone());
            let inside = tokio::task::spawn_blocking(move || contained_in(&check, &r))
                .await
                .unwrap_or(false);
            if inside {
                let _ = tokio::fs::remove_dir_all(&p).await;
            } else {
                tracing::warn!(
                    "Refusing to delete {} (outside the download folders)",
                    p.display()
                );
            }
        }
        self.core.bump_history();
    }

    async fn history_remove(&self, ids: &[NzoId], archive: bool) -> Result<(), ApiError> {
        let ids = ids.to_vec();
        let r = run_store(&self.core.store, move |s| {
            if archive {
                s.history_archive(&ids).map(|_| ())
            } else {
                s.history_delete(&ids).map(|_| ())
            }
        })
        .await;
        self.core.bump_history();
        r
    }

    async fn history_purge(
        &self,
        scope: PurgeScope,
        search: Option<String>,
        archive: bool,
    ) -> Result<(), ApiError> {
        let r = run_store(&self.core.store, move |s| {
            s.history_purge(scope, search.as_deref(), archive)
                .map(|_| ())
        })
        .await;
        self.core.bump_history();
        r
    }

    async fn history_mark_completed(&self, id: &NzoId) -> Result<(), ApiError> {
        let id = id.clone();
        let r = run_store(&self.core.store, move |s| {
            s.history_mark_completed(&id).map(|_| ())
        })
        .await;
        self.core.bump_history();
        r
    }

    async fn eval_sort(
        &self,
        sort_string: &str,
        job_name: &str,
        multipart_label: &str,
    ) -> Option<String> {
        fenzbd_sorting::eval_sort(sort_string, job_name, multipart_label)
    }

    async fn log_file(&self) -> Vec<u8> {
        match &self.core.log_file {
            Some(p) => tokio::fs::read(p).await.unwrap_or_default(),
            None => Vec::new(),
        }
    }

    async fn test_server(&self, params: &fenzbd_api::params::Params) -> TestResult {
        // Apply the form to an in-memory copy of the config, exactly as saving would
        // (on top of the saved server, if it exists), and test the result. `modes.rs` has
        // already swapped a masked password for the stored one.
        let name = params.get_nonempty("server").unwrap_or("test");
        let form: std::collections::BTreeMap<String, String> = params
            .keys()
            .filter_map(|k| params.get(k).map(|v| (k.to_owned(), v.to_owned())))
            .collect();
        let mut trial = (*self.core.config.get()).clone();
        let server = trial
            .set_item("servers", name, &form)
            .map_err(|e| e.to_string())
            .and_then(|()| {
                fenzbd_config::clean_section_name(name)
                    .and_then(|clean| trial.server(&clean).cloned())
                    .ok_or_else(|| "Invalid server details".to_owned())
            });
        let outcome = match server {
            Ok(server) => {
                let spec = crate::convert::server_spec(0, &server);
                fenzbd_downloader::test_server(&spec)
                    .await
                    .map_err(|e| e.to_string())
            }
            Err(e) => Err(e),
        };
        match outcome {
            Ok(()) => TestResult {
                result: true,
                message: "Connection Successful!".to_owned(),
            },
            Err(message) => TestResult {
                result: false,
                message,
            },
        }
    }

    async fn test_notification(&self, kind: NotifyKind) -> Result<(), String> {
        use fenzbd_services::notify::TestKind;
        let Some(s) = self.core.services() else {
            return Err("not running".to_owned());
        };
        let k = match kind {
            NotifyKind::Email => TestKind::Email,
            NotifyKind::Windows => TestKind::Windows,
            NotifyKind::Notif => TestKind::NotificationCenter,
            NotifyKind::Osd => TestKind::Osd,
            NotifyKind::Pushover => TestKind::Pushover,
            NotifyKind::Pushbullet => TestKind::Pushbullet,
            NotifyKind::Apprise => TestKind::Apprise,
            NotifyKind::Prowl => TestKind::Prowl,
            NotifyKind::Nscript => TestKind::Nscript,
        };
        s.notifier
            .test(k, &std::collections::BTreeMap::new())
            .await
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    async fn regenerate_certs(&self) -> bool {
        let p = self.core.paths();
        tokio::task::spawn_blocking(move || {
            crate::tls::write_certificate(&p.https_cert, &p.https_key).is_ok()
        })
        .await
        .unwrap_or(false)
    }

    async fn create_backup(&self) -> (bool, String) {
        let core = Arc::clone(&self.core);
        match tokio::task::spawn_blocking(move || create_backup(&core))
            .await
            .unwrap_or_else(|e| Err(std::io::Error::other(e)))
        {
            Ok(p) => (true, p.to_string_lossy().into_owned()),
            Err(e) => (false, e.to_string()),
        }
    }

    async fn purge_log_files(&self) {
        crate::logging::clean(&self.core.paths().log_dir);
    }

    async fn delete_orphan(&self, folder: &str) -> bool {
        let Some(name) = single_component(folder) else {
            return false;
        };
        let dir = self.core.paths().download_dir.join(name);
        if !dir.is_dir() {
            return false;
        }
        tokio::fs::remove_dir_all(dir).await.is_ok()
    }

    async fn add_orphan(&self, folder: &str) -> bool {
        let Some(name) = single_component(folder) else {
            return false;
        };
        let dir = self.core.paths().download_dir.join(name);
        let Ok(Some((data, name))) =
            tokio::task::spawn_blocking(move || crate::app::orphan_nzb(&dir)).await
        else {
            return false;
        };
        self.core
            .engine
            .add_nzb(data, name, AddOptions::default())
            .await
            .is_ok()
    }
}

/// `name` if it is exactly one normal path component (no separators, `.`/`..`, roots or
/// drive prefixes).
pub(crate) fn single_component(name: &str) -> Option<&str> {
    let mut comps = Path::new(name).components();
    match (comps.next(), comps.next()) {
        (Some(std::path::Component::Normal(c)), None)
            if c == std::ffi::OsStr::new(name) && !name.contains(['/', '\\']) =>
        {
            Some(name)
        }
        _ => None,
    }
}

/// Whether `path`, with symlinks and `..` resolved, lies strictly inside one of `roots`.
pub(crate) fn contained_in(path: &Path, roots: &[PathBuf]) -> bool {
    let Ok(p) = path.canonicalize() else {
        return false;
    };
    roots
        .iter()
        .any(|r| r.canonicalize().is_ok_and(|r| p.starts_with(&r) && p != r))
}

fn list_scripts(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_file())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| !n.starts_with('.') && !n.starts_with('_'))
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|s| s.to_lowercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orphan_names_must_be_one_component() {
        assert_eq!(single_component("Some.Job"), Some("Some.Job"));
        for bad in ["", ".", "..", "../x", "a/b", "/etc", "a\\b", "x/..", "./x"] {
            assert_eq!(single_component(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn containment_resolves_dotdot_and_symlinks() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("incomplete");
        let outside = tmp.path().join("outside");
        std::fs::create_dir_all(root.join("job")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let roots = vec![root.clone()];
        assert!(contained_in(&root.join("job"), &roots));
        assert!(
            !contained_in(&root, &roots),
            "the root itself is never deleted"
        );
        assert!(!contained_in(&root.join("job/../../outside"), &roots));
        assert!(!contained_in(&outside, &roots));
        assert!(!contained_in(Path::new("/"), &roots));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
            assert!(!contained_in(&root.join("link"), &roots));
        }
    }
}
