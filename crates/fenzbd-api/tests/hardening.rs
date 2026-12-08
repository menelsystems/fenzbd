//! Security hardening: pre-auth body limits, spooling, multipart errors, fail-closed peer
//! address, CSRF token handling, proxy header trust.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::{Method, StatusCode};
use common::{Harness, Req};
use serde_json::json;

fn login_form(user: &str, pass: &str) -> Req {
    Req::post_form("/login", &format!("username={user}&password={pass}"))
}

fn upload_req(query: &str, fields: &[(&str, &str)], files: &[(&str, &str, &[u8])]) -> Req {
    let (ct, body) = common::multipart(fields, files);
    let mut r = Req::get(format!("/api?{query}"));
    r.method = Method::POST;
    r.headers.push(("content-type".into(), ct));
    r.body = body;
    r
}

fn with_login() -> Harness {
    Harness::with(|f| {
        f.configure(|c| {
            c.misc.username = "alice".into();
            c.misc.password = "s3cret".into();
        });
    })
}

#[tokio::test]
async fn missing_connect_info_fails_closed() {
    let h = Harness::new();
    let key = h.fake.api_key();
    // exposure 0: an unknown peer is external, so even a valid key is refused
    let r = h
        .send(Req::get(format!("/api?mode=queue&apikey={key}")).no_peer())
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(r.body.starts_with("External internet access denied"));
    assert_eq!(
        h.send(Req::get("/").no_peer()).await.status,
        StatusCode::FORBIDDEN
    );
    // level-1 calls within the configured exposure still work
    h.fake.configure(|c| c.misc.inet_exposure = 1);
    let r = h.send(Req::get("/api?mode=version").no_peer()).await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn unauthenticated_bodies_are_capped() {
    let h = Harness::new();
    let key = h.fake.api_key();
    let big = vec![b'x'; 2 * 1024 * 1024];
    // no key at all: the 1 MiB pre-auth cap applies
    let r = h
        .send(upload_req("mode=addfile", &[], &[("name", "a.nzb", &big)]))
        .await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    // wrong key: same
    let r = h
        .send(upload_req(
            "mode=addfile&apikey=bad",
            &[],
            &[("name", "a.nzb", &big)],
        ))
        .await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    // a valid key for a non-upload mode does not raise the cap either
    let r = h
        .send(upload_req(
            &format!("mode=queue&apikey={key}"),
            &[],
            &[("name", "a.nzb", &big)],
        ))
        .await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    // oversized urlencoded body
    let form = format!("mode=version&junk={}", "a".repeat(2 * 1024 * 1024));
    let r = h.send(Req::post_form("/api", &form)).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    // a small body-only key still works
    let r = h
        .send(upload_req("", &[("mode", "queue"), ("apikey", &key)], &[]))
        .await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn authenticated_uploads_may_be_large_and_are_spooled() {
    let h = Harness::new();
    let key = h.fake.api_key();
    let big = vec![b'y'; 9 * 1024 * 1024];
    let r = h
        .send(upload_req(
            &format!("mode=addfile&apikey={key}&output=json"),
            &[],
            &[("name", "big.nzb", &big)],
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(
        r.json(),
        json!({"status": true, "nzo_ids": ["SABnzbd_nzo_new00001"]})
    );
    let calls = h.fake.calls().join("\n");
    assert!(
        calls.contains(&format!("add(spooled:big.nzb:{}", big.len())),
        "{calls}"
    );
    // small uploads stay in memory
    h.send(upload_req(
        &format!("mode=addfile&apikey={key}"),
        &[],
        &[("name", "s.nzb", b"abc")],
    ))
    .await;
    assert!(h.fake.calls().join("\n").contains("add(file:s.nzb:3"));
    // the nzbkey may upload too
    let nzb = h.fake.nzb_key();
    let r = h
        .send(upload_req(
            &format!("mode=addfile&apikey={nzb}"),
            &[],
            &[("name", "n.nzb", &big)],
        ))
        .await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn multipart_limits_and_errors_are_4xx() {
    let h = Harness::new();
    let key = h.fake.api_key();
    let q = format!("mode=addfile&apikey={key}");
    // too many fields
    let many: Vec<(String, String)> = (0..70).map(|i| (format!("f{i}"), "v".to_owned())).collect();
    let fields: Vec<(&str, &str)> = many.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let r = h.send(upload_req(&q, &fields, &[])).await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // oversized text field
    let long = "z".repeat(70 * 1024);
    let r = h.send(upload_req(&q, &[("nzbname", &long)], &[])).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
    // truncated body (no closing boundary, cut mid-file)
    let mut r = upload_req(&q, &[], &[("name", "a.nzb", b"0123456789")]);
    let cut = r.body.len() - 25;
    r.body.truncate(cut);
    let resp = h.send(r).await;
    assert!(resp.status.is_client_error(), "{}", resp.status);
    // garbage multipart without a boundary
    let mut r = Req::get(format!("/api?{q}"));
    r.method = Method::POST;
    r.headers
        .push(("content-type".into(), "multipart/form-data".into()));
    r.body = b"junk".to_vec();
    assert!(h.send(r).await.status.is_client_error());
    // nothing was added by any of the failed requests
    assert!(!h.fake.calls().iter().any(|c| c.starts_with("add(")));
}

#[tokio::test]
async fn csrf_token_enables_cookie_api_and_logout() {
    let h = with_login();
    let r = h.send(login_form("alice", "s3cret")).await;
    let cookie = r.header("set-cookie").split(';').next().unwrap().to_owned();
    let page = h.send(Req::get("/").header("cookie", &cookie)).await;
    let marker = "<meta name=\"fenzbd-csrf\" content=\"";
    let start = page.body.find(marker).expect("csrf meta") + marker.len();
    let token = page.body[start..].split('"').next().unwrap().to_owned();
    assert_eq!(token.len(), 64);
    // cookie + token authenticates /api without an api key
    let r = h
        .send(
            Req::get("/api?mode=queue")
                .header("cookie", &cookie)
                .header("x-sabnzbd-csrf", &token),
        )
        .await;
    assert_eq!(r.status, StatusCode::OK);
    // a wrong token is refused
    let r = h
        .send(
            Req::get("/api?mode=queue")
                .header("cookie", &cookie)
                .header("x-sabnzbd-csrf", "bad"),
        )
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // logout needs the token
    let mut out = Req::get("/logout");
    out.method = Method::POST;
    assert_eq!(
        h.send(out.header("cookie", &cookie)).await.status,
        StatusCode::FORBIDDEN
    );
    let mut out = Req::get("/logout");
    out.method = Method::POST;
    let r = h
        .send(
            out.header("cookie", &cookie)
                .header("x-sabnzbd-csrf", &token),
        )
        .await;
    assert_eq!(r.status, StatusCode::FOUND);
    assert!(r.header("set-cookie").contains("Max-Age=0"));
    assert_eq!(
        h.send(Req::get("/").header("cookie", &cookie)).await.status,
        StatusCode::FOUND
    );
    // with login bypassed the anonymous token works too
    let h2 = Harness::new();
    let page = h2.send(Req::get("/")).await;
    let start = page.body.find(marker).expect("csrf meta") + marker.len();
    let token = page.body[start..].split('"').next().unwrap().to_owned();
    let r = h2
        .send(Req::get("/api?mode=queue").header("x-sabnzbd-csrf", &token))
        .await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn forwarded_proto_needs_a_trusted_proxy() {
    let h = Harness::with(|f| {
        f.configure(|c| {
            c.misc.username = "alice".into();
            c.misc.password = "s3cret".into();
            c.misc.inet_exposure = 4;
        });
    });
    let r = h
        .send(login_form("alice", "s3cret").header("x-forwarded-proto", "https"))
        .await;
    assert!(r.header("set-cookie").contains("Secure"));
    let r = h
        .send(
            login_form("alice", "s3cret")
                .peer("8.8.8.8")
                .header("x-forwarded-proto", "https"),
        )
        .await;
    assert_eq!(r.status, StatusCode::FOUND);
    assert!(!r.header("set-cookie").contains("Secure"));
}

#[tokio::test]
async fn raw_replies_carry_api_headers() {
    let h = Harness::new();
    for q in ["mode=showlog", "mode=scriptlog&value=SABnzbd_nzo_done0001"] {
        let r = h.api(q).await;
        assert_eq!(r.header("access-control-allow-origin"), "*", "{q}");
        assert_eq!(r.header("pragma"), "no-cache", "{q}");
        assert_eq!(r.header("cache-control"), "no-store", "{q}");
    }
}
