//! [`EngineWork`]: the engine's [`WorkSource`] for the downloader.
//!
//! Requests and reports become messages to the actor. Wakeups use a generation counter
//! published by the actor on a `watch` channel: [`EngineWork::next_batch`] remembers, per
//! calling task, the generation it saw *before* asking; [`EngineWork::wait_for_work`] returns
//! immediately if the generation moved since, so a change racing with an empty batch is never
//! lost.

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use fenzbd_core::ServerIdx;
use fenzbd_core::work::{ArticleOutcome, ArticleRequest, ServerEvent, WorkSource};
use tokio::sync::{mpsc, oneshot, watch};

/// Messages from the downloader side to the actor.
#[derive(Debug)]
pub(crate) enum WorkMsg {
    NextBatch {
        server: ServerIdx,
        max: usize,
        reply: oneshot::Sender<Vec<ArticleRequest>>,
    },
    Report(Vec<ArticleOutcome>),
    Server(ServerIdx, ServerEvent),
}

/// Safety net: re-poll at least this often even without a signalled change.
const MAX_WAIT: Duration = Duration::from_secs(5);
/// Bound on remembered per-task generations.
const MAX_SEEN: usize = 1024;

/// The work source handed to `fenzbd-downloader`.
#[derive(Debug)]
pub struct EngineWork {
    tx: mpsc::UnboundedSender<WorkMsg>,
    generation: watch::Receiver<u64>,
    seen: Mutex<HashMap<tokio::task::Id, u64>>,
}

impl EngineWork {
    pub(crate) fn new(
        tx: mpsc::UnboundedSender<WorkMsg>,
        generation: watch::Receiver<u64>,
    ) -> Self {
        Self {
            tx,
            generation,
            seen: Mutex::new(HashMap::new()),
        }
    }

    fn seen(&self) -> std::sync::MutexGuard<'_, HashMap<tokio::task::Id, u64>> {
        self.seen.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl WorkSource for EngineWork {
    async fn next_batch(&self, server: ServerIdx, max: usize) -> Vec<ArticleRequest> {
        let generation = *self.generation.borrow();
        let (reply, rx) = oneshot::channel();
        if self
            .tx
            .send(WorkMsg::NextBatch { server, max, reply })
            .is_err()
        {
            return Vec::new();
        }
        let batch = rx.await.unwrap_or_default();
        if batch.is_empty()
            && let Some(id) = tokio::task::try_id()
        {
            let mut seen = self.seen();
            if seen.len() >= MAX_SEEN {
                // Entries of tasks that ended without waiting: drop the oldest half. A dropped
                // live entry only delays that task's wakeup to the `MAX_WAIT` re-poll.
                let mut gens: Vec<u64> = seen.values().copied().collect();
                gens.sort_unstable();
                let cut = gens[gens.len() / 2];
                seen.retain(|_, g| *g > cut);
            }
            seen.insert(id, generation);
        }
        batch
    }

    fn report(&self, outcomes: Vec<ArticleOutcome>) {
        if !outcomes.is_empty() {
            let _ = self.tx.send(WorkMsg::Report(outcomes));
        }
    }

    fn server_event(&self, server: ServerIdx, event: ServerEvent) {
        let _ = self.tx.send(WorkMsg::Server(server, event));
    }

    async fn wait_for_work(&self) {
        let mut rx = self.generation.clone();
        let current = *rx.borrow_and_update();
        let seen = tokio::task::try_id()
            .and_then(|id| self.seen().remove(&id))
            .unwrap_or(current);
        if seen != current {
            return;
        }
        if let Ok(Err(_)) = tokio::time::timeout(MAX_WAIT, rx.changed()).await {
            // The engine stopped; don't let callers spin.
            tokio::time::sleep(MAX_WAIT).await;
        }
    }
}
