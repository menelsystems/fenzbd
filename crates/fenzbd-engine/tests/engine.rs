//! End-to-end tests of the engine actor with a hand-driven fake downloader.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{FileSpec, Harness, Registry, Reply, completed, spec};
use fenzbd_core::post::RetryRequest;
use fenzbd_core::work::WorkSource;
use fenzbd_core::{Event, JobStatus, Priority, ServerIdx};
use fenzbd_engine::{AddError, AddOptions, DupeAction, SortDirection, SortField, SwitchWith};
use fenzbd_store::HistoryQuery;

fn ok(_: &fenzbd_core::work::ArticleRequest) -> Reply {
    Reply::Ok
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn download_complete_renames_and_hands_to_postproc() {
    let mut h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    let mut obf = FileSpec::new("a1b2c3d4e5.bin", 2500, 1000);
    obf.yenc_name = Some("Nice Movie.mkv".into());
    let id = h
        .add(
            "job",
            &[
                FileSpec::new("release.rar", 3500, 1000),
                obf,
                FileSpec::new("release.nfo", 300, 1000),
            ],
        )
        .await;
    let snap = h.snapshot_where(|s| s.slots.len() == 1).await;
    assert_eq!(snap.slots[0].nzo_id, id);
    assert_eq!(snap.slots[0].status, JobStatus::Downloading);
    assert_eq!(snap.slots[0].bytes, (4 + 3 + 1) * 100 + 3500 + 2500 + 300);

    // First batch: the first article of every file, in NZB order.
    let first = h.round(0, 3, ok).await;
    assert!(first.iter().all(|r| r.first_of_file && r.key.index == 0));
    let served = h.drain(0, ok).await;
    assert_eq!(served + 3, 4 + 3 + 1);

    let job = h.next_post_job().await;
    assert_eq!(job.nzo_id, id);
    assert!(job.download_failure.is_none());
    let names: Vec<String> = job
        .files
        .iter()
        .map(|f| f.path.to_string_lossy().into_owned())
        .collect();
    // Download order: "a1b2…" sorts before the "release" group (main rar before the nfo).
    assert_eq!(names, vec!["Nice Movie.mkv", "release.rar", "release.nfo"]);
    let rar = &job.files[1];
    assert_eq!(rar.size, 3500);
    let content = std::fs::read(job.work_dir.join("release.rar")).unwrap();
    assert_eq!(rar.crc32, Some(crc32fast::hash(&content)));
    assert!(job.work_dir.join("Nice Movie.mkv").exists());
    assert!(job.nzb_path.as_ref().unwrap().exists());
    assert_eq!(h.dl.closed.lock().unwrap().len(), 3);
    assert!(job.download_log.is_empty() || job.download_log[0].starts_with("Downloaded in"));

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
    h.engine.flush().await.unwrap();
    let (rows, total) = h.store.history(&HistoryQuery::default()).unwrap();
    assert_eq!(total, 1);
    assert_eq!(rows[0].nzo_id, id);
    assert_eq!(rows[0].status, JobStatus::Completed);
    assert!(h.store.load_queue().unwrap().is_empty());
    h.snapshot_where(|s| s.slots.is_empty() && s.post_processing.is_empty())
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn backup_server_fills_in_and_missing_counts() {
    let mut h = Harness::start(|_| {}, vec![spec(0, 0), spec(1, 1)]).await;
    h.add("fb", &[FileSpec::new("data.bin", 4000, 1000)]).await;
    // Backup server gets nothing while the primary has not tried.
    assert!(h.round(1, 10, ok).await.is_empty());
    // Primary misses segments 1 and 2.
    let missing = |r: &fenzbd_core::work::ArticleRequest| {
        if r.key.index == 1 || r.key.index == 2 {
            Reply::NotFound
        } else {
            Reply::Ok
        }
    };
    h.drain(0, missing).await;
    // Backup has segment 1, not segment 2.
    let reqs = h
        .round(1, 10, |r| {
            if r.key.index == 1 {
                Reply::Ok
            } else {
                Reply::NotFound
            }
        })
        .await;
    let mut idx: Vec<u32> = reqs.iter().map(|r| r.key.index).collect();
    idx.sort_unstable();
    assert_eq!(idx, vec![1, 2]);
    let job = h.next_post_job().await;
    assert_eq!(job.missing_articles, 1);
    assert_eq!(job.files[0].missing_articles, 1);
    assert_eq!(job.files[0].crc32, None);
    assert_eq!(job.files[0].size, 4000, "padded to the yEnc size");
    assert!(job.download_failure.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hopeless_job_is_aborted() {
    let mut h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    h.add("hope", &[FileSpec::new("big.bin", 20_000, 1000)])
        .await;
    h.drain(0, |_| Reply::NotFound).await;
    let job = h.next_post_job().await;
    assert_eq!(
        job.download_failure.as_deref(),
        Some("Aborted, cannot be completed - https://sabnzbd.org/not-complete")
    );
    let ev = h
        .wait_event(|e| matches!(e, Event::JobFinished { .. }))
        .await;
    assert!(matches!(
        ev,
        Event::JobFinished {
            status: JobStatus::Failed,
            ..
        }
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pause_resume_and_force() {
    let h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    let a = h.add("pa", &[FileSpec::new("a.bin", 3000, 1000)]).await;
    h.engine.pause().await.unwrap();
    h.snapshot_where(|s| s.paused).await;
    assert!(h.round(0, 10, ok).await.is_empty());
    assert!(*h.dl.disconnects.lock().unwrap() >= 1);

    // A forced job downloads while paused.
    let b = h.add("pb", &[FileSpec::new("b.bin", 2000, 1000)]).await;
    h.engine
        .set_priority(vec![b.clone()], Priority::Force)
        .await
        .unwrap();
    let reqs = h.round(0, 10, |_| Reply::Cancel).await;
    assert!(!reqs.is_empty());
    // Force goes first (`snapshot_where` fails the test if that never shows up).
    h.snapshot_where(|s| s.slots.len() == 2 && s.slots[0].nzo_id == b)
        .await;

    // Paused job is skipped even after a global resume.
    h.engine
        .set_priority(vec![b.clone()], Priority::Normal)
        .await
        .unwrap();
    h.engine
        .pause_jobs(vec![a.clone(), b.clone()])
        .await
        .unwrap();
    h.engine.resume().await.unwrap();
    assert!(h.round(0, 10, ok).await.is_empty());
    h.engine.resume_jobs(vec![a.clone()]).await.unwrap();
    let reqs = h.round(0, 10, |_| Reply::Cancel).await;
    assert!(!reqs.is_empty());
    assert!(reqs.iter().all(|r| r.key.job == reqs[0].key.job));

    // Timed pause resumes by itself.
    h.engine
        .pause_for(Duration::from_millis(800))
        .await
        .unwrap();
    let s = h.snapshot_where(|s| s.paused_until.is_some()).await;
    assert!(s.paused);
    h.snapshot_where(|s| !s.paused).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn wait_for_work_wakes_on_add() {
    let h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    assert!(h.work.next_batch(ServerIdx(0), 5).await.is_empty());
    let work = Arc::clone(&h.work);
    let waiter = tokio::spawn(async move {
        // Same task as the empty next_batch would be in a real connection; here a fresh task
        // must still wake on the next change.
        work.wait_for_work().await;
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    h.add("w", &[FileSpec::new("w.bin", 100, 1000)]).await;
    tokio::time::timeout(Duration::from_secs(2), waiter)
        .await
        .expect("woken")
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queue_ordering_operations() {
    let h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    let a = h.add("charlie", &[FileSpec::new("c.bin", 300, 100)]).await;
    let b = h.add("alpha", &[FileSpec::new("a.bin", 100, 100)]).await;
    let c = h.add("bravo", &[FileSpec::new("b.bin", 200, 100)]).await;
    let order = |s: &fenzbd_engine::QueueSnapshot| {
        s.slots.iter().map(|x| x.nzo_id.clone()).collect::<Vec<_>>()
    };
    h.snapshot_where(|s| s.slots.len() == 3).await;

    assert_eq!(
        h.engine
            .set_priority(vec![c.clone()], Priority::High)
            .await
            .unwrap(),
        Some(0)
    );
    let s = h
        .snapshot_where(|s| s.slots.first().is_some_and(|x| x.nzo_id == c))
        .await;
    assert_eq!(order(&s), vec![c.clone(), a.clone(), b.clone()]);

    assert_eq!(h.engine.move_job(b.clone(), 1).await.unwrap(), Some(1));
    // switch b onto c (High): b adopts High and takes position 0.
    let r = h
        .engine
        .switch(b.clone(), SwitchWith::Job(c.clone()))
        .await
        .unwrap();
    assert_eq!(r, Some((0, Priority::High)));
    let s = h.snapshot_where(|s| s.slots[0].nzo_id == b).await;
    assert_eq!(order(&s), vec![b.clone(), c.clone(), a.clone()]);

    h.engine
        .set_priority(vec![b.clone()], Priority::Normal)
        .await
        .unwrap();
    h.engine
        .set_priority(vec![c.clone()], Priority::Normal)
        .await
        .unwrap();
    h.engine
        .sort(SortField::Name, SortDirection::Asc)
        .await
        .unwrap();
    let s = h
        .snapshot_where(|s| s.slots[0].nzo_id == b && s.slots[1].nzo_id == c)
        .await;
    assert_eq!(order(&s), vec![b.clone(), c.clone(), a.clone()]);
    h.engine
        .sort(SortField::Size, SortDirection::Desc)
        .await
        .unwrap();
    let s = h.snapshot_where(|s| s.slots[0].nzo_id == a).await;
    assert_eq!(order(&s), vec![a.clone(), c.clone(), b.clone()]);

    assert_eq!(
        h.engine
            .switch(a.clone(), SwitchWith::Job(a.clone()))
            .await
            .unwrap(),
        None
    );
    let removed = h.engine.delete_jobs(vec![c.clone()], true).await.unwrap();
    assert_eq!(removed, vec![c.clone()]);
    let s = h.snapshot_where(|s| s.slots.len() == 2).await;
    assert_eq!(order(&s), vec![a.clone(), b.clone()]);
    h.engine.flush().await.unwrap();
    assert_eq!(h.store.job_order().unwrap(), vec![a, b]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn restart_resumes_from_store() {
    let dir = Arc::new(tempfile::tempdir().unwrap());
    let config = common::base_config(dir.path());
    let registry = Registry::default();
    let h = Harness::start_in(
        Arc::clone(&dir),
        config.clone(),
        vec![spec(0, 0)],
        registry.clone(),
    )
    .await;
    let id = h
        .add(
            "rs",
            &[
                FileSpec::new("one.bin", 3000, 1000),
                FileSpec::new("two.bin", 2000, 1000),
            ],
        )
        .await;
    // Serve the two first articles and the first file's second article, fail its third on
    // the only server.
    h.round(0, 2, ok).await;
    h.round(0, 1, ok).await;
    h.round(0, 1, |_| Reply::NotFound).await;
    h.engine.shutdown().await.unwrap();
    drop(h);

    let mut h = Harness::start_in(dir, config, vec![spec(0, 0)], registry).await;
    let snap = h.snapshot_where(|s| s.slots.len() == 1).await;
    assert_eq!(snap.slots[0].nzo_id, id);
    assert_eq!(
        snap.slots[0].bytes_left, 1100,
        "only two.bin's second article is left"
    );
    let served = h.drain(0, ok).await;
    assert_eq!(served, 1);
    let job = h.next_post_job().await;
    assert_eq!(job.missing_articles, 1);
    let names: Vec<_> = job.files.iter().map(|f| f.path.clone()).collect();
    let one = job
        .files
        .iter()
        .find(|f| f.path.to_string_lossy() == "one.bin")
        .unwrap_or_else(|| panic!("{names:?}"));
    assert_eq!(one.missing_articles, 1);
    assert_eq!(one.size, 3000);
    let two = std::fs::read(job.work_dir.join("two.bin")).unwrap();
    assert_eq!(two.len(), 2000);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn duplicates_detected_in_queue_and_history() {
    let mut h = Harness::start(|c| c.no_dupes = DupeAction::Discard, vec![spec(0, 0)]).await;
    let files = [FileSpec::new("d.bin", 500, 1000)];
    let nzb = h.registry.nzb("dup", &files);
    let first = h
        .engine
        .add_nzb(nzb.clone(), "Dup.Job.nzb", AddOptions::default())
        .await
        .unwrap();
    // Same NZB while the first is queued: an alternative, added paused.
    let second = h
        .engine
        .add_nzb(nzb.clone(), "Dup.Job.nzb", AddOptions::default())
        .await
        .unwrap();
    let s = h.snapshot_where(|s| s.slots.len() == 2).await;
    assert_eq!(s.slots[1].nzo_id, second[0]);
    assert_eq!(s.slots[1].status, JobStatus::Paused);
    assert_eq!(s.slots[1].labels, vec!["ALTERNATIVE".to_string()]);
    h.engine.delete_jobs(second, true).await.unwrap();

    h.drain(0, ok).await;
    let job = h.next_post_job().await;
    assert_eq!(job.nzo_id, first[0]);
    h.wait_event(|e| matches!(e, Event::JobFinished { .. }))
        .await;
    h.engine.flush().await.unwrap();
    let err = h
        .engine
        .add_nzb(nzb, "Dup.Job.nzb", AddOptions::default())
        .await
        .unwrap_err();
    assert!(matches!(err, AddError::Duplicate(_)), "{err}");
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
async fn par2_volumes_postponed_until_damage() {
    let mut h = Harness::start(|c| c.fail_hopeless = false, vec![spec(0, 0)]).await;
    let data = FileSpec::new("data.rar", 10_000, 1000);
    let index = FileSpec::with_data("set.par2", par2_index(&data.data, "data.rar"), 100_000);
    let vol1 = FileSpec::new("set.vol00+01.par2", 2000, 1000);
    let vol2 = FileSpec::new("set.vol01+02.par2", 4000, 1000);
    h.add("par", &[data, index, vol1, vol2]).await;
    let s = h.snapshot_where(|s| s.slots.len() == 1).await;
    assert_eq!(
        s.slots[0].bytes,
        10 * 1100
            + h.registry
                .0
                .lock()
                .unwrap()
                .values()
                .find(|a| a.file.subject_name == "set.par2")
                .unwrap()
                .len as u64
            + 100
    );

    // First articles of all four files, then the index and data — never the rest of the vols.
    let first = h.round(0, 4, ok).await;
    assert_eq!(first.len(), 4);
    let reqs = h
        .round(0, 100, |r| {
            if r.key.file == 0 && r.key.index == 5 {
                Reply::NotFound
            } else {
                Reply::Ok
            }
        })
        .await;
    assert!(reqs.iter().all(|r| r.key.file <= 1), "vols stay postponed");
    // The failed article triggers a prospective add: vol articles are now dispatched.
    let reqs = h.round(0, 100, ok).await;
    let vol_files: std::collections::BTreeSet<u32> = reqs.iter().map(|r| r.key.file).collect();
    assert!(
        vol_files.contains(&2) || vol_files.contains(&3),
        "{vol_files:?}"
    );
    let job = h.serve_until_post(0, ok).await;
    let names: Vec<String> = job
        .files
        .iter()
        .map(|f| f.path.to_string_lossy().into_owned())
        .collect();
    assert!(names.contains(&"set.par2".to_string()));
    assert!(names.contains(&"data.rar".to_string()));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fetch_more_blocks_requeues_job() {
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
    let id = h.add("fmb", &[data, index, vol]).await;
    h.drain(0, ok).await;
    let first = h.next_post_job().await;
    let postponed: Vec<_> = first
        .files
        .iter()
        .filter(|f| f.size == 0 && f.is_par2)
        .collect();
    assert_eq!(
        postponed.len(),
        1,
        "postponed volume listed for post-processing"
    );
    // Back in the queue: the volume's remaining articles are served. Wait for the work, not
    // for a snapshot shape: the job is listed before it is handed back to the downloader.
    let s = h.snapshot_where(|s| s.slots.len() == 1).await;
    assert_eq!(s.slots[0].nzo_id, id);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let mut served = 0;
    while served < 2 && std::time::Instant::now() < deadline {
        served += h.drain(0, ok).await;
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(served, 2);
    let second = h.next_post_job().await;
    assert!(
        second
            .files
            .iter()
            .any(|f| f.path.to_string_lossy() == "set.vol00+02.par2" && f.size == 3000)
    );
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
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn connection_failures_and_files_api() {
    let h = Harness::start(|_| {}, vec![spec(0, 0), spec(1, 1)]).await;
    let id = h
        .add(
            "cf",
            &[
                FileSpec::new("x.bin", 2000, 1000),
                FileSpec::new("y.bin", 1000, 1000),
            ],
        )
        .await;
    // Connection failures don't mark the server tried: the primary keeps getting the article.
    for _ in 0..3 {
        let reqs = h.round(0, 1, |_| Reply::ConnFail).await;
        assert_eq!(reqs.len(), 1);
    }
    let files = h.engine.files(id.clone()).await.unwrap().unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].filename, "x.bin");
    assert_eq!(files[0].status.as_str(), "queued");
    let removed = h
        .engine
        .delete_files(id.clone(), vec![files[1].nzf_id.clone()])
        .await
        .unwrap();
    assert_eq!(removed.len(), 1);
    let s = h
        .snapshot_where(|s| s.slots.first().is_some_and(|x| x.file_count == 1))
        .await;
    assert_eq!(s.slots[0].bytes, 2200);
    assert!(
        h.engine
            .files(fenzbd_core::NzoId::new("nope"))
            .await
            .unwrap()
            .is_none()
    );
}

/// Read-your-writes: once an add returns, the published snapshot already has the job. The
/// URL grabber checks a placeholder in the snapshot right after creating it; with the
/// snapshot lagging up to one tick it saw "no such job" and dropped every URL.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adds_are_in_the_snapshot_when_they_return() {
    let h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    for _ in 0..20 {
        let id_url = h
            .engine
            .add_url_placeholder("http://x/y.nzb", AddOptions::default())
            .await
            .unwrap();
        assert!(
            h.engine
                .snapshot()
                .borrow()
                .slots
                .iter()
                .any(|s| s.nzo_id == id_url),
            "placeholder missing from the snapshot"
        );
        let id = h.add("ryw", &[FileSpec::new("a.bin", 100, 1000)]).await;
        assert!(
            h.engine
                .snapshot()
                .borrow()
                .slots
                .iter()
                .any(|s| s.nzo_id == id),
            "added job missing from the snapshot"
        );
        assert!(h.engine.fail_url(&id_url, "gone").await.unwrap());
        assert!(
            !h.engine
                .snapshot()
                .borrow()
                .slots
                .iter()
                .any(|s| s.nzo_id == id_url),
            "failed placeholder still in the snapshot"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn url_placeholder_then_fulfil() {
    let mut h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    let id = h
        .engine
        .add_url_placeholder("http://x/y.nzb", AddOptions::default())
        .await
        .unwrap();
    let s = h.snapshot_where(|s| s.slots.len() == 1).await;
    assert_eq!(s.slots[0].status, JobStatus::Grabbing);
    assert!(h.round(0, 10, ok).await.is_empty());
    let nzb = h.registry.nzb("url", &[FileSpec::new("u.bin", 100, 1000)]);
    let ids = h.engine.fulfil_url(&id, nzb, "y.nzb").await.unwrap();
    assert_eq!(ids, vec![id.clone()]);
    h.drain(0, ok).await;
    let job = h.next_post_job().await;
    assert_eq!(job.nzo_id, id);
    assert_eq!(job.url.as_deref(), Some("http://x/y.nzb"));

    let id2 = h
        .engine
        .add_url_placeholder("http://x/z.nzb", AddOptions::default())
        .await
        .unwrap();
    assert!(h.engine.fail_url(&id2, "404").await.unwrap());
    h.engine.flush().await.unwrap();
    let rec = h.store.history_get(&id2).unwrap().unwrap();
    assert_eq!(rec.report, "future");
    assert_eq!(rec.status, JobStatus::Failed);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stop_priority_ends_job_with_partial_files() {
    let mut h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    let id = h
        .add(
            "stop",
            &[
                FileSpec::new("a.bin", 3000, 1000),
                FileSpec::new("b.bin", 3000, 1000),
            ],
        )
        .await;
    // Only the first articles arrive, then the user stops the job.
    h.round(0, 2, ok).await;
    h.engine
        .set_priority(vec![id.clone()], Priority::Stop)
        .await
        .unwrap();
    let job = h.next_post_job().await;
    assert_eq!(job.nzo_id, id);
    assert_eq!(job.files.len(), 2);
    assert!(job.work_dir.join("a.bin").exists());
    // Nothing more is handed out for it.
    assert!(h.round(0, 10, ok).await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn quota_exhaustion_pauses_and_stats_are_stored() {
    use fenzbd_engine::Clock;
    let h = Harness::start(
        |c| {
            c.quota = Some(fenzbd_engine::QuotaConfig {
                size: 2000,
                period: fenzbd_engine::QuotaPeriod::Month,
                day: 1,
                hour: 0,
                minute: 0,
                resume: false,
            });
        },
        vec![spec(0, 0)],
    )
    .await;
    h.add("q", &[FileSpec::new("q.bin", 5000, 1000)]).await;
    h.round(0, 2, ok).await;
    let s = h.snapshot_where(|s| s.paused).await;
    assert!(s.quota_left <= 0);
    assert!(h.round(0, 10, ok).await.is_empty());
    h.engine.reset_quota().await.unwrap();
    h.engine.resume().await.unwrap();
    h.snapshot_where(|s| !s.paused).await;
    assert!(!h.round(0, 1, ok).await.is_empty());
    h.engine.shutdown().await.unwrap();
    let p = fenzbd_store::Periods {
        today: fenzbd_engine::SystemClock.local_day(common::NOW),
        week_start: "1970-01-01".into(),
        month_start: "1970-01-01".into(),
    };
    let stats = h.store.server_stats(&p).unwrap();
    assert_eq!(stats.servers["server0"].total, 3 * 1100);
    assert_eq!(
        stats.servers["server0"]
            .articles_tried
            .values()
            .sum::<u64>(),
        3
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn article_map_shows_delivering_server_and_missing() {
    let h = Harness::start(|_| {}, vec![spec(0, 0), spec(1, 1)]).await;
    let id = h
        .add(
            "map",
            &[
                FileSpec::new("a.rar", 4000, 1000),
                FileSpec::new("b.r00", 3000, 1000),
            ],
        )
        .await;
    assert!(
        h.engine
            .article_map(&fenzbd_core::NzoId::new("nope"))
            .await
            .is_none()
    );
    // First articles of both files from the primary, then a.rar #1/#2 missing there, #3 ok.
    h.round(0, 2, ok).await;
    h.round(0, 3, |r| {
        if r.key.file == 0 && r.key.index != 3 {
            Reply::NotFound
        } else {
            Reply::Ok
        }
    })
    .await;
    // The backup has a.rar #1 but not #2.
    h.round(1, 10, |r| {
        if r.key.index == 1 {
            Reply::Ok
        } else {
            Reply::NotFound
        }
    })
    .await;
    let mut map = h.engine.article_map(&id).await.unwrap();
    for _ in 0..100 {
        if map.counts.missing == 1 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        map = h.engine.article_map(&id).await.unwrap();
    }
    assert_eq!(map.servers.len(), 2);
    assert_eq!(map.servers[1].idx, ServerIdx(1));
    // a.rar: primary, backup, missing, primary; b.r00: primary, then two waiting.
    assert_eq!(map.states, vec![4, 5, 2, 4, 4, 0, 0]);
    assert_eq!(map.counts.by_server, vec![3, 1]);
    assert_eq!(
        (map.counts.waiting, map.counts.in_flight, map.counts.done),
        (2, 0, 4)
    );
    assert_eq!(map.repair.missing_articles, 1);
    assert_eq!(map.repair.blocks_needed, 3);
    assert_eq!(map.repair.volumes_postponed, 0);
    assert_eq!(
        (map.archive, map.archive_volumes),
        (Some(fenzbd_engine::ArchiveType::Rar), 2)
    );
    // The snapshot carries the per-job numbers the overview needs.
    let snap = h
        .snapshot_where(|s| s.slots.first().is_some_and(|j| j.articles_done == 5))
        .await;
    assert_eq!(snap.slots[0].article_count, 7);
}

/// Live updates are driven by snapshot changes, so an engine that isn't doing anything must
/// not publish: not idle, and not during a timed pause (a deadline, not a countdown).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn idle_engine_publishes_nothing() {
    let h = Harness::start(|_| {}, vec![spec(0, 0)]).await;
    h.engine.pause_for(Duration::from_secs(600)).await.unwrap();
    let mut rx = h.engine.snapshot();
    h.snapshot_where(|s| s.paused_until.is_some()).await;
    // Let the tick settle anything pending, then watch a few more ticks.
    tokio::time::sleep(Duration::from_millis(600)).await;
    rx.mark_unchanged();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(!rx.has_changed().unwrap(), "snapshot changed while idle");
}
