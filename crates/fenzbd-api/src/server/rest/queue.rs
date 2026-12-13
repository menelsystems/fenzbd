//! `/api/v1/queue`: jobs waiting for or in download.

use axum::Json;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::StatusCode;
use fenzbd_core::{JobStatus, NzoId, Priority};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use super::model::{JobPriorityValue, JobState, Paging, PostProcessingValue, ms};
use super::{ErrorBody, RestError};
use crate::backend::{
    AddRequest, AddSource, Header, JobSelector, QueueJob, QueueSnapshot, SwitchTarget,
};
use crate::server::Shared;

/// A job in the queue.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Job {
    /// Job id.
    pub id: String,
    /// Zero-based position in the whole queue (searching does not change it).
    pub position: usize,
    /// Display name.
    pub name: String,
    /// Where the job is, as the user sees it (a queued job of a running queue is
    /// `downloading`).
    pub state: JobState,
    /// Priority.
    pub priority: JobPriorityValue,
    /// Category; null = none.
    #[schema(required = true)]
    pub category: Option<String>,
    /// Post-processing.
    pub post_processing: PostProcessingValue,
    /// Post-processing script; null = none.
    #[schema(required = true)]
    pub script: Option<String>,
    /// Archive password; null = none.
    #[schema(required = true)]
    pub password: Option<String>,
    /// Labels such as `DUPLICATE`, `ENCRYPTED`.
    pub labels: Vec<String>,
    /// Total size.
    pub size_bytes: u64,
    /// Still to download.
    pub remaining_bytes: u64,
    /// Known missing on every server.
    pub missing_bytes: u64,
    /// Seconds until done at the current speed, counting the jobs ahead; null when it is not
    /// downloading.
    #[schema(required = true)]
    pub eta_secs: Option<u64>,
    /// When it was added (Unix ms).
    pub added_at: i64,
    /// Average posting date of its articles (Unix ms); null when unknown.
    #[schema(required = true)]
    pub posted_at: Option<i64>,
    /// Direct-unpack progress while active.
    #[schema(required = true)]
    pub direct_unpack: Option<String>,
}

/// A page of the queue.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct QueuePage {
    /// Jobs in queue order.
    pub items: Vec<Job>,
    /// Jobs matching the search, over all pages.
    pub total: usize,
    /// Jobs in the whole queue, regardless of the search (the last `position` + 1).
    pub queue_size: usize,
}

/// Queue filters.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct QueueQuery {
    /// Case-insensitive substring of the name.
    pub search: Option<String>,
}

fn state(job: &QueueJob, h: &Header) -> JobState {
    let s = if !h.paused
        && !matches!(
            job.status,
            JobStatus::Paused | JobStatus::Fetching | JobStatus::Grabbing
        ) {
        if job.propagating {
            JobStatus::Propagating
        } else if job.status == JobStatus::Checking {
            JobStatus::Checking
        } else {
            JobStatus::Downloading
        }
    } else if job.priority == Priority::Force || job.status == JobStatus::Deleted {
        JobStatus::Downloading
    } else {
        job.status
    };
    s.into()
}

/// Every job, in queue order.
pub(super) fn all_jobs(snap: &QueueSnapshot) -> Vec<Job> {
    let mut ahead = 0;
    snap.jobs
        .iter()
        .enumerate()
        .map(|(i, j)| job_dto(i, j, &snap.header, snap.bps, &mut ahead))
        .collect()
}

fn job_dto(position: usize, job: &QueueJob, h: &Header, bps: u64, ahead: &mut u64) -> Job {
    let active = job.priority == Priority::Force
        || (!h.paused
            && !job.propagating
            && matches!(
                job.status,
                JobStatus::Downloading | JobStatus::Fetching | JobStatus::Queued
            ));
    let eta_secs = if active && bps > 0 {
        *ahead += job.bytes_left;
        Some(*ahead / bps)
    } else {
        None
    };
    Job {
        id: job.nzo_id.to_string(),
        position,
        name: job.name.clone(),
        state: state(job, h),
        priority: job.priority.into(),
        category: job.category.clone(),
        post_processing: job.pp.into(),
        script: job.script.clone(),
        password: job.password.clone(),
        labels: job.labels.clone(),
        size_bytes: job.bytes,
        remaining_bytes: job.bytes_left,
        missing_bytes: job.bytes_missing,
        eta_secs,
        added_at: job.time_added.saturating_mul(1000),
        posted_at: ms(job.avg_date),
        direct_unpack: job.direct_unpack.clone(),
    }
}

/// The queue, in order.
#[utoipa::path(operation_id = "queue_list", get, path = "", tag = "queue", params(QueueQuery, Paging),
    responses((status = 200, body = QueuePage), (status = 401, body = ErrorBody)))]
pub(super) async fn list(
    State(st): State<Shared>,
    Query(q): Query<QueueQuery>,
    Query(page): Query<Paging>,
) -> Json<QueuePage> {
    let snap = st.backend.queue().await;
    let queue_size = snap.jobs.len();
    let needle = q.search.filter(|s| !s.is_empty()).map(|s| s.to_lowercase());
    let mut ahead = 0;
    let all: Vec<Job> = snap
        .jobs
        .iter()
        .enumerate()
        .map(|(i, j)| job_dto(i, j, &snap.header, snap.bps, &mut ahead))
        .filter(|j| {
            needle
                .as_ref()
                .is_none_or(|n| j.name.to_lowercase().contains(n))
        })
        .collect();
    let total = all.len();
    Json(QueuePage {
        items: page.apply(all),
        total,
        queue_size,
    })
}

/// One job.
#[utoipa::path(operation_id = "queue_get", get, path = "/{id}", tag = "queue",
    params(("id" = String, Path, description = "Job id")),
    responses((status = 200, body = Job), (status = 404, body = ErrorBody)))]
pub(super) async fn get_one(
    State(st): State<Shared>,
    Path(id): Path<String>,
) -> Result<Json<Job>, RestError> {
    let snap = st.backend.queue().await;
    let mut ahead = 0;
    snap.jobs
        .iter()
        .enumerate()
        .map(|(i, j)| job_dto(i, j, &snap.header, snap.bps, &mut ahead))
        .find(|j| j.id == id)
        .map(Json)
        .ok_or_else(|| RestError::not_found("job"))
}

/// Fields to change on a job. Absent fields stay as they are.
#[derive(Debug, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(super) struct JobUpdate {
    /// New name.
    pub name: Option<String>,
    /// Archive password; empty clears it.
    pub password: Option<String>,
    /// Category; `*` = the default category.
    pub category: Option<String>,
    /// Priority (`default` is not allowed here).
    pub priority: Option<JobPriorityValue>,
    /// Post-processing.
    pub post_processing: Option<PostProcessingValue>,
    /// Script; empty = none.
    pub script: Option<String>,
    /// Pause or resume the job.
    pub paused: Option<bool>,
}

fn bad_request(message: impl Into<String>) -> RestError {
    RestError::new(StatusCode::BAD_REQUEST, "bad_request", message)
}

async fn exists(st: &Shared, id: &NzoId) -> bool {
    st.backend
        .queue()
        .await
        .jobs
        .iter()
        .any(|j| &j.nzo_id == id)
}

/// Changes a job.
#[utoipa::path(operation_id = "queue_update", patch, path = "/{id}", tag = "queue",
    params(("id" = String, Path, description = "Job id")), request_body = JobUpdate,
    responses((status = 204), (status = 400, body = ErrorBody), (status = 404, body = ErrorBody)))]
pub(super) async fn update(
    State(st): State<Shared>,
    Path(id): Path<String>,
    Json(u): Json<JobUpdate>,
) -> Result<StatusCode, RestError> {
    let id = NzoId::new(id);
    if !exists(&st, &id).await {
        return Err(RestError::not_found("job"));
    }
    let b = &st.backend;
    let ids = std::slice::from_ref(&id);
    if u.priority == Some(JobPriorityValue::Default) {
        return Err(bad_request("priority `default` only applies when adding"));
    }
    if u.name.is_some() || u.password.is_some() {
        let name = match u.name {
            Some(n) if !n.trim().is_empty() => n,
            Some(_) => return Err(bad_request("name is empty")),
            None => current_name(&st, &id).await,
        };
        b.queue_rename(&id, &name, u.password.as_deref()).await;
    }
    if let Some(c) = u.category {
        b.change_category(ids, Some(c)).await;
    }
    if let Some(p) = u.priority {
        b.queue_priority(&id, p.into()).await;
    }
    if let Some(p) = u.post_processing {
        b.change_opts(ids, p.into()).await;
    }
    if let Some(s) = u.script {
        b.change_script(ids, (!s.is_empty()).then_some(s)).await;
    }
    if let Some(paused) = u.paused {
        b.queue_set_paused(ids, paused).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn current_name(st: &Shared, id: &NzoId) -> String {
    st.backend
        .queue()
        .await
        .jobs
        .into_iter()
        .find(|j| &j.nzo_id == id)
        .map(|j| j.name)
        .unwrap_or_default()
}

/// Whether to delete downloaded data too.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(super) struct DeleteQuery {
    /// Also delete what was downloaded so far.
    #[serde(default)]
    pub delete_files: bool,
}

/// Removes a job.
#[utoipa::path(operation_id = "queue_remove", delete, path = "/{id}", tag = "queue",
    params(("id" = String, Path, description = "Job id"), DeleteQuery),
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub(super) async fn remove(
    State(st): State<Shared>,
    Path(id): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> Result<StatusCode, RestError> {
    let removed = st
        .backend
        .queue_delete(JobSelector::Ids(vec![NzoId::new(id)]), q.delete_files)
        .await;
    if removed.is_empty() {
        Err(RestError::not_found("job"))
    } else {
        Ok(StatusCode::NO_CONTENT)
    }
}

/// New position of a job.
#[derive(Debug, Deserialize, ToSchema)]
pub(super) struct Move {
    /// Zero-based index in the queue.
    pub position: usize,
}

/// Moves a job to a position.
#[utoipa::path(operation_id = "queue_move", post, path = "/{id}/move", tag = "queue",
    params(("id" = String, Path, description = "Job id")), request_body = Move,
    responses((status = 204), (status = 404, body = ErrorBody)))]
pub(super) async fn move_job(
    State(st): State<Shared>,
    Path(id): Path<String>,
    Json(m): Json<Move>,
) -> Result<StatusCode, RestError> {
    st.backend
        .queue_switch(&NzoId::new(id), SwitchTarget::Index(m.position))
        .await
        .map(|_| StatusCode::NO_CONTENT)
        .ok_or_else(|| RestError::not_found("job"))
}

/// What to do to many jobs at once.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(super) enum BulkAction {
    /// Pause them.
    Pause,
    /// Resume them.
    Resume,
    /// Remove them.
    Delete {
        /// Also delete downloaded data.
        #[serde(default)]
        delete_files: bool,
    },
    /// Set their priority.
    Priority {
        /// The priority.
        priority: JobPriorityValue,
    },
    /// Set their category.
    Category {
        /// The category; `*` = default.
        category: String,
    },
    /// Set their post-processing.
    PostProcessing {
        /// The level.
        post_processing: PostProcessingValue,
    },
}

/// Jobs and an action.
#[derive(Debug, Deserialize, ToSchema)]
pub(super) struct Bulk {
    /// Job ids.
    pub ids: Vec<String>,
    /// The action.
    #[serde(flatten)]
    pub action: BulkAction,
}

/// Applies one action to many jobs.
#[utoipa::path(operation_id = "queue_bulk", post, path = "/bulk", tag = "queue", request_body = Bulk,
    responses((status = 204), (status = 400, body = ErrorBody)))]
pub(super) async fn bulk(
    State(st): State<Shared>,
    Json(req): Json<Bulk>,
) -> Result<StatusCode, RestError> {
    let ids: Vec<NzoId> = req.ids.into_iter().map(NzoId::new).collect();
    if ids.is_empty() {
        return Err(bad_request("ids is empty"));
    }
    let b = &st.backend;
    match req.action {
        BulkAction::Pause => b.queue_set_paused(&ids, true).await,
        BulkAction::Resume => b.queue_set_paused(&ids, false).await,
        BulkAction::Delete { delete_files } => {
            b.queue_delete(JobSelector::Ids(ids), delete_files).await;
        }
        BulkAction::Priority { priority } => {
            if priority == JobPriorityValue::Default {
                return Err(bad_request("priority `default` only applies when adding"));
            }
            for id in &ids {
                b.queue_priority(id, priority.into()).await;
            }
        }
        BulkAction::Category { category } => {
            b.change_category(&ids, Some(category)).await;
        }
        BulkAction::PostProcessing { post_processing } => {
            b.change_opts(&ids, post_processing.into()).await;
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

/// One file of a job.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct JobFileItem {
    /// File id.
    pub id: String,
    /// File name.
    pub name: String,
    /// Size.
    pub size_bytes: u64,
    /// Still to download.
    pub remaining_bytes: u64,
    /// Download state.
    pub state: FileState,
    /// Par2 set, for extra par2 files held back until needed.
    #[schema(required = true)]
    pub par2_set: Option<String>,
}

/// Download state of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum FileState {
    /// Fully downloaded.
    Finished,
    /// Downloading now.
    Active,
    /// Waiting.
    Queued,
}

/// Files of a job.
#[utoipa::path(operation_id = "queue_files", get, path = "/{id}/files", tag = "queue",
    params(("id" = String, Path, description = "Job id")),
    responses((status = 200, body = Vec<JobFileItem>), (status = 404, body = ErrorBody)))]
pub(super) async fn files(
    State(st): State<Shared>,
    Path(id): Path<String>,
) -> Result<Json<Vec<JobFileItem>>, RestError> {
    let files = st
        .backend
        .job_files(&NzoId::new(id))
        .await
        .ok_or_else(|| RestError::not_found("job"))?;
    Ok(Json(
        files
            .into_iter()
            .map(|f| JobFileItem {
                id: f.nzf_id,
                name: f.filename,
                size_bytes: f.bytes,
                remaining_bytes: f.bytes_left,
                state: match f.status {
                    "finished" => FileState::Finished,
                    "active" => FileState::Active,
                    _ => FileState::Queued,
                },
                par2_set: f.set,
            })
            .collect(),
    ))
}

/// Options for new jobs. Absent = the category's default.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub(super) struct AddOptions {
    /// Category.
    pub category: Option<String>,
    /// Priority.
    pub priority: Option<JobPriorityValue>,
    /// Post-processing.
    pub post_processing: Option<PostProcessingValue>,
    /// Script; empty = none.
    pub script: Option<String>,
    /// Job name (instead of the NZB's).
    pub name: Option<String>,
    /// Archive password.
    pub password: Option<String>,
}

/// A URL to add.
#[derive(Debug, Deserialize, ToSchema)]
pub(super) struct AddUrl {
    /// `http(s)` URL of an NZB.
    pub url: String,
    /// Options.
    #[serde(flatten)]
    pub options: AddOptions,
}

/// Ids of the jobs created.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Added {
    /// One id per created job.
    pub ids: Vec<String>,
}

fn request(source: AddSource, o: AddOptions) -> AddRequest {
    AddRequest {
        source,
        nzbname: o.name.filter(|s| !s.is_empty()),
        password: o.password.filter(|s| !s.is_empty()),
        category: o.category.filter(|s| !s.is_empty()),
        script: o.script,
        pp: o.post_processing.map(Into::into),
        priority: o.priority.map_or(Priority::Default, Into::into),
    }
}

fn added(ids: &[NzoId]) -> Result<(StatusCode, Json<Added>), RestError> {
    if ids.is_empty() {
        return Err(RestError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "not_added",
            "nothing was added",
        ));
    }
    Ok((
        StatusCode::CREATED,
        Json(Added {
            ids: ids.iter().map(ToString::to_string).collect(),
        }),
    ))
}

/// Adds a job from a URL.
#[utoipa::path(operation_id = "queue_add_url", post, path = "/url", tag = "queue", request_body = AddUrl,
    responses((status = 201, body = Added), (status = 400, body = ErrorBody),
        (status = 422, body = ErrorBody)))]
pub(super) async fn add_url(
    State(st): State<Shared>,
    Json(a): Json<AddUrl>,
) -> Result<(StatusCode, Json<Added>), RestError> {
    let url = a.url.trim().to_owned();
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return Err(bad_request("url must be http(s)"));
    }
    added(
        &st.backend
            .add(request(AddSource::Url(url), a.options))
            .await,
    )
}

/// Multipart upload: one or more `file` parts, plus an optional `options` part holding
/// [`AddOptions`] as JSON.
#[derive(Debug, ToSchema)]
#[allow(dead_code)]
pub(super) struct Upload {
    /// NZB files (`.nzb`, `.gz`, `.bz2`, `.zip`, `.rar`, `.7z`).
    #[schema(value_type = Vec<String>, format = Binary)]
    pub file: Vec<Vec<u8>>,
    /// Options as JSON.
    #[schema(value_type = Option<AddOptions>)]
    pub options: Option<String>,
}

/// Adds jobs from uploaded NZB files.
#[utoipa::path(operation_id = "queue_upload", post, path = "", tag = "queue",
    request_body(content = Upload, content_type = "multipart/form-data"),
    responses((status = 201, body = Added), (status = 400, body = ErrorBody),
        (status = 422, body = ErrorBody)))]
pub(super) async fn upload(
    State(st): State<Shared>,
    mut form: Multipart,
) -> Result<(StatusCode, Json<Added>), RestError> {
    let mut files: Vec<crate::params::Upload> = Vec::new();
    let mut total = 0usize;
    let mut options = AddOptions::default();
    while let Some(field) = form
        .next_field()
        .await
        .map_err(|e| bad_request(e.body_text()))?
    {
        match field.name() {
            Some("file") => {
                let name = field.file_name().unwrap_or("upload.nzb").to_owned();
                // Spooled to disk above a few MiB, like `/api` uploads.
                let upload = crate::server::read_file_field(
                    field,
                    name,
                    &mut total,
                    crate::server::MAX_BODY,
                )
                .await
                .map_err(|_| bad_request("upload failed or too large"))?;
                files.push(upload);
            }
            Some("options") => {
                let text = field.text().await.map_err(|e| bad_request(e.body_text()))?;
                options = serde_json::from_str(&text)
                    .map_err(|e| bad_request(format!("options: {e}")))?;
            }
            _ => {}
        }
    }
    if files.is_empty() {
        return Err(bad_request("no file part"));
    }
    let mut ids = Vec::new();
    for upload in files {
        let source = match upload.content {
            crate::params::UploadContent::Memory(data) => AddSource::File {
                filename: upload.filename,
                data,
            },
            crate::params::UploadContent::Spooled(file) => AddSource::Spooled {
                filename: upload.filename,
                file,
            },
        };
        let o = AddOptions {
            category: options.category.clone(),
            priority: options.priority,
            post_processing: options.post_processing,
            script: options.script.clone(),
            name: options.name.clone(),
            password: options.password.clone(),
        };
        ids.extend(st.backend.add(request(source, o)).await);
    }
    added(&ids)
}
