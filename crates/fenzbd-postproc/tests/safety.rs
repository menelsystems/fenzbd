//! Data-safety behaviour: shared category folders, sample heuristics, failed moves, stale
//! folders, NZB hand-over failures and the unwanted-extension override.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;

use common::*;
use fenzbd_core::JobStatus;
use fenzbd_postproc::CategoryDir;

fn cat(name: &str, dir: &str, flat: bool) -> CategoryDir {
    CategoryDir {
        name: name.into(),
        dir: dir.into(),
        no_job_folder: flat,
    }
}

#[tokio::test]
async fn shared_category_folder_is_left_alone() {
    let env = Env::new();
    let shared = env.complete.join("Flat");
    fs::create_dir_all(shared.join("other-job")).unwrap();
    fs::write(shared.join("foreign-sample.mkv"), b"x").unwrap();
    fs::write(shared.join("other-job/keep.txt"), b"x").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            shared.join("foreign-sample.mkv"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
    }
    let mut cfg = env.config();
    cfg.categories = vec![cat("*", "", false), cat("flat", "Flat", true)];
    cfg.ignore_samples = true;
    cfg.permissions = Some(0o700);
    let mut job = env.job("Flat.Job");
    job.category = "flat".into();
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "Some.Movie-sample.mkv", &blob(50, 2));
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(
        ls(&shared),
        ["Some.Movie.mkv", "foreign-sample.mkv", "other-job"].map(String::from)
    );
    assert!(shared.join("other-job/keep.txt").exists());
    assert_eq!(out.storage, shared.join("Some.Movie.mkv"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &std::path::Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode(&shared.join("foreign-sample.mkv")),
            0o755,
            "foreign file untouched"
        );
        assert_eq!(
            mode(&shared.join("other-job")),
            0o755 & mode(&shared.join("other-job"))
        );
        assert_eq!(mode(&shared.join("Some.Movie.mkv")), 0o700 & !0o111);
    }
}

#[tokio::test]
async fn shared_folder_with_several_files_reports_the_folder() {
    let env = Env::new();
    let mut cfg = env.config();
    cfg.categories = vec![cat("*", "", false), cat("flat", "Flat", true)];
    let mut job = env.job("Flat.Two");
    job.category = "flat".into();
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "Other.File.txt", b"x");
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.storage, env.complete.join("Flat"));
}

#[tokio::test]
async fn name_match_does_not_delete_real_movies() {
    let env = Env::new();
    let mut job = env.job("Proof.Job");
    let big = job.work_dir.join("Proof.of.Life.mkv");
    add_file(&mut job, "Proof.of.Life.mkv", &[]);
    let f = fs::OpenOptions::new().write(true).open(&big).unwrap();
    f.set_len(200 * 1024 * 1024).unwrap();
    // Close it, as the downloader has by post-processing time. An open handle can leave the
    // size NTFS reports for the path stale.
    drop(f);
    add_file(&mut job, "Readme.txt", b"hi");
    let mut cfg = env.config();
    cfg.ignore_samples = true;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert!(env.complete.join("Proof.Job/Proof.of.Life.mkv").exists());
}

#[tokio::test]
async fn failed_move_fails_the_job_and_keeps_files() {
    let env = Env::new();
    // The category folder cannot be created: a file is in the way.
    fs::write(env.complete.join("Blocked"), b"file").unwrap();
    let mut cfg = env.config();
    cfg.categories = vec![cat("*", "", false), cat("blocked", "Blocked", false)];
    let mut job = env.job("Move.Fail");
    job.category = "blocked".into();
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "b.txt", b"b");
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert!(stage_has(&out, "Unpack", "Failed moving"));
    assert!(env.incomplete.join("Move.Fail/Some.Movie.mkv").exists());
    assert_eq!(fs::read(env.complete.join("Blocked")).unwrap(), b"file");
}

#[tokio::test]
async fn stale_unpack_folder_is_reused() {
    let env = Env::new();
    let stale = env.complete.join("_UNPACK_Stale.Job");
    fs::create_dir_all(&stale).unwrap();
    fs::write(stale.join("partial.bin"), b"half").unwrap();
    let mut job = env.job("Stale.Job");
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "b.txt", b"b");
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(ls(&env.complete), ["Stale.Job"]);
    assert_eq!(
        ls(&env.complete.join("Stale.Job")),
        ["Some.Movie.mkv", "b.txt"]
    );
}

#[tokio::test]
async fn nzb_handover_failure_fails_the_job() {
    let env = Env::new();
    let mut job = env.job("Nzb.Fail");
    add_file(&mut job, "other.nzb", b"<nzb/>");
    // A file where the hand-over folder should be.
    fs::write(job.work_dir.join("__ADMIN__/new_nzbs"), b"in the way").unwrap();
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(
        out.fail_message,
        "Failed to hand over NZB file to the queue"
    );
    assert!(out.new_nzbs.is_empty());
    assert!(stage_has(&out, "Download", "Failed moving"));
    // The NZB was not lost: it is still in the unpack folder.
    let remaining = ls(&env.complete);
    assert_eq!(remaining.len(), 1, "{remaining:?}");
}

#[tokio::test]
async fn unwanted_override_keeps_files() {
    let env = Env::new();
    let mut job = env.job("Override.Job");
    job.unwanted_ext_override = true;
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "tool.exe", b"MZ");
    let mut cfg = env.config();
    cfg.unwanted_extensions = vec!["exe".into()];
    cfg.action_on_unwanted_extensions = 2;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(
        ls(&env.complete.join("Override.Job")),
        ["Some.Movie.mkv", "tool.exe"]
    );
}

#[cfg(unix)]
#[tokio::test]
async fn full_script_environment() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    let p = env.scripts.join("env.sh");
    fs::write(
        &p,
        "#!/bin/sh\nenv | grep '^SAB_' | cut -d= -f1 | LC_ALL=C sort | tr '\\n' ' '\n",
    )
    .unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    let mut job = env.job("Env.Job");
    job.script = Some("env.sh".into());
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "b.txt", b"b");
    let (out, _) = run(env.config(), job).await;
    let got = out.script_log.unwrap();
    let mut expected: Vec<&str> =
        "BYTES BYTES_DOWNLOADED BYTES_TRIED CAT CORRECT_PASSWORD DUPLICATE \
        DUPLICATE_KEY ENCRYPTED FAIL_MSG FILENAME FINAL_NAME GROUP NZO_ID OVERSIZED PASSWORD PP \
        PRIORITY REPAIR SCRIPT STATUS UNPACK UNWANTED_EXT URL FAILURE_URL COMPLETE_DIR PP_STATUS \
        DOWNLOAD_TIME AVG_BPS AGE ORIG_NZB_GZ FILES PROGRAM_DIR API_KEY API_URL RAR_COMMAND \
        7ZIP_COMMAND VERSION"
            .split_whitespace()
            .map(|k| k.trim())
            .collect();
    expected.sort_unstable();
    let expected: Vec<String> = expected.iter().map(|k| format!("SAB_{k}")).collect();
    assert_eq!(got.trim(), expected.join(" "));
}
