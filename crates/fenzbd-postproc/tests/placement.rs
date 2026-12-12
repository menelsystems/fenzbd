//! Sorting, user scripts, the failure path and cancellation.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

#[cfg(unix)]
use std::fs;
#[cfg(unix)]
use std::time::{Duration, Instant};

use common::*;
use fenzbd_core::JobStatus;
use fenzbd_core::post::PpStatus;
use fenzbd_sorting::{SortType, Sorter};
use tokio_util::sync::CancellationToken;

fn tv_sorter() -> Sorter {
    Sorter {
        name: "tv".into(),
        order: 0,
        min_size: 0,
        multipart_label: String::new(),
        sort_string: "%sn/Season %s/%sn - S%0sE%0e - %en.%ext".into(),
        sort_cats: vec!["tv".into()],
        sort_type: vec![SortType::Tv],
        is_active: true,
    }
}

#[tokio::test]
async fn tv_sorting_builds_the_folder_structure() {
    let env = Env::new();
    let name = "Some.Show.S02E05.The.Title.720p.HDTV.x264-GRP";
    let mut job = env.job(name);
    job.category = "tv".into();
    add_file(&mut job, "0123456789abcdef.mkv", &blob(8000, 1));
    add_file(&mut job, "info.nfo", b"nfo");
    let mut cfg = env.config();
    cfg.sorters = vec![tv_sorter()];
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    let season = env.complete.join("Some Show").join("Season 2");
    assert_eq!(
        ls(&season),
        [
            "Some Show - S02E05 - The Title.mkv",
            "Some Show - S02E05 - The Title.nfo"
        ]
        .map(String::from)
    );
    assert_eq!(out.storage, season);
    assert!(!season.join(name).exists(), "job folder removed");
    assert!(!env.complete.join("_UNPACK_".to_owned() + name).exists());
}

#[tokio::test]
async fn other_categories_are_not_sorted() {
    let env = Env::new();
    let name = "Some.Show.S02E05.The.Title.720p.HDTV.x264-GRP";
    let mut job = env.job(name);
    job.category = "movies".into();
    add_file(&mut job, "Some.Show.File.mkv", &blob(8000, 1));
    add_file(&mut job, "b.txt", b"b");
    let mut cfg = env.config();
    cfg.sorters = vec![tv_sorter()];
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.storage, env.complete.join(name));
}

#[cfg(unix)]
fn write_script(env: &Env, name: &str, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    let p = env.scripts.join(name);
    fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
}

#[cfg(unix)]
#[tokio::test]
async fn user_script_gets_env_and_output_is_captured() {
    let env = Env::new();
    write_script(
        &env,
        "pp.sh",
        "echo \"first line\"\n\
         echo \"args=$# status=$SAB_PP_STATUS cat=$SAB_CAT name=$SAB_FINAL_NAME nzo=$SAB_NZO_ID pp=$SAB_PP\"\n\
         echo \"dir=$SAB_COMPLETE_DIR\"\n\
         echo \"files=$SAB_FILES\"\n\
         echo \"err\" >&2\n\
         echo \"pwd_set=${SAB_PASSWORD}\"\n\
         exit 0",
    );
    let mut job = env.job("Script.Job");
    job.script = Some("pp.sh".into());
    job.category = "tv".into();
    job.passwords = vec![secret("pw1")];
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "b.txt", b"b");
    let (out, progress) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    let log = out.script_log.clone().unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines[0], "first line");
    assert_eq!(
        lines[1],
        "args=0 status=0 cat=tv name=Script.Job nzo=SABnzbd_nzo_test0001 pp=3"
    );
    let dest = env.complete.join("Script.Job");
    assert_eq!(lines[2], format!("dir={}", dest.display()));
    assert_eq!(lines[3], r#"files=["Some.Movie.mkv","b.txt"]"#);
    assert!(lines.contains(&"err"));
    assert!(lines.contains(&"pwd_set=pw1"));
    assert_eq!(out.script_line.as_deref(), Some("pwd_set=pw1"));
    assert_eq!(stage_lines(&out, "Script"), ["pwd_set=pw1"]);
    assert!(progress.iter().any(|p| p.status == JobStatus::Running));
}

#[cfg(unix)]
#[tokio::test]
async fn script_exit_code_is_reported_and_only_fails_when_allowed() {
    let env = Env::new();
    write_script(&env, "fail.sh", "echo \"went wrong\"\nexit 3");
    let mut job = env.job("Script.Fail");
    job.script = Some("fail.sh".into());
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "b.txt", b"b");
    let (out, _) = run(env.config(), job.clone()).await;
    assert_eq!(
        out.status,
        JobStatus::Completed,
        "failure ignored by default"
    );
    assert_eq!(out.script_line.as_deref(), Some("Exit(3): went wrong "));
    assert_eq!(stage_lines(&out, "Script"), ["Exit(3): went wrong "]);

    let env = Env::new();
    write_script(&env, "fail.sh", "exit 4");
    let mut job = env.job("Script.Fail2");
    job.script = Some("fail.sh".into());
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "b.txt", b"b");
    let mut cfg = env.config();
    cfg.script_can_fail = true;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(out.fail_message, "Script exit code is 4");
    assert_eq!(out.script_line.as_deref(), Some("Script exit code is 4"));
}

#[cfg(unix)]
#[tokio::test]
async fn silent_script_reports_ran() {
    let env = Env::new();
    write_script(&env, "quiet.sh", "exit 0");
    let mut job = env.job("Script.Quiet");
    job.script = Some("quiet.sh".into());
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.script_line.as_deref(), Some("Ran quiet.sh"));
}

#[cfg(unix)]
#[tokio::test]
async fn unknown_or_non_executable_scripts_are_ignored() {
    let env = Env::new();
    fs::write(env.scripts.join("noexec.sh"), "#!/bin/sh\necho hi\n").unwrap();
    for name in ["noexec.sh", "missing.sh", "None", "Default"] {
        let mut job = env.job("Script.Ignored");
        job.script = Some(name.into());
        add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
        let (out, _) = run(env.config(), job).await;
        assert!(out.script_line.is_none(), "{name}");
        fs::remove_dir_all(env.complete.join("Script.Ignored")).unwrap();
        fs::remove_dir_all(env.incomplete.join("Script.Ignored")).unwrap();
    }
}

#[cfg(unix)]
#[tokio::test]
async fn failed_download_runs_script_with_status_minus_one() {
    let env = Env::new();
    write_script(
        &env,
        "pp.sh",
        "echo \"status=$SAB_PP_STATUS fail=$SAB_FAIL_MSG dir=$SAB_COMPLETE_DIR\"",
    );
    let mut job = env.job("Dl.Failed");
    job.script = Some("pp.sh".into());
    job.download_failure = Some("Aborted, cannot be completed".into());
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(out.fail_message, "Aborted, cannot be completed");
    assert_eq!(out.pp_status, PpStatus::DownloadFailed);
    let work = env.incomplete.join("Dl.Failed");
    assert_eq!(out.storage, work);
    assert_eq!(
        out.script_line.unwrap(),
        format!(
            "status=-1 fail=Aborted, cannot be completed dir={}",
            work.display()
        )
    );
    assert!(
        work.join("Some.Movie.mkv").exists(),
        "files stay in the job folder"
    );
    assert!(ls(&env.complete).is_empty());
}

#[tokio::test]
async fn failed_download_without_script() {
    let env = Env::new();
    let mut job = env.job("Dl.Failed.NoScript");
    job.download_failure = Some("Download failed - hopeless".into());
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(out.fail_message, "Download failed - hopeless");
    assert_eq!(out.pp_status, PpStatus::DownloadFailed);
    assert!(out.retry.is_none() && out.new_nzbs.is_empty());
}

#[tokio::test]
async fn empty_download_fails() {
    let env = Env::new();
    let job = env.job("Empty.Job");
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(
        out.fail_message,
        "Download failed - Not on your server(s) - https://sabnzbd.org/not-complete"
    );
    assert_eq!(out.pp_status, PpStatus::DownloadFailed);
    assert_eq!(
        stage_lines(&out, "Download").last().unwrap(),
        "Download failed - Not on your server(s) - https://sabnzbd.org/not-complete"
    );
}

#[tokio::test]
async fn cancelled_before_start_is_aborted() {
    let env = Env::new();
    let mut job = env.job("Cancel.Early");
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    let token = CancellationToken::new();
    token.cancel();
    let (out, _) = run_with_cancel(env.config(), job, token).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(out.fail_message, "Post-processing was aborted");
    assert!(env.incomplete.join("Cancel.Early/Some.Movie.mkv").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn cancellation_stops_a_running_script() {
    let env = Env::new();
    write_script(&env, "slow.sh", "echo started\nsleep 30");
    let mut job = env.job("Cancel.Script");
    job.script = Some("slow.sh".into());
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    let token = CancellationToken::new();
    let t2 = token.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(500)).await;
        t2.cancel();
    });
    let started = Instant::now();
    let (out, _) = run_with_cancel(env.config(), job, token).await;
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "script was killed"
    );
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(out.fail_message, "Post-processing was aborted");
}
