//! `GET /api/v1/events`: server-sent events, so the UI stops polling.
//!
//! On connect the stream sends `overview` (the full [`Overview`]) and then, checking once a
//! second, sends:
//! - `overview` again when anything in it changed;
//! - `articles` (an [`ArticleMap`]) for the job currently downloading, when its map changed;
//! - `queue` (empty data) when the queue changed, so the client refetches the page it shows;
//! - `history` (empty data) when history or post-processing changed.
//!
//! A comment line every 15 s keeps proxies from closing an idle stream.

use std::collections::hash_map::DefaultHasher;
use std::convert::Infallible;
use std::hash::{Hash, Hasher};
use std::time::Duration;

use axum::extract::State;
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::stream::{self, Stream};

use crate::server::Shared;
use crate::v1::{ArticleMap, Overview};
use fenzbd_core::NzoId;

const TICK: Duration = Duration::from_secs(1);
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// What the stream last sent, to send only changes.
#[derive(Default)]
struct Seen {
    overview: Option<String>,
    articles: Option<String>,
    queue: Option<u64>,
    history: Option<u64>,
    first: bool,
}

fn digest(h: impl Hash) -> u64 {
    let mut s = DefaultHasher::new();
    h.hash(&mut s);
    s.finish()
}

async fn queue_digest(st: &Shared) -> u64 {
    let snap = st.backend.queue().await;
    digest((
        snap.header.paused,
        snap.jobs
            .iter()
            .map(|j| {
                (
                    j.nzo_id.as_str().to_owned(),
                    j.name.clone(),
                    j.status.as_str(),
                    j.bytes_left,
                    j.priority.to_string(),
                    j.category.clone(),
                    j.pp.as_u8(),
                    j.propagating,
                )
            })
            .collect::<Vec<_>>(),
    ))
}

async fn history_digest(st: &Shared) -> u64 {
    let revision = st.backend.history_revision().await;
    let pp: Vec<(String, String, String)> = st
        .backend
        .postproc_items()
        .await
        .into_iter()
        .map(|i| {
            (
                i.record.nzo_id.to_string(),
                i.record.status.as_str().to_owned(),
                i.action_line,
            )
        })
        .collect();
    digest((revision, pp))
}

/// The events due now: those whose subject changed since the last tick.
async fn due(st: &Shared, seen: &mut Seen) -> Vec<Event> {
    let mut out = Vec::new();
    let overview: Overview = st.backend.dashboard_overview().await;
    let current = overview.current_job.as_ref().map(|j| j.id.clone());
    if let Ok(json) = serde_json::to_string(&overview)
        && seen.overview.as_ref() != Some(&json)
    {
        out.push(Event::default().event("overview").data(json.clone()));
        seen.overview = Some(json);
    }
    if let Some(id) = current {
        let map: Option<ArticleMap> = st.backend.dashboard_articles(&NzoId::new(id)).await;
        if let Some(json) = map.and_then(|m| serde_json::to_string(&m).ok())
            && seen.articles.as_ref() != Some(&json)
        {
            out.push(Event::default().event("articles").data(json.clone()));
            seen.articles = Some(json);
        }
    }
    let q = queue_digest(st).await;
    if seen.queue.replace(q) != Some(q) && seen.first {
        out.push(Event::default().event("queue").data("{}"));
    }
    let h = history_digest(st).await;
    if seen.history.replace(h) != Some(h) && seen.first {
        out.push(Event::default().event("history").data("{}"));
    }
    // The client loads the queue and history itself when it connects.
    seen.first = true;
    out
}

/// Live updates as server-sent events (`overview`, `articles`, `queue`, `history`).
#[utoipa::path(operation_id = "events", get, path = "/events", tag = "events",
    responses((status = 200, content_type = "text/event-stream", body = String,
        description = "`event: overview` with an `Overview` as data, sent on connect and on \
                       every change; `event: articles` with the `ArticleMap` of the job \
                       downloading now, when it changed; `event: queue` and `event: history` \
                       with `{}` when those changed.")))]
pub(super) async fn events(
    State(st): State<Shared>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let ticks = tokio::time::interval(TICK);
    let state = (st, Seen::default(), ticks, Vec::<Event>::new());
    let stream = stream::unfold(state, |(st, mut seen, mut ticks, mut pending)| async move {
        loop {
            if let Some(ev) = pending.pop() {
                return Some((Ok(ev), (st, seen, ticks, pending)));
            }
            ticks.tick().await;
            pending = due(&st, &mut seen).await;
            pending.reverse();
        }
    });
    Sse::new(stream).keep_alive(KeepAlive::new().interval(KEEP_ALIVE))
}
