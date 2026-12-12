//! [`Engine::start`] and the cloneable [`EngineHandle`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use fenzbd_core::work::ServerSpec;
use fenzbd_core::{Event, JobKey, JobStatus, NzoId, PostProcessing, Priority, ServerSet};
use fenzbd_store::kv::keys;
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::actor::{Actor, ActorInit, Cmd, Shared, SwitchWith};
use crate::article_map::ArticleMapData;
use crate::config::{EngineConfig, SortDirection, SortField, cat_to_opts};
use crate::deps::EngineDeps;
use crate::ingest::{self, IngestEnv, QueueDupes, Reuse};
use crate::meter::Quota;
use crate::model::{Job, Par2State};
use crate::queue::FileMove;
use crate::records;
use crate::types::{
    AddError, AddOptions, EngineError, FileSlot, PpSlot, QueueSnapshot, RetryResult, SpeedLimit,
};
use crate::work::EngineWork;

/// Entry point.
#[derive(Debug)]
pub struct Engine;

impl Engine {
    /// Loads the persisted queue, starts the actor and returns the control handle plus the
    /// work source to hand to the downloader.
    ///
    /// # Errors
    /// [`EngineError::Store`] if the queue cannot be loaded.
    pub async fn start(deps: EngineDeps) -> Result<(EngineHandle, Arc<EngineWork>), EngineError> {
        let EngineDeps {
            store,
            config,
            downloader,
            post,
            clock,
            servers,
            pre_queue,
            duplicate_key,
            disk,
        } = deps;
        let mut config = config;
        if !config.categories.iter().any(|c| c.name == "*") {
            config
                .categories
                .insert(0, crate::config::Category::default_category());
        }
        let config = Arc::new(config);
        let s = store.clone();
        let (records, quota_state, paused_kv) = tokio::task::spawn_blocking(move || {
            let q = s.load_queue()?;
            let quota = s.quota_state()?;
            let paused = s.kv_get_bool(keys::PAUSED)?;
            Ok::<_, fenzbd_store::Error>((q, quota, paused))
        })
        .await
        .map_err(|e| EngineError::Store(e.to_string()))?
        .map_err(|e| EngineError::Store(e.to_string()))?;

        let mut file_ids = HashMap::new();
        let mut jobs = Vec::with_capacity(records.len());
        for rec in records {
            file_ids.insert(rec.nzo_id.clone(), rec.files.iter().map(|f| f.id).collect());
            jobs.push(records::restore_job(rec, JobKey(0)));
        }
        let (store_tx, writer) = crate::persist::spawn(store.clone(), file_ids);
        let (cmd_tx, cmd_rx) = mpsc::channel(256);
        let (work_tx, work_rx) = mpsc::unbounded_channel();
        let (internal_tx, internal_rx) = mpsc::unbounded_channel();
        let (gen_tx, gen_rx) = watch::channel(0u64);
        let (snap_tx, snap_rx) = watch::channel(Arc::new(QueueSnapshot::default()));
        let (events, _) = broadcast::channel(256);
        let paused =
            config.start_paused || (config.preserve_paused_state && paused_kv == Some(true));
        let quota = Quota::new(config.quota.clone(), quota_state, clock.as_ref());
        let shared = Arc::new(Shared {
            config: RwLock::new(Arc::clone(&config)),
            store,
            clock: Arc::clone(&clock),
            pre_queue,
            duplicate_key,
            snapshot: snap_rx,
            events: events.clone(),
            paused_priorities: RwLock::new(Vec::new()),
        });
        let mut actor = Actor::new(ActorInit {
            shared: Arc::clone(&shared),
            config,
            store_tx,
            writer,
            downloader,
            post,
            clock,
            disk,
            internal_tx,
            cmd_weak: cmd_tx.downgrade(),
            servers,
            paused,
            quota,
            work_gen: gen_tx,
            snapshot_tx: snap_tx,
            events,
            jobs,
        });
        // Restored jobs are in the snapshot before anyone can read it (the URL grabber resumes
        // `Grabbing` placeholders from it right after start).
        actor.publish();
        tokio::spawn(actor.run(cmd_rx, work_rx, internal_rx));
        Ok((
            EngineHandle::from_parts(cmd_tx, shared),
            Arc::new(EngineWork::new(work_tx, gen_rx)),
        ))
    }
}

/// Cloneable control handle used by the API, services and the binary.
#[derive(Clone)]
pub struct EngineHandle {
    tx: mpsc::Sender<Cmd>,
    shared: Arc<Shared>,
}

impl std::fmt::Debug for EngineHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineHandle").finish_non_exhaustive()
    }
}

impl EngineHandle {
    pub(crate) fn from_parts(tx: mpsc::Sender<Cmd>, shared: Arc<Shared>) -> Self {
        Self { tx, shared }
    }

    async fn send(&self, cmd: Cmd) -> Result<(), EngineError> {
        self.tx.send(cmd).await.map_err(|_| EngineError::Stopped)
    }

    async fn ask<T>(&self, make: impl FnOnce(oneshot::Sender<T>) -> Cmd) -> Result<T, EngineError> {
        let (tx, rx) = oneshot::channel();
        self.send(make(tx)).await?;
        rx.await.map_err(|_| EngineError::Stopped)
    }

    /// Latest queue/status snapshot (updated on change, at most 4 times a second).
    pub fn snapshot(&self) -> watch::Receiver<Arc<QueueSnapshot>> {
        self.shared.snapshot.clone()
    }

    /// Event stream.
    pub fn events(&self) -> broadcast::Receiver<Event> {
        self.shared.events.subscribe()
    }

    /// Jobs waiting for or in post-processing, for merging into the history view.
    pub fn pp_jobs(&self) -> Vec<PpSlot> {
        self.shared.snapshot.borrow().post_processing.clone()
    }

    /// The configuration currently in effect.
    pub fn config(&self) -> Arc<EngineConfig> {
        self.shared.config()
    }

    async fn prepare(
        &self,
        data: Vec<u8>,
        filename: String,
        opts: AddOptions,
        reuse: Reuse,
    ) -> Result<Vec<ingest::Prepared>, AddError> {
        let tx = self.tx.clone();
        let queue_dupes = move |name: String,
                                md5: Option<String>,
                                key: Option<String>|
              -> crate::deps::BoxFuture<'static, QueueDupes> {
            let tx = tx.clone();
            Box::pin(async move {
                let (reply, rx) = oneshot::channel();
                if tx
                    .send(Cmd::QueueDupes {
                        name,
                        md5,
                        key,
                        reply,
                    })
                    .await
                    .is_err()
                {
                    return QueueDupes::default();
                }
                rx.await.unwrap_or_default()
            })
        };
        let paused_priorities = self
            .shared
            .paused_priorities
            .read()
            .map(|p| p.clone())
            .unwrap_or_default();
        let env = IngestEnv {
            config: self.shared.config(),
            store: &self.shared.store,
            now: self.shared.clock.now(),
            pre_queue: self.shared.pre_queue.clone(),
            duplicate_key: self.shared.duplicate_key.clone(),
            queue_dupes: &queue_dupes,
            paused_priorities,
        };
        ingest::prepare(&env, data, filename, opts, reuse).await
    }

    async fn insert(
        &self,
        prepared: Vec<ingest::Prepared>,
        replace: Option<NzoId>,
        history_delete: Option<NzoId>,
    ) -> Result<Vec<NzoId>, AddError> {
        let (reply, rx) = oneshot::channel();
        self.tx
            .send(Cmd::Insert {
                prepared,
                replace,
                history_delete,
                reply,
            })
            .await
            .map_err(|_| AddError::Stopped)?;
        rx.await.map_err(|_| AddError::Stopped)
    }

    /// Adds an NZB (plain, gzip, bzip2 or a zip of NZBs). Returns the new job ids; jobs sent
    /// straight to history (duplicate "fail" action, unwanted extension abort, pre-queue
    /// reject-to-history) are included.
    ///
    /// # Errors
    /// See [`AddError`].
    pub async fn add_nzb(
        &self,
        data: Vec<u8>,
        filename: impl Into<String>,
        opts: AddOptions,
    ) -> Result<Vec<NzoId>, AddError> {
        let prepared = self
            .prepare(data, filename.into(), opts, Reuse::default())
            .await?;
        self.insert(prepared, None, None).await
    }

    /// Queues a `Grabbing` placeholder for a URL; the grabber later calls
    /// [`Self::fulfil_url`] or [`Self::fail_url`].
    ///
    /// # Errors
    /// [`EngineError::Stopped`].
    pub async fn add_url_placeholder(
        &self,
        url: impl Into<String>,
        opts: AddOptions,
    ) -> Result<NzoId, EngineError> {
        let url = url.into();
        let config = self.shared.config();
        let r = cat_to_opts(
            &config,
            opts.category.as_deref(),
            opts.pp,
            opts.script.as_deref(),
            opts.priority,
        );
        let nzo_id = opts.nzo_id.clone().unwrap_or_else(fenzbd_store::new_nzo_id);
        let job = placeholder_job(
            nzo_id,
            &url,
            &opts,
            &r,
            self.shared.clock.now(),
            &config.incomplete_dir,
        );
        self.ask(|reply| Cmd::Placeholder {
            job: Box::new(job),
            reply,
        })
        .await
    }

    /// Completes a URL placeholder with the fetched NZB (keeps its id and position).
    ///
    /// # Errors
    /// [`EngineError::NotFound`] if no such placeholder; [`EngineError::Add`] if the NZB is bad.
    pub async fn fulfil_url(
        &self,
        nzo_id: &NzoId,
        data: Vec<u8>,
        filename: impl Into<String>,
    ) -> Result<Vec<NzoId>, EngineError> {
        let opts = self
            .ask(|reply| Cmd::PlaceholderInfo {
                nzo: nzo_id.clone(),
                reply,
            })
            .await?
            .ok_or(EngineError::NotFound)?;
        let prepared = self
            .prepare(data, filename.into(), opts, Reuse::default())
            .await?;
        Ok(self.insert(prepared, Some(nzo_id.clone()), None).await?)
    }

    /// Fails a URL placeholder into history (`report = future`, retryable).
    ///
    /// # Errors
    /// [`EngineError::Stopped`].
    pub async fn fail_url(
        &self,
        nzo_id: &NzoId,
        message: impl Into<String>,
    ) -> Result<bool, EngineError> {
        let message = message.into();
        self.ask(|reply| Cmd::FailUrl {
            nzo: nzo_id.clone(),
            message,
            reply,
        })
        .await
    }

    /// Pauses downloading (cancels a timed pause).
    pub async fn pause(&self) -> Result<(), EngineError> {
        self.send(Cmd::Pause).await
    }

    /// Resumes downloading (cancels a timed pause).
    pub async fn resume(&self) -> Result<(), EngineError> {
        self.send(Cmd::Resume).await
    }

    /// Pauses for `d`, then resumes; zero resumes immediately.
    pub async fn pause_for(&self, d: Duration) -> Result<(), EngineError> {
        self.send(Cmd::PauseFor(d)).await
    }

    /// Pauses jobs; returns the ids as given.
    pub async fn pause_jobs(&self, ids: Vec<NzoId>) -> Result<Vec<NzoId>, EngineError> {
        self.ask(|reply| Cmd::PauseJobs {
            ids,
            pause: true,
            reply,
        })
        .await
    }

    /// Resumes jobs; returns the ids as given.
    pub async fn resume_jobs(&self, ids: Vec<NzoId>) -> Result<Vec<NzoId>, EngineError> {
        self.ask(|reply| Cmd::PauseJobs {
            ids,
            pause: false,
            reply,
        })
        .await
    }

    /// Pauses (or resumes) every job of a category (scheduler `pause_cat`/`resume_cat`).
    pub async fn pause_category(
        &self,
        category: impl Into<String>,
        pause: bool,
    ) -> Result<(), EngineError> {
        self.send(Cmd::PauseCategory {
            category: category.into(),
            pause,
        })
        .await
    }

    /// Pauses (or resumes) every job of a priority; while paused, new jobs of that priority
    /// are added paused (scheduler `pause_all_low/normal/high`).
    pub async fn pause_priority(&self, priority: Priority, pause: bool) -> Result<(), EngineError> {
        self.send(Cmd::PausePriority { priority, pause }).await
    }

    /// Removes queued jobs; returns the removed ids.
    pub async fn delete_jobs(
        &self,
        ids: Vec<NzoId>,
        delete_files: bool,
    ) -> Result<Vec<NzoId>, EngineError> {
        self.ask(|reply| Cmd::Delete {
            ids: Some(ids),
            search: None,
            delete_files,
            reply,
        })
        .await
    }

    /// Removes every queued job (optionally only names containing `search`).
    pub async fn delete_all(
        &self,
        search: Option<String>,
        delete_files: bool,
    ) -> Result<Vec<NzoId>, EngineError> {
        self.ask(|reply| Cmd::Delete {
            ids: None,
            search,
            delete_files,
            reply,
        })
        .await
    }

    /// Moves a job to a queue index; returns the final index.
    pub async fn move_job(&self, id: NzoId, index: usize) -> Result<Option<usize>, EngineError> {
        self.ask(|reply| Cmd::Move { id, index, reply }).await
    }

    /// sabnzbd `switch`: returns `(new position, new priority)`, `None` for unknown ids.
    pub async fn switch(
        &self,
        id: NzoId,
        with: SwitchWith,
    ) -> Result<Option<(usize, Priority)>, EngineError> {
        self.ask(|reply| Cmd::Switch { id, with, reply }).await
    }

    /// Sorts the queue.
    pub async fn sort(&self, field: SortField, dir: SortDirection) -> Result<(), EngineError> {
        self.send(Cmd::Sort { field, dir }).await
    }

    /// Sets the priority of jobs; returns the last job's new position (`None` for unknown
    /// ids or Stop, which ends the job).
    pub async fn set_priority(
        &self,
        ids: Vec<NzoId>,
        priority: Priority,
    ) -> Result<Option<usize>, EngineError> {
        self.ask(|reply| Cmd::SetPriority {
            ids,
            priority,
            reply,
        })
        .await
    }

    /// Changes the category (re-applying its pp/script/priority); returns how many changed.
    pub async fn change_category(
        &self,
        ids: Vec<NzoId>,
        category: impl Into<String>,
    ) -> Result<usize, EngineError> {
        let category = category.into();
        self.ask(|reply| Cmd::ChangeCategory {
            ids,
            category,
            reply,
        })
        .await
    }

    /// Changes the script (`None` = no script).
    pub async fn change_script(
        &self,
        ids: Vec<NzoId>,
        script: Option<String>,
    ) -> Result<usize, EngineError> {
        self.ask(|reply| Cmd::ChangeScript { ids, script, reply })
            .await
    }

    /// Changes post-processing.
    pub async fn change_pp(
        &self,
        ids: Vec<NzoId>,
        pp: PostProcessing,
    ) -> Result<usize, EngineError> {
        self.ask(|reply| Cmd::ChangePp { ids, pp, reply }).await
    }

    /// Renames a job; a `{{password}}` in `name` is split off unless `password` is given.
    pub async fn rename(
        &self,
        id: NzoId,
        name: impl Into<String>,
        password: Option<String>,
    ) -> Result<bool, EngineError> {
        let name = name.into();
        self.ask(|reply| Cmd::Rename {
            id,
            name,
            password,
            reply,
        })
        .await
    }

    /// Files of a job (`get_files`), `None` for an unknown job.
    pub async fn files(&self, id: NzoId) -> Result<Option<Vec<FileSlot>>, EngineError> {
        self.ask(|reply| Cmd::Files { id, reply }).await
    }

    /// Per-article state map of a job (see [`ArticleMapData`]), `None` for an unknown job
    /// or a stopped engine. Built from in-memory state in one pass over the articles.
    pub async fn article_map(&self, id: &NzoId) -> Option<ArticleMapData> {
        self.ask(|reply| Cmd::ArticleMap {
            id: id.clone(),
            reply,
        })
        .await
        .ok()
        .flatten()
    }

    /// Removes files from a downloading job; returns the removed nzf ids.
    pub async fn delete_files(
        &self,
        id: NzoId,
        nzf_ids: Vec<String>,
    ) -> Result<Vec<String>, EngineError> {
        self.ask(|reply| Cmd::DeleteFiles { id, nzf_ids, reply })
            .await
    }

    /// Moves files inside a job's download order.
    pub async fn move_files(
        &self,
        id: NzoId,
        nzf_ids: Vec<String>,
        how: FileMove,
    ) -> Result<bool, EngineError> {
        self.ask(|reply| Cmd::MoveFiles {
            id,
            nzf_ids,
            how,
            reply,
        })
        .await
    }

    /// Retries a failed history job: re-queues its stored NZB (or `nzb`, a replacement upload)
    /// into the existing work dir, keeping already completed files.
    ///
    /// # Errors
    /// [`EngineError::NotFound`] if the job is not in history or its NZB is gone.
    pub async fn retry(
        &self,
        nzo_id: &NzoId,
        nzb: Option<(Vec<u8>, String)>,
        password: Option<String>,
    ) -> Result<RetryResult, EngineError> {
        let store = self.shared.store.clone();
        let id = nzo_id.clone();
        let rec = tokio::task::spawn_blocking(move || store.history_get(&id))
            .await
            .map_err(|e| EngineError::Store(e.to_string()))?
            .map_err(|e| EngineError::Store(e.to_string()))?
            .ok_or(EngineError::NotFound)?;
        let opts = AddOptions {
            name: Some(rec.name.clone()),
            password: password.or(rec.password.clone()),
            category: rec.category.clone(),
            pp: Some(rec.pp),
            script: rec.script.clone(),
            priority: Priority::Default,
            url: rec.url.clone(),
            nzo_id: Some(nzo_id.clone()),
            skip_dupe_check: true,
        };
        if rec.report == "future"
            && let Some(url) = rec.url.clone()
        {
            let store = self.shared.store.clone();
            let id = nzo_id.clone();
            let _ = tokio::task::spawn_blocking(move || store.history_delete(&[id])).await;
            let new = self
                .add_url_placeholder(url.clone(), AddOptions { name: None, ..opts })
                .await?;
            return Ok(RetryResult::Url { nzo_id: new, url });
        }
        let work_dir = PathBuf::from(&rec.path);
        let (data, filename) = match nzb {
            Some(n) => n,
            None => {
                let dir = work_dir.clone();
                tokio::task::spawn_blocking(move || find_stored_nzb(&dir))
                    .await
                    .map_err(|e| EngineError::Store(e.to_string()))?
                    .ok_or(EngineError::NotFound)?
            }
        };
        let mut prepared = self
            .prepare(
                data,
                filename,
                opts,
                Reuse {
                    work_dir: Some(work_dir),
                },
            )
            .await?;
        let mut done = Vec::with_capacity(prepared.len());
        for mut p in prepared.drain(..) {
            p.job = tokio::task::spawn_blocking(move || {
                let mut job = p.job;
                ingest::mark_existing_files(&mut job);
                job
            })
            .await
            .map_err(|e| EngineError::Store(e.to_string()))?;
            p.to_history = None;
            done.push(p);
        }
        let ids = self.insert(done, None, Some(nzo_id.clone())).await?;
        ids.into_iter()
            .next()
            .map(RetryResult::Queued)
            .ok_or(EngineError::NotFound)
    }

    /// Sets the speed limit.
    pub async fn set_speed_limit(&self, limit: SpeedLimit) -> Result<(), EngineError> {
        self.send(Cmd::SpeedLimit(limit)).await
    }

    /// Applies a new server table (also forwarded to the downloader).
    pub async fn set_servers(&self, servers: Vec<ServerSpec>) -> Result<(), EngineError> {
        self.send(Cmd::Servers(servers)).await
    }

    /// Applies a new configuration.
    pub async fn set_config(&self, config: EngineConfig) -> Result<(), EngineError> {
        self.send(Cmd::Config(Box::new(config))).await
    }

    /// Resets the download quota now.
    pub async fn reset_quota(&self) -> Result<(), EngineError> {
        self.send(Cmd::ResetQuota).await
    }

    /// Drops all server connections.
    pub async fn disconnect(&self) -> Result<(), EngineError> {
        self.send(Cmd::Disconnect).await
    }

    /// Adds a warning to the warnings list (e.g. from other subsystems).
    pub async fn warn(&self, text: impl Into<String>) -> Result<(), EngineError> {
        self.send(Cmd::Warn(text.into())).await
    }

    /// Clears the warnings list.
    pub async fn clear_warnings(&self) -> Result<(), EngineError> {
        self.send(Cmd::ClearWarnings).await
    }

    /// Cancels post-processing of jobs (waiting ones go to history as aborted; a running one
    /// is cancelled). Returns the ids handled.
    pub async fn cancel_pp(&self, ids: Vec<NzoId>) -> Result<Vec<NzoId>, EngineError> {
        self.ask(|reply| Cmd::CancelPp { ids, reply }).await
    }

    /// Pauses or resumes post-processing (between jobs).
    pub async fn pause_pp(&self, pause: bool) -> Result<(), EngineError> {
        self.send(Cmd::PausePp(pause)).await
    }

    /// Writes all pending state to the store and waits for it.
    pub async fn flush(&self) -> Result<(), EngineError> {
        self.ask(Cmd::Flush).await
    }

    /// Persists everything and stops the actor.
    pub async fn shutdown(&self) -> Result<(), EngineError> {
        self.ask(Cmd::Shutdown).await
    }
}

fn find_stored_nzb(work_dir: &Path) -> Option<(Vec<u8>, String)> {
    let admin = work_dir.join(fenzbd_nzb::JOB_ADMIN);
    let entry = std::fs::read_dir(&admin).ok()?.flatten().find(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.ends_with(".nzb.gz") || n.ends_with(".nzb")
    })?;
    let data = std::fs::read(entry.path()).ok()?;
    Some((data, entry.file_name().to_string_lossy().into_owned()))
}

fn placeholder_job(
    nzo_id: NzoId,
    url: &str,
    opts: &AddOptions,
    r: &crate::config::ResolvedOpts,
    now: i64,
    incomplete: &Path,
) -> Job {
    let name = opts.name.clone().unwrap_or_else(|| url.to_owned());
    Job {
        key: JobKey(0),
        nzo_id,
        name: name.clone(),
        nzb_name: name.clone(),
        password: opts.password.clone(),
        category: r.category.clone(),
        script: r.script.clone(),
        priority: r.priority,
        pp: r.pp,
        status: JobStatus::Grabbing,
        time_added: now,
        avg_stamp: now,
        url: Some(url.to_owned()),
        md5sum: None,
        duplicate_key: None,
        duplicate: None,
        oversized: false,
        unwanted: false,
        fail_message: String::new(),
        work_dir: incomplete.join(fenzbd_nzb::sanitize_foldername(
            &name,
            &fenzbd_nzb::FsRules::default(),
        )),
        nzb_path: None,
        meta: BTreeMap::new(),
        files: Vec::new(),
        order: Vec::new(),
        bytes: 0,
        bytes_par2: 0,
        bytes_downloaded: 0,
        bytes_missing: 0,
        bad_articles: 0,
        missing_articles: 0,
        malformed_articles: 0,
        duplicate_articles: 0,
        first_pending: 0,
        first_count: 0,
        in_flight: 0,
        exhausted: ServerSet::new(),
        retention_excluded: ServerSet::new(),
        precheck: false,
        reuse: false,
        propagate_until: None,
        par2: Par2State::default(),
        server_bytes: BTreeMap::new(),
        download_ms: 0,
        finalizing: 0,
        last_prospective: None,
        renames: BTreeMap::new(),
        used_names: HashSet::new(),
        refetches: 0,
        ending: false,
        alive: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        prospective_pending: false,
        unwanted_override: false,
    }
}
