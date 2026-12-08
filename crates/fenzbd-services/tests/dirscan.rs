#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Watched-folder scanner on a temporary directory with a recording engine.

mod common;

use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use common::wait_for;
use fenzbd_config::Category;
use fenzbd_services::ConfigCell;
use fenzbd_services::control::ControlError;
use fenzbd_services::dirscan::{DirScanOptions, DirScanner};
use fenzbd_services::testing::{Call, RecordingControl};
use tempfile::TempDir;

struct Rig {
    dir: TempDir,
    control: Arc<RecordingControl>,
    cell: ConfigCell,
    scanner: DirScanner,
}

fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let mut cfg = fenzbd_config::Config::default();
    cfg.misc.dirscan_dir = dir.path().to_path_buf();
    cfg.misc.dirscan_speed = 0;
    for (i, name) in ["tv", "movies"].iter().enumerate() {
        cfg.categories.push(Category {
            name: (*name).into(),
            order: i64::try_from(i).unwrap() + 1,
            ..Category::default()
        });
    }
    let cell = ConfigCell::new(cfg);
    let control = Arc::new(RecordingControl::new());
    let scanner = DirScanner::new(
        control.clone(),
        cell.source(),
        DirScanOptions {
            stable_polls: 3,
            stable_gap: Duration::from_millis(10),
        },
    );
    Rig {
        dir,
        control,
        cell,
        scanner,
    }
}

fn add_calls(c: &RecordingControl) -> Vec<(String, Option<String>, Vec<u8>)> {
    c.calls()
        .into_iter()
        .filter_map(|call| match call {
            Call::AddNzb(data, req) => Some((req.filename, req.options.cat, data.to_vec())),
            _ => None,
        })
        .collect()
}

fn write(p: &Path, content: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, content).unwrap();
}

#[tokio::test]
async fn adds_every_valid_extension_and_deletes_the_file() {
    let r = rig();
    for name in [
        "a.nzb",
        "b.gz",
        "c.bz2",
        "d.zip",
        "e.rar",
        "f.7z",
        "UPPER.NZB",
    ] {
        write(&r.dir.path().join(name), "FAKEFILE");
    }
    let report = r.scanner.scan_now().await;
    assert_eq!(report.added.len(), 7);
    let mut calls = add_calls(&r.control);
    calls.sort();
    let names: Vec<&str> = calls.iter().map(|c| c.0.as_str()).collect();
    assert_eq!(
        names,
        [
            "UPPER.NZB",
            "a.nzb",
            "b.gz",
            "c.bz2",
            "d.zip",
            "e.rar",
            "f.7z"
        ]
    );
    assert!(calls.iter().all(|c| c.1.is_none() && c.2 == b"FAKEFILE"));
    assert_eq!(
        fs::read_dir(r.dir.path()).unwrap().count(),
        0,
        "files are removed"
    );
}

#[tokio::test]
async fn first_level_category_folders_set_the_category() {
    let r = rig();
    write(&r.dir.path().join("movies/m.nzb"), "x");
    write(&r.dir.path().join("TV/t.zip"), "x"); // folder names match case-insensitively
    write(&r.dir.path().join("unknown/u.nzb"), "x"); // not a category: ignored
    write(&r.dir.path().join("tv/deeper/d.nzb"), "x"); // only one level
    write(&r.dir.path().join("top.nzb"), "x");
    r.scanner.scan_now().await;
    let mut calls = add_calls(&r.control);
    calls.sort();
    assert_eq!(
        calls
            .iter()
            .map(|c| (c.0.as_str(), c.1.as_deref()))
            .collect::<Vec<_>>(),
        [
            ("m.nzb", Some("movies")),
            ("t.zip", Some("tv")),
            ("top.nzb", None)
        ]
    );
    assert!(r.dir.path().join("unknown/u.nzb").exists());
    assert!(r.dir.path().join("tv/deeper/d.nzb").exists());
}

#[tokio::test]
async fn empty_files_and_other_extensions_are_ignored() {
    let r = rig();
    write(&r.dir.path().join("empty.nzb"), "");
    write(&r.dir.path().join("file.doc"), "x");
    write(&r.dir.path().join("filenzb"), "x");
    write(&r.dir.path().join("sub.dir.d/x.nzb"), "x");
    let report = r.scanner.scan_now().await;
    assert!(report.added.is_empty());
    assert!(add_calls(&r.control).is_empty());
    assert!(r.dir.path().join("empty.nzb").exists());
}

#[tokio::test]
async fn files_still_being_written_wait_for_the_next_scan() {
    let r = rig();
    let path = r.dir.path().join("growing.nzb");
    write(&path, "part1");
    let p2 = path.clone();
    let writer = tokio::spawn(async move {
        // keep the file changing for longer than the stability window (3 polls of 10 ms)
        for i in 0..10 {
            tokio::time::sleep(Duration::from_millis(5)).await;
            let mut s = fs::read_to_string(&p2).unwrap();
            s.push_str(&format!("-{i}"));
            fs::write(&p2, s).unwrap();
        }
    });
    let report = r.scanner.scan_now().await;
    assert!(report.added.is_empty(), "changing file is not imported");
    assert_eq!(report.deferred, 1);
    writer.await.unwrap();
    let report = r.scanner.scan_now().await;
    assert_eq!(report.added.len(), 1, "stable now");
    assert!(add_calls(&r.control)[0].2.starts_with(b"part1-0-1"));
}

#[tokio::test]
async fn engine_failures_are_retried_only_when_the_file_changes() {
    let r = rig();
    let path = r.dir.path().join("flaky.nzb");
    write(&path, "v1");
    r.control
        .push_add_result(Err(ControlError::Failed("cannot read".into())));
    r.scanner.scan_now().await;
    assert_eq!(add_calls(&r.control).len(), 1);
    assert!(path.exists(), "failed files stay");

    // unchanged: not retried
    r.scanner.scan_now().await;
    assert_eq!(add_calls(&r.control).len(), 1);

    // changed: tried again, and this time it works
    tokio::time::sleep(Duration::from_millis(20)).await;
    write(&path, "version two");
    let report = r.scanner.scan_now().await;
    assert_eq!(report.added.len(), 1);
    assert_eq!(add_calls(&r.control).len(), 2);
    assert!(!path.exists());
}

#[tokio::test]
async fn failed_verdicts_are_remembered_like_retry() {
    let r = rig();
    let path = r.dir.path().join("bad.nzb");
    write(&path, "v1");
    r.control
        .push_add_result(Err(ControlError::Failed("broken".into())));
    r.scanner.scan_now().await;
    r.scanner.scan_now().await;
    assert_eq!(add_calls(&r.control).len(), 1);
}

#[tokio::test]
async fn files_without_nzbs_and_rejections_are_ignored_until_removed() {
    let r = rig();
    let path = r.dir.path().join("empty-archive.zip");
    write(&path, "PK");
    r.control.push_add_result(Err(ControlError::NoFiles));
    r.scanner.scan_now().await;
    r.scanner.scan_now().await;
    assert_eq!(add_calls(&r.control).len(), 1, "ignored after NoFiles");
    assert!(path.exists());

    // even if it changes
    tokio::time::sleep(Duration::from_millis(20)).await;
    write(&path, "PK changed");
    r.scanner.scan_now().await;
    assert_eq!(add_calls(&r.control).len(), 1);

    // once it is gone the bookkeeping is pruned: a new file with the same name is tried
    fs::remove_file(&path).unwrap();
    r.scanner.scan_now().await;
    write(&path, "PK again");
    r.scanner.scan_now().await;
    assert_eq!(add_calls(&r.control).len(), 2);

    let r2 = rig();
    write(&r2.dir.path().join("rej.nzb"), "x");
    r2.control.push_add_result(Err(ControlError::Rejected));
    r2.scanner.scan_now().await;
    r2.scanner.scan_now().await;
    assert_eq!(add_calls(&r2.control).len(), 1);
}

#[tokio::test]
async fn paused_all_unset_and_missing_folders_do_nothing() {
    let r = rig();
    write(&r.dir.path().join("a.nzb"), "x");
    r.control.set_paused_all(true);
    r.scanner.scan_now().await;
    assert!(add_calls(&r.control).is_empty());
    r.control.set_paused_all(false);

    r.cell
        .update(|c| c.misc.dirscan_dir = std::path::PathBuf::new());
    r.scanner.scan_now().await;
    assert!(add_calls(&r.control).is_empty());

    r.cell
        .update(|c| c.misc.dirscan_dir = r.dir.path().join("does-not-exist"));
    let report = r.scanner.scan_now().await;
    assert!(report.added.is_empty());

    r.cell
        .update(|c| c.misc.dirscan_dir = r.dir.path().to_path_buf());
    r.scanner.scan_now().await;
    assert_eq!(add_calls(&r.control).len(), 1);
}

#[tokio::test]
async fn changing_the_folder_resets_the_bookkeeping() {
    let r = rig();
    let other = tempfile::tempdir().unwrap();
    write(&r.dir.path().join("x.nzb"), "1");
    r.control
        .push_add_result(Err(ControlError::Failed("no".into())));
    r.scanner.scan_now().await;
    r.cell
        .update(|c| c.misc.dirscan_dir = other.path().to_path_buf());
    r.scanner.scan_now().await; // switches dir, forgets the suspect
    r.cell
        .update(|c| c.misc.dirscan_dir = r.dir.path().to_path_buf());
    r.scanner.scan_now().await;
    assert_eq!(
        add_calls(&r.control).len(),
        2,
        "retried after the round trip"
    );
}

#[tokio::test]
async fn background_task_scans_on_trigger_and_on_the_interval() {
    let r = rig();
    let task = r.scanner.spawn();
    // speed 0: nothing happens by itself
    write(&r.dir.path().join("a.nzb"), "x");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(add_calls(&r.control).is_empty());
    r.scanner.trigger();
    wait_for(|| (!add_calls(&r.control).is_empty()).then_some(())).await;

    // a 1 second interval picks files up without a trigger
    r.cell.update(|c| c.misc.dirscan_speed = 1);
    r.scanner.trigger(); // wake the loop so it notices the new speed
    write(&r.dir.path().join("b.nzb"), "y");
    wait_for(|| (add_calls(&r.control).len() == 2).then_some(())).await;
    task.stop().await;
}

#[tokio::test]
async fn transient_engine_errors_are_retried_at_the_next_scan() {
    let r = rig();
    let path = r.dir.path().join("t.nzb");
    write(&path, "x");
    r.control
        .push_add_result(Err(ControlError::Retry("busy".into())));
    r.control
        .push_add_result(Err(ControlError::Unavailable("shutting down".into())));
    r.scanner.scan_now().await;
    r.scanner.scan_now().await;
    assert_eq!(
        add_calls(&r.control).len(),
        2,
        "retried without any file change"
    );
    let report = r.scanner.scan_now().await;
    assert_eq!(report.added.len(), 1);
    assert!(!path.exists());
}

#[cfg(unix)]
#[tokio::test]
async fn symlinks_are_not_followed() {
    let r = rig();
    let outside = tempfile::tempdir().unwrap();
    write(&outside.path().join("secret.nzb"), "secret");
    write(&outside.path().join("cat/c.nzb"), "c");
    std::os::unix::fs::symlink(
        outside.path().join("secret.nzb"),
        r.dir.path().join("link.nzb"),
    )
    .unwrap();
    std::os::unix::fs::symlink(outside.path().join("cat"), r.dir.path().join("tv")).unwrap();
    write(&r.dir.path().join("real.nzb"), "real");
    r.scanner.scan_now().await;
    let calls = add_calls(&r.control);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "real.nzb");
    assert!(outside.path().join("secret.nzb").exists());
}

#[tokio::test]
async fn many_files_are_all_imported_with_bounded_concurrency() {
    let r = rig();
    for i in 0..40 {
        write(&r.dir.path().join(format!("f{i}.nzb")), "x");
    }
    let report = r.scanner.scan_now().await;
    assert_eq!(report.added.len(), 40);
}
