//! Authentication, access-level, host-check, login and UI-serving tests.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::redundant_clone,
    clippy::needless_pass_by_value
)]

mod common;

use axum::http::StatusCode;
use common::{Harness, Req};
use serde_json::json;

fn get(h: &Harness, q: &str) -> Req {
    Req::get(format!("/api?{q}"))
        .header("host", "localhost")
        .peer("127.0.0.1")
        .header("x-test", &h.fake.api_key().len().to_string())
}

#[tokio::test]
async fn key_matrix() {
    let h = Harness::new();
    let (api, nzb) = (h.fake.api_key(), h.fake.nzb_key());
    // no key
    let r = h.send(get(&h, "mode=queue")).await;
    assert_eq!(
        (r.status, r.body.as_str()),
        (StatusCode::FORBIDDEN, "API Key Required")
    );
    assert!(r.header("content-type").starts_with("text/plain"));
    assert_eq!(r.header("access-control-allow-origin"), "");
    // wrong key
    let r = h.send(get(&h, "mode=queue&apikey=nope")).await;
    assert_eq!(
        (r.status, r.body.as_str()),
        (StatusCode::FORBIDDEN, "API Key Incorrect")
    );
    // api key everywhere
    for m in ["queue", "get_config", "addurl&name=http://x/y", "history"] {
        let r = h.send(get(&h, &format!("mode={m}&apikey={api}"))).await;
        assert_eq!(r.status, StatusCode::OK, "{m}");
    }
    // nzb key only for level-1 calls
    let r = h.send(get(&h, &format!("mode=queue&apikey={nzb}"))).await;
    assert_eq!(
        (r.status, r.body.as_str()),
        (StatusCode::FORBIDDEN, "API Key Incorrect")
    );
    let r = h
        .send(get(
            &h,
            &format!("mode=addurl&name=http://x/y&apikey={nzb}"),
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["status"], true);
    let r = h
        .send(get(
            &h,
            &format!("mode=addlocalfile&name=/nope.nzb&apikey={nzb}"),
        ))
        .await;
    assert_eq!(r.json()["error"], "file does not exist");
    // version and auth need no key
    let r = h.send(get(&h, "mode=version")).await;
    assert_eq!(r.json(), json!({"version": "4.5.0"}));
    let r = h.send(get(&h, "mode=auth")).await;
    assert_eq!(r.json(), json!({"auth": "apikey"}));
    let r = h.send(get(&h, &format!("mode=auth&key={nzb}"))).await;
    assert_eq!(r.json(), json!({"auth": "nzbkey"}));
    let r = h.send(get(&h, &format!("mode=auth&key={api}"))).await;
    assert_eq!(r.json(), json!({"auth": "apikey"}));
    let r = h.send(get(&h, "mode=auth&key=zzz")).await;
    assert_eq!(r.json(), json!({"auth": "badkey"}));
    // unknown mode needs a key too and then reports not implemented
    let r = h.send(get(&h, "mode=bogus")).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = h.send(get(&h, &format!("mode=bogus&apikey={api}"))).await;
    assert_eq!(
        r.json(),
        json!({"status": false, "error": "not implemented"})
    );
    // xml output of an error
    let r = h.api("mode=queue&name=delete&output=xml").await;
    assert!(r.body.contains("<error>expects one parameter</error>"));
}

#[tokio::test]
async fn empty_denial_bodies_without_api_warnings() {
    let h = Harness::with(|f| f.configure(|c| c.misc.api_warnings = false));
    let r = h.send(get(&h, "mode=queue")).await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::FORBIDDEN, ""));
    let r = h.send(get(&h, "mode=queue&apikey=bad")).await;
    assert_eq!((r.status, r.body.as_str()), (StatusCode::FORBIDDEN, ""));
}

#[tokio::test]
async fn inet_exposure_levels() {
    let h = Harness::new();
    let ext = |h: &Harness, q: &str| {
        Req::get(format!("/api?{q}&apikey={}", h.fake.api_key()))
            .header("host", "example.com")
            .peer("8.8.8.8")
    };
    // exposure 0 (default): external clients are refused
    let r = h.send(ext(&h, "mode=queue")).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // host check also applies (no login configured): add the host to the whitelist
    h.fake
        .configure(|c| c.misc.host_whitelist = vec!["example.com".into()]);
    let r = h.send(ext(&h, "mode=queue")).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(
        r.body,
        "External internet access denied - https://sabnzbd.org/access-denied"
    );
    // level 1 lets nzb-adding calls and version through, nothing else
    h.fake.configure(|c| c.misc.inet_exposure = 1);
    assert_eq!(h.send(ext(&h, "mode=version")).await.status, StatusCode::OK);
    assert_eq!(
        h.send(ext(&h, "mode=addurl&name=http://x/y")).await.status,
        StatusCode::OK
    );
    assert_eq!(
        h.send(ext(&h, "mode=queue")).await.status,
        StatusCode::FORBIDDEN
    );
    h.fake.configure(|c| c.misc.inet_exposure = 2);
    assert_eq!(h.send(ext(&h, "mode=queue")).await.status, StatusCode::OK);
    assert_eq!(
        h.send(ext(&h, "mode=get_config")).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        h.send(ext(&h, "mode=shutdown")).await.status,
        StatusCode::FORBIDDEN
    );
    h.fake.configure(|c| c.misc.inet_exposure = 3);
    assert_eq!(
        h.send(ext(&h, "mode=get_config")).await.status,
        StatusCode::OK
    );
    // unknown modes are level 4
    assert_eq!(
        h.send(ext(&h, "mode=bogus")).await.status,
        StatusCode::FORBIDDEN
    );
    h.fake.configure(|c| c.misc.inet_exposure = 4);
    assert_eq!(h.send(ext(&h, "mode=bogus")).await.status, StatusCode::OK);
    // the key is still required externally
    let r = h
        .send(
            Req::get("/api?mode=queue")
                .header("host", "example.com")
                .peer("8.8.8.8"),
        )
        .await;
    assert_eq!(r.body, "API Key Required");
}

#[tokio::test]
async fn local_ranges_and_lan() {
    let h = Harness::new();
    let from = |h: &Harness, peer: &str| {
        Req::get(format!("/api?mode=queue&apikey={}", h.fake.api_key())).peer(peer)
    };
    // LAN is local by default
    assert_eq!(
        h.send(from(&h, "192.168.1.20")).await.status,
        StatusCode::OK
    );
    assert_eq!(
        h.send(from(&h, "8.8.8.8")).await.status,
        StatusCode::FORBIDDEN
    );
    // explicit local_ranges replace the LAN default (loopback always stays local)
    h.fake
        .configure(|c| c.misc.local_ranges = vec!["8.8.8.0/24".into()]);
    assert_eq!(h.send(from(&h, "8.8.8.8")).await.status, StatusCode::OK);
    assert_eq!(
        h.send(from(&h, "192.168.1.20")).await.status,
        StatusCode::FORBIDDEN
    );
    assert_eq!(h.send(from(&h, "127.0.0.1")).await.status, StatusCode::OK);
}

#[tokio::test]
async fn forwarded_for() {
    let h = Harness::new();
    let q = |h: &Harness| format!("/api?mode=queue&apikey={}", h.fake.api_key());
    // loopback proxy forwarding an external client: treated as external
    let r = h
        .send(Req::get(q(&h)).header("x-forwarded-for", "8.8.8.8"))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // ... and as local when the forwarded client is on the LAN
    let r = h
        .send(Req::get(q(&h)).header("x-forwarded-for", "192.168.0.7"))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    // an untrusted peer cannot claim to be local
    let r = h
        .send(
            Req::get(q(&h))
                .peer("8.8.8.8")
                .header("x-forwarded-for", "127.0.0.1"),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(r.body.contains("X-Forwarded-For"));
    // RFC 7239 Forwarded is not supported
    let r = h
        .send(Req::get(q(&h)).header("forwarded", "for=1.2.3.4"))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn host_whitelist() {
    let h = Harness::new();
    let q = |host: &str| {
        Req::get(format!("/api?mode=queue&apikey={}", h.fake.api_key())).header("host", host)
    };
    for ok in [
        "localhost",
        "localhost:8080",
        "192.168.1.5:8080",
        "[::1]:8080",
        "box.local",
    ] {
        assert_eq!(h.send(q(ok)).await.status, StatusCode::OK, "{ok}");
    }
    let r = h.send(q("evil.example.org")).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(
        r.body,
        "Access denied - Hostname verification failed: https://sabnzbd.org/hostname-check"
    );
    h.fake
        .configure(|c| c.misc.host_whitelist = vec!["evil.example.org".into()]);
    assert_eq!(
        h.send(q("Evil.Example.org:80")).await.status,
        StatusCode::OK
    );
    // missing Host header
    let mut r = Req::get("/api?mode=version");
    r.headers.clear();
    assert_eq!(h.send(r).await.status, StatusCode::FORBIDDEN);
    // host check is skipped when login is configured
    h.fake.configure(|c| {
        c.misc.username = "u".into();
        c.misc.password = "p".into();
    });
    assert_eq!(
        h.send(q("anything.example.org")).await.status,
        StatusCode::OK
    );
}

#[tokio::test]
async fn config_lock() {
    let h = Harness::with(|f| f.configure(|c| c.misc.config_lock = true));
    for q in [
        "mode=set_config&section=misc&keyword=language&value=nl",
        "mode=set_config_default&keyword=language",
        "mode=del_config&section=categories&keyword=x",
        "mode=config&name=speedlimit&value=50",
        "mode=config",
    ] {
        let r = h.api(q).await;
        assert_eq!(
            r.json(),
            json!({"status": false, "error": "Configuration locked"}),
            "{q}"
        );
    }
    // non-config calls still work
    assert_eq!(h.api("mode=queue").await.status, StatusCode::OK);
}

#[tokio::test]
async fn url_base_and_headers() {
    let h = Harness::with(|f| f.configure(|c| c.misc.url_base = "/sabnzbd".into()));
    let key = h.fake.api_key();
    let r = h
        .send(Req::get(format!("/sabnzbd/api?mode=version&apikey={key}")))
        .await;
    assert_eq!(r.json(), json!({"version": "4.5.0"}));
    let r = h
        .send(Req::get(format!("/api?mode=version&apikey={key}")))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.header("x-frame-options"), "SAMEORIGIN");
    let r = h.send(Req::get("/sabnzbd")).await;
    assert_eq!(r.status, StatusCode::FOUND);
    assert_eq!(r.header("location"), "/sabnzbd/");
    let r = h.send(Req::get("/sabnzbd/")).await;
    assert!(r.body.contains(&key), "index served under url_base");
    assert!(r.body.contains("content=\"/sabnzbd\""), "url_base injected");
    assert!(
        !r.body.contains("\"/assets/"),
        "asset URLs moved under url_base"
    );
    let r = h.send(Req::get("/sabnzbd/queue")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains(&key), "client route under url_base");
    let r = h.send(Req::get("/robots.txt")).await;
    assert_eq!(r.body, "User-agent: *\nDisallow: /\n");
}

fn login_form(user: &str, pass: &str, remember: bool) -> Req {
    let r = if remember { "&remember_me=1" } else { "" };
    Req::post_form("/login", &format!("username={user}&password={pass}{r}"))
}

#[tokio::test]
async fn login_session_and_ui() {
    let h = Harness::with(|f| {
        f.configure(|c| {
            c.misc.username = "alice".into();
            c.misc.password = "s3cret".into();
        });
    });
    let key = h.fake.api_key();
    // the UI requires a session
    let r = h.send(Req::get("/")).await;
    assert_eq!(
        (r.status, r.header("location")),
        (StatusCode::FOUND, "/login")
    );
    assert!(!r.body.contains(&key));
    // login page is available
    let r = h.send(Req::get("/login")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.header("content-type").starts_with("text/html"));
    // the SPA renders its own form; the login shell never carries the api key
    assert!(r.body.contains("<form") || r.body.contains("name=\"fenzbd-login\" content=\"1\""));
    assert!(!r.body.contains(&key));
    // wrong credentials
    let r = h.send(login_form("alice", "wrong", false)).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert!(
        r.body
            .contains("Authentication failed, check username/password.")
    );
    assert_eq!(r.header("set-cookie"), "");
    // success
    let r = h.send(login_form("alice", "s3cret", true)).await;
    assert_eq!(r.status, StatusCode::FOUND);
    let set = r.header("set-cookie").to_owned();
    assert!(set.starts_with("sabnzbd_user="), "{set}");
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict") && set.contains("Path=/"));
    assert!(set.contains("Max-Age=7776000"));
    assert!(!set.contains("Secure"));
    let cookie = set.split(';').next().unwrap().to_owned();
    // with the cookie the UI is served with the api key injected (escaped) and a strict CSP
    let r = h.send(Req::get("/").header("cookie", &cookie)).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(
        r.body
            .contains(&format!("<meta name=\"fenzbd-apikey\" content=\"{key}\""))
    );
    assert!(!r.body.contains("{{APIKEY}}"));
    assert!(
        r.header("content-security-policy")
            .starts_with("default-src 'self'")
    );
    assert!(r.header("content-type").starts_with("text/html"));
    assert!(!r.body.contains("{{CSRF}}") && !r.body.contains("{{URLBASE}}"));
    // every inline script of the shell is allowed by hash, nothing else
    let csp = r.header("content-security-policy").to_owned();
    assert!(!csp.contains("unsafe-inline"), "{csp}");
    assert_eq!(
        csp.matches("'sha256-").count(),
        r.body.matches("<script>").count() + r.body.matches("<script data-").count(),
        "{csp}"
    );
    // client routes deep-link to the shell
    for route in ["/queue", "/config/servers", "/history"] {
        let r = h.send(Req::get(route).header("cookie", &cookie)).await;
        assert_eq!(r.status, StatusCode::OK, "{route}");
        assert!(r.body.contains(&key), "{route}");
    }
    // static assets referenced by the shell are served with immutable caching
    if let Some(start) = r.body.find("href=\"/assets/") {
        let href = r.body[start + 6..].split('"').next().unwrap().to_owned();
        let a = h.send(Req::get(&href).header("cookie", &cookie)).await;
        assert_eq!(a.status, StatusCode::OK, "{href}");
        assert!(a.header("cache-control").contains("immutable"));
        let ct = a.header("content-type");
        assert!(
            ct.starts_with("text/css") || ct.starts_with("text/javascript"),
            "{ct}"
        );
    }
    // unknown files are 404, not the shell
    let r = h
        .send(Req::get("/assets/missing-0000.js").header("cookie", &cookie))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = h.send(Req::get("/mock.js").header("cookie", &cookie)).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    // path traversal attempts never leave the embedded set
    let r = h
        .send(Req::get("/../Cargo.toml").header("cookie", &cookie))
        .await;
    assert!(!r.body.contains("[package]"));
    // the session is listed
    let r = h.api("mode=sessions").await;
    let s = &r.json()["sessions"][0];
    assert_eq!(s["ip"], "127.0.0.1");
    // a cookie without a key on /api: invalid session token, not "key required"
    let r = h
        .send(Req::get("/api?mode=queue").header("cookie", &cookie))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(
        r.body,
        "Access denied - Missing or invalid session token, reload the page and try again"
    );
    // a stale cookie gets 401
    let r = h
        .send(Req::get("/api?mode=queue").header("cookie", "sabnzbd_user=stale"))
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.body, "Session expired, reload the page");
    // deleting all sessions logs the UI out
    h.api_json("mode=sessions&name=delete_all").await;
    let r = h.send(Req::get("/").header("cookie", &cookie)).await;
    assert_eq!(r.status, StatusCode::FOUND);
    // API still works with the key while login is configured
    assert_eq!(h.api("mode=queue").await.status, StatusCode::OK);
}

#[tokio::test]
async fn credential_change_invalidates_sessions() {
    let h = Harness::with(|f| {
        f.configure(|c| {
            c.misc.username = "alice".into();
            c.misc.password = "s3cret".into();
        });
    });
    let r = h.send(login_form("alice", "s3cret", false)).await;
    let set = r.header("set-cookie").to_owned();
    assert!(!set.contains("Max-Age"));
    let cookie = set.split(';').next().unwrap().to_owned();
    assert_eq!(
        h.send(Req::get("/").header("cookie", &cookie)).await.status,
        StatusCode::OK
    );
    h.fake.configure(|c| c.misc.password = "other".into());
    assert_eq!(
        h.send(Req::get("/").header("cookie", &cookie)).await.status,
        StatusCode::FOUND
    );
}

#[tokio::test]
async fn login_rate_limit() {
    let h = Harness::with(|f| {
        f.configure(|c| {
            c.misc.username = "alice".into();
            c.misc.password = "s3cret".into();
        });
    });
    for _ in 0..5 {
        let r = h.send(login_form("alice", "bad", false)).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    }
    let r = h.send(login_form("alice", "s3cret", false)).await;
    assert_eq!(r.status, StatusCode::TOO_MANY_REQUESTS);
    assert!(r.header("retry-after").parse::<u64>().unwrap() > 0);
    assert_eq!(r.body, "Too many failed login attempts, try again later.");
    // another client is unaffected
    let r = h
        .send(login_form("alice", "s3cret", false).peer("192.168.0.9"))
        .await;
    assert_eq!(r.status, StatusCode::FOUND);
}

#[tokio::test]
async fn exposure_5_bypasses_login_for_local_clients() {
    let h = Harness::with(|f| {
        f.configure(|c| {
            c.misc.username = "alice".into();
            c.misc.password = "s3cret".into();
            c.misc.inet_exposure = 5;
        });
    });
    // local: no login needed
    assert_eq!(h.send(Req::get("/")).await.status, StatusCode::OK);
    // external: login required
    let r = h.send(Req::get("/").peer("8.8.8.8")).await;
    assert_eq!(r.status, StatusCode::FOUND);
}

#[tokio::test]
async fn ui_without_login_is_served_directly_and_escapes_key() {
    let h = Harness::new();
    let r = h.send(Req::get("/")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.body.contains(&h.fake.api_key()));
    // external clients are refused at exposure 0
    let r = h
        .send(Req::get("/").peer("8.8.8.8").header("host", "localhost"))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // a key with markup characters is escaped
    h.fake
        .configure(|c| c.misc.api_key = fenzbd_config::Secret::new("a\"<b>&"));
    let r = h.send(Req::get("/")).await;
    assert!(r.body.contains("content=\"a&quot;&lt;b&gt;&amp;\""));
}

#[tokio::test]
async fn login_page_assets_load_without_a_session() {
    let h = Harness::with(|f| {
        f.configure(|c| {
            c.misc.username = "alice".into();
            c.misc.password = "s3cret".into();
        });
    });
    let page = h.send(Req::get("/login")).await;
    assert_eq!(page.status, StatusCode::OK);
    // hashed assets are public so the login page can render
    let missing = h.send(Req::get("/assets/missing-0000.js")).await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    if let Some(start) = page.body.find("href=\"/assets/") {
        let href = page.body[start + 6..].split('"').next().unwrap().to_owned();
        let r = h.send(Req::get(&href)).await;
        assert_eq!(r.status, StatusCode::OK, "{href}");
        assert!(r.header("cache-control").contains("immutable"));
    }
    // everything else still needs the session
    let r = h.send(Req::get("/queue")).await;
    assert_eq!(
        (r.status, r.header("location")),
        (StatusCode::FOUND, "/login")
    );
    // unknown server paths are 404, never the shell
    let r = h.send(Req::get("/fenzbd/v2/x")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = h.send(Req::get("/api/x")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn api_key_header_is_accepted() {
    let h = Harness::new();
    let key = h.fake.api_key();
    let r = h
        .send(Req::get("/api?mode=queue&output=json").header("x-api-key", &key))
        .await;
    assert_eq!(r.status, StatusCode::OK);
    let r = h
        .send(Req::get("/api?mode=queue&output=json").header("x-api-key", "wrong"))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert_eq!(r.body, "API Key Incorrect");
}
