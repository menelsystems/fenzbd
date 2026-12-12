//! `/api/v1/history`: finished jobs, and jobs still in post-processing (listed first).

use std::path::{Path as FsPath, PathBuf};

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use fenzbd_core::{JobStatus, NzoId};
use fenzbd_store::{HistoryQuery, HistoryRecord, PurgeScope};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::model::{JobState, Paging};
use super::{ErrorBody, RestError};
use crate::backend::{PostprocItem, run_store};
use crate::server::Shared;

/// A finished job, or one in post-processing.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct HistoryEntry {
    /// Job id.
    pub id: String,
    /// Name.
    pub name: String,
    /// `completed` or `failed`, or the post-processing stage it is in.
    pub state: JobState,
    /// What post-processing is doing now (e.g. `Unpacking 3/5`); null when finished.
    #[schema(required = true)]
    pub action: Option<String>,
    /// Category; null = none.
    #[schema(required = true)]
    pub category: Option<String>,
    /// Size.
    pub size_bytes: u64,
    /// Bytes downloaded.
    pub downloaded_bytes: u64,
    /// When it finished (Unix ms); null while post-processing.
    #[schema(required = true)]
    pub completed_at: Option<i64>,
    /// Seconds spent downloading.
    pub download_secs: i64,
    /// Seconds spent post-processing.
    pub postprocessing_secs: i64,
    /// Final folder; empty when the job never got there (failed jobs).
    pub storage: String,
    /// Download (incomplete) folder.
    pub path: String,
    /// Why it failed; empty when it did not.
    pub fail_message: String,
    /// Post-processing log, per stage.
    pub stages: Vec<Stage>,
    /// Last line of script output.
    pub script_line: String,
    /// Where the NZB came from, for URL jobs.
    #[schema(required = true)]
    pub url: Option<String>,
    /// A failed job whose files are still on disk, so it can be retried.
    pub retryable: bool,
}

/// Log lines of one post-processing stage.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Stage {
    /// Stage name (`Download`, `Repair`, `Unpack`, ...).
    pub name: String,
    /// Log lines.
    pub lines: Vec<String>,
}

/// A page of history.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct HistoryPage {
    /// Entries: post-processing first, then newest first.
    pub items: Vec<HistoryEntry>,
    /// Entries matching the filters, over all pages.
    pub total: usize,
}

/// Which finished jobs to include.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum HistoryFilter {
    /// Completed only.
    Completed,
    /// Failed only.
    Failed,
}

/// History filters.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct HistoryParams {
    /// Only completed or only failed jobs.
    #[param(inline)]
    pub status: Option<HistoryFilter>,
    /// Case-insensitive substring of the name.
    pub search: Option<String>,
    /// Only this category (`*` = default).
    pub category: Option<String>,
}

fn entry(r: &HistoryRecord, pp: Option<&PostprocItem>, retryable: bool) -> HistoryEntry {
    HistoryEntry {
        id: r.nzo_id.to_string(),
        name: r.name.clone(),
        state: r.status.into(),
        action: pp.map(|i| i.action_line.clone()).filter(|s| !s.is_empty()),
        category: r.category.clone(),
        size_bytes: r.bytes,
        downloaded_bytes: r.downloaded,
        completed_at: if pp.is_some() {
            None
        } else {
            super::model::ms(r.completed)
        },
        download_secs: r.download_time,
        postprocessing_secs: r.postproc_time,
        storage: r.storage.clone(),
        path: r.path.clone(),
        fail_message: r.fail_message.clone(),
        stages: r
            .stage_log
            .iter()
            .map(|s| Stage {
                name: s.name.clone(),
                lines: s.actions.clone(),
            })
            .collect(),
        script_line: r.script_line.clone(),
        url: r.url.clone(),
        retryable,
    }
}

fn store_error(e: impl std::fmt::Display) -> RestError {
    RestError::new(StatusCode::INTERNAL_SERVER_ERROR, "store", e.to_string())
}

/// History, newest first; jobs still in post-processing come first.
#[utoipa::path(operation_id = "history_list", get, path = "", tag = "history", params(HistoryParams, Paging),
    responses((status = 200, body = HistoryPage)))]
pub(super) async fn list(
    State(st): State<Shared>,
    Query(q): Query<HistoryParams>,
    Query(page): Query<Paging>,
) -> Result<Json<HistoryPage>, RestError> {
    let b = &st.backend;
    let search = q.search.filter(|s| !s.is_empty());
    let needle = search.as_ref().map(|s| s.to_lowercase());
    let category = q.category.filter(|s| !s.is_empty());
    // Post-processing items are neither completed nor failed yet.
    let pp: Vec<PostprocItem> = if q.status.is_some() {
        Vec::new()
    } else {
        b.postproc_items()
            .await
            .into_iter()
            .filter(|i| {
                let r = &i.record;
                needle
                    .as_ref()
                    .is_none_or(|n| r.name.to_lowercase().contains(n))
                    && category
                        .as_ref()
                        .is_none_or(|c| r.category.as_deref().unwrap_or("*") == c)
            })
            .collect()
    };
    let pp_total = pp.len();
    let pp_page: Vec<&PostprocItem> = pp
        .iter()
        .skip(page.offset)
        .take(if page.limit == 0 {
            usize::MAX
        } else {
            page.limit
        })
        .collect();
    let db_offset = page.offset.saturating_sub(pp_total);
    let db_limit = if page.limit == 0 {
        0
    } else {
        page.limit - pp_page.len()
    };
    let want_rows = page.limit == 0 || db_limit > 0;
    let query = HistoryQuery {
        start: db_offset,
        limit: Some(if page.limit == 0 { 0 } else { db_limit.max(1) }),
        search,
        categories: category.into_iter().collect(),
        statuses: match q.status {
            Some(HistoryFilter::Completed) => vec![JobStatus::Completed],
            Some(HistoryFilter::Failed) => vec![JobStatus::Failed],
            None => Vec::new(),
        },
        failed_only: false,
        nzo_ids: Vec::new(),
        archive: false,
    };
    let (rows, total) = run_store(b.store(), move |s| s.history(&query))
        .await
        .map_err(store_error)?;
    let pp_ids: Vec<&NzoId> = pp_page.iter().map(|i| &i.record.nzo_id).collect();
    let mut items: Vec<HistoryEntry> = pp_page
        .iter()
        .map(|i| entry(&i.record, Some(i), false))
        .collect();
    if want_rows {
        for r in rows.iter().filter(|r| !pp_ids.contains(&&r.nzo_id)) {
            // A failed URL fetch ("future") is retried from its URL, without files.
            let retryable = r.status == JobStatus::Failed
                && (r.report == "future" || !r.path.is_empty() && FsPath::new(&r.path).is_dir());
            items.push(entry(r, None, retryable));
        }
    }
    Ok(Json(HistoryPage {
        items,
        total: total + pp_total,
    }))
}

/// Whether to delete the job's files too.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct DeleteParams {
    /// Also delete the job's folder.
    #[serde(default)]
    pub delete_files: bool,
}

/// Removes an entry. A job still in post-processing is stopped.
#[utoipa::path(operation_id = "history_remove", delete, path = "/{id}", tag = "history",
    params(("id" = String, Path, description = "Job id"), DeleteParams),
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub(super) async fn remove(
    State(st): State<Shared>,
    Path(id): Path<String>,
    Query(q): Query<DeleteParams>,
) -> Result<StatusCode, RestError> {
    let b = &st.backend;
    let id = NzoId::new(id);
    if b.postproc_items()
        .await
        .iter()
        .any(|i| i.record.nzo_id == id)
    {
        b.cancel_pp(std::slice::from_ref(&id)).await;
        return Ok(StatusCode::NO_CONTENT);
    }
    let lookup = id.clone();
    let record = run_store(b.store(), move |s| s.history_get(&lookup))
        .await
        .map_err(store_error)?
        .ok_or_else(|| RestError::not_found("history entry"))?;
    b.history_remove(std::slice::from_ref(&id), false)
        .await
        .map_err(store_error)?;
    if q.delete_files && !record.path.is_empty() {
        b.remove_paths(vec![PathBuf::from(record.path)]).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Which entries to purge.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct PurgeParams {
    /// Only completed or only failed entries; absent = both.
    #[param(inline)]
    pub status: Option<HistoryFilter>,
    /// Also delete the folders of failed jobs.
    #[serde(default)]
    pub delete_files: bool,
}

/// Removes many entries at once.
#[utoipa::path(operation_id = "history_purge", delete, path = "", tag = "history", params(PurgeParams),
    responses((status = 204)))]
pub(super) async fn purge(
    State(st): State<Shared>,
    Query(q): Query<PurgeParams>,
) -> Result<StatusCode, RestError> {
    let b = &st.backend;
    let scope = match q.status {
        Some(HistoryFilter::Completed) => PurgeScope::Completed,
        Some(HistoryFilter::Failed) => PurgeScope::Failed,
        None => PurgeScope::All,
    };
    let paths = if q.delete_files && scope != PurgeScope::Completed {
        run_store(b.store(), |s| s.history_failed_paths(None))
            .await
            .map_err(store_error)?
    } else {
        Vec::new()
    };
    b.history_purge(scope, None, false)
        .await
        .map_err(store_error)?;
    b.remove_paths(paths.into_iter().map(PathBuf::from).collect())
        .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Options for a retry.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub(super) struct Retry {
    /// Archive password to try this time.
    pub password: Option<String>,
}

/// The job created by a retry.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Retried {
    /// Id of the queued job.
    pub id: String,
}

/// Queues a failed job again.
#[utoipa::path(operation_id = "history_retry", post, path = "/{id}/retry", tag = "history",
    params(("id" = String, Path, description = "Job id")), request_body(content = Option<Retry>),
    responses((status = 201, body = Retried), (status = 404, body = ErrorBody),
        (status = 409, body = ErrorBody)))]
pub(super) async fn retry(
    State(st): State<Shared>,
    Path(id): Path<String>,
    body: Option<Json<Retry>>,
) -> Result<(StatusCode, Json<Retried>), RestError> {
    let b = &st.backend;
    let id = NzoId::new(id);
    let lookup = id.clone();
    run_store(b.store(), move |s| s.history_get(&lookup))
        .await
        .map_err(store_error)?
        .ok_or_else(|| RestError::not_found("history entry"))?;
    let password = body
        .and_then(|Json(r)| r.password)
        .filter(|p| !p.is_empty());
    b.retry(&id, None, password)
        .await
        .map(|new| {
            (
                StatusCode::CREATED,
                Json(Retried {
                    id: new.to_string(),
                }),
            )
        })
        .ok_or_else(|| {
            RestError::new(
                StatusCode::CONFLICT,
                "not_retryable",
                "this job cannot be retried (its files are gone)",
            )
        })
}

/// Ids of the jobs queued again.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct RetriedAll {
    /// One id per retried job.
    pub ids: Vec<String>,
}

/// Queues every retryable failed job again.
#[utoipa::path(operation_id = "history_retry_failed", post, path = "/retry-failed", tag = "history",
    responses((status = 200, body = RetriedAll)))]
pub(super) async fn retry_failed(State(st): State<Shared>) -> Json<RetriedAll> {
    Json(RetriedAll {
        ids: st
            .backend
            .retry_all()
            .await
            .into_iter()
            .flatten()
            .map(|id| id.to_string())
            .collect(),
    })
}
