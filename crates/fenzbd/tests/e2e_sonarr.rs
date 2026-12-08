//! End-to-end: the calls Sonarr/Radarr make (version, get_config, addfile, queue and history
//! polling, history delete), including a failed download.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashSet;
use std::path::Path;
use std::time::Duration;

use fenzbd_testkit::{Packing, Release, TestApp, poll};
use serde_json::Value;

const TIMEOUT: Duration = Duration::from_secs(90);

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn sonarr_flow() {
    let release = common::show_release(Packing::Zip, 21);
    // Slow server so the job is observable in the queue for a while.
    let server = release
        .mock_server_with(&HashSet::new(), |b| b.latency(Duration::from_millis(15)))
        .await;
    let app = TestApp::builder()
        .server("news", server.addr(), 0)
        .category("tv", "tv")
        .category("movies", "movies")
        .start()
        .await
        .unwrap();
    let c = app.client();

    // Connection test.
    let v = c.get("version", &[]).await.unwrap();
    assert!(
        v["version"].as_str().is_some_and(|s| s.starts_with("4.")),
        "{v}"
    );

    // Categories come from get_config.
    let cfg = c.get("get_config", &[]).await.unwrap();
    let cats: Vec<&str> = cfg["config"]["categories"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert!(cats.contains(&"tv") && cats.contains(&"movies"), "{cats:?}");

    // Add with category and priority, as Sonarr does.
    let id = c
        .add_nzb(
            &release.nzb_filename(),
            release.nzb().into_bytes(),
            &[("cat", "tv"), ("priority", "1"), ("pp", "3")],
        )
        .await
        .unwrap();
    assert!(id.starts_with("SABnzbd_nzo_"), "{id}");

    // Poll the queue: fields Sonarr reads, progress increases until the job leaves.
    let mut seen_slot = false;
    let mut last_pct = -1i64;
    let mut progressed = false;
    let deadline = std::time::Instant::now() + TIMEOUT;
    loop {
        assert!(
            std::time::Instant::now() < deadline,
            "job never left the queue"
        );
        let q = c.get("queue", &[]).await.unwrap();
        let queue = &q["queue"];
        assert!(queue["status"].is_string(), "{q}");
        let slot = queue["slots"]
            .as_array()
            .and_then(|s| s.iter().find(|s| s["nzo_id"] == id.as_str()).cloned());
        let Some(slot) = slot else {
            if seen_slot {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        seen_slot = true;
        assert_eq!(slot["filename"], common::SHOW, "{slot}");
        assert_eq!(slot["cat"], "tv", "{slot}");
        assert_eq!(slot["priority"], "High", "{slot}");
        for key in [
            "mb", "mbleft", "size", "sizeleft", "timeleft", "status", "index",
        ] {
            assert!(!slot[key].is_null(), "missing {key} in {slot}");
        }
        let pct: i64 = slot["percentage"]
            .as_str()
            .unwrap_or("0")
            .parse()
            .unwrap_or(0);
        assert!(pct >= last_pct, "progress went back: {last_pct} -> {pct}");
        if last_pct >= 0 && pct > last_pct {
            progressed = true;
        }
        last_pct = pct;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(seen_slot, "job never showed up in the queue");
    assert!(progressed, "queue percentage never increased");

    // History filtered by category until Completed.
    let slot = poll(TIMEOUT, Duration::from_millis(200), || async {
        let s = c.history_slot(&id, &[("category", "tv")]).await?;
        Ok(s.filter(|s| matches!(s["status"].as_str(), Some("Completed" | "Failed"))))
    })
    .await
    .unwrap();
    assert_eq!(slot["status"], "Completed", "{slot:#}");
    assert_eq!(slot["category"], "tv");
    let storage = slot["storage"].as_str().unwrap();
    assert!(Path::new(storage).is_dir(), "storage {storage} missing");
    assert!(Path::new(storage).starts_with(app.complete_dir().join("tv")));
    // Other category filters exclude it.
    assert!(
        c.history_slot(&id, &[("category", "movies")])
            .await
            .unwrap()
            .is_none()
    );

    // Delete from history (files kept: it completed).
    let r = c
        .get("history", &[("name", "delete"), ("value", &id)])
        .await
        .unwrap();
    assert_eq!(r["status"], Value::Bool(true), "{r}");
    assert!(c.history_slot(&id, &[]).await.unwrap().is_none());
    assert!(Path::new(storage).is_dir(), "completed files must stay");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn failed_download_and_delete() {
    let release = Release::builder("Broken.Release.2024")
        .file("movie.mkv", 2_000_000)
        .packing(Packing::Zip)
        .par2(5)
        .article_size(32 * 1024)
        .seed(99)
        .build()
        .unwrap();
    let data = release.data_article_ids();
    let missing = Release::pick(&data, data.len() / 3, 5, &HashSet::new());
    let server = release.mock_server(&missing).await;
    let app = TestApp::builder()
        .server("news", server.addr(), 0)
        .category("movies", "movies")
        .start()
        .await
        .unwrap();
    let c = app.client();
    let id = c
        .add_nzb(
            &release.nzb_filename(),
            release.nzb().into_bytes(),
            &[("cat", "movies")],
        )
        .await
        .unwrap();
    let slot = c.wait_finished(&id, TIMEOUT).await.unwrap();
    assert_eq!(slot["status"], "Failed", "{slot:#}");
    let msg = slot["fail_message"].as_str().unwrap_or_default();
    assert!(!msg.is_empty(), "no fail_message: {slot:#}");

    // Failed jobs show up in the failed-only view, and can be deleted with their files.
    let failed = c.get("history", &[("failed_only", "1")]).await.unwrap();
    assert!(
        failed["history"]["slots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["nzo_id"] == id.as_str()),
        "{failed}"
    );
    let path = slot["path"].as_str().unwrap_or_default().to_owned();
    let r = c
        .get(
            "history",
            &[("name", "delete"), ("value", &id), ("del_files", "1")],
        )
        .await
        .unwrap();
    assert_eq!(r["status"], Value::Bool(true), "{r}");
    assert!(c.history_slot(&id, &[]).await.unwrap().is_none());
    if !path.is_empty() {
        poll(
            Duration::from_secs(10),
            Duration::from_millis(100),
            || async { Ok((!Path::new(&path).exists()).then_some(())) },
        )
        .await
        .unwrap_or_else(|_| panic!("failed job folder {path} not removed"));
    }
}
