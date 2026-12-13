//! End-to-end: the native dashboard API (`/api/v1`) during a download from two mock servers.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::{Duration, Instant};

use base64::Engine as _;
use fenzbd_testkit::Packing;
use serde_json::Value;

async fn get(http: &reqwest::Client, base: &str, key: &str, path: &str) -> (u16, Value) {
    let r = http
        .get(format!("{base}{path}"))
        .header("x-api-key", key)
        .send()
        .await
        .unwrap();
    let status = r.status().as_u16();
    (status, r.json().await.unwrap_or(Value::Null))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn article_map_and_overview_with_two_servers() {
    let release = common::show_release(Packing::None, 21);
    let servers = common::servers(&release, 3).await;
    let app = common::app(&servers).await;
    let client = app.client();
    fenzbd_nntp::install_crypto_provider();
    let http = reqwest::Client::new();
    let (base, key) = (client.base().to_owned(), client.apikey().to_owned());

    // Keep the job in the queue long enough to look at it.
    client
        .get("config", &[("name", "speedlimit"), ("value", "600K")])
        .await
        .unwrap();
    let id = client
        .add_nzb(
            &release.nzb_filename(),
            release.nzb().into_bytes(),
            &[("cat", "tv")],
        )
        .await
        .unwrap();

    // Without credentials the endpoints are closed, version is open.
    let anon = reqwest::get(format!("{base}/api/v1/overview"))
        .await
        .unwrap();
    assert_eq!(anon.status().as_u16(), 401);
    let (status, v) = get(&http, &base, "", "/api/v1/version").await;
    assert_eq!((status, v["api_version"].clone()), (200, Value::from(1)));

    // Wait (by the mocks' served-article counts) until both servers delivered something,
    // then pause so the state cannot change while it is inspected.
    let deadline = Instant::now() + Duration::from_secs(60);
    while servers.primary.stats().articles_served == 0
        || servers.backup.stats().articles_served == 0
    {
        assert!(
            Instant::now() < deadline,
            "a server never served an article"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // Pause and let in-flight articles settle. An article a server served just before the
    // pause may have been cancelled; then resume and look again.
    let map = loop {
        client.get("pause", &[]).await.unwrap();
        let mut last = Value::Null;
        let map = loop {
            let (status, map) =
                get(&http, &base, &key, &format!("/api/v1/queue/{id}/articles")).await;
            assert_eq!(status, 200, "{map}");
            // Settled: nothing in flight, and the same twice in a row.
            if map["counts"]["in_flight"] == 0 && map == last {
                break map;
            }
            last = map;
            assert!(Instant::now() < deadline, "article map never settled");
            tokio::time::sleep(Duration::from_millis(600)).await; // past the 500 ms map cache
        };
        let by = &map["counts"]["by_server"];
        if by[0].as_u64().unwrap() > 0 && by[1].as_u64().unwrap() > 0 {
            break map;
        }
        assert!(
            Instant::now() < deadline,
            "no article from both servers: {map}"
        );
        client.get("resume", &[]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(300)).await;
    };
    client.get("resume", &[]).await.unwrap();
    let by = &map["counts"]["by_server"];
    for (i, srv) in [&servers.primary, &servers.backup].into_iter().enumerate() {
        assert!(by[i].as_u64().unwrap() <= srv.stats().articles_served);
    }
    let ids: Vec<&str> = map["servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["primary", "backup"]);
    let states = base64::engine::general_purpose::STANDARD
        .decode(map["states"].as_str().unwrap())
        .unwrap();
    assert_eq!(states.len() as u64, map["article_count"].as_u64().unwrap());
    let n = |code: u8| states.iter().filter(|s| **s == code).count() as u64;
    assert_eq!(n(4), map["counts"]["by_server"][0].as_u64().unwrap());
    assert_eq!(n(5), map["counts"]["by_server"][1].as_u64().unwrap());
    assert!(n(0) + n(1) > 0, "the job should still be downloading");
    assert!(map["repair"]["volumes_postponed"].as_u64().is_some());

    // The overview of the same moment.
    // (The snapshot is published at 4 Hz: wait for the resume to show.)
    let ov = loop {
        let (status, ov) = get(&http, &base, &key, "/api/v1/overview").await;
        assert_eq!(status, 200, "{ov}");
        if ov["paused"] == false && !ov["current_job"].is_null() {
            break ov;
        }
        assert!(
            Instant::now() < deadline,
            "overview never showed the job: {ov}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let (status, history) = get(&http, &base, &key, "/api/v1/speed").await;
    assert_eq!(status, 200, "{history}");
    let history = &history;
    assert_eq!(history["interval_ms"], 5000);
    let cols: Vec<&str> = history["servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert_eq!(cols, ["primary", "backup"]);
    for s in history["samples"].as_array().unwrap() {
        assert_eq!(s["bps"].as_array().unwrap().len(), 2);
    }
    assert_eq!(ov["servers"].as_array().unwrap().len(), 2);
    assert_eq!(ov["servers"][0]["id"], "primary");
    assert!(ov["servers"][0]["bytes_today"].as_u64().is_some());
    assert_eq!(ov["current_job"]["id"], id.as_str());
    assert_eq!(ov["pipeline"]["downloading"][0]["id"], id.as_str());
    assert!(ov["speed_limit_bps"].as_u64().is_some());
    assert_eq!(ov["paused"], false);

    // Unknown jobs are 404.
    let (status, e) = get(
        &http,
        &base,
        &key,
        "/api/v1/queue/SABnzbd_nzo_nope/articles",
    )
    .await;
    assert_eq!(status, 404);
    assert_eq!(e["error"]["code"], "not_found");

    // Let it finish: the history then shows up under `recent` / `done_today`.
    client
        .get("config", &[("name", "speedlimit"), ("value", "0")])
        .await
        .unwrap();
    client.wait_finished(&id, common::TIMEOUT).await.unwrap();
    // Statistics reach the store every 10 s; wait for them.
    let deadline = Instant::now() + Duration::from_secs(30);
    let ov = loop {
        let (_, ov) = get(&http, &base, &key, "/api/v1/overview").await;
        if ov["today_bytes"].as_u64().unwrap_or(0) > 0 {
            break ov;
        }
        assert!(Instant::now() < deadline, "no statistics: {ov}");
        tokio::time::sleep(Duration::from_millis(500)).await;
    };
    assert_eq!(ov["recent"][0]["id"], id.as_str());
    assert_eq!(ov["recent"][0]["status"], "completed");
    assert_eq!(ov["done_today"]["completed"], 1);
    assert!(ov["servers"][0]["articles_today"].as_u64().unwrap() > 0);
    assert!(ov["servers"][1]["missing_today"].as_u64().is_some());
    let (status, _) = get(&http, &base, &key, &format!("/api/v1/queue/{id}/articles")).await;
    assert_eq!(status, 404, "a finished job has no article map");
}

/// Reads SSE events until `until` matches the text so far or `timeout` passes.
async fn read_events(
    resp: &mut reqwest::Response,
    text: &mut String,
    timeout: Duration,
    until: impl Fn(&str) -> bool,
) {
    let deadline = tokio::time::Instant::now() + timeout;
    while !until(text) {
        match tokio::time::timeout_at(deadline, resp.chunk()).await {
            Ok(Ok(Some(chunk))) => text.push_str(&String::from_utf8_lossy(&chunk)),
            _ => return,
        }
    }
}

/// Live updates follow changes: an idle server sends nothing after the initial state, and a
/// download sends `queue` then `progress`.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn live_updates_are_driven_by_changes() {
    let release = common::show_release(Packing::None, 21);
    let servers = common::servers(&release, 3).await;
    let app = common::app(&servers).await;
    let client = app.client();
    fenzbd_nntp::install_crypto_provider();
    let (base, key) = (client.base().to_owned(), client.apikey().to_owned());
    client
        .get("config", &[("name", "speedlimit"), ("value", "600K")])
        .await
        .unwrap();
    // Let the config change settle before listening.
    tokio::time::sleep(Duration::from_millis(300)).await;

    let mut resp = reqwest::Client::new()
        .get(format!("{base}/api/v1/events"))
        .header("x-api-key", &key)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status().as_u16(), 200);
    let mut text = String::new();
    read_events(&mut resp, &mut text, Duration::from_secs(10), |t| {
        t.contains("event: overview") && t.contains("event: speed") && t.ends_with("\n\n")
    })
    .await;
    assert!(text.contains("event: overview"), "{text}");

    // Idle: nothing for several seconds (the speed sampler and engine tick keep running).
    let mut idle = String::new();
    read_events(&mut resp, &mut idle, Duration::from_secs(6), |t| {
        t.contains("event:")
    })
    .await;
    assert!(!idle.contains("event:"), "idle server sent: {idle}");

    client
        .add_nzb(&release.nzb_filename(), release.nzb().into_bytes(), &[])
        .await
        .unwrap();
    let mut busy = String::new();
    read_events(&mut resp, &mut busy, Duration::from_secs(30), |t| {
        t.contains("event: queue") && t.contains("event: progress")
    })
    .await;
    assert!(busy.contains("event: queue"), "{busy}");
    assert!(busy.contains("event: progress"), "{busy}");
}
