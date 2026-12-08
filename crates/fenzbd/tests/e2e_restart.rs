//! End-to-end: stop the app mid-download, start it again on the same home directory and the
//! job resumes from the store and completes.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::HashSet;
use std::path::Path;
use std::time::{Duration, Instant};

use fenzbd_testkit::{Packing, TestApp};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn restart_mid_download_resumes() {
    let release = common::show_release(Packing::SevenZip, 31);
    let total_articles = release.articles().count() as u64;
    let server = release
        .mock_server_with(&HashSet::new(), |b| b.latency(Duration::from_millis(40)))
        .await;
    let mut app = TestApp::builder()
        .server("news", server.addr(), 0)
        .category("tv", "tv")
        .start()
        .await
        .unwrap();
    let id = app
        .client()
        .add_nzb(
            &release.nzb_filename(),
            release.nzb().into_bytes(),
            &[("cat", "tv")],
        )
        .await
        .unwrap();

    // Wait until the download is under way but not finished.
    let deadline = Instant::now() + Duration::from_secs(60);
    let pct_at_stop = loop {
        assert!(Instant::now() < deadline, "download never started");
        if let Some(slot) = app.client().queue_slot(&id).await.unwrap() {
            let pct: u32 = slot["percentage"]
                .as_str()
                .unwrap_or("0")
                .parse()
                .unwrap_or(0);
            if (10..80).contains(&pct) {
                break pct;
            }
            assert!(pct < 80, "download finished before the restart ({pct}%)");
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let fetched_before = server.stats().count("BODY");

    app.restart().await.unwrap();

    // The job is back in the queue with its progress.
    let slot = app.client().queue_slot(&id).await.unwrap();
    if let Some(slot) = &slot {
        let pct: u32 = slot["percentage"]
            .as_str()
            .unwrap_or("0")
            .parse()
            .unwrap_or(0);
        assert!(
            pct + 10 >= pct_at_stop,
            "progress lost: {pct_at_stop}% -> {pct}%"
        );
    }

    let slot = app
        .client()
        .wait_finished(&id, common::TIMEOUT)
        .await
        .unwrap();
    assert_eq!(slot["status"], "Completed", "{slot:#}");
    let storage = slot["storage"].as_str().unwrap();
    let episode = Path::new(storage).join("show.name.s01e02.720p.web.x264-grp.mkv");
    let data = std::fs::read(&episode).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; folder {:?}",
            episode.display(),
            common::ls(Path::new(storage))
        )
    });
    assert!(data == release.payload[0].1, "content differs after resume");

    // Articles finished before the stop were not fetched again (allow in-flight ones).
    let fetched_total = server.stats().count("BODY");
    assert!(
        fetched_total < total_articles + fetched_before / 2,
        "refetched too much: {fetched_before} before stop, {fetched_total} total, {total_articles} articles"
    );
}
