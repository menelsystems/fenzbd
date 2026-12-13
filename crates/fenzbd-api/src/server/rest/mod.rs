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

mod events;
mod history;
mod model;
mod queue;
mod settings;
mod status;

use super::{COOKIE, CSRF_HEADER, Ctx, Shared, cookie, csrf_token, ct_eq, peer_ip, session_ok};
use crate::v1::{API_VERSION, ArticleMap, Overview, SpeedHistory, VersionInfo};

/// Where the native API is mounted, below `url_base`.
pub(crate) use events::LiveHub;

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
    let mut resp = if let Err(m) = ctx.access(2) {
        RestError::new(StatusCode::FORBIDDEN, "forbidden", m).into_response()
    } else if let Err(e) = credentials(&st, &ctx, req.headers()) {
        e.into_response()
    } else {
        next.run(req).await
    };
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn credentials(st: &super::ApiState, ctx: &Ctx, headers: &HeaderMap) -> Result<(), RestError> {
    let unauthorized = |m: &str| RestError::new(StatusCode::UNAUTHORIZED, "unauthorized", m);
    // A valid session (or bypassed login) with its CSRF token wins, so a page whose embedded
    // key went stale (rotated elsewhere) keeps working, as with `/api`.
    let csrf = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok());
    let identity = if session_ok(st, ctx, headers) {
        cookie(headers, COOKIE)
    } else if ctx.login_bypassed() {
        Some("anonymous".to_owned())
    } else {
        None
    };
    if let (Some(id), Some(token)) = (&identity, csrf)
        && ct_eq(token, &csrf_token(st, id))
    {
        return Ok(());
    }
    if let Some(key) = headers.get("x-api-key").and_then(|v| v.to_str().ok()) {
        let api_key = &ctx.cfg.misc.api_key;
        return if !api_key.is_empty() && ct_eq(key, api_key.expose()) {
            Ok(())
        } else {
            Err(unauthorized("API key incorrect"))
        };
    }
    Err(if identity.is_some() {
        unauthorized("CSRF token missing or invalid")
    } else {
        unauthorized("credentials required")
    })
}

// ---- OpenAPI ------------------------------------------------------------------------------

#[derive(OpenApi)]
#[openapi(
    info(
        title = "fenzbd",
        description = "The native fenzbd API. See docs/design/api.md for conventions."
    ),
    modifiers(&Security),
    security(("api_key" = [])),
    // Event payloads of `GET /events`, which no operation references directly.
    components(schemas(events::Progress, events::JobProgress))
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
        .routes(routes!(speed))
        .routes(routes!(events::events))
        .nest(
            "/settings",
            OpenApiRouter::new()
                .routes(routes!(settings::get_settings, settings::update_settings))
                .routes(routes!(settings::settings_fields)),
        )
        .nest(
            "/status",
            OpenApiRouter::new()
                .routes(routes!(status::get_status))
                .routes(routes!(status::pause))
                .routes(routes!(status::resume))
                .routes(routes!(status::set_speed_limit)),
        )
        .nest(
            "/warnings",
            OpenApiRouter::new().routes(routes!(status::warnings, status::clear_warnings)),
        )
        .nest(
            "/queue",
            OpenApiRouter::new()
                .routes(routes!(queue::list, queue::upload))
                .routes(routes!(queue::add_url))
                .routes(routes!(queue::bulk))
                .routes(routes!(queue::get_one, queue::update, queue::remove))
                .routes(routes!(queue::move_job))
                .routes(routes!(queue::files))
                .routes(routes!(articles)),
        )
        .nest(
            "/history",
            OpenApiRouter::new()
                .routes(routes!(history::list, history::purge))
                .routes(routes!(history::retry_failed))
                .routes(routes!(history::remove))
                .routes(routes!(history::retry)),
        )
}

/// The OpenAPI document of the native API.
pub fn openapi() -> utoipa::openapi::OpenApi {
    let mut doc = OpenApiRouter::with_openapi(ApiDoc::openapi())
        .nest(PREFIX, open_routes().merge(authed_routes()))
        .into_openapi();
    doc.info.version = API_VERSION.to_string();
    document_responses(&mut doc);
    portable_defaults(doc)
}

/// Default folders use the platform's separator; the document shows one form everywhere.
fn portable_defaults(doc: utoipa::openapi::OpenApi) -> utoipa::openapi::OpenApi {
    /// Every string in a default value, also inside objects (a section's default).
    fn slashes(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::String(s) => *s = s.replace('\\', "/"),
            serde_json::Value::Object(m) => m.values_mut().for_each(slashes),
            serde_json::Value::Array(a) => a.iter_mut().for_each(slashes),
            _ => {}
        }
    }
    fn walk(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(m) => {
                for (k, child) in m.iter_mut() {
                    if k == "default" {
                        slashes(child);
                    } else {
                        walk(child);
                    }
                }
            }
            serde_json::Value::Array(a) => a.iter_mut().for_each(walk),
            _ => {}
        }
    }
    // Through JSON on every platform, so the document is built the same way everywhere.
    let Ok(mut v) = serde_json::to_value(&doc) else {
        return doc;
    };
    walk(&mut v);
    serde_json::from_value(v).unwrap_or(doc)
}

/// Adds the 401/403 every authenticated operation can return, and a description to every
/// response that lacks one (OpenAPI requires it).
fn document_responses(doc: &mut utoipa::openapi::OpenApi) {
    use utoipa::openapi::{ContentBuilder, Ref, RefOr, ResponseBuilder};
    let error = |text: &str| {
        RefOr::T(
            ResponseBuilder::new()
                .description(text)
                .content(
                    "application/json",
                    ContentBuilder::new()
                        .schema(Some(Ref::from_schema_name("ErrorBody")))
                        .build(),
                )
                .build(),
        )
    };
    for item in doc.paths.paths.values_mut() {
        for op in [
            &mut item.get,
            &mut item.post,
            &mut item.put,
            &mut item.patch,
            &mut item.delete,
        ]
        .into_iter()
        .flatten()
        {
            let open = op
                .security
                .as_ref()
                .is_some_and(|s| s.iter().all(|r| *r == Default::default()));
            let responses = &mut op.responses.responses;
            if !open {
                responses
                    .entry("401".to_owned())
                    .or_insert_with(|| error("Missing or wrong credentials."));
                responses
                    .entry("403".to_owned())
                    .or_insert_with(|| error("Client outside the allowed network exposure."));
            }
            for (code, resp) in responses.iter_mut() {
                if let RefOr::T(r) = resp
                    && r.description.is_empty()
                {
                    r.description = match code.as_str() {
                        "200" => "OK.",
                        "201" => "Created.",
                        "204" => "Done.",
                        "400" => "Invalid request.",
                        "401" => "Missing or wrong credentials.",
                        "404" => "Not found.",
                        "409" => "Conflict.",
                        "422" => "Not acceptable.",
                        _ => "Response.",
                    }
                    .to_owned();
                }
            }
        }
    }
}

/// The native API router, mounted at [`PREFIX`].
pub(super) fn router(state: Shared) -> axum::Router<Shared> {
    let authed = authed_routes().layer(middleware::from_fn_with_state(state, require_auth));
    let (router, _) = OpenApiRouter::new()
        .nest(PREFIX, open_routes().merge(authed))
        .split_for_parts();
    // Unknown paths under the prefix answer in the API's error shape, not the UI's.
    router.route(
        &format!("{PREFIX}/{{*rest}}"),
        axum::routing::any(|| async { RestError::not_found("route") }),
    )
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

/// Everything the dashboard shows, except the speed history.
#[utoipa::path(get, path = "/overview", tag = "dashboard",
    responses((status = 200, body = Overview)))]
async fn overview(State(st): State<Shared>) -> Json<Overview> {
    Json(st.backend.dashboard_overview().await)
}

/// Per-server throughput of the last ten minutes.
#[utoipa::path(get, path = "/speed", tag = "dashboard",
    responses((status = 200, body = SpeedHistory)))]
async fn speed(State(st): State<Shared>) -> Json<SpeedHistory> {
    Json(st.backend.dashboard_speed().await)
}

/// Article map of a queued job.
#[utoipa::path(get, path = "/{id}/articles", tag = "queue",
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
