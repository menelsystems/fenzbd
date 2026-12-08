//! The single store-writer task.
//!
//! The actor never touches SQLite. It sends [`StoreOp`]s over an unbounded channel; this task
//! applies them in order on a blocking thread. Article/file/job progress is accumulated into
//! one [`ProgressBatch`] and flushed every 500 ms or 1000 updates, and before any other
//! operation so ordering is preserved.
//!
//! The actor addresses files by their index in the job; the writer maps them to store
//! [`FileId`]s (files are inserted in index order and never reordered in the store).

use std::collections::HashMap;
use std::time::Duration;

use fenzbd_core::{NzoId, ServerSet};
use fenzbd_store::kv::keys;
use fenzbd_store::{
    ArticleRef, ArticleState, FileId, FileRecord, HistoryRecord, InsertAt, JobProgress, JobRecord,
    ProgressBatch, QuotaState, StatDelta, Store,
};
use tokio::sync::{mpsc, oneshot};

/// One write.
#[derive(Debug)]
pub(crate) enum StoreOp {
    InsertJob {
        record: Box<JobRecord>,
        at: InsertAt,
    },
    UpdateJob(Box<JobRecord>),
    RemoveJob(NzoId),
    SetOrder(Vec<NzoId>),
    UpdateFile {
        nzo: NzoId,
        file: u32,
        record: Box<FileRecord>,
    },
    FinishFile {
        nzo: NzoId,
        file: u32,
        crc32: Option<u32>,
        md5: Option<[u8; 16]>,
    },
    Article {
        nzo: NzoId,
        file: u32,
        number: u32,
        state: ArticleState,
    },
    Tried {
        nzo: NzoId,
        file: u32,
        number: u32,
        tried: ServerSet,
    },
    FileLeft {
        nzo: NzoId,
        file: u32,
        left: u64,
    },
    Progress(JobProgress),
    ResetTried(NzoId),
    FinishJob {
        nzo: NzoId,
        record: Box<HistoryRecord>,
        script_log: Option<String>,
    },
    HistoryDelete(Vec<NzoId>),
    Stats(Vec<StatDelta>),
    Quota(QuotaState),
    KvSet(&'static str, String),
    Flush(oneshot::Sender<()>),
}

impl StoreOp {
    fn batched(&self) -> bool {
        matches!(
            self,
            Self::Article { .. } | Self::Tried { .. } | Self::FileLeft { .. } | Self::Progress(_)
        )
    }
}

const FLUSH_INTERVAL: Duration = Duration::from_millis(500);
const FLUSH_ITEMS: usize = 1000;

struct Writer {
    store: Store,
    files: HashMap<NzoId, Vec<FileId>>,
    batch: ProgressBatch,
    tried: Vec<(ArticleRef, ServerSet)>,
    file_left: HashMap<FileId, u64>,
    jobs: HashMap<NzoId, JobProgress>,
    pending: usize,
}

/// Spawns the writer. `files` seeds the file-id map for jobs loaded at startup.
pub(crate) fn spawn(
    store: Store,
    files: HashMap<NzoId, Vec<FileId>>,
) -> (mpsc::UnboundedSender<StoreOp>, tokio::task::JoinHandle<()>) {
    let (tx, rx) = mpsc::unbounded_channel();
    let w = Writer {
        store,
        files,
        batch: ProgressBatch::default(),
        tried: Vec::new(),
        file_left: HashMap::new(),
        jobs: HashMap::new(),
        pending: 0,
    };
    (tx, tokio::spawn(w.run(rx)))
}

impl Writer {
    async fn run(mut self, mut rx: mpsc::UnboundedReceiver<StoreOp>) {
        let mut tick = tokio::time::interval(FLUSH_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                op = rx.recv() => match op {
                    None => break,
                    Some(op) if op.batched() => {
                        self.add(op);
                        if self.pending >= FLUSH_ITEMS {
                            self.flush().await;
                        }
                    }
                    Some(op) => {
                        self.flush().await;
                        self.exec(op).await;
                    }
                },
                _ = tick.tick() => self.flush().await,
            }
        }
        self.flush().await;
    }

    fn file_id(&self, nzo: &NzoId, file: u32) -> Option<FileId> {
        self.files
            .get(nzo)
            .and_then(|v| v.get(file as usize))
            .copied()
    }

    fn add(&mut self, op: StoreOp) {
        self.pending += 1;
        match op {
            StoreOp::Article {
                nzo,
                file,
                number,
                state,
            } => {
                if let Some(id) = self.file_id(&nzo, file) {
                    self.batch
                        .articles
                        .push((ArticleRef { file: id, number }, state));
                }
            }
            StoreOp::Tried {
                nzo,
                file,
                number,
                tried,
            } => {
                if let Some(id) = self.file_id(&nzo, file) {
                    self.tried.push((ArticleRef { file: id, number }, tried));
                }
            }
            StoreOp::FileLeft { nzo, file, left } => {
                if let Some(id) = self.file_id(&nzo, file) {
                    self.file_left.insert(id, left);
                }
            }
            StoreOp::Progress(p) => {
                self.jobs.insert(p.nzo_id.clone(), p);
            }
            _ => {}
        }
    }

    async fn flush(&mut self) {
        if self.pending == 0 {
            return;
        }
        self.pending = 0;
        let mut batch = std::mem::take(&mut self.batch);
        batch.files = self.file_left.drain().collect();
        batch.jobs = self.jobs.drain().map(|(_, v)| v).collect();
        let tried = std::mem::take(&mut self.tried);
        let store = self.store.clone();
        let res = tokio::task::spawn_blocking(move || {
            store.apply_progress(&batch)?;
            if !tried.is_empty() {
                store.record_tried_servers(&tried)?;
            }
            Ok::<(), fenzbd_store::Error>(())
        })
        .await;
        report(res, "progress flush");
    }

    async fn exec(&mut self, op: StoreOp) {
        let store = self.store.clone();
        match op {
            StoreOp::InsertJob { record, at } => {
                let nzo = record.nzo_id.clone();
                let res = tokio::task::spawn_blocking(move || store.insert_job(&record, at)).await;
                if let Some(ids) = report(res, "insert job") {
                    self.files.insert(nzo, ids);
                }
            }
            StoreOp::UpdateJob(record) => {
                report(
                    blocking(move || store.update_job(&record)).await,
                    "update job",
                );
            }
            StoreOp::RemoveJob(nzo) => {
                self.files.remove(&nzo);
                report(blocking(move || store.remove_job(&nzo)).await, "remove job");
            }
            StoreOp::SetOrder(order) => {
                let res = blocking(move || {
                    let mut cur = store.job_order()?;
                    for (i, id) in order.iter().enumerate() {
                        if cur.get(i) != Some(id) && cur.contains(id) {
                            store.move_job(id, i)?;
                            if let Some(p) = cur.iter().position(|x| x == id) {
                                let v = cur.remove(p);
                                cur.insert(i.min(cur.len()), v);
                            }
                        }
                    }
                    Ok(())
                })
                .await;
                report(res, "reorder queue");
            }
            StoreOp::UpdateFile {
                nzo,
                file,
                mut record,
            } => {
                if let Some(id) = self.file_id(&nzo, file) {
                    record.id = id;
                    report(
                        blocking(move || store.update_file(&record)).await,
                        "update file",
                    );
                }
            }
            StoreOp::FinishFile {
                nzo,
                file,
                crc32,
                md5,
            } => {
                if let Some(id) = self.file_id(&nzo, file) {
                    let res = blocking(move || {
                        store.finish_file(id, crc32, md5.as_ref().map(|m| &m[..]))
                    })
                    .await;
                    report(res, "finish file");
                }
            }
            StoreOp::ResetTried(nzo) => {
                report(
                    blocking(move || store.reset_tried_servers(&nzo)).await,
                    "reset tried",
                );
            }
            StoreOp::FinishJob {
                nzo,
                record,
                script_log,
            } => {
                self.files.remove(&nzo);
                let res = blocking(move || {
                    store.finish_job(&nzo, &record)?;
                    if let Some(log) = script_log {
                        store.history_set_script_log(&nzo, &log)?;
                    }
                    store.kv_incr(keys::HISTORY_UPDATED)?;
                    Ok(())
                })
                .await;
                report(res, "finish job");
            }
            StoreOp::HistoryDelete(ids) => {
                let res = blocking(move || {
                    store.history_delete(&ids)?;
                    store.kv_incr(keys::HISTORY_UPDATED)?;
                    Ok(())
                })
                .await;
                report(res, "delete history");
            }
            StoreOp::Stats(deltas) => {
                report(blocking(move || store.stats_add(&deltas)).await, "stats");
            }
            StoreOp::Quota(q) => {
                report(blocking(move || store.set_quota_state(&q)).await, "quota");
            }
            StoreOp::KvSet(key, value) => {
                report(blocking(move || store.kv_set(key, &value)).await, "kv");
            }
            StoreOp::Flush(done) => {
                let _ = done.send(());
            }
            StoreOp::Article { .. }
            | StoreOp::Tried { .. }
            | StoreOp::FileLeft { .. }
            | StoreOp::Progress(_) => {}
        }
    }
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> fenzbd_store::Result<T> + Send + 'static,
) -> Result<fenzbd_store::Result<T>, tokio::task::JoinError> {
    tokio::task::spawn_blocking(f).await
}

fn report<T>(
    res: Result<fenzbd_store::Result<T>, tokio::task::JoinError>,
    what: &str,
) -> Option<T> {
    match res {
        Ok(Ok(v)) => Some(v),
        Ok(Err(e)) => {
            tracing::error!(error = %e, "store write failed: {what}");
            None
        }
        Err(e) => {
            tracing::error!(error = %e, "store task failed: {what}");
            None
        }
    }
}
