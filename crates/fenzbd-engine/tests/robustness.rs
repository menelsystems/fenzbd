//! Engine robustness: pre-check, early stop, lost files, penalised servers, removal.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{FileSpec, Harness, Registry, Reply, completed, spec};
use fenzbd_core::post::RetryRequest;
use fenzbd_core::work::{ArticleOutcome, ArticleRequest, ArticleResult, ServerEvent, WorkSource};
use fenzbd_core::{Event, JobStatus, Priority, ServerIdx};

fn ok(_: &ArticleRequest) -> Reply {
    Reply::Ok
}

/// A real par2 index for `data` (slice 1000).
fn par2_index(data: &[u8], name: &str) -> Vec<u8> {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join(name);
    std::fs::write(&p, data).unwrap();
    let opts = fenzbd_par2::CreateOptions {
        slices: fenzbd_par2::SliceSpec::Size(1000),
        recovery_slices: 1,
        layout: fenzbd_par2::VolumeLayout::Single,
        ..Default::default()
    };
    let paths = fenzbd_par2::create(
        &dir.path().join("set.par2"),
        &[p],
        &opts,
        &fenzbd_par2::NoProgress,
    )
    .unwrap();
    std::fs::read(&paths[0]).unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn precheck_then_download_survives_restarts() {
    let dir = Arc::new(tempfile::tempdir().unwrap());
    let mut config = common::base_config(dir.path());
    config.pre_check = true;
    let registry = Registry::default();
    let files = [
        FileSpec::new("a.bin", 3000, 1000),
        FileSpec::new("b.bin", 2000, 1000),
    ];
    let h = Harness::start_in(
        Arc::clone(&dir),
        config.clone(),
        vec![spec(0, 0)],
        registry.clone(),
    )
    .await;
    let id = h.add("pc", &files).await;
    let s = h.snapshot_where(|s| s.slots.len() == 1).await;
    assert_eq!(s.slots[0].status, JobStatus::Checking);
    // Part of the check, then a restart: pre-check progress is not persisted.
    let reqs = h.round(0, 2, |_| Reply::Exists).await;
    assert_eq!(reqs.len(), 2);
    assert!(reqs.iter().all(|r| r.stat_only));
    h.engine.shutdown().await.unwrap();
    drop(h);

    let h = Harness::start_in(
        Arc::clone(&dir),
        config.clone(),
        vec![spec(0, 0)],
        registry.clone(),
    )
    .await;
    let s = h.snapshot_where(|s| s.slots.len() == 1).await;
    assert_eq!(s.slots[0].nzo_id, id);
    assert_eq!(s.slots[0].status, JobStatus::Checking);
    assert_eq!(s.slots[0].bytes_left, 5 * 1100);
    // Finish the check; the job comes back for the real download.
    let mut checked = 0;
    for _ in 0..100 {
        let reqs = h
            .round(0, 50, |r| {
                if r.stat_only {
                    Reply::Exists
                } else {
                    Reply::Cancel
                }
            })
            .await;
        checked += reqs.iter().filter(|r| r.stat_only).count();
        if reqs.iter().any(|r| !r.stat_only) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(checked, 5);
    let reqs = h.round(0, 2, ok).await;
    assert_eq!(reqs.len(), 2);
    assert!(reqs.iter().all(|r| !r.stat_only));
    h.engine.shutdown().await.unwrap();
    drop(h);

    let mut h = Harness::start_in(dir, config, vec![spec(0, 0)], registry).await;
    let s = h.snapshot_where(|s| s.slots.len() == 1).await;
    assert_eq!(s.slots[0].status, JobStatus::Downloading);
    assert_eq!(s.slots[0].bytes_left, 3 * 1100);
    let job = h.serve_until_post(0, ok).await;
    assert!(!job.precheck);
    assert!(job.download_failure.is_none());
    assert_eq!(
        std::fs::read(job.work_dir.join("a.bin")).unwrap(),
        files[0].data
    );
    assert_eq!(
        std::fs::read(job.work_dir.join("b.bin")).unwrap(),
        files[1].data
    );
    assert!(!job.work_dir.join("a.1.bin").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_then_fetch_more_blocks_with_late_reports() {
    let mut h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    let data = FileSpec::new("data.rar", 3000, 1000);
    let index = FileSpec::with_data("set.par2", par2_index(&data.data, "data.rar"), 100_000);
    let vol = FileSpec::new("set.vol00+02.par2", 3000, 1000);
    h.post.responses.lock().unwrap().push_back(Box::new(|job| {
        let mut o = completed(job);
        o.status = JobStatus::Fetching;
        o.retry = Some(RetryRequest::FetchMoreBlocks {
            set: "set".into(),
            blocks: 2,
        });
        o
    }));
    let id = h.add("sfm", &[data, index, vol]).await;
    // First articles of all three files plus one more data article go out; only the data
    // and index first articles report before the user stops the job.
    let held = h.work.next_batch(ServerIdx(0), 4).await;
    assert_eq!(held.len(), 4);
    let (now, late): (Vec<_>, Vec<_>) = held
        .into_iter()
        .partition(|r| r.key.file <= 1 && r.key.index == 0);
    let outcomes = now.iter().map(|r| h.answer(0, r, Reply::Ok)).collect();
    h.work.report(outcomes);
    h.engine
        .set_priority(vec![id.clone()], Priority::Stop)
        .await
        .unwrap();
    let first = h.next_post_job().await;
    assert!(
        first
            .files
            .iter()
            .any(|f| f.path.to_string_lossy() == "data.rar")
    );
    // The stalled requests report late: ignored, nothing breaks.
    let outcomes = late.iter().map(|r| h.answer(0, r, Reply::Ok)).collect();
    h.work.report(outcomes);
    // Sent back for blocks: the volume downloads and the job completes.
    let second = h.serve_until_post(0, ok).await;
    assert_eq!(second.nzo_id, id);
    let vol = second
        .files
        .iter()
        .find(|f| f.path.to_string_lossy() == "set.vol00+02.par2")
        .expect("volume downloaded");
    assert_eq!(vol.size, 3000);
    let ev = h
        .wait_event(|e| matches!(e, Event::JobFinished { .. }))
        .await;
    assert!(matches!(
        ev,
        Event::JobFinished {
            status: JobStatus::Completed,
            ..
        }
    ));
    let s = h
        .snapshot_where(|s| s.slots.is_empty() && s.post_processing.is_empty())
        .await;
    assert!(s.slots.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_part_file_fails_job_instead_of_faking_it() {
    let mut h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    h.add(
        "lost",
        &[
            FileSpec::new("gone.bin", 2000, 1000),
            FileSpec::new("kept.bin", 1000, 1000),
        ],
    )
    .await;
    // gone.bin is reported written but its part file never appears.
    let job = h
        .serve_until_post(0, |r| {
            if r.key.file == 0 {
                Reply::Phantom
            } else {
                Reply::Ok
            }
        })
        .await;
    let failure = job.download_failure.clone().expect("job failed");
    assert!(
        failure.contains("Could not finish file gone.bin"),
        "{failure}"
    );
    let names: Vec<_> = job.files.iter().map(|f| f.path.clone()).collect();
    assert_eq!(names, vec![std::path::PathBuf::from("kept.bin")]);
    assert!(!job.work_dir.join("gone.bin").exists());
    let s = h.snapshot_where(|s| !s.warnings.is_empty()).await;
    assert!(s.warnings.iter().any(|w| w.text.contains("gone.bin")));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn penalised_server_is_waited_for() {
    let mut h = Harness::start(|_| {}, vec![spec(0, 0), spec(1, 1)]).await;
    h.work.server_event(
        ServerIdx(1),
        ServerEvent::Inactive {
            reason: "too many connections".into(),
            retry_after: Duration::from_secs(600),
        },
    );
    h.add("pen", &[FileSpec::new("p.bin", 1000, 1000)]).await;
    assert_eq!(h.round(0, 5, |_| Reply::NotFound).await.len(), 1);
    // Not missing: the penalised backup has not tried it yet.
    assert!(h.round(1, 5, ok).await.is_empty());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(h.post_jobs.try_recv().is_err());
    let s = h
        .snapshot_where(|s| s.servers.iter().any(|x| !x.active) && !s.slots.is_empty())
        .await;
    assert_eq!(s.slots[0].bytes_left, 1100);
    h.work.server_event(ServerIdx(1), ServerEvent::Active);
    assert_eq!(h.round(1, 5, ok).await.len(), 1);
    let job = h.next_post_job().await;
    assert_eq!(job.missing_articles, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn removing_a_job_closes_its_files() {
    let h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    let id = h.add("rm", &[FileSpec::new("r.bin", 3000, 1000)]).await;
    let served = h.round(0, 1, ok).await;
    assert_eq!(served.len(), 1);
    let in_flight = h.work.next_batch(ServerIdx(0), 1).await;
    assert_eq!(in_flight.len(), 1);
    let work_dir = served[0]
        .target
        .part_path
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    assert!(work_dir.exists());
    h.engine.delete_jobs(vec![id], true).await.unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        while work_dir.exists() || h.dl.closed.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("closed and removed");
    // A late report for the removed job is ignored.
    h.work.report(vec![ArticleOutcome {
        key: in_flight[0].key,
        server: ServerIdx(0),
        result: ArticleResult::Cancelled,
        wire_bytes: 0,
    }]);
    assert!(h.round(0, 10, ok).await.is_empty());
    assert!(!work_dir.exists());
}
