//! Contract tests of `/fenzbd/v1` against `FakeBackend`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::StatusCode;
use common::{Harness, Req};
use serde_json::{Value, json};

const JOB: &str = "SABnzbd_nzo_aaaa0001";

fn get(path: &str) -> Req {
    Req::get(path).header("host", "localhost")
}

fn keys(v: &Value) -> Vec<&str> {
    let mut k: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    k.sort_unstable();
    k
}

#[tokio::test]
async fn version_needs_no_credentials() {
    let h = Harness::new();
    let r = h.send(get("/fenzbd/v1/version")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.header("content-type").starts_with("application/json"));
    let j = r.json();
    assert_eq!(j["api_version"], 1);
    assert!(j["version"].as_str().is_some_and(|v| !v.is_empty()));
    assert_eq!(keys(&j), ["api_version", "version"]);
}

#[tokio::test]
async fn overview_shape() {
    let h = Harness::new();
    let key = h.fake.api_key();
    let r = h
        .send(get(&format!("/fenzbd/v1/overview?apikey={key}")))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert!(r.header("content-type").starts_with("application/json"));
    let j = r.json();
    assert_eq!(
        keys(&j),
        [
            "current_job",
            "done_today",
            "free_bytes",
            "paused",
            "paused_until",
            "pipeline",
            "recent",
            "remaining_bytes",
            "servers",
            "speed_bps",
            "speed_history",
            "speed_limit_bps",
            "timeleft_secs",
            "today_bytes",
        ]
    );
    assert_eq!(j["speed_history"]["interval_ms"], 5000);
    assert_eq!(
        j["speed_history"]["samples"][1]["bps"]
            .as_array()
            .unwrap()
            .len(),
        j["speed_history"]["servers"].as_array().unwrap().len()
    );
    assert_eq!(
        keys(&j["servers"][0]),
        [
            "articles_today",
            "bps",
            "bytes_today",
            "connections_busy",
            "connections_total",
            "display_name",
            "enabled",
            "id",
            "missing_today",
            "optional",
            "priority",
            "reason",
            "required",
            "retry_at",
            "state",
        ]
    );
    assert_eq!(j["servers"][0]["state"], "active");
    assert_eq!(
        keys(&j["pipeline"]),
        [
            "downloading",
            "finishing",
            "queued",
            "queued_total",
            "repair",
            "unpack"
        ]
    );
    assert_eq!(
        keys(&j["pipeline"]["downloading"][0]),
        [
            "category",
            "detail",
            "eta_secs",
            "name",
            "nzo_id",
            "paused",
            "priority",
            "progress",
            "size_bytes",
            "waiting_until",
        ]
    );
    assert_eq!(j["pipeline"]["downloading"][0]["priority"], "Normal");
    assert_eq!(
        keys(&j["recent"][0]),
        [
            "category",
            "completed_at",
            "fail_message",
            "name",
            "nzo_id",
            "repaired_blocks",
            "size_bytes",
            "status",
            "storage",
        ]
    );
    assert_eq!(j["recent"][0]["status"], "Completed");
    assert_eq!(
        j["done_today"],
        json!({"completed": 1, "failed": 0, "repaired": 0})
    );
}

#[tokio::test]
async fn articles_shape() {
    let h = Harness::new();
    let key = h.fake.api_key();
    let r = h
        .send(get(&format!("/fenzbd/v1/jobs/{JOB}/articles?apikey={key}")))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let j = r.json();
    assert_eq!(
        keys(&j),
        [
            "article_count",
            "counts",
            "next",
            "nzo_id",
            "repair",
            "servers",
            "states"
        ]
    );
    assert_eq!(j["nzo_id"], JOB);
    assert_eq!(j["states"], "AAECAwQFBQ==");
    assert_eq!(j["article_count"], 7);
    assert_eq!(
        keys(&j["counts"]),
        ["by_server", "done", "in_flight", "missing", "waiting"]
    );
    assert_eq!(
        keys(&j["repair"]),
        [
            "blocks_available",
            "blocks_needed",
            "missing_articles",
            "volumes_postponed"
        ]
    );
    assert_eq!(
        keys(&j["next"]),
        ["archive", "archive_volumes", "script", "sort_target"]
    );
    assert_eq!(j["next"]["archive"], "rar");
    assert_eq!(keys(&j["servers"][0]), ["display_name", "id", "idx"]);
}

#[tokio::test]
async fn credentials_header_query_and_401() {
    let h = Harness::new();
    let key = h.fake.api_key();
    for path in [
        "/fenzbd/v1/overview",
        &format!("/fenzbd/v1/jobs/{JOB}/articles"),
    ] {
        // none
        let r = h.send(get(path)).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{path}");
        assert!(r.header("content-type").starts_with("application/json"));
        assert!(r.json()["error"].as_str().is_some());
        // wrong key, query or header
        let r = h.send(get(&format!("{path}?apikey=nope"))).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{path}");
        let r = h.send(get(path).header("x-api-key", "nope")).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{path}");
        // stale cookie
        let r = h
            .send(get(path).header("cookie", "sabnzbd_user=stale"))
            .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{path}");
        // header accepted
        let r = h.send(get(path).header("x-api-key", &key)).await;
        assert_eq!(r.status, StatusCode::OK, "{path}");
        // the nzb key only opens level-1 calls
        let nzb = h.fake.nzb_key();
        let r = h.send(get(&format!("{path}?apikey={nzb}"))).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn session_cookie_is_accepted() {
    let h = Harness::with(|f| {
        f.configure(|c| {
            c.misc.username = "alice".into();
            c.misc.password = "s3cret".to_owned().into();
        });
    });
    let r = h
        .send(Req::post_form("/login", "username=alice&password=s3cret"))
        .await;
    let set = r.header("set-cookie").to_owned();
    let cookie = set.split(';').next().unwrap().to_owned();
    assert!(cookie.starts_with("sabnzbd_user="), "{set}");
    let r = h
        .send(get("/fenzbd/v1/overview").header("cookie", &cookie))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let r = h.send(get("/fenzbd/v1/overview")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn unknown_job_is_404_json() {
    let h = Harness::new();
    let key = h.fake.api_key();
    let r = h
        .send(get(&format!(
            "/fenzbd/v1/jobs/SABnzbd_nzo_nope/articles?apikey={key}"
        )))
        .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(r.header("content-type").starts_with("application/json"));
    assert!(r.json()["error"].as_str().is_some());
}

#[tokio::test]
async fn external_clients_follow_inet_exposure() {
    let h = Harness::new();
    let key = h.fake.api_key();
    // Default exposure (0): a public address may not use level-2 calls.
    let r = h
        .send(get(&format!("/fenzbd/v1/overview?apikey={key}")).peer("8.8.8.8"))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    assert!(r.json()["error"].as_str().is_some());
    let r = h.send(get("/fenzbd/v1/version").peer("8.8.8.8")).await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn served_under_url_base_too() {
    let h = Harness::with(|f| f.configure(|c| c.misc.url_base = "/sab".into()));
    let key = h.fake.api_key();
    for base in ["/sab", ""] {
        let r = h
            .send(get(&format!("{base}/fenzbd/v1/overview?apikey={key}")))
            .await;
        assert_eq!(r.status, StatusCode::OK, "{base}");
    }
}

#[tokio::test]
async fn bypassed_login_accepts_the_anonymous_csrf_token() {
    // No username/password configured: the UI page carries the anonymous token.
    let h = Harness::new();
    let page = h.send(get("/")).await;
    let marker = "<meta name=\"fenzbd-csrf\" content=\"";
    let start = page.body.find(marker).expect("csrf meta") + marker.len();
    let token = page.body[start..].split('"').next().unwrap().to_owned();
    let r = h
        .send(get("/fenzbd/v1/overview").header("x-sabnzbd-csrf", &token))
        .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let r = h
        .send(get("/fenzbd/v1/overview").header("x-sabnzbd-csrf", "bad"))
        .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}
