//! `/api/v1/status` (global download state) and `/api/v1/warnings`.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use super::{ErrorBody, RestError};
use crate::backend::{DiskSpace, SpeedLimit};
use crate::server::Shared;

const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// Global download state.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Status {
    /// Downloading is paused.
    pub paused: bool,
    /// When a timed pause ends (Unix ms); null without a timer.
    #[schema(required = true)]
    pub paused_until: Option<i64>,
    /// Post-processing is paused too.
    pub postprocessing_paused: bool,
    /// Current download speed.
    pub speed_bps: u64,
    /// Bytes left over the whole queue.
    pub remaining_bytes: u64,
    /// Seconds until the queue is done at the current speed; null when idle or paused.
    #[schema(required = true)]
    pub eta_secs: Option<u64>,
    /// The active speed limit; null = none.
    #[schema(required = true)]
    pub speed_limit: Option<SpeedLimitValue>,
    /// Space of the incomplete and complete folders.
    pub disk: Disks,
    /// Download quota; null = none configured.
    #[schema(required = true)]
    pub quota: Option<Quota>,
    /// Warnings waiting to be read.
    pub warning_count: usize,
    /// Action when the queue finishes; null = none.
    #[schema(required = true)]
    pub on_queue_finish: Option<String>,
}

/// A speed limit: either absolute or a share of the configured line speed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(super) enum SpeedLimitValue {
    /// Bytes per second.
    Bps(u64),
    /// Percent of the line speed (`bandwidth_max`).
    Percent(u32),
}

/// Both download folders.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Disks {
    /// Incomplete folder.
    pub incomplete: Disk,
    /// Complete folder.
    pub complete: Disk,
}

/// Space of one folder.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Disk {
    /// Free bytes.
    pub free_bytes: u64,
    /// Total bytes.
    pub total_bytes: u64,
}

/// Download quota.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Quota {
    /// Allowed per period.
    pub total_bytes: u64,
    /// Left in this period (negative when overrun).
    pub left_bytes: i64,
}

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn disk(d: DiskSpace) -> Disk {
    Disk {
        free_bytes: (d.free_gib.max(0.0) * GIB) as u64,
        total_bytes: (d.total_gib.max(0.0) * GIB) as u64,
    }
}

/// Global download state.
#[utoipa::path(operation_id = "status_get", get, path = "", tag = "status", responses((status = 200, body = Status)))]
pub(super) async fn get_status(State(st): State<Shared>) -> Json<Status> {
    let b = &st.backend;
    let snap = b.queue().await;
    let h = snap.header;
    let remaining: u64 = snap
        .jobs
        .iter()
        // Like the queue totals: paused and checking jobs wait, unless forced.
        .filter(|j| {
            !matches!(
                j.status,
                fenzbd_core::JobStatus::Paused | fenzbd_core::JobStatus::Checking
            ) || j.priority == fenzbd_core::Priority::Force
        })
        .map(|j| j.bytes_left)
        .sum();
    let speed_limit = if h.speedlimit_abs > 0 {
        Some(SpeedLimitValue::Bps(h.speedlimit_abs))
    } else if h.speedlimit_pct > 0 && h.speedlimit_pct < 100 {
        Some(SpeedLimitValue::Percent(h.speedlimit_pct))
    } else {
        None
    };
    Json(Status {
        paused: h.paused,
        paused_until: h
            .pause_remaining_secs
            .map(|s| (b.now() + s).saturating_mul(1000)),
        postprocessing_paused: h.paused_all,
        speed_bps: snap.bps,
        remaining_bytes: remaining,
        // Forced jobs download even when the queue is paused.
        eta_secs: (snap.bps > 0 && remaining > 0).then(|| remaining / snap.bps),
        speed_limit,
        disk: Disks {
            incomplete: disk(h.download_disk),
            complete: disk(h.complete_disk),
        },
        quota: (h.quota > 0).then_some(Quota {
            total_bytes: h.quota,
            left_bytes: h.quota_left,
        }),
        warning_count: h.have_warnings,
        on_queue_finish: h.finish_action,
    })
}

/// How long to pause.
#[derive(Debug, Default, Deserialize, ToSchema)]
pub(super) struct Pause {
    /// Resume automatically after this many seconds; absent = until resumed.
    pub duration_secs: Option<u64>,
}

/// Pauses downloading.
#[utoipa::path(operation_id = "status_pause", post, path = "/pause", tag = "status", request_body(content = Option<Pause>),
    responses((status = 204)))]
pub(super) async fn pause(State(st): State<Shared>, body: Option<Json<Pause>>) -> StatusCode {
    match body.and_then(|Json(p)| p.duration_secs) {
        Some(secs) if secs > 0 => {
            let minutes = i64::try_from(secs.div_ceil(60)).unwrap_or(i64::MAX);
            st.backend.pause_for(minutes).await;
        }
        _ => st.backend.pause().await,
    }
    StatusCode::NO_CONTENT
}

/// Resumes downloading.
#[utoipa::path(operation_id = "status_resume", post, path = "/resume", tag = "status", responses((status = 204)))]
pub(super) async fn resume(State(st): State<Shared>) -> StatusCode {
    st.backend.resume().await;
    StatusCode::NO_CONTENT
}

/// A new speed limit.
#[derive(Debug, Deserialize, ToSchema)]
pub(super) struct SetSpeedLimit {
    /// The limit; null removes it.
    pub limit: Option<SpeedLimitValue>,
}

/// Sets or clears the speed limit.
#[utoipa::path(operation_id = "status_set_speed_limit", put, path = "/speed-limit", tag = "status", request_body = SetSpeedLimit,
    responses((status = 204), (status = 400, body = ErrorBody)))]
pub(super) async fn set_speed_limit(
    State(st): State<Shared>,
    Json(s): Json<SetSpeedLimit>,
) -> Result<StatusCode, RestError> {
    let limit = match s.limit {
        None | Some(SpeedLimitValue::Bps(0) | SpeedLimitValue::Percent(0 | 100)) => {
            SpeedLimit::Unlimited
        }
        Some(SpeedLimitValue::Percent(p)) if p > 100 => {
            return Err(RestError::new(
                StatusCode::BAD_REQUEST,
                "bad_request",
                "percent must be 1-100",
            ));
        }
        Some(SpeedLimitValue::Percent(p)) => SpeedLimit::Percent(p),
        Some(SpeedLimitValue::Bps(b)) => SpeedLimit::Bytes(b),
    };
    st.backend.set_speed_limit(limit).await;
    Ok(StatusCode::NO_CONTENT)
}

/// A retained warning or error.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct Warning {
    /// `warning`, `error` or `critical`.
    pub level: String,
    /// Message.
    pub message: String,
    /// When it happened (Unix ms).
    pub at: i64,
}

/// Warnings and errors since they were last cleared, oldest first.
#[utoipa::path(operation_id = "warnings_list", get, path = "", tag = "warnings", responses((status = 200, body = Vec<Warning>)))]
pub(super) async fn warnings(State(st): State<Shared>) -> Json<Vec<Warning>> {
    Json(
        st.backend
            .warnings()
            .await
            .into_iter()
            .map(|w| Warning {
                level: w.kind.to_lowercase(),
                message: w.text,
                at: w.time.saturating_mul(1000),
            })
            .collect(),
    )
}

/// Clears the warnings.
#[utoipa::path(operation_id = "warnings_clear", delete, path = "", tag = "warnings", responses((status = 204)))]
pub(super) async fn clear_warnings(State(st): State<Shared>) -> StatusCode {
    st.backend.clear_warnings().await;
    StatusCode::NO_CONTENT
}
