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

    // Stop once a fixed share of the articles has been served (counted by the mock server,
    // not by timing).
    let stop_after = total_articles / 3;
    let deadline = Instant::now() + Duration::from_secs(60);
    while server.stats().articles_served < stop_after {
        assert!(Instant::now() < deadline, "download never got going");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let fetched_before = server.stats().count("BODY");
    assert!(
        fetched_before < total_articles,
        "download finished before the restart"
    );

    app.restart().await.unwrap();

    // The job is back in the queue with its progress (nothing is lost, at most the
    // in-flight articles are fetched again).
    // (The engine publishes its first snapshot on a 250 ms tick.)
    let client = app.client().clone();
    let slot = fenzbd_testkit::poll(Duration::from_secs(5), Duration::from_millis(50), || {
        let (c, id) = (client.clone(), id.clone());
        async move { c.queue_slot(&id).await }
    })
    .await
    .expect("job back in the queue after restart");
    let mb: f64 = slot["mb"].as_str().unwrap_or("0").parse().unwrap_or(0.0);
    let mbleft: f64 = slot["mbleft"]
        .as_str()
        .unwrap_or("0")
        .parse()
        .unwrap_or(0.0);
    assert!(mbleft < mb, "no progress kept: {slot}");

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
