//! Live updates: `GET /api/v1/events` (server-sent events).
//!
//! One [`LiveHub`] per server listens to [`Backend::changes`](crate::Backend::changes). When
//! something changes it rebuilds only the affected parts, once for every client, and
//! broadcasts them. Each connection just forwards that broadcast, so open tabs cost nothing
//! while nothing happens. The hub never polls: with no change notifications it sleeps.
//!
//! Events, in the order a client sees them on connect:
//! - `overview`: the full [`Overview`]. Sent on connect, then whenever it changed.
//! - `speed`: a [`SpeedHistory`]. The full ten minutes on connect; afterwards only new
//!   samples, which the client appends (it replaces its copy when the first sample isn't
//!   newer than its last, or the server columns differ).
//! - `articles`: the [`ArticleMap`] of the job downloading now, when it changed.
//! - `progress`: [`Progress`], the jobs whose bytes moved.
//! - `queue`: jobs were added, removed, reordered or edited (`{}`); refetch.
//! - `history`: history or post-processing changed (`{}`); refetch.
//!
//! Queue and status changes go out within [`DEBOUNCE`]. Progress (bytes, speed,
//! post-processing) changes many times a second while busy, so it is coalesced to one update
//! per [`PROGRESS_EVERY`], and stops when the work does. History changes ride along with it.
//!
//! A comment line every 15 s keeps proxies from closing an idle stream. Streams end when the
//! server shuts down.

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::extract::State;
use axum::http::HeaderName;
use axum::http::header::HeaderValue;
use axum::response::IntoResponse;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::{StreamExt, stream};
use serde::Serialize;
use tokio::sync::{OnceCell, broadcast};
use tokio::time::Instant;
use utoipa::ToSchema;

use super::queue::all_jobs;
use crate::backend::Change;
use crate::server::Shared;
use crate::v1::{ArticleMap, Overview, SpeedHistory};
use fenzbd_core::NzoId;

const KEEP_ALIVE: Duration = Duration::from_secs(15);
/// Structural changes often come in bursts (a bulk delete); wait this long to send one update.
const DEBOUNCE: Duration = Duration::from_millis(50);
/// Progress updates are coalesced to at most one per this interval.
const PROGRESS_EVERY: Duration = Duration::from_secs(1);
/// Messages a slow client may fall behind before it is dropped (it reconnects and catches up).
const BACKLOG: usize = 64;

/// Jobs whose download progress changed.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct Progress {
    /// Only the jobs that changed since the last `progress` event.
    pub jobs: Vec<JobProgress>,
}

/// Download progress of one job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub(crate) struct JobProgress {
    /// Job id.
    pub id: String,
    /// Bytes left to download.
    pub remaining_bytes: u64,
    /// Known missing on every server.
    pub missing_bytes: u64,
    /// Seconds until done at the current speed; null when it is not downloading.
    #[schema(required = true)]
    pub eta_secs: Option<u64>,
}

/// One event, serialised once for every client.
#[derive(Debug)]
struct Msg {
    event: &'static str,
    data: String,
}

impl Msg {
    fn new(event: &'static str, data: impl Serialize) -> Option<Arc<Self>> {
        serde_json::to_string(&data)
            .ok()
            .map(|data| Arc::new(Self { event, data }))
    }

    fn sse(&self) -> Event {
        Event::default().event(self.event).data(&self.data)
    }
}

/// What a new client is sent first, and what the hub last sent.
#[derive(Default)]
struct Latest {
    overview: Option<Arc<Msg>>,
    /// The full speed history.
    speed: Option<Arc<Msg>>,
    speed_history: Option<SpeedHistory>,
    articles: Option<Arc<Msg>>,
    /// The job `articles` belongs to.
    articles_id: Option<String>,
    progress: HashMap<String, JobProgress>,
}

/// Builds live updates from change notifications; see the module docs.
pub(crate) struct LiveHub {
    tx: broadcast::Sender<Arc<Msg>>,
    /// Held while publishing, so a client subscribing sees either the old state and the
    /// update, or the new state, never a gap.
    latest: Mutex<Latest>,
    started: OnceCell<()>,
}

impl Default for LiveHub {
    fn default() -> Self {
        Self {
            tx: broadcast::channel(BACKLOG).0,
            latest: Mutex::default(),
            started: OnceCell::new(),
        }
    }
}

impl LiveHub {
    fn lock(&self) -> std::sync::MutexGuard<'_, Latest> {
        self.latest.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts the hub on first use: builds the initial state, then follows changes.
    async fn ensure_started(st: &Shared) {
        st.live
            .started
            .get_or_init(|| async {
                // Subscribe before the first build so nothing in between is missed.
                let changes = st.backend.changes();
                let deadline = publish(st, Change::ALL).await;
                tokio::spawn(run(st.clone(), changes, deadline));
            })
            .await;
    }

    /// The current state as events, and a receiver for everything after it.
    fn subscribe(&self) -> (Vec<Arc<Msg>>, broadcast::Receiver<Arc<Msg>>) {
        let latest = self.lock();
        let rx = self.tx.subscribe();
        let first = [&latest.overview, &latest.speed, &latest.articles]
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        (first, rx)
    }
}

/// Follows change notifications until the server stops.
async fn run(st: Shared, mut changes: broadcast::Receiver<Change>, first: Option<Instant>) {
    let mut pending = Change::default();
    let mut due: Option<Instant> = None;
    let mut last_progress = Instant::now();
    // A moment the overview shows that passes without any notification (a server penalty or
    // timed pause ending); the hub rebuilds then.
    let mut deadline = first;
    loop {
        tokio::select! {
            () = st.stop.cancelled() => return,
            () = sleep_until(deadline), if deadline.is_some() => {
                deadline = None;
                pending = pending.merge(Change::STATUS);
                due = Some(Instant::now());
            }
            r = changes.recv() => {
                let change = match r {
                    Ok(c) => c,
                    // Missed some: rebuild everything.
                    Err(broadcast::error::RecvError::Lagged(_)) => Change::ALL,
                    Err(broadcast::error::RecvError::Closed) => return,
                };
                pending = pending.merge(change);
                let now = Instant::now();
                let at = if change.urgent() {
                    now + DEBOUNCE
                } else {
                    (last_progress + PROGRESS_EVERY).max(now)
                };
                due = Some(due.map_or(at, |d| d.min(at)));
            }
            () = sleep_until(due), if due.is_some() => {
                if pending.progress {
                    last_progress = Instant::now();
                }
                deadline = publish(&st, std::mem::take(&mut pending)).await;
                due = None;
            }
        }
    }
}

async fn sleep_until(at: Option<Instant>) {
    if let Some(at) = at {
        tokio::time::sleep_until(at).await;
    }
}

/// The next future moment in `overview` (Unix ms), as an [`Instant`].
fn next_deadline(overview: &Overview) -> Option<Instant> {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())?;
    overview
        .servers
        .iter()
        .filter_map(|s| s.retry_at)
        .chain(overview.paused_until)
        .filter(|t| *t > now_ms)
        .min()
        .and_then(|t| u64::try_from(t - now_ms).ok())
        // A moment past the deadline, so the rebuild sees it passed.
        .map(|ms| Instant::now() + Duration::from_millis(ms + 250))
}

/// Rebuilds what `change` touched and broadcasts what differs from the last update. Returns
/// when to rebuild next if nothing else changes (see [`next_deadline`]).
async fn publish(st: &Shared, change: Change) -> Option<Instant> {
    let b = &st.backend;
    let overview: Overview = b.dashboard_overview().await;
    let speed = if change.progress || change.status {
        Some(b.dashboard_speed().await)
    } else {
        None
    };
    let current = overview.current_job.as_ref().map(|j| j.id.clone());
    let deadline = next_deadline(&overview);
    let switched = st.live.lock().articles_id != current;
    let articles: Option<ArticleMap> = match &current {
        Some(id) if change.progress || change.queue || switched => {
            b.dashboard_articles(&NzoId::new(id.clone())).await
        }
        _ => None,
    };
    let jobs = if change.progress || change.queue {
        Some(all_jobs(&b.queue().await))
    } else {
        None
    };

    let hub = &st.live;
    let mut latest = hub.lock();
    let mut out: Vec<Arc<Msg>> = Vec::new();
    if let Some(m) = Msg::new("overview", &overview)
        && latest.overview.as_ref().is_none_or(|o| o.data != m.data)
    {
        latest.overview = Some(m.clone());
        out.push(m);
    }
    if let Some(history) = speed {
        let new = speed_update(latest.speed_history.as_ref(), &history);
        if let Some(update) = new {
            latest.speed = Msg::new("speed", &history);
            if let Some(m) = Msg::new("speed", &update) {
                out.push(m);
            }
            latest.speed_history = Some(history);
        }
    }
    // A new client must not get the map of a job that is no longer the current one.
    if latest.articles_id != current {
        latest.articles = None;
        latest.articles_id.clone_from(&current);
    }
    if let Some(map) = articles
        && let Some(m) = Msg::new("articles", &map)
        && latest.articles.as_ref().is_none_or(|a| a.data != m.data)
    {
        latest.articles = Some(m.clone());
        out.push(m);
    }
    if let Some(jobs) = jobs {
        let mut changed = Vec::new();
        let mut seen = HashMap::with_capacity(jobs.len());
        for j in jobs {
            let p = JobProgress {
                id: j.id,
                remaining_bytes: j.remaining_bytes,
                missing_bytes: j.missing_bytes,
                eta_secs: j.eta_secs,
            };
            if latest.progress.get(&p.id) != Some(&p) {
                changed.push(p.clone());
            }
            seen.insert(p.id.clone(), p);
        }
        latest.progress = seen;
        // Structural changes refetch the queue anyway.
        if !change.queue
            && !changed.is_empty()
            && let Some(m) = Msg::new("progress", Progress { jobs: changed })
        {
            out.push(m);
        }
    }
    if change.queue
        && let Some(m) = Msg::new("queue", serde_json::json!({}))
    {
        out.push(m);
    }
    if change.history
        && let Some(m) = Msg::new("history", serde_json::json!({}))
    {
        out.push(m);
    }
    for m in out {
        // No subscribers is fine.
        let _ = hub.tx.send(m);
    }
    deadline
}

/// What to send for a new speed history: the full history when the columns changed or there
/// was none, only the new samples otherwise, nothing when nothing is new.
fn speed_update(old: Option<&SpeedHistory>, new: &SpeedHistory) -> Option<SpeedHistory> {
    let Some(old) = old.filter(|o| o.servers == new.servers) else {
        return Some(new.clone());
    };
    let last = old.samples.last().map_or(i64::MIN, |s| s.t);
    let samples: Vec<_> = new.samples.iter().filter(|s| s.t > last).cloned().collect();
    (!samples.is_empty()).then(|| SpeedHistory {
        interval_ms: new.interval_ms,
        servers: new.servers.clone(),
        samples,
    })
}

/// Live updates as server-sent events.
#[utoipa::path(operation_id = "events", get, path = "/events", tag = "events",
    responses((status = 200, content_type = "text/event-stream", body = String,
        description = "`event: overview` (`Overview`) on connect and on change; `event: speed` \
                       (`SpeedHistory`), full on connect, then new samples only; `event: \
                       articles` (`ArticleMap`) for the job downloading now; `event: progress` \
                       (`Progress`) for jobs whose bytes moved; `event: queue` and `event: \
                       history` (`{}`) when those changed structurally. Nothing is sent while \
                       nothing changes, apart from a keep-alive comment every 15 s.")))]
pub(super) async fn events(State(st): State<Shared>) -> impl IntoResponse {
    LiveHub::ensure_started(&st).await;
    let (first, rx) = st.live.subscribe();
    let stop = st.stop.clone();
    let rest = stream::unfold(rx, |mut rx| async move {
        match rx.recv().await {
            Ok(m) => Some((m, rx)),
            // Too far behind or shutting down: end the stream; the client reconnects and
            // starts from the current state.
            Err(_) => None,
        }
    });
    let events = stream::iter(first)
        .chain(rest)
        .map(|m| Ok::<_, Infallible>(m.sse()))
        .take_until(stop.cancelled_owned());
    let sse = Sse::new(events).keep_alive(KeepAlive::new().interval(KEEP_ALIVE));
    // nginx buffers responses by default, which would hold events back.
    (
        [(
            HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        )],
        sse,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::v1::{SpeedSample, SpeedServer};

    fn history(columns: &[&str], times: &[i64]) -> SpeedHistory {
        SpeedHistory {
            interval_ms: 5000,
            servers: columns
                .iter()
                .map(|c| SpeedServer {
                    id: (*c).to_owned(),
                    display_name: (*c).to_owned(),
                })
                .collect(),
            samples: times
                .iter()
                .map(|t| SpeedSample {
                    t: *t,
                    bps: vec![1; columns.len()],
                })
                .collect(),
        }
    }

    #[test]
    fn speed_updates_send_only_new_samples() {
        let first = history(&["a"], &[5, 10]);
        assert_eq!(speed_update(None, &first), Some(first.clone()));
        assert_eq!(speed_update(Some(&first), &first), None);
        let next = history(&["a"], &[5, 10, 15]);
        assert_eq!(
            speed_update(Some(&first), &next).map(|h| h.samples.len()),
            Some(1)
        );
        // New columns: the whole history again.
        let wider = history(&["a", "b"], &[5, 10, 15]);
        assert_eq!(speed_update(Some(&first), &wider), Some(wider.clone()));
    }
}
