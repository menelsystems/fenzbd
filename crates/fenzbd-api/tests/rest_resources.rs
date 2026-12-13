//! Contract tests of the native queue, status, history and warnings resources against
//! `FakeBackend`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::StatusCode;
use common::{Harness, Req, multipart};
use serde_json::{Value, json};

const A: &str = "SABnzbd_nzo_aaaa0001";
const B: &str = "SABnzbd_nzo_bbbb0002";

fn send_as(h: &Harness, r: Req) -> Req {
    r.header("x-api-key", &h.fake.api_key())
}

async fn call(h: &Harness, r: Req) -> common::Resp {
    h.send(send_as(h, r)).await
}

fn keys(v: &Value) -> Vec<&str> {
    let mut k: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
    k.sort_unstable();
    k
}

#[tokio::test]
async fn queue_lists_jobs_with_paging_and_search() {
    let h = Harness::new();
    let r = call(&h, Req::get("/api/v1/queue")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let j = r.json();
    assert_eq!(j["total"], 2);
    assert_eq!(j["items"][0]["id"], A);
    assert_eq!(
        keys(&j["items"][0]),
        [
            "added_at",
            "category",
            "direct_unpack",
            "eta_secs",
            "id",
            "labels",
            "missing_bytes",
            "name",
            "password",
            "position",
            "post_processing",
            "posted_at",
            "priority",
            "remaining_bytes",
            "script",
            "size_bytes",
            "state",
        ]
    );
    let r = call(&h, Req::get("/api/v1/queue?offset=1&limit=1")).await;
    let j = r.json();
    assert_eq!(
        (j["total"].clone(), j["items"][0]["id"].clone()),
        (json!(2), json!(B))
    );
    let name = j["items"][0]["name"].as_str().unwrap().to_owned();
    let needle = &name[..4];
    let r = call(&h, Req::get(format!("/api/v1/queue?search={needle}"))).await;
    assert!(r.json()["items"].as_array().unwrap().iter().all(|i| {
        i["name"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains(&needle.to_lowercase())
    }));
}

#[tokio::test]
async fn queue_job_get_patch_move_delete() {
    let h = Harness::new();
    let r = call(&h, Req::get(format!("/api/v1/queue/{A}"))).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["id"], A);
    let r = call(&h, Req::get("/api/v1/queue/SABnzbd_nzo_nope")).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let patch = json!({"name": "New name", "priority": "high", "category": "tv",
        "post_processing": "unpack", "script": "", "paused": true});
    let r = call(&h, Req::json("PATCH", format!("/api/v1/queue/{A}"), &patch)).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.body);
    let calls = h.fake.calls();
    for want in [
        format!("queue_rename({A},New name,None)"),
        format!("change_category({A},Some(\"tv\"))"),
        format!("change_script({A},None)"),
        format!("queue_set_paused({A},true)"),
    ] {
        assert!(calls.contains(&want), "{want} not in {calls:?}");
    }
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with(&format!("queue_priority({A},")))
    );
    assert!(
        calls
            .iter()
            .any(|c| c.starts_with(&format!("change_opts({A},")))
    );

    // Unknown fields and `default` priority are rejected.
    let r = call(
        &h,
        Req::json("PATCH", format!("/api/v1/queue/{A}"), &json!({"nope": 1})),
    )
    .await;
    assert!(r.status.is_client_error());
    let r = call(
        &h,
        Req::json(
            "PATCH",
            format!("/api/v1/queue/{A}"),
            &json!({"priority": "default"}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    assert_eq!(r.json()["error"]["code"], "bad_request");

    let r = call(
        &h,
        Req::json(
            "POST",
            format!("/api/v1/queue/{B}/move"),
            &json!({"position": 0}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(
        h.fake
            .calls()
            .iter()
            .any(|c| c == &format!("queue_switch({B},Index(0))"))
    );

    let r = call(
        &h,
        Req::method("DELETE", format!("/api/v1/queue/{A}?delete_files=true")),
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert!(
        h.fake
            .calls()
            .iter()
            .any(|c| c.starts_with("queue_delete(") && c.ends_with("files=true)"))
    );
}

#[tokio::test]
async fn queue_bulk_actions() {
    let h = Harness::new();
    for (body, want) in [
        (
            json!({"ids": [A, B], "action": "pause"}),
            format!("queue_set_paused({A},{B},true)"),
        ),
        (
            json!({"ids": [A], "action": "resume"}),
            format!("queue_set_paused({A},false)"),
        ),
        (
            json!({"ids": [A], "action": "category", "category": "movies"}),
            format!("change_category({A},Some(\"movies\"))"),
        ),
    ] {
        let r = call(&h, Req::json("POST", "/api/v1/queue/bulk", &body)).await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{body} {}", r.body);
        assert!(
            h.fake.calls().contains(&want),
            "{want} not in {:?}",
            h.fake.calls()
        );
    }
    let r = call(
        &h,
        Req::json(
            "POST",
            "/api/v1/queue/bulk",
            &json!({"ids": [], "action": "pause"}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn queue_files_and_adding() {
    let h = Harness::new();
    let r = call(&h, Req::get(format!("/api/v1/queue/{A}/files"))).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let files = r.json();
    assert_eq!(
        keys(&files[0]),
        [
            "id",
            "name",
            "par2_set",
            "remaining_bytes",
            "size_bytes",
            "state"
        ]
    );

    let body =
        json!({"url": "https://indexer.example/get/1", "category": "tv", "priority": "high"});
    let r = call(&h, Req::json("POST", "/api/v1/queue/url", &body)).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    assert_eq!(r.json()["ids"][0], "SABnzbd_nzo_new00001");
    assert!(
        h.fake
            .calls()
            .iter()
            .any(|c| c.starts_with("add(url:https://indexer.example/get/1,")
                && c.contains("cat=Some(\"tv\")"))
    );
    let r = call(
        &h,
        Req::json("POST", "/api/v1/queue/url", &json!({"url": "ftp://x"})),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);

    let (ct, data) = multipart(
        &[("options", r#"{"category":"movies"}"#)],
        &[("file", "show.nzb", b"<nzb/>")],
    );
    let mut req = Req::method("POST", "/api/v1/queue").header("content-type", &ct);
    req.body = data;
    let r = call(&h, req).await;
    assert_eq!(r.status, StatusCode::CREATED, "{}", r.body);
    assert!(
        h.fake
            .calls()
            .iter()
            .any(|c| c.starts_with("add(file:show.nzb:6,") && c.contains("cat=Some(\"movies\")"))
    );
}

#[tokio::test]
async fn status_pause_resume_and_speed_limit() {
    let h = Harness::new();
    let r = call(&h, Req::get("/api/v1/status")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(
        keys(&r.json()),
        [
            "disk",
            "eta_secs",
            "on_queue_finish",
            "paused",
            "paused_until",
            "postprocessing_paused",
            "quota",
            "remaining_bytes",
            "speed_bps",
            "speed_limit",
            "warning_count",
        ]
    );
    assert_eq!(
        call(&h, Req::method("POST", "/api/v1/status/pause"))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    let r = call(
        &h,
        Req::json(
            "POST",
            "/api/v1/status/pause",
            &json!({"duration_secs": 300}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
    assert_eq!(
        call(&h, Req::method("POST", "/api/v1/status/resume"))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    for (body, want) in [
        (
            json!({"limit": {"bps": 2_000_000}}),
            "set_speed_limit(Bytes(2000000))",
        ),
        (
            json!({"limit": {"percent": 50}}),
            "set_speed_limit(Percent(50))",
        ),
        (json!({"limit": null}), "set_speed_limit(Unlimited)"),
    ] {
        let r = call(&h, Req::json("PUT", "/api/v1/status/speed-limit", &body)).await;
        assert_eq!(r.status, StatusCode::NO_CONTENT, "{body}");
        assert!(h.fake.calls().iter().any(|c| c == want), "{want}");
    }
    let r = call(
        &h,
        Req::json(
            "PUT",
            "/api/v1/status/speed-limit",
            &json!({"limit": {"percent": 150}}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    let calls = h.fake.calls();
    for want in ["pause", "pause_for(5)", "resume"] {
        assert!(calls.iter().any(|c| c == want), "{want} not in {calls:?}");
    }
}

#[tokio::test]
async fn history_lists_postprocessing_first_and_filters() {
    let h = Harness::new();
    let r = call(&h, Req::get("/api/v1/history")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let j = r.json();
    let items = j["items"].as_array().unwrap();
    assert_eq!(j["total"].as_u64().unwrap() as usize, items.len());
    assert_eq!(
        keys(&items[0]),
        [
            "action",
            "category",
            "completed_at",
            "download_secs",
            "downloaded_bytes",
            "fail_message",
            "id",
            "name",
            "path",
            "postprocessing_secs",
            "retryable",
            "script_line",
            "size_bytes",
            "stages",
            "state",
            "storage",
            "url",
        ]
    );
    let r = call(&h, Req::get("/api/v1/history?status=completed")).await;
    let j = r.json();
    assert!(
        j["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["state"] == "completed")
    );
    let r = call(&h, Req::get("/api/v1/history?status=nope")).await;
    assert!(r.status.is_client_error());
}

#[tokio::test]
async fn history_delete_retry_and_purge() {
    let h = Harness::new();
    let r = call(
        &h,
        Req::method("DELETE", "/api/v1/history/SABnzbd_nzo_done0001"),
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT, "{}", r.body);
    let r = call(&h, Req::get("/api/v1/history?status=completed")).await;
    assert!(
        r.json()["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["id"] != "SABnzbd_nzo_done0001")
    );
    let r = call(
        &h,
        Req::method("DELETE", "/api/v1/history/SABnzbd_nzo_nope"),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);

    let r = call(&h, Req::method("POST", "/api/v1/history/retry-failed")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert_eq!(r.json()["ids"], json!(["SABnzbd_nzo_retry001"]));

    let r = call(
        &h,
        Req::method("DELETE", "/api/v1/history?status=failed&delete_files=true"),
    )
    .await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn warnings_list_and_clear() {
    let h = Harness::new();
    let r = call(&h, Req::get("/api/v1/warnings")).await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(r.json().is_array());
    let r = call(&h, Req::method("DELETE", "/api/v1/warnings")).await;
    assert_eq!(r.status, StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn events_stream_the_overview_and_need_credentials() {
    let h = Harness::new();
    let (status, headers, text) = h
        .stream_until(send_as(&h, Req::get("/api/v1/events")), |t| {
            t.contains("event: speed") && t.ends_with("\n\n")
        })
        .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        headers["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    assert_eq!(headers["x-accel-buffering"], "no");
    let data = text
        .lines()
        .skip_while(|l| *l != "event: overview")
        .find_map(|l| l.strip_prefix("data: "))
        .expect("overview data");
    let overview: Value = serde_json::from_str(data).unwrap();
    assert!(overview["servers"].is_array());
    assert!(text.contains("event: speed"), "{text}");

    let r = h.send(Req::get("/api/v1/events")).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn events_report_queue_changes() {
    let h = Harness::new();
    let app = h.app.clone();
    let key = h.fake.api_key();
    let fired = std::sync::atomic::AtomicBool::new(false);
    // Change the queue once the stream has sent its first overview.
    let (_, _, text) = h
        .stream_until(send_as(&h, Req::get("/api/v1/events")), |t| {
            if t.contains("event: overview")
                && !fired.swap(true, std::sync::atomic::Ordering::SeqCst)
            {
                let mut req = axum::http::Request::builder()
                    .method("DELETE")
                    .uri(format!("/api/v1/queue/{A}"))
                    .header("host", "localhost")
                    .header("x-api-key", key.clone())
                    .body(axum::body::Body::empty())
                    .unwrap();
                req.extensions_mut().insert(axum::extract::ConnectInfo(
                    "127.0.0.1:50000".parse::<std::net::SocketAddr>().unwrap(),
                ));
                tokio::spawn(tower::ServiceExt::oneshot(app.clone(), req));
            }
            t.contains("event: queue")
        })
        .await;
    assert!(text.contains("event: queue\ndata: {}"), "{text}");
}

#[tokio::test]
async fn settings_read_and_patch() {
    let h = Harness::new();
    let r = call(&h, Req::get("/api/v1/settings")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let v = r.json();
    assert!(v["values"]["web"]["port"].is_u64());
    assert!(v["locked"].is_object());
    assert!(v["file"].as_str().unwrap().ends_with("fenzbd.toml"));

    // Partial changes; a new server gets its defaults.
    let patch = json!({
        "downloads": {"pre_check": true},
        "servers": {"eweka": {"host": "news.eweka.nl", "password": "hunter2"}},
    });
    let r = call(&h, Req::json("PATCH", "/api/v1/settings", &patch)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let v = r.json();
    assert_eq!(v["values"]["downloads"]["pre_check"], true);
    assert_eq!(v["values"]["servers"]["eweka"]["port"], 119);
    // Secrets are masked; sending the mask back keeps them.
    assert_eq!(v["values"]["servers"]["eweka"]["password"], "********");
    let patch = json!({"servers": {"eweka": {"password": "********", "connections": 20}}});
    let r = call(&h, Req::json("PATCH", "/api/v1/settings", &patch)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let s = fenzbd_api::Backend::config(&*h.fake).settings();
    assert_eq!(s.servers["eweka"].password, "hunter2");
    assert_eq!(s.servers["eweka"].connections, 20);

    // null removes an item.
    let r = call(
        &h,
        Req::json(
            "PATCH",
            "/api/v1/settings",
            &json!({"servers": {"eweka": null}}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert!(
        fenzbd_api::Backend::config(&*h.fake)
            .settings()
            .servers
            .is_empty()
    );

    // An event turned off stays off: per-event maps are replaced whole.
    let patch = json!({"notifications": {"prowl": {"events": {"complete": 1}}}});
    let r = call(&h, Req::json("PATCH", "/api/v1/settings", &patch)).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    assert_eq!(
        r.json()["values"]["notifications"]["prowl"]["events"],
        json!({"complete": 1})
    );

    // The default category stays, and names must be usable.
    for patch in [
        json!({"categories": {"default": null}}),
        json!({"servers": {"*": {"host": "x"}}}),
    ] {
        let r = call(&h, Req::json("PATCH", "/api/v1/settings", &patch)).await;
        assert_eq!(
            r.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{patch}: {}",
            r.body
        );
    }

    // Bad values are 422.
    let r = call(
        &h,
        Req::json(
            "PATCH",
            "/api/v1/settings",
            &json!({"web": {"port": "high"}}),
        ),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.body);
    assert_eq!(r.json()["error"]["code"], "invalid");
}

#[tokio::test]
async fn settings_fields_describe_forms() {
    let h = Harness::new();
    let r = call(&h, Req::get("/api/v1/settings/fields")).await;
    assert_eq!(r.status, StatusCode::OK, "{}", r.body);
    let groups = r.json();
    let web = groups
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["path"] == "web")
        .unwrap();
    let port = web["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "web.port")
        .unwrap();
    assert_eq!(port["label"], "Port");
    assert_eq!(port["env"], "FENZBD_WEB__PORT");
    assert_eq!(port["kind"], "integer");
}
