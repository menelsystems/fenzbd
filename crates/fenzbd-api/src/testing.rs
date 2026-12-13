//! [`FakeBackend`]: an in-memory [`Backend`] with canned data, for contract tests and for
//! developing the UI without an engine. Every mutating call is recorded in
//! [`FakeBackend::calls`].

#![allow(clippy::expect_used)]

use std::path::PathBuf;
use std::sync::Mutex;

use async_trait::async_trait;
use bytes::Bytes;
use fenzbd_config::ConfigStore;
use fenzbd_core::{JobStatus, NzoId, PostProcessing, Priority};
use fenzbd_store::{HistoryRecord, Periods, StageLog, Store};

use crate::backend::{
    AddRequest, Backend, DiskSpace, Header, JobFile, JobSelector, MoveAction, NotifyKind,
    NzbSearchResults, PostprocItem, QueueJob, QueueSnapshot, ServerConnection, ServerStatus,
    SortField, SpeedLimit, StatusInfo, SwitchTarget, TestResult, WarningEntry,
};
use crate::params::Params;
use crate::v1;

/// The fake's fixed "now" (2023-11-14T22:13:20Z).
pub const NOW: i64 = 1_700_000_000;

/// Mutable canned state of the fake.
#[derive(Debug)]
pub struct FakeState {
    /// Queue snapshot returned by `queue()`.
    pub queue: QueueSnapshot,
    /// Post-processing items.
    pub postproc: Vec<PostprocItem>,
    /// Retained warnings.
    pub warnings: Vec<WarningEntry>,
    /// Scripts in the script dir.
    pub scripts: Vec<String>,
    /// History revision counter.
    pub history_revision: i64,
    /// Ids that exist (for retry, files etc.).
    pub files: Vec<JobFile>,
    /// Log of mutating calls, e.g. `"pause"`, `"queue_delete(all)"`.
    pub calls: Vec<String>,
}

/// A fake engine.
#[derive(Debug)]
pub struct FakeBackend {
    store: Store,
    config: std::sync::Arc<ConfigStore>,
    _dir: tempfile::TempDir,
    state: Mutex<FakeState>,
    /// Every recorded call counts as a change of everything.
    changes: tokio::sync::broadcast::Sender<crate::backend::Change>,
}

fn job(id: &str, name: &str, status: JobStatus, bytes: u64, left: u64) -> QueueJob {
    QueueJob {
        nzo_id: NzoId::new(id),
        name: name.to_owned(),
        priority: Priority::Normal,
        script: None,
        pp: PostProcessing::Delete,
        labels: vec!["DUPLICATE".to_owned()],
        password: None,
        category: Some("*".to_owned()),
        bytes,
        bytes_left: left,
        bytes_missing: 0,
        direct_unpack: None,
        status,
        avg_date: NOW - 3 * 86_400,
        time_added: NOW - 600,
        propagating: false,
    }
}

impl Default for FakeBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeBackend {
    /// A fake with two queued jobs, one job in post-processing, one finished job in history
    /// and one warning. Config is a fresh default (new keys are generated).
    pub fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let config =
            std::sync::Arc::new(ConfigStore::open(dir.path().join("sabnzbd.ini")).expect("config"));
        let store = Store::open_in_memory().expect("store");
        let mut done = HistoryRecord::new(
            NzoId::new("SABnzbd_nzo_done0001"),
            "Finished.Release",
            JobStatus::Completed,
            NOW - 100,
        );
        done.bytes = 3 << 20;
        done.downloaded = 3 << 20;
        done.storage = "/complete/Finished.Release".to_owned();
        done.category = Some("movies".to_owned());
        done.stage_log = vec![StageLog {
            name: "Download".to_owned(),
            actions: vec!["Downloaded in 5 seconds".to_owned()],
        }];
        store.history_add(&done).expect("history");
        let mut pp = HistoryRecord::new(
            NzoId::new("SABnzbd_nzo_pp000001"),
            "Unpacking.Release",
            JobStatus::Extracting,
            NOW,
        );
        pp.bytes = 1 << 20;
        pp.stage_log = vec![StageLog {
            name: "Download".to_owned(),
            actions: vec!["Downloaded in 1 second".to_owned()],
        }];
        let header = Header {
            download_disk: DiskSpace {
                free_gib: 120.5,
                total_gib: 500.0,
            },
            complete_disk: DiskSpace {
                free_gib: 80.25,
                total_gib: 250.0,
            },
            speedlimit_pct: 50,
            speedlimit_abs: 1_048_576,
            have_warnings: 1,
            cache_articles: 3,
            cache_bytes: 2048,
            ..Header::default()
        };
        let queue = QueueSnapshot {
            header,
            bps: 1_572_864,
            jobs: vec![
                job(
                    "SABnzbd_nzo_aaaa0001",
                    "First.Release",
                    JobStatus::Downloading,
                    10 << 20,
                    4 << 20,
                ),
                job(
                    "SABnzbd_nzo_bbbb0002",
                    "Second.Release",
                    JobStatus::Queued,
                    5 << 20,
                    5 << 20,
                ),
            ],
        };
        let files = vec![
            JobFile {
                filename: "a.rar".to_owned(),
                bytes_left: 0,
                bytes: 1 << 20,
                date: NOW - 7200,
                nzf_id: "SABnzbd_nzf_aaaa0001".to_owned(),
                status: "finished",
                set: None,
            },
            JobFile {
                filename: "b.par2".to_owned(),
                bytes_left: 100,
                bytes: 2 << 20,
                date: NOW - 7200,
                nzf_id: "SABnzbd_nzf_aaaa0002".to_owned(),
                status: "queued",
                set: Some("b".to_owned()),
            },
        ];
        let state = FakeState {
            queue,
            postproc: vec![PostprocItem {
                record: pp,
                action_line: "Unpacking 3/5".to_owned(),
                active: true,
            }],
            warnings: vec![WarningEntry {
                kind: "WARNING".to_owned(),
                text: "Something odd".to_owned(),
                time: NOW - 5,
                origin: "interface123".to_owned(),
            }],
            scripts: vec!["notify.py".to_owned(), "Another.sh".to_owned()],
            history_revision: 7,
            files,
            calls: Vec::new(),
        };
        Self {
            store,
            config,
            _dir: dir,
            changes: tokio::sync::broadcast::channel(64).0,
            state: Mutex::new(state),
        }
    }

    /// Mutates the config through the real [`ConfigStore`].
    pub fn configure(&self, f: impl FnOnce(&mut fenzbd_config::Config)) {
        self.config
            .update(|c| {
                f(c);
                Ok(())
            })
            .expect("config update");
    }

    /// The current api key.
    pub fn api_key(&self) -> String {
        self.config.get().misc.api_key.expose().to_owned()
    }

    /// The current nzb key.
    pub fn nzb_key(&self) -> String {
        self.config.get().misc.nzb_key.expose().to_owned()
    }

    /// Mutates the canned state.
    pub fn with_state<R>(&self, f: impl FnOnce(&mut FakeState) -> R) -> R {
        f(&mut self.lock())
    }

    /// Recorded mutating calls.
    pub fn calls(&self) -> Vec<String> {
        self.lock().calls.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn rec(&self, call: impl Into<String>) {
        self.lock().calls.push(call.into());
        let _ = self.changes.send(crate::backend::Change::ALL);
    }

    fn known(&self, id: &NzoId) -> bool {
        self.lock().queue.jobs.iter().any(|j| &j.nzo_id == id)
    }
}

fn join(ids: &[NzoId]) -> String {
    ids.iter().map(NzoId::as_str).collect::<Vec<_>>().join(",")
}

#[async_trait]
impl Backend for FakeBackend {
    fn changes(&self) -> tokio::sync::broadcast::Receiver<crate::backend::Change> {
        self.changes.subscribe()
    }

    fn store(&self) -> &Store {
        &self.store
    }
    fn config(&self) -> std::sync::Arc<ConfigStore> {
        self.config.clone()
    }
    fn now(&self) -> i64 {
        NOW
    }
    fn periods(&self) -> Periods {
        Periods {
            today: "2023-11-14".to_owned(),
            week_start: "2023-11-13".to_owned(),
            month_start: "2023-11-01".to_owned(),
        }
    }
    fn version(&self) -> String {
        "4.5.0".to_owned()
    }

    async fn dashboard_overview(&self) -> v1::Overview {
        let card = |id: &str, name: &str, p: Option<f64>| v1::JobCard {
            id: id.to_owned(),
            name: name.to_owned(),
            category: "movies".to_owned(),
            size_bytes: 5 << 20,
            priority: v1::JobPriority::Normal,
            progress: p,
            eta_secs: p.map(|_| 90),
            detail: None,
            waiting_until: None,
            paused: false,
        };
        v1::Overview {
            speed_bps: 1_572_864,
            remaining_bytes: 9 << 20,
            timeleft_secs: Some(6),
            today_bytes: 3 << 30,
            free_bytes: v1::FreeBytes {
                incomplete: 120 << 30,
                complete: 80 << 30,
            },
            paused: false,
            paused_until: None,
            speed_limit_bps: Some(1_048_576),
            servers: vec![v1::ServerLive {
                id: "main".to_owned(),
                display_name: "Main".to_owned(),
                priority: 0,
                optional: false,
                required: false,
                enabled: true,
                state: v1::ServerLiveState::Active,
                reason: None,
                retry_at: None,
                connections_busy: 7,
                connections_total: 8,
                bps: 1_200_000,
                bytes_today: 3 << 30,
                articles_today: 4000,
                missing_today: 12,
            }],
            current_job: Some(v1::CurrentJob {
                id: "SABnzbd_nzo_aaaa0001".to_owned(),
                name: "First.Release".to_owned(),
                category: "movies".to_owned(),
                size_bytes: 10 << 20,
                file_count: 12,
                article_count: 100,
                articles_done: 60,
                added_at: (NOW - 600) * 1000,
            }),
            pipeline: v1::Pipeline {
                queued: vec![card("SABnzbd_nzo_bbbb0002", "Second.Release", None)],
                queued_total: 1,
                downloading: vec![card("SABnzbd_nzo_aaaa0001", "First.Release", Some(0.6))],
                repair: Vec::new(),
                unpack: Vec::new(),
                finishing: Vec::new(),
            },
            done_today: v1::DoneToday {
                completed: 1,
                failed: 0,
                repaired: 0,
            },
            recent: vec![v1::HistoryItem {
                id: "SABnzbd_nzo_done0001".to_owned(),
                name: "Finished.Release".to_owned(),
                category: "movies".to_owned(),
                size_bytes: 3 << 20,
                status: v1::HistoryStatus::Completed,
                fail_message: String::new(),
                repaired_blocks: None,
                storage: "Finished.Release".to_owned(),
                completed_at: (NOW - 100) * 1000,
            }],
        }
    }

    async fn dashboard_speed(&self) -> v1::SpeedHistory {
        v1::SpeedHistory {
            interval_ms: 5000,
            servers: vec![
                v1::SpeedServer {
                    id: "main".to_owned(),
                    display_name: "Main".to_owned(),
                },
                v1::SpeedServer {
                    id: "backup".to_owned(),
                    display_name: "Backup".to_owned(),
                },
            ],
            samples: vec![
                v1::SpeedSample {
                    t: (NOW - 5) * 1000,
                    bps: vec![1_000_000, 0],
                },
                v1::SpeedSample {
                    t: NOW * 1000,
                    bps: vec![1_200_000, 300_000],
                },
            ],
        }
    }

    async fn dashboard_articles(&self, id: &NzoId) -> Option<v1::ArticleMap> {
        if !self.known(id) {
            return None;
        }
        // waiting, in flight, missing, done (unknown), delivered by server 0 / 1
        let states = [0u8, 1, 2, 3, 4, 5, 5];
        Some(v1::ArticleMap {
            id: id.as_str().to_owned(),
            article_count: states.len() as u64,
            servers: vec![
                v1::ArticleServer {
                    idx: 0,
                    id: "main".to_owned(),
                    display_name: "Main".to_owned(),
                },
                v1::ArticleServer {
                    idx: 1,
                    id: "backup".to_owned(),
                    display_name: "Backup".to_owned(),
                },
            ],
            states: v1::encode_states(&states),
            counts: v1::ArticleCounts {
                waiting: 1,
                in_flight: 1,
                missing: 1,
                done: 4,
                by_server: vec![0, 2],
            },
            repair: v1::RepairOutlook {
                missing_articles: 1,
                blocks_needed: 3,
                blocks_available: 40,
                volumes_postponed: 3,
            },
            next: v1::NextSteps {
                archive: Some(v1::ArchiveKind::Rar),
                archive_volumes: 12,
                sort_target: Some("Movies/First Release (2020)".to_owned()),
                script: None,
            },
        })
    }

    async fn queue(&self) -> QueueSnapshot {
        self.lock().queue.clone()
    }

    async fn status(&self, _calculate_performance: bool, _skip_dashboard: bool) -> StatusInfo {
        let q = self.lock().queue.clone();
        StatusInfo {
            header: q.header,
            logfile: "/log/sabnzbd.log".to_owned(),
            weblogfile: "/log/sabnzbd.html".to_owned(),
            webdir: "/ui".to_owned(),
            loglevel: "1".to_owned(),
            orphan_folders: vec!["orphan1".to_owned()],
            configfn: "/cfg/sabnzbd.ini".to_owned(),
            warnings: self.lock().warnings.clone(),
            uptime: "1h".to_owned(),
            color_scheme: "Default".to_owned(),
            confighelpuri: "https://sabnzbd.org/wiki/configuration/4.5/".to_owned(),
            pid: 4242,
            active_lang: "en".to_owned(),
            url_base: String::new(),
            cache_buster: "4.5.0-fake".to_owned(),
            loadavg: "0.10 | 0.20 | 0.30".to_owned(),
            downloaddir: "/incomplete".to_owned(),
            completedir: "/complete".to_owned(),
            localipv4: "192.168.0.2".to_owned(),
            servers: vec![ServerStatus {
                name: "news.example.com".to_owned(),
                active: true,
                active_connections: 1,
                total_connections: 8,
                connections: vec![ServerConnection {
                    thread_num: 1,
                    art_name: "<abc@example>".to_owned(),
                    nzf_name: "a.rar".to_owned(),
                    nzo_name: "First.Release".to_owned(),
                }],
                ssl: true,
                ssl_info: "TLSv1.3".to_owned(),
                ip_address: Some("203.0.113.9".to_owned()),
                canon_name: None,
                warning: String::new(),
                error: String::new(),
                priority: 0,
                optional: false,
                bps: 1_048_576,
            }],
            ..StatusInfo::default()
        }
    }

    async fn postproc_items(&self) -> Vec<PostprocItem> {
        self.lock().postproc.clone()
    }
    async fn warnings(&self) -> Vec<WarningEntry> {
        self.lock().warnings.clone()
    }
    async fn clear_warnings(&self) {
        self.lock().warnings.clear();
        self.rec("clear_warnings");
    }
    async fn job_files(&self, id: &NzoId) -> Option<Vec<JobFile>> {
        self.known(id).then(|| self.lock().files.clone())
    }
    async fn scripts(&self) -> Vec<String> {
        self.lock().scripts.clone()
    }
    async fn history_revision(&self) -> i64 {
        self.lock().history_revision
    }

    async fn queue_delete(&self, selector: JobSelector, delete_files: bool) -> Vec<NzoId> {
        let mut st = self.lock();
        let (removed, tag) = match &selector {
            JobSelector::All { .. } => {
                let all: Vec<NzoId> = st.queue.jobs.iter().map(|j| j.nzo_id.clone()).collect();
                st.queue.jobs.clear();
                (all, "all".to_owned())
            }
            JobSelector::Ids(ids) => {
                let mut removed = Vec::new();
                st.queue.jobs.retain(|j| {
                    let hit = ids.contains(&j.nzo_id);
                    if hit {
                        removed.push(j.nzo_id.clone());
                    }
                    !hit
                });
                (removed, join(ids))
            }
        };
        st.calls
            .push(format!("queue_delete({tag},files={delete_files})"));
        drop(st);
        let _ = self.changes.send(crate::backend::Change::ALL);
        removed
    }
    async fn queue_delete_files(&self, id: &NzoId, nzf_ids: &[String]) -> Vec<String> {
        self.rec(format!("queue_delete_files({id},{})", nzf_ids.join(",")));
        if self.known(id) {
            nzf_ids.to_vec()
        } else {
            Vec::new()
        }
    }
    async fn queue_rename(&self, id: &NzoId, name: &str, password: Option<&str>) -> bool {
        self.rec(format!("queue_rename({id},{name},{password:?})"));
        let mut st = self.lock();
        match st.queue.jobs.iter_mut().find(|j| &j.nzo_id == id) {
            Some(j) => {
                j.name = name.to_owned();
                true
            }
            None => false,
        }
    }
    async fn queue_set_paused(&self, ids: &[NzoId], paused: bool) {
        self.rec(format!("queue_set_paused({},{paused})", join(ids)));
    }
    async fn queue_priority(&self, id: &NzoId, priority: Priority) -> Option<i64> {
        self.rec(format!("queue_priority({id},{priority})"));
        if priority == Priority::Stop {
            return None;
        }
        let st = self.lock();
        Some(
            st.queue
                .jobs
                .iter()
                .position(|j| &j.nzo_id == id)
                .map_or(-1, |p| p as i64),
        )
    }
    async fn queue_sort(&self, field: SortField, descending: bool) {
        self.rec(format!("queue_sort({field:?},{descending})"));
    }
    async fn set_complete_action(&self, action: Option<String>) {
        self.rec(format!("set_complete_action({action:?})"));
        self.lock().queue.header.finish_action = action;
    }
    async fn queue_switch(&self, id: &NzoId, target: SwitchTarget) -> Option<(i64, i8)> {
        self.rec(format!("queue_switch({id},{target:?})"));
        self.known(id).then_some((0, 0))
    }
    async fn change_category(&self, ids: &[NzoId], category: Option<String>) -> usize {
        self.rec(format!("change_category({},{category:?})", join(ids)));
        ids.iter().filter(|i| self.known(i)).count()
    }
    async fn change_script(&self, ids: &[NzoId], script: Option<String>) -> bool {
        self.rec(format!("change_script({},{script:?})", join(ids)));
        script.is_none_or(|s| self.lock().scripts.contains(&s)) && ids.iter().any(|i| self.known(i))
    }
    async fn change_opts(&self, ids: &[NzoId], pp: PostProcessing) -> usize {
        self.rec(format!("change_opts({},{pp})", join(ids)));
        ids.iter().filter(|i| self.known(i)).count()
    }
    async fn move_files(
        &self,
        action: MoveAction,
        id: &NzoId,
        nzf_ids: &[String],
        size: Option<usize>,
    ) -> Vec<String> {
        self.rec(format!("move_files({action:?},{id},{size:?})"));
        nzf_ids.to_vec()
    }
    async fn cancel_pp(&self, ids: &[NzoId]) -> bool {
        self.rec(format!("cancel_pp({})", join(ids)));
        let mut st = self.lock();
        let before = st.postproc.len();
        st.postproc.retain(|i| !ids.contains(&i.record.nzo_id));
        st.postproc.len() != before
    }

    async fn pause(&self) {
        self.rec("pause");
        self.lock().queue.header.paused = true;
    }
    async fn resume(&self) {
        self.rec("resume");
        self.lock().queue.header.paused = false;
    }
    async fn pause_for(&self, minutes: i64) {
        self.rec(format!("pause_for({minutes})"));
    }
    async fn set_speed_limit(&self, limit: SpeedLimit) {
        self.rec(format!("set_speed_limit({limit:?})"));
    }
    async fn pause_pp(&self) {
        self.rec("pause_pp");
    }
    async fn resume_pp(&self) {
        self.rec("resume_pp");
    }
    async fn reset_quota(&self) {
        self.rec("reset_quota");
    }
    async fn disconnect(&self) {
        self.rec("disconnect");
    }
    async fn rss_now(&self) {
        self.rec("rss_now");
    }
    async fn watched_now(&self) {
        self.rec("watched_now");
    }
    async fn shutdown(&self) {
        self.rec("shutdown");
    }
    async fn restart(&self, repair: bool) {
        self.rec(format!("restart(repair={repair})"));
    }

    async fn add(&self, request: AddRequest) -> Vec<NzoId> {
        let what = match &request.source {
            crate::backend::AddSource::File { filename, data } => {
                format!("file:{filename}:{}", data.len())
            }
            crate::backend::AddSource::Url(u) => format!("url:{u}"),
            crate::backend::AddSource::Spooled { filename, file } => {
                let len = std::fs::metadata(&**file).map_or(0, |m| m.len());
                format!("spooled:{filename}:{len}")
            }
            crate::backend::AddSource::LocalFile(p) => format!("local:{}", p.display()),
        };
        self.rec(format!(
            "add({what},nzbname={:?},cat={:?},script={:?},pp={:?},prio={})",
            request.nzbname, request.category, request.script, request.pp, request.priority
        ));
        vec![NzoId::new("SABnzbd_nzo_new00001")]
    }
    async fn retry(
        &self,
        id: &NzoId,
        new_nzb: Option<(String, Bytes)>,
        _password: Option<String>,
    ) -> Option<NzoId> {
        self.rec(format!("retry({id},upload={})", new_nzb.is_some()));
        (id.as_str() == "SABnzbd_nzo_failed01").then(|| NzoId::new("SABnzbd_nzo_retry001"))
    }
    async fn retry_all(&self) -> Vec<Option<NzoId>> {
        self.rec("retry_all");
        vec![Some(NzoId::new("SABnzbd_nzo_retry001")), None]
    }
    async fn remove_paths(&self, paths: Vec<PathBuf>) {
        self.rec(format!("remove_paths({})", paths.len()));
    }

    async fn translate(&self, value: &str) -> String {
        value.to_uppercase()
    }
    async fn gc_stats(&self) -> Vec<String> {
        vec!["TryList(1)".to_owned()]
    }
    async fn eval_sort(&self, sort_string: &str, job_name: &str, _label: &str) -> Option<String> {
        Some(format!("/sorted/{job_name}/{sort_string}"))
    }
    async fn log_file(&self) -> Vec<u8> {
        b"log line 1\nlog line 2\n".to_vec()
    }
    async fn test_notification(&self, kind: NotifyKind) -> Result<(), String> {
        self.rec(format!("test_notification({})", kind.mode()));
        if kind == NotifyKind::Prowl {
            Err("Prowl failed".to_owned())
        } else {
            Ok(())
        }
    }
    async fn test_server(&self, params: &Params) -> TestResult {
        self.rec(format!("test_server({})", params.get("host").unwrap_or("")));
        TestResult {
            result: true,
            message: "Connection Successful!".to_owned(),
        }
    }
    async fn test_indexer(&self, _params: &Params) -> TestResult {
        TestResult {
            result: true,
            message: "Connected".to_owned(),
        }
    }
    async fn regenerate_certs(&self) -> bool {
        true
    }
    async fn create_backup(&self) -> (bool, String) {
        (true, "/backup/sabnzbd.zip".to_owned())
    }
    async fn purge_log_files(&self) {
        self.rec("purge_log_files");
    }
    async fn nzb_search(
        &self,
        search: &str,
        _c: &str,
    ) -> Result<NzbSearchResults, crate::ApiError> {
        Ok(NzbSearchResults {
            query: search.to_owned(),
            results: vec![serde_json::json!({"title": "Hit", "age": "2d"})],
            total: 1,
            total_available: 5,
        })
    }
    async fn nzb_search_caps(&self) -> (Vec<String>, Vec<String>) {
        (vec!["Movies".to_owned()], vec!["indexer1".to_owned()])
    }
    async fn unblock_server(&self, server: &str) {
        self.rec(format!("unblock_server({server})"));
    }
    async fn delete_orphan(&self, folder: &str) -> bool {
        self.rec(format!("delete_orphan({folder})"));
        folder == "orphan1"
    }
    async fn delete_all_orphans(&self) {
        self.rec("delete_all_orphans");
    }
    async fn add_orphan(&self, folder: &str) -> bool {
        self.rec(format!("add_orphan({folder})"));
        folder == "orphan1"
    }
    async fn add_all_orphans(&self) {
        self.rec("add_all_orphans");
    }
}
