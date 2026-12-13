//! The axum application: `/api`, the embedded UI, login/logout, and the security layers.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Instant;

use axum::Router;
use axum::body::Body;
use axum::extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Multipart, Request, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};

use crate::auth;
use crate::auth::{
    Client, LocalNets, LoginLimiter, SessionStore, check_access, credential_fingerprint, ct_eq,
    hmac_sha256_hex, host_allowed, msg, random_key, resolve_client,
};
use crate::backend::Backend;
use crate::modes::{self, CONFIG_LOCKED, Reply};
use crate::params::{Params, Upload, UploadContent};

/// Largest accepted request body (NZB archives).
pub(crate) const MAX_BODY: usize = 256 * 1024 * 1024;
const COOKIE: &str = "sabnzbd_user";
const CSRF_HEADER: &str = "x-sabnzbd-csrf";

/// Shared state of the HTTP application.
pub(crate) struct ApiState {
    pub(crate) backend: Arc<dyn Backend>,
    pub(crate) sessions: SessionStore,
    pub(crate) limiter: LoginLimiter,
    /// Cancelled when the server stops, so open event streams end and shutdown isn't held up.
    pub(crate) stop: CancellationToken,
    /// Live updates for `GET /api/v1/events`.
    pub(crate) live: rest::LiveHub,
    csrf_key: [u8; 32],
}

type Shared = Arc<ApiState>;

use tokio_util::sync::CancellationToken;

mod rest;
mod ui;

pub use rest::{ErrorBody, ErrorDetail, openapi};

/// Builds the router for `backend`. Serve it with
/// `into_make_service_with_connect_info::<SocketAddr>()` (see [`serve`]) so the peer address
/// is known; without it every request counts as coming from loopback.
pub fn router(backend: Arc<dyn Backend>) -> Router {
    router_with_stop(backend, CancellationToken::new())
}

/// Like [`router`]; cancelling `stop` ends long-lived responses (the event stream) so a
/// graceful shutdown doesn't wait on them.
pub fn router_with_stop(backend: Arc<dyn Backend>, stop: CancellationToken) -> Router {
    let state: Shared = Arc::new(ApiState {
        backend,
        sessions: SessionStore::default(),
        limiter: LoginLimiter::default(),
        stop,
        live: rest::LiveHub::default(),
        csrf_key: rand::random(),
    });
    let base = normalize_base(&state.backend.config().get().misc.url_base);
    let inner = Router::new()
        .route("/api", get(api_handler).post(api_handler))
        .route("/login", get(login_page).post(login_post))
        .route("/logout", post(logout))
        .route("/robots.txt", get(robots))
        .merge(rest::router(state.clone()))
        .fallback(ui_handler)
        .with_state(state.clone());
    let app = if base.is_empty() {
        inner
    } else {
        // Served under url_base and also at the root.
        let nested = inner.clone();
        let redirect_base = format!("{base}/");
        Router::new()
            .route(
                &base,
                get(move || {
                    let to = redirect_base.clone();
                    async move { redirect(&to) }
                }),
            )
            .nest(&base, nested)
            .merge(inner)
    };
    app.layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn_with_state(state, global_layer))
}

/// Serves `backend` on `listener` until `shutdown` completes.
///
/// # Errors
/// Propagates the server's IO error.
pub async fn serve(
    listener: tokio::net::TcpListener,
    backend: Arc<dyn Backend>,
    shutdown: impl std::future::Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let stop = CancellationToken::new();
    let app = router_with_stop(backend, stop.clone());
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(async move {
        shutdown.await;
        stop.cancel();
    })
    .await
}

fn normalize_base(b: &str) -> String {
    let t = b.trim().trim_matches('/');
    if t.is_empty() {
        String::new()
    } else {
        format!("/{t}")
    }
}

// ---- request context ----------------------------------------------------------------------

struct Ctx {
    cfg: Arc<fenzbd_config::Config>,
    client: Client,
    ip_text: String,
    nets: LocalNets,
    /// The TCP peer is a trusted proxy (loopback or local) and `verify_xff_header` is on.
    proxy_trusted: bool,
}

impl Ctx {
    fn new(st: &ApiState, headers: &HeaderMap, peer: IpAddr) -> Self {
        let cfg = st.backend.config().get();
        let nets = LocalNets::parse(&cfg.misc.local_ranges);
        let xff = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok());
        let client = resolve_client(
            peer,
            xff,
            headers.contains_key(header::FORWARDED),
            cfg.misc.verify_xff_header,
            &nets,
        );
        let ip_text = match &client {
            Client::Known(ip) => ip.to_string(),
            Client::Unresolved(_) => peer.to_string(),
        };
        let proxy_trusted =
            cfg.misc.verify_xff_header && (auth::is_loopback(peer) || nets.is_local(peer));
        Self {
            cfg,
            client,
            ip_text,
            nets,
            proxy_trusted,
        }
    }

    fn api_warnings(&self) -> bool {
        self.cfg.misc.api_warnings
    }

    fn login_configured(&self) -> bool {
        !self.cfg.misc.username.is_empty() && !self.cfg.misc.password.is_empty()
    }

    /// `login_bypassed`: nothing configured, or exposure 5 and the client is local.
    fn login_bypassed(&self) -> bool {
        !self.login_configured()
            || (self.cfg.misc.inet_exposure == 5
                && check_access(6, 0, &self.client, &self.nets).is_ok())
    }

    fn fingerprint(&self) -> String {
        credential_fingerprint(&self.cfg.misc.username, self.cfg.misc.password.expose())
    }

    fn access(&self, level: u8) -> Result<(), String> {
        check_access(level, self.cfg.misc.inet_exposure, &self.client, &self.nets)
    }

    /// Whether the original request was HTTPS: `X-Forwarded-Proto` counts only from a trusted
    /// proxy.
    fn https(&self, headers: &HeaderMap) -> bool {
        self.proxy_trusted
            && headers
                .get("x-forwarded-proto")
                .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"https"))
    }
}

/// The TCP peer address. A request without `ConnectInfo` (the router was not served with
/// `into_make_service_with_connect_info`) fails closed: the peer is treated as an external
/// address, so only calls within `inet_exposure` succeed.
fn peer_ip(req: &Request) -> IpAddr {
    req.extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or_else(
            || {
                tracing::error!("request without peer address; treating the client as external");
                IpAddr::V4(Ipv4Addr::UNSPECIFIED)
            },
            |c| c.0.ip(),
        )
}

fn cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|kv| kv.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| v.to_owned())
}

fn session_ok(st: &ApiState, ctx: &Ctx, headers: &HeaderMap) -> bool {
    cookie(headers, COOKIE).is_some_and(|t| {
        st.sessions
            .validate(&t, &ctx.fingerprint(), &ctx.ip_text, st.backend.now())
    })
}

fn csrf_token(st: &ApiState, identity: &str) -> String {
    hmac_sha256_hex(&st.csrf_key, identity.as_bytes())
}

fn deny(status: StatusCode, message: &str, ctx_warnings: bool) -> Response {
    let body = if ctx_warnings {
        message.to_owned()
    } else {
        String::new()
    };
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        body,
    )
        .into_response()
}

fn redirect(to: &str) -> Response {
    Response::builder()
        .status(StatusCode::FOUND)
        .header(header::LOCATION, to)
        .body(Body::empty())
        .unwrap_or_default()
}

// ---- global layer: host check, frame options, CSP -----------------------------------------------

async fn global_layer(State(st): State<Shared>, req: Request, next: Next) -> Response {
    let cfg = st.backend.config().get();
    let login = !cfg.misc.username.is_empty() && !cfg.misc.password.is_empty();
    // DNS-rebinding protection only matters for unauthenticated instances: when a username and
    // password are configured every UI page needs a login and the API needs a key, so a
    // rebinding page cannot reach anything useful (sabnzbd skips the check in that case too).
    if !login {
        let host = req
            .headers()
            .get(header::HOST)
            .and_then(|h| h.to_str().ok());
        if !host_allowed(host, &cfg.misc.host_whitelist) {
            tracing::warn!("Refused connection with hostname {host:?}; add it to host_whitelist");
            return deny(StatusCode::FORBIDDEN, msg::HOSTNAME, cfg.misc.api_warnings);
        }
    }
    let mut resp = next.run(req).await;
    if cfg.misc.x_frame_options {
        resp.headers_mut()
            .insert("x-frame-options", HeaderValue::from_static("SAMEORIGIN"));
    }
    resp
}

// ---- /api -----------------------------------------------------------------------------------

/// Largest body accepted before the caller has been authenticated.
const PRE_AUTH_LIMIT: usize = 1024 * 1024;
/// Uploads larger than this are spooled to a temporary file instead of held in memory.
const SPOOL_THRESHOLD: usize = 8 * 1024 * 1024;
/// Most multipart fields accepted in one request.
const MAX_FIELDS: usize = 64;
/// Largest non-file multipart field.
const MAX_TEXT_FIELD: usize = 64 * 1024;

fn reject(status: StatusCode, message: &'static str) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        message,
    )
        .into_response()
}

/// Reads one file field, spooling to disk above [`SPOOL_THRESHOLD`]. `total` counts every body
/// byte read so far and must stay within `limit`.
pub(crate) async fn read_file_field(
    mut field: axum::extract::multipart::Field<'_>,
    filename: String,
    total: &mut usize,
    limit: usize,
) -> Result<Upload, Response> {
    use tokio::io::AsyncWriteExt;
    let mut mem: Vec<u8> = Vec::new();
    let mut spool: Option<(tokio::fs::File, tempfile::TempPath)> = None;
    loop {
        let chunk = match field.chunk().await {
            Ok(Some(c)) => c,
            Ok(None) => break,
            Err(e) => return Err(e.into_response()),
        };
        *total += chunk.len();
        if *total > limit {
            return Err(reject(
                StatusCode::PAYLOAD_TOO_LARGE,
                "Request body too large",
            ));
        }
        if spool.is_none() && mem.len() + chunk.len() > SPOOL_THRESHOLD {
            let tmp = tempfile::NamedTempFile::new().map_err(|_| {
                reject(StatusCode::INTERNAL_SERVER_ERROR, "Cannot create temp file")
            })?;
            let (file, path) = tmp.into_parts();
            let mut file = tokio::fs::File::from_std(file);
            file.write_all(&mem)
                .await
                .map_err(|_| reject(StatusCode::INTERNAL_SERVER_ERROR, "Cannot write temp file"))?;
            mem = Vec::new();
            spool = Some((file, path));
        }
        match &mut spool {
            Some((file, _)) => file
                .write_all(&chunk)
                .await
                .map_err(|_| reject(StatusCode::INTERNAL_SERVER_ERROR, "Cannot write temp file"))?,
            None => mem.extend_from_slice(&chunk),
        }
    }
    Ok(match spool {
        Some((mut file, path)) => {
            file.flush()
                .await
                .map_err(|_| reject(StatusCode::INTERNAL_SERVER_ERROR, "Cannot write temp file"))?;
            Upload {
                filename,
                content: UploadContent::Spooled(Arc::new(path)),
            }
        }
        None => Upload::memory(filename, bytes::Bytes::from(mem)),
    })
}

/// Reads the form body (urlencoded or multipart) of a POST. Truncated, malformed or over-limit
/// bodies are errors (4xx), never silently dropped.
async fn read_body_params(req: Request, limit: usize) -> Result<Params, Response> {
    if req.method() != Method::POST {
        return Ok(Params::new());
    }
    let ct = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ct.starts_with("application/x-www-form-urlencoded") {
        let bytes = axum::body::to_bytes(req.into_body(), limit.min(PRE_AUTH_LIMIT))
            .await
            .map_err(|_| reject(StatusCode::PAYLOAD_TOO_LARGE, "Request body too large"))?;
        Ok(Params::from_urlencoded(&String::from_utf8_lossy(&bytes)))
    } else if ct.starts_with("multipart/form-data") {
        let mut mp = Multipart::from_request(req, &())
            .await
            .map_err(IntoResponse::into_response)?;
        let mut body = Params::new();
        let (mut total, mut count) = (0usize, 0usize);
        loop {
            let field = match mp.next_field().await {
                Ok(Some(f)) => f,
                Ok(None) => break,
                Err(e) => return Err(e.into_response()),
            };
            count += 1;
            if count > MAX_FIELDS {
                return Err(reject(StatusCode::BAD_REQUEST, "Too many form fields"));
            }
            let name = field.name().unwrap_or("").to_owned();
            match field.file_name().map(str::to_owned) {
                Some(f) if !f.is_empty() => {
                    let up = read_file_field(field, f, &mut total, limit).await?;
                    body.add_file(name, up);
                }
                // A file input left empty: nothing to read.
                Some(_) => {}
                None => {
                    let mut field = field;
                    let mut text = Vec::new();
                    loop {
                        let chunk = match field.chunk().await {
                            Ok(Some(c)) => c,
                            Ok(None) => break,
                            Err(e) => return Err(e.into_response()),
                        };
                        total += chunk.len();
                        text.extend_from_slice(&chunk);
                        if text.len() > MAX_TEXT_FIELD || total > limit {
                            return Err(reject(
                                StatusCode::PAYLOAD_TOO_LARGE,
                                "Form field too large",
                            ));
                        }
                    }
                    body.add(name, String::from_utf8_lossy(&text).into_owned());
                }
            }
        }
        Ok(body)
    } else {
        Ok(Params::new())
    }
}

/// Uploads are the only calls allowed to send large bodies.
fn accepts_large_body(spec: modes::CallSpec) -> bool {
    matches!(spec.mode, "addfile" | "retry")
}

async fn api_handler(State(st): State<Shared>, req: Request) -> Response {
    let peer = peer_ip(&req);
    let headers = req.headers().clone();
    let ctx = Ctx::new(&st, &headers, peer);
    let query = Params::from_urlencoded(req.uri().query().unwrap_or(""));

    // Authenticate from the query string and cookie *before* buffering a large body: only a
    // caller that already proved itself may send an upload bigger than PRE_AUTH_LIMIT. Clients
    // that put mode/apikey in the body get the small limit.
    let pre_spec = modes::resolve(
        query.get("mode").unwrap_or(""),
        query.get("name").unwrap_or(""),
    );
    let pre_authed = query.get("mode").is_some()
        && ctx.access(pre_spec.level).is_ok()
        && (matches!(query.get("mode"), Some("version" | "auth"))
            || check_key(&st, &ctx, &headers, &query, pre_spec.level, true).is_ok());
    let limit = if pre_authed && accepts_large_body(pre_spec) {
        MAX_BODY
    } else {
        PRE_AUTH_LIMIT
    };
    let body = match read_body_params(req, limit).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let params = query.merged_with(body);

    let mode = params.get("mode").unwrap_or("").to_owned();
    let name = params.get("name").unwrap_or("").to_owned();
    let spec = modes::resolve(&mode, &name);

    // 1. access level
    if let Err(m) = ctx.access(spec.level) {
        return deny(StatusCode::FORBIDDEN, &m, ctx.api_warnings());
    }
    // 2..6. key check
    if !matches!(mode.as_str(), "version" | "auth")
        && let Err(r) = check_key(&st, &ctx, &headers, &params, spec.level, false)
    {
        return r;
    }
    if spec.config_locked && ctx.cfg.misc.config_lock {
        return render_reply(&params, &Reply::Err(CONFIG_LOCKED.to_owned()));
    }
    let reply = modes::dispatch(&st, spec, &params).await;
    render_reply(&params, &reply)
}

#[allow(clippy::result_large_err)]
fn check_key(
    st: &ApiState,
    ctx: &Ctx,
    headers: &HeaderMap,
    params: &Params,
    level: u8,
    quiet: bool,
) -> Result<(), Response> {
    let csrf_hdr = headers.get(CSRF_HEADER).and_then(|v| v.to_str().ok());
    // 3. session cookie (or bypassed login) plus matching CSRF header
    let have_cookie = cookie(headers, COOKIE);
    let session = session_ok(st, ctx, headers);
    if let Some(h) = csrf_hdr {
        let identity = if session {
            have_cookie.clone()
        } else if ctx.login_bypassed() {
            Some("anonymous".to_owned())
        } else {
            None
        };
        if let Some(id) = identity
            && ct_eq(h, &csrf_token(st, &id))
        {
            return Ok(());
        }
    }
    let warn = ctx.api_warnings();
    let (api_key, nzb_key) = (&ctx.cfg.misc.api_key, &ctx.cfg.misc.nzb_key);
    // 4. api key
    // `X-Api-Key` is a fenzbd addition (sabnzbd reads only the parameter): it keeps the key
    // out of URLs and request logs.
    let header_key = headers.get("x-api-key").and_then(|v| v.to_str().ok());
    if let Some(key) = params.get("apikey").or(header_key) {
        let nz_ok = level == 1 && ct_eq(key, nzb_key.expose()) && !nzb_key.is_empty();
        if nz_ok || (ct_eq(key, api_key.expose()) && !api_key.is_empty()) {
            return Ok(());
        }
        if !quiet {
            tracing::warn!(
                "API Key Incorrect, Use the api key from Config->General in your 3rd party program: {}",
                ctx.ip_text
            );
        }
        return Err(deny(StatusCode::FORBIDDEN, msg::KEY_INCORRECT, warn));
    }
    // 5. stale session / token
    if csrf_hdr.is_some() || have_cookie.is_some() {
        return Err(if session || ctx.login_bypassed() {
            deny(StatusCode::FORBIDDEN, msg::SESSION_INVALID, warn)
        } else {
            deny(StatusCode::UNAUTHORIZED, msg::SESSION_EXPIRED, warn)
        });
    }
    if !quiet {
        tracing::warn!(
            "API Key missing, please enter the api key from Config->General into your 3rd party program: {}",
            ctx.ip_text
        );
    }
    Err(deny(StatusCode::FORBIDDEN, msg::KEY_REQUIRED, warn))
}

/// Headers every `/api` report carries (CORS is open; responses are never cached).
fn api_headers(resp: &mut Response) {
    let h = resp.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    h.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
}

fn render_reply(params: &Params, reply: &Reply) -> Response {
    let mut resp = match reply {
        Reply::Plain(t) => (
            [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
            t.clone(),
        )
            .into_response(),
        Reply::Download(bytes) => (
            [
                (header::CONTENT_TYPE, "application/x-download;charset=utf-8"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment;filename=\"sabnzbd.log\"",
                ),
            ],
            bytes.clone(),
        )
            .into_response(),
        other => {
            let (ct, body) = modes::render(other, params.wants_xml());
            ([(header::CONTENT_TYPE, ct)], body).into_response()
        }
    };
    api_headers(&mut resp);
    resp
}

// ---- UI: login, logout, static files ---------------------------------------------------------------

const LOGIN_HTML: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Login</title>\
<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"></head><body>\
<form method=\"post\" action=\"login\"><h1>fenzbd</h1>{{MESSAGE}}\
<p><input name=\"username\" placeholder=\"Username\" autofocus></p>\
<p><input name=\"password\" type=\"password\" placeholder=\"Password\"></p>\
<p><label><input type=\"checkbox\" name=\"remember_me\" value=\"1\"> Remember me</label></p>\
<p><button type=\"submit\">Log in</button></p></form></body></html>";

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn page(status: StatusCode, body: String) -> Response {
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
            (header::CONTENT_SECURITY_POLICY, CSP),
        ],
        body,
    )
        .into_response()
}

use ui::CSP;

async fn login_page(State(st): State<Shared>, req: Request) -> Response {
    let ctx = Ctx::new(&st, req.headers(), peer_ip(&req));
    if let Err(m) = ctx.access(4) {
        return deny(StatusCode::FORBIDDEN, &m, ctx.api_warnings());
    }
    login_form(&st, StatusCode::OK, "")
}

/// The login form: the SPA's own `/login` route when the UI is built, else a bare HTML form.
fn login_form(st: &ApiState, status: StatusCode, message: &str) -> Response {
    if ui::has_login_page() {
        let base = normalize_base(&st.backend.config().get().misc.url_base);
        return ui::shell_page(
            status,
            &ui::ShellVars {
                apikey: "",
                csrf: "",
                base: &base,
                login: true,
                message,
            },
        );
    }
    let message = if message.is_empty() {
        String::new()
    } else {
        format!("<p>{}</p>", html_escape(message))
    };
    page(status, LOGIN_HTML.replace("{{MESSAGE}}", &message))
}

async fn login_post(State(st): State<Shared>, req: Request) -> Response {
    let peer = peer_ip(&req);
    let headers = req.headers().clone();
    let ctx = Ctx::new(&st, &headers, peer);
    if let Err(m) = ctx.access(4) {
        return deny(StatusCode::FORBIDDEN, &m, ctx.api_warnings());
    }
    let Ok(bytes) = axum::body::to_bytes(req.into_body(), 64 * 1024).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let form = Params::from_urlencoded(&String::from_utf8_lossy(&bytes));
    let now = Instant::now();
    if let Some(wait) = st.limiter.locked_for(&ctx.ip_text, now) {
        let mut r = deny(StatusCode::TOO_MANY_REQUESTS, msg::TOO_MANY_LOGINS, true);
        if let Ok(v) = HeaderValue::from_str(&wait.to_string()) {
            r.headers_mut().insert(header::RETRY_AFTER, v);
        }
        return r;
    }
    let user = form.get("username").unwrap_or("").trim();
    let pass = form.get("password").unwrap_or("");
    // Evaluate both comparisons so timing does not reveal which one failed.
    let u_ok = ct_eq(user, &ctx.cfg.misc.username);
    let p_ok = ct_eq(pass, ctx.cfg.misc.password.expose());
    if !(ctx.login_configured() && u_ok && p_ok) {
        st.limiter.record_failure(&ctx.ip_text, now);
        tracing::warn!("Authentication failed from {}", ctx.ip_text);
        return login_form(&st, StatusCode::UNAUTHORIZED, msg::LOGIN_FAILED);
    }
    st.limiter.clear(&ctx.ip_text);
    let ua = headers
        .get(header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let token = st
        .sessions
        .create(&ctx.ip_text, ua, &ctx.fingerprint(), st.backend.now());
    st.backend.login_notice(&ctx.ip_text).await;
    let mut cookie = format!("{COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/");
    if form.flag("remember_me") {
        cookie.push_str("; Max-Age=7776000");
    }
    if ctx.https(&headers) {
        cookie.push_str("; Secure");
    }
    let mut r = redirect("./");
    r.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    r
}

async fn logout(State(st): State<Shared>, req: Request) -> Response {
    let ctx = Ctx::new(&st, req.headers(), peer_ip(&req));
    let tok = cookie(req.headers(), COOKIE);
    if let Some(t) = &tok {
        let supplied = req
            .headers()
            .get(CSRF_HEADER)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if !ct_eq(supplied, &csrf_token(&st, t)) {
            return deny(
                StatusCode::FORBIDDEN,
                msg::SESSION_INVALID,
                ctx.api_warnings(),
            );
        }
        st.sessions.remove_token(t);
    }
    let mut r = redirect("login");
    r.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_static("sabnzbd_user=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0"),
    );
    r
}

async fn robots() -> Response {
    (
        [(header::CONTENT_TYPE, "text/plain")],
        "User-agent: *\nDisallow: /\n",
    )
        .into_response()
}

async fn ui_handler(State(st): State<Shared>, req: Request) -> Response {
    let ctx = Ctx::new(&st, req.headers(), peer_ip(&req));
    if let Err(m) = ctx.access(4) {
        return deny(StatusCode::FORBIDDEN, &m, ctx.api_warnings());
    }
    if req.method() != Method::GET && req.method() != Method::HEAD {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    let base = normalize_base(&st.backend.config().get().misc.url_base);
    let mut path = req.uri().path().to_owned();
    if !base.is_empty() && (path == base || path.starts_with(&format!("{base}/"))) {
        path = path[base.len()..].to_owned();
    }
    let rel = path.trim_start_matches('/');
    if rel.split('/').any(|c| c == "..") {
        return StatusCode::NOT_FOUND.into_response();
    }
    // Hashed build assets are public (the login page needs them) and carry no secrets.
    if rel.starts_with("assets/") {
        return ui::asset(rel).unwrap_or_else(|| StatusCode::NOT_FOUND.into_response());
    }
    // Other server namespaces never fall back to the SPA shell.
    if ui::is_server_namespace(rel) {
        return StatusCode::NOT_FOUND.into_response();
    }
    // Everything except the login page needs a session when login is configured.
    if !ctx.login_bypassed() && !session_ok(&st, &ctx, req.headers()) {
        return redirect(&format!("{base}/login"));
    }
    if ui::is_client_route(rel) {
        // CSRF token for this session (or the anonymous identity when login is bypassed).
        let identity = if session_ok(&st, &ctx, req.headers()) {
            cookie(req.headers(), COOKIE).unwrap_or_default()
        } else {
            "anonymous".to_owned()
        };
        return ui::shell_page(
            StatusCode::OK,
            &ui::ShellVars {
                apikey: ctx.cfg.misc.api_key.expose(),
                csrf: &csrf_token(&st, &identity),
                base: &base,
                login: ctx.login_configured(),
                message: "",
            },
        );
    }
    ui::asset(rel).unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
}

/// Generates a fresh 32-hex-character key (exposed for the binary's first-run setup).
pub fn new_api_key() -> String {
    random_key()
}
