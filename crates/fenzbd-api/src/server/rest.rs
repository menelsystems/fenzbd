//! The native API, `<url_base>/api/v1` (see `docs/design/api.md`).
//!
//! Handlers carry `#[utoipa::path]` and are registered through `utoipa-axum`, so every route
//! is in the OpenAPI document ([`openapi`]) the web client is generated from.
//!
//! Auth: an `X-Api-Key` header, or the UI session cookie plus its CSRF header, or (login
//! disabled) the anonymous CSRF token. Never a key in the URL. `GET /version` is open.
//! Errors are `{"error": {"code", "message"}}`.

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use fenzbd_core::NzoId;
use serde::Serialize;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::{Modify, OpenApi, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use super::{COOKIE, CSRF_HEADER, Ctx, Shared, cookie, csrf_token, ct_eq, peer_ip, session_ok};
use crate::v1::{API_VERSION, ArticleMap, Overview, VersionInfo};

/// Where the native API is mounted, below `url_base`.
pub(crate) const PREFIX: &str = "/api/v1";

// ---- errors -------------------------------------------------------------------------------

/// The body of every error response.
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorBody {
    /// What went wrong.
    pub error: ErrorDetail,
}

/// A machine-readable code and a message for people.
#[derive(Debug, Serialize, ToSchema)]
pub struct ErrorDetail {
    /// Stable identifier, e.g. `not_found`, `unauthorized`.
    pub code: String,
    /// Human-readable explanation.
    pub message: String,
}

/// An error a handler returns; rendered as [`ErrorBody`] with its status.
#[derive(Debug)]
pub(crate) struct RestError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl RestError {
    pub(crate) fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
        }
    }

    pub(crate) fn not_found(what: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "not_found",
            format!("{what} not found"),
        )
    }
}

impl IntoResponse for RestError {
    fn into_response(self) -> Response {
        let body = ErrorBody {
            error: ErrorDetail {
                code: self.code.to_owned(),
                message: self.message,
            },
        };
        (self.status, Json(body)).into_response()
    }
}

// ---- auth ---------------------------------------------------------------------------------

/// Exposure (access level 2) and credentials for every route but `/version`.
async fn require_auth(State(st): State<Shared>, req: Request, next: Next) -> Response {
    let ctx = Ctx::new(&st, req.headers(), peer_ip(&req));
    if let Err(m) = ctx.access(2) {
        return RestError::new(StatusCode::FORBIDDEN, "forbidden", m).into_response();
    }
    if let Err(e) = credentials(&st, &ctx, req.headers()) {
        return e.into_response();
    }
    let mut resp = next.run(req).await;
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn credentials(st: &super::ApiState, ctx: &Ctx, headers: &HeaderMap) -> Result<(), RestError> {
    let unauthorized = |m: &str| RestError::new(StatusCode::UNAUTHORIZED, "unauthorized", m);
    if let Some(key) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        let api_key = &ctx.cfg.misc.api_key;
        return if !api_key.is_empty() && ct_eq(key, api_key.expose()) {
            Ok(())
        } else {
            Err(unauthorized("API key incorrect"))
        };
    }
    let csrf = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok());
    let identity = if session_ok(st, ctx, headers) {
        cookie(headers, COOKIE)
    } else if ctx.login_bypassed() {
        Some("anonymous".to_owned())
    } else {
        None
    };
    match (identity, csrf) {
        (Some(id), Some(token)) if ct_eq(token, &csrf_token(st, &id)) => Ok(()),
        (Some(_), _) => Err(unauthorized("CSRF token missing or invalid")),
        (None, _) => Err(unauthorized("credentials required")),
    }
}

// ---- OpenAPI ------------------------------------------------------------------------------

#[derive(OpenApi)]
#[openapi(
    info(
        title = "fenzbd",
        description = "The native fenzbd API. See docs/design/api.md for conventions."
    ),
    modifiers(&Security),
    security(("api_key" = []))
)]
struct ApiDoc;

struct Security;

impl Modify for Security {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            "api_key",
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::new("X-Api-Key"))),
        );
    }
}

/// Routes that need no credentials.
fn open_routes() -> OpenApiRouter<Shared> {
    OpenApiRouter::new().routes(routes!(version))
}

/// Routes behind [`require_auth`].
fn authed_routes() -> OpenApiRouter<Shared> {
    OpenApiRouter::new()
        .routes(routes!(overview))
        .routes(routes!(articles))
}

/// The OpenAPI document of the native API.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut doc = OpenApiRouter::with_openapi(ApiDoc::openapi())
        .nest(PREFIX, open_routes().merge(authed_routes()))
        .into_openapi();
    doc.info.version = API_VERSION.to_string();
    doc
}

/// The native API router, mounted at [`PREFIX`].
pub(super) fn router(state: Shared) -> axum::Router<Shared> {
    let authed = authed_routes().layer(middleware::from_fn_with_state(state, require_auth));
    let (router, _) = OpenApiRouter::new()
        .nest(PREFIX, open_routes().merge(authed))
        .split_for_parts();
    router
}

// ---- handlers -----------------------------------------------------------------------------

/// App and API version. Needs no credentials.
#[utoipa::path(get, path = "/version", tag = "system", security(()),
    responses((status = 200, body = VersionInfo)))]
async fn version(State(st): State<Shared>) -> Json<VersionInfo> {
    Json(VersionInfo {
        version: st.backend.app_version(),
        api_version: API_VERSION,
    })
}

/// Everything the dashboard shows.
#[utoipa::path(get, path = "/overview", tag = "dashboard",
    responses((status = 200, body = Overview), (status = 401, body = ErrorBody)))]
async fn overview(State(st): State<Shared>) -> Json<Overview> {
    Json(st.backend.dashboard_overview().await)
}

/// Article map of a queued job.
#[utoipa::path(get, path = "/queue/{id}/articles", tag = "queue",
    params(("id" = String, Path, description = "Job id")),
    responses((status = 200, body = ArticleMap), (status = 404, body = ErrorBody)))]
async fn articles(
    State(st): State<Shared>,
    Path(id): Path<String>,
) -> Result<Json<ArticleMap>, RestError> {
    st.backend
        .dashboard_articles(&NzoId::new(id))
        .await
        .map(Json)
        .ok_or_else(|| RestError::not_found("job"))
}
