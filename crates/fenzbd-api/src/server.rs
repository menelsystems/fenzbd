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
use rust_embed::RustEmbed;

use crate::auth::{
    Client, LocalNets, LoginLimiter, SessionStore, check_access, credential_fingerprint, ct_eq,
    hmac_sha256_hex, host_allowed, msg, random_key, resolve_client,
};
use crate::backend::Backend;
use crate::modes::{self, CONFIG_LOCKED, Reply};
use crate::params::{Params, Upload};

/// Largest accepted request body (NZB archives).
const MAX_BODY: usize = 256 * 1024 * 1024;
const COOKIE: &str = "sabnzbd_user";
const CSRF_HEADER: &str = "x-sabnzbd-csrf";

#[derive(RustEmbed)]
#[folder = "ui/"]
#[exclude = "mock.js"]
struct UiAssets;

/// Shared state of the HTTP application.
pub(crate) struct ApiState {
    pub(crate) backend: Arc<dyn Backend>,
    pub(crate) sessions: SessionStore,
    pub(crate) limiter: LoginLimiter,
    csrf_key: [u8; 32],
}

type Shared = Arc<ApiState>;

/// Builds the router for `backend`. Serve it with
/// `into_make_service_with_connect_info::<SocketAddr>()` (see [`serve`]) so the peer address
/// is known; without it every request counts as coming from loopback.
pub fn router(backend: Arc<dyn Backend>) -> Router {
    let state: Shared = Arc::new(ApiState {
        backend,
        sessions: SessionStore::default(),
        limiter: LoginLimiter::default(),
        csrf_key: rand::random(),
    });
    let base = normalize_base(&state.backend.config().get().misc.url_base);
    let inner = Router::new()
        .route("/api", get(api_handler).post(api_handler))
        .route("/login", get(login_page).post(login_post))
        .route("/logout", post(logout))
        .route("/robots.txt", get(robots))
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
    axum::serve(
        listener,
        router(backend).into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown)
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
    client: Client,
    ip_text: String,
    nets: LocalNets,
    inet_exposure: i64,
    api_warnings: bool,
    username: String,
    password: String,
    api_key: String,
    nzb_key: String,
    config_lock: bool,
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
        Self {
            client,
            ip_text,
            nets,
            inet_exposure: cfg.misc.inet_exposure,
            api_warnings: cfg.misc.api_warnings,
            username: cfg.misc.username.clone(),
            password: cfg.misc.password.expose().to_owned(),
            api_key: cfg.misc.api_key.expose().to_owned(),
            nzb_key: cfg.misc.nzb_key.expose().to_owned(),
            config_lock: cfg.misc.config_lock,
        }
    }

    fn login_configured(&self) -> bool {
        !self.username.is_empty() && !self.password.is_empty()
    }

    /// `login_bypassed`: nothing configured, or exposure 5 and the client is local.
    fn login_bypassed(&self) -> bool {
        !self.login_configured()
            || (self.inet_exposure == 5 && check_access(6, 0, &self.client, &self.nets).is_ok())
    }

    fn fingerprint(&self) -> String {
        credential_fingerprint(&self.username, &self.password)
    }

    fn access(&self, level: u8) -> Result<(), String> {
        check_access(level, self.inet_exposure, &self.client, &self.nets)
    }
}

fn peer_ip(req: &Request) -> IpAddr {
    req.extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |c| c.0.ip())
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

async fn read_params(req: Request) -> Result<(Params, Option<Reply>), Response> {
    let query = Params::from_urlencoded(req.uri().query().unwrap_or(""));
    if req.method() != Method::POST {
        return Ok((query, None));
    }
    let ct = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ct.starts_with("application/x-www-form-urlencoded") {
        let bytes = axum::body::to_bytes(req.into_body(), MAX_BODY)
            .await
            .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE.into_response())?;
        let body = Params::from_urlencoded(&String::from_utf8_lossy(&bytes));
        Ok((query.merged_with(body), None))
    } else if ct.starts_with("multipart/form-data") {
        let mut mp = Multipart::from_request(req, &())
            .await
            .map_err(|e| e.into_response())?;
        let mut body = Params::new();
        while let Ok(Some(field)) = mp.next_field().await {
            let name = field.name().unwrap_or("").to_owned();
            let filename = field.file_name().map(str::to_owned);
            let Ok(data) = field.bytes().await else {
                continue;
            };
            match filename {
                Some(f) if !f.is_empty() => body.add_file(name, Upload { filename: f, data }),
                Some(_) => {}
                None => body.add(name, String::from_utf8_lossy(&data).into_owned()),
            }
        }
        Ok((query.merged_with(body), None))
    } else {
        Ok((query, None))
    }
}

async fn api_handler(State(st): State<Shared>, req: Request) -> Response {
    let peer = peer_ip(&req);
    let headers = req.headers().clone();
    let ctx = Ctx::new(&st, &headers, peer);
    let (params, _) = match read_params(req).await {
        Ok(p) => p,
        Err(r) => return r,
    };
    let mode = params.get("mode").unwrap_or("").to_owned();
    let name = params.get("name").unwrap_or("").to_owned();
    let spec = modes::resolve(&mode, &name);

    // 1. access level
    if let Err(m) = ctx.access(spec.level) {
        return deny(StatusCode::FORBIDDEN, &m, ctx.api_warnings);
    }
    // 2..6. key check
    if !matches!(mode.as_str(), "version" | "auth")
        && let Err(r) = check_key(&st, &ctx, &headers, &params, spec.level)
    {
        return r;
    }
    if spec.config_locked && ctx.config_lock {
        return render_reply(&st, &params, &Reply::Err(CONFIG_LOCKED.to_owned()));
    }
    let reply = modes::dispatch(&st, spec, &params).await;
    render_reply(&st, &params, &reply)
}

#[allow(clippy::result_large_err)]
fn check_key(
    st: &ApiState,
    ctx: &Ctx,
    headers: &HeaderMap,
    params: &Params,
    level: u8,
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
    // 4. api key
    if let Some(key) = params.get("apikey") {
        let nz_ok = level == 1 && ct_eq(key, &ctx.nzb_key) && !ctx.nzb_key.is_empty();
        if nz_ok || (ct_eq(key, &ctx.api_key) && !ctx.api_key.is_empty()) {
            return Ok(());
        }
        tracing::warn!(
            "API Key Incorrect, Use the api key from Config->General in your 3rd party program: {}",
            ctx.ip_text
        );
        return Err(deny(
            StatusCode::FORBIDDEN,
            msg::KEY_INCORRECT,
            ctx.api_warnings,
        ));
    }
    // 5. stale session / token
    if csrf_hdr.is_some() || have_cookie.is_some() {
        return Err(if session || ctx.login_bypassed() {
            deny(
                StatusCode::FORBIDDEN,
                msg::SESSION_INVALID,
                ctx.api_warnings,
            )
        } else {
            deny(
                StatusCode::UNAUTHORIZED,
                msg::SESSION_EXPIRED,
                ctx.api_warnings,
            )
        });
    }
    tracing::warn!(
        "API Key missing, please enter the api key from Config->General into your 3rd party program: {}",
        ctx.ip_text
    );
    Err(deny(
        StatusCode::FORBIDDEN,
        msg::KEY_REQUIRED,
        ctx.api_warnings,
    ))
}

fn render_reply(st: &ApiState, params: &Params, reply: &Reply) -> Response {
    let mut resp = match reply {
        Reply::Plain(t) => {
            return (
                [
                    (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                t.clone(),
            )
                .into_response();
        }
        Reply::Download(bytes) => {
            return (
                [
                    (header::CONTENT_TYPE, "application/x-download;charset=utf-8"),
                    (
                        header::CONTENT_DISPOSITION,
                        "attachment;filename=\"sabnzbd.log\"",
                    ),
                    (header::CACHE_CONTROL, "no-store"),
                ],
                bytes.clone(),
            )
                .into_response();
        }
        other => {
            let (ct, body) = modes::render(other, params.wants_xml());
            ([(header::CONTENT_TYPE, ct)], body).into_response()
        }
    };
    let _ = st;
    let h = resp.headers_mut();
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(header::PRAGMA, HeaderValue::from_static("no-cache"));
    h.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static("*"),
    );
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

/// Strict policy for the embedded UI (all assets are same-origin; the favicon is a data URI).
const CSP: &str = "default-src 'self'; img-src 'self' data:; frame-ancestors 'self'";

async fn login_page(State(st): State<Shared>, req: Request) -> Response {
    let ctx = Ctx::new(&st, req.headers(), peer_ip(&req));
    if let Err(m) = ctx.access(4) {
        return deny(StatusCode::FORBIDDEN, &m, ctx.api_warnings);
    }
    page(StatusCode::OK, LOGIN_HTML.replace("{{MESSAGE}}", ""))
}

async fn login_post(State(st): State<Shared>, req: Request) -> Response {
    let peer = peer_ip(&req);
    let headers = req.headers().clone();
    let ctx = Ctx::new(&st, &headers, peer);
    if let Err(m) = ctx.access(4) {
        return deny(StatusCode::FORBIDDEN, &m, ctx.api_warnings);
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
    let u_ok = ct_eq(user, &ctx.username);
    let p_ok = ct_eq(pass, &ctx.password);
    if !(ctx.login_configured() && u_ok && p_ok) {
        st.limiter.record_failure(&ctx.ip_text, now);
        tracing::warn!("Authentication failed from {}", ctx.ip_text);
        let body = LOGIN_HTML.replace(
            "{{MESSAGE}}",
            &format!("<p>{}</p>", html_escape(msg::LOGIN_FAILED)),
        );
        return page(StatusCode::UNAUTHORIZED, body);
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
    if headers
        .get("x-forwarded-proto")
        .is_some_and(|v| v == "https")
    {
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
                ctx.api_warnings,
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

const PLACEHOLDER: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>fenzbd</title></head>\
<body><h1>fenzbd</h1><p>The web UI is not installed in this build. The API is available at <code>api</code>.</p></body></html>";

async fn ui_handler(State(st): State<Shared>, req: Request) -> Response {
    let ctx = Ctx::new(&st, req.headers(), peer_ip(&req));
    if let Err(m) = ctx.access(4) {
        return deny(StatusCode::FORBIDDEN, &m, ctx.api_warnings);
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
    let rel = if rel.is_empty() { "index.html" } else { rel };
    if rel.split('/').any(|c| c == ".." || c.is_empty()) {
        return redirect("/");
    }
    // Everything except the login page needs a session when login is configured.
    if !ctx.login_bypassed() && !session_ok(&st, &ctx, req.headers()) {
        return redirect(&format!("{base}/login"));
    }
    if rel == "index.html" {
        let html = UiAssets::get("index.html").map_or_else(
            || PLACEHOLDER.to_owned(),
            |f| String::from_utf8_lossy(&f.data).into_owned(),
        );
        let key = html_escape(&ctx.api_key);
        return page(StatusCode::OK, html.replace("{{APIKEY}}", &key));
    }
    match UiAssets::get(rel) {
        Some(f) => {
            let mime = mime_guess::from_path(rel).first_or_octet_stream();
            let mime = if mime.type_() == "application" && mime.subtype() == "javascript" {
                "text/javascript".to_owned()
            } else {
                mime.to_string()
            };
            let ct = if mime.starts_with("text/") {
                format!("{mime}; charset=utf-8")
            } else {
                mime
            };
            (
                [
                    (header::CONTENT_TYPE, ct),
                    (header::CACHE_CONTROL, "no-cache".to_owned()),
                    (header::CONTENT_SECURITY_POLICY, CSP.to_owned()),
                ],
                f.data.into_owned(),
            )
                .into_response()
        }
        None => redirect(&format!("{base}/")),
    }
}

/// Generates a fresh 32-hex-character key (exposed for the binary's first-run setup).
pub fn new_api_key() -> String {
    random_key()
}
