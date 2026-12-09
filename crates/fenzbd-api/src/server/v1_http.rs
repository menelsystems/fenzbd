//! HTTP handlers of the dashboard API (`/fenzbd/v1`, see `docs/design/dashboard-api.md`).
//!
//! Read-only JSON. Access level 2 like `/api`; credentials are the `apikey` query parameter,
//! an `X-Api-Key` header or a UI session cookie. `version` needs neither. Errors are
//! `{"error": "..."}` with 401 (credentials), 403 (outside `inet_exposure`) or 404.

use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fenzbd_core::NzoId;
use serde::Serialize;

use super::{ApiState, Ctx, Shared, ct_eq, msg, peer_ip, session_ok};
use crate::params::Params;
use crate::v1::{API_VERSION, VersionInfo};

fn json<T: Serialize>(status: StatusCode, body: &T) -> Response {
    let text = serde_json::to_string(body).unwrap_or_else(|_| "null".to_owned());
    let mut resp = (status, [(header::CONTENT_TYPE, "application/json")], text).into_response();
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn error(status: StatusCode, message: &str) -> Response {
    json(status, &serde_json::json!({ "error": message }))
}

/// Checks exposure (level 2) and credentials.
#[allow(clippy::result_large_err)]
fn authorize(st: &ApiState, ctx: &Ctx, headers: &HeaderMap, query: &str) -> Result<(), Response> {
    if let Err(m) = ctx.access(2) {
        return Err(error(StatusCode::FORBIDDEN, &m));
    }
    let query = Params::from_urlencoded(query);
    let given = query.get("apikey").map(str::to_owned).or_else(|| {
        headers
            .get("x-api-key")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    });
    if let Some(key) = given {
        let api_key = &ctx.cfg.misc.api_key;
        return if !api_key.is_empty() && ct_eq(&key, api_key.expose()) {
            Ok(())
        } else {
            Err(error(StatusCode::UNAUTHORIZED, msg::KEY_INCORRECT))
        };
    }
    if session_ok(st, ctx, headers) {
        return Ok(());
    }
    // Like `/api`: with the login bypassed, the anonymous CSRF token the UI page carries is
    // as good as a session.
    if ctx.login_bypassed()
        && let Some(h) = headers
            .get(super::CSRF_HEADER)
            .and_then(|v| v.to_str().ok())
        && ct_eq(h, &super::csrf_token(st, "anonymous"))
    {
        return Ok(());
    }
    Err(error(StatusCode::UNAUTHORIZED, msg::KEY_REQUIRED))
}

/// `GET /fenzbd/v1/version` (no credentials).
pub(super) async fn version(State(st): State<Shared>) -> Response {
    json(
        StatusCode::OK,
        &VersionInfo {
            version: st.backend.app_version(),
            api_version: API_VERSION,
        },
    )
}

/// `GET /fenzbd/v1/overview`.
pub(super) async fn overview(State(st): State<Shared>, req: Request) -> Response {
    let ctx = Ctx::new(&st, req.headers(), peer_ip(&req));
    if let Err(r) = authorize(&st, &ctx, req.headers(), req.uri().query().unwrap_or("")) {
        return r;
    }
    json(StatusCode::OK, &st.backend.dashboard_overview().await)
}

/// `GET /fenzbd/v1/jobs/{nzo_id}/articles`.
pub(super) async fn articles(
    State(st): State<Shared>,
    Path(nzo_id): Path<String>,
    req: Request,
) -> Response {
    let ctx = Ctx::new(&st, req.headers(), peer_ip(&req));
    if let Err(r) = authorize(&st, &ctx, req.headers(), req.uri().query().unwrap_or("")) {
        return r;
    }
    match st.backend.dashboard_articles(&NzoId::new(nzo_id)).await {
        Some(map) => json(StatusCode::OK, &map),
        None => error(StatusCode::NOT_FOUND, "item does not exist"),
    }
}
