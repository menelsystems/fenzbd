//! Verification and repair: quick check, par2 repair, renames, retry requests.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::path::PathBuf;

use common::*;
use fenzbd_core::JobStatus;
use fenzbd_core::PostProcessing;
use fenzbd_core::post::{PpStatus, RetryRequest};
use fenzbd_par2::{CreateOptions, NoProgress, SliceSpec, VolumeLayout, create};

/// A 20000-byte file with 20 slices of 1000 bytes and `recovery` recovery blocks in volumes of
/// `per_volume` blocks.
fn par2_fixture(
    dir: &std::path::Path,
    name: &str,
    recovery: u32,
    per_volume: u32,
) -> (Vec<u8>, Vec<PathBuf>) {
    let data = blob(20_000, 7);
    let file = dir.join(name);
    fs::write(&file, &data).unwrap();
    let opts = CreateOptions {
        slices: SliceSpec::Size(1000),
        recovery_slices: recovery,
        layout: VolumeLayout::Uniform(per_volume),
        ..CreateOptions::default()
    };
    let par2 = create(&dir.join("set.par2"), &[file], &opts, &NoProgress).unwrap();
    (data, par2)
}

fn corrupt(path: &std::path::Path, slices: &[usize]) -> Vec<u8> {
    let mut data = fs::read(path).unwrap();
    for s in slices {
        for b in &mut data[s * 1000..s * 1000 + 50] {
            *b ^= 0xFF;
        }
    }
    fs::write(path, &data).unwrap();
    data
}

fn register_par2(job: &mut fenzbd_core::post::PostJob, par2: &[PathBuf]) {
    for p in par2 {
        let name = p.file_name().unwrap().to_string_lossy().into_owned();
        let size = fs::metadata(p).map_or(0, |m| m.len());
        register(job, &name, size, None);
    }
}

#[tokio::test]
async fn plain_files_without_par2() {
    let env = Env::new();
    let mut job = env.job("Plain.Job");
    add_file(&mut job, "Some.Movie.mkv", &blob(5000, 1));
    add_file(&mut job, "readme.txt", b"hello");
    let (out, progress) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(out.pp_status, PpStatus::Ok);
    assert_eq!(out.fail_message, "");
    let dest = env.complete.join("Plain.Job");
    assert_eq!(out.storage, dest);
    assert_eq!(ls(&dest), ["Some.Movie.mkv", "readme.txt"]);
    assert!(stage_has(&out, "Repair", "[Plain.Job] No par2 sets"));
    assert_eq!(
        stage_lines(&out, "Download"),
        ["Downloaded in 1 sec at an average of 1 MB/s"]
    );
    assert!(progress.iter().any(|p| p.status == JobStatus::Moving));
    assert_eq!(ls(&env.complete), ["Plain.Job"], "no _UNPACK_ folder left");
    assert!(ls(&env.incomplete.join("Plain.Job")).contains(&"__ADMIN__".to_owned()));
}

#[tokio::test]
async fn single_file_job_reports_the_file() {
    let env = Env::new();
    let mut job = env.job("One.File");
    add_file(&mut job, "Only.File.bin", &blob(100, 2));
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed);
    assert_eq!(
        out.storage,
        env.complete.join("One.File").join("Only.File.bin")
    );
}

#[tokio::test]
async fn quick_check_skips_verification() {
    let env = Env::new();
    let mut job = env.job("Quick");
    let (data, par2) = par2_fixture(&job.work_dir, "Some.Movie.bin", 4, 4);
    register(
        &mut job,
        "Some.Movie.bin",
        data.len() as u64,
        Some(crc32fast::hash(&data)),
    );
    register_par2(&mut job, &par2);
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(stage_lines(&out, "Repair"), ["[set] Quick Check OK"]);
    // par2 files are deleted after a successful check.
    assert_eq!(ls(&env.complete.join("Quick")), ["Some.Movie.bin"]);
}

#[tokio::test]
async fn damaged_file_is_repaired() {
    let env = Env::new();
    let mut job = env.job("Damaged");
    let (original, par2) = par2_fixture(&job.work_dir, "Some.Movie.bin", 6, 3);
    let bad = corrupt(&job.work_dir.join("Some.Movie.bin"), &[2, 9, 15]);
    register(
        &mut job,
        "Some.Movie.bin",
        bad.len() as u64,
        Some(crc32fast::hash(&bad)),
    );
    register_par2(&mut job, &par2);
    let (out, progress) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    let lines = stage_lines(&out, "Repair");
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(
        lines[0].starts_with("[set] Verified in ") && lines[0].ends_with(", repair is required")
    );
    assert!(lines[1].starts_with("[set] Repaired in "), "{lines:?}");
    let repaired = fs::read(env.complete.join("Damaged").join("Some.Movie.bin")).unwrap();
    assert_eq!(repaired, original);
    assert_eq!(
        ls(&env.complete.join("Damaged")),
        ["Some.Movie.bin"],
        "par2 files cleaned up"
    );
    assert!(progress.iter().any(|p| p.status == JobStatus::Verifying));
    assert!(
        progress
            .iter()
            .any(|p| p.action_line.starts_with("Repairing"))
    );
}

#[tokio::test]
async fn par2_files_kept_without_cleanup() {
    let env = Env::new();
    let mut job = env.job("Keep.Par");
    let (data, par2) = par2_fixture(&job.work_dir, "Some.Movie.bin", 2, 2);
    register(
        &mut job,
        "Some.Movie.bin",
        data.len() as u64,
        Some(crc32fast::hash(&data)),
    );
    register_par2(&mut job, &par2);
    let mut cfg = env.config();
    cfg.enable_par_cleanup = false;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed);
    assert!(
        ls(&env.complete.join("Keep.Par"))
            .iter()
            .any(|n| n.ends_with(".par2"))
    );
}

#[tokio::test]
async fn misnamed_file_renamed_by_quick_check() {
    let env = Env::new();
    let mut job = env.job("Misnamed");
    let (data, par2) = par2_fixture(&job.work_dir, "Some.Movie.bin", 2, 2);
    fs::rename(
        job.work_dir.join("Some.Movie.bin"),
        job.work_dir.join("0123abcd"),
    )
    .unwrap();
    register(
        &mut job,
        "0123abcd",
        data.len() as u64,
        Some(crc32fast::hash(&data)),
    );
    register_par2(&mut job, &par2);
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(stage_lines(&out, "Repair"), ["[set] Quick Check OK"]);
    assert_eq!(
        fs::read(env.complete.join("Misnamed/Some.Movie.bin")).unwrap(),
        data
    );
}

#[tokio::test]
async fn misnamed_file_renamed_by_par2_verify() {
    let env = Env::new();
    let mut job = env.job("Misnamed.Verify");
    let (data, par2) = par2_fixture(&job.work_dir, "Some.Movie.bin", 2, 2);
    fs::rename(
        job.work_dir.join("Some.Movie.bin"),
        job.work_dir.join("zzzz"),
    )
    .unwrap();
    // The engine could not vouch for the file: no CRC.
    register(&mut job, "zzzz", data.len() as u64, None);
    register_par2(&mut job, &par2);
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert!(stage_has(&out, "Repair", "repair is required"));
    assert!(stage_has(&out, "Repair", "Repaired in"));
    assert_eq!(
        fs::read(env.complete.join("Misnamed.Verify/Some.Movie.bin")).unwrap(),
        data
    );
}

#[tokio::test]
async fn too_few_blocks_requests_more_when_postponed_volumes_exist() {
    let env = Env::new();
    let mut job = env.job("Short.Retry");
    // 10 recovery blocks in volumes of 2; only the index and the first volume were downloaded.
    let (_, par2) = par2_fixture(&job.work_dir, "Some.Movie.bin", 10, 2);
    let bad = corrupt(&job.work_dir.join("Some.Movie.bin"), &[1, 5, 9, 13]);
    register(
        &mut job,
        "Some.Movie.bin",
        bad.len() as u64,
        Some(crc32fast::hash(&bad)),
    );
    for (i, p) in par2.iter().enumerate() {
        if i > 1 {
            // Postponed: known to the engine, not on disk.
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            fs::remove_file(p).unwrap();
            register(&mut job, &name, 1000, None);
        } else {
            register_par2(&mut job, std::slice::from_ref(p));
        }
    }
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Fetching, "{out:?}");
    assert_eq!(
        out.retry,
        Some(RetryRequest::FetchMoreBlocks {
            set: "set".into(),
            blocks: 2
        })
    );
    assert!(
        env.incomplete.join("Short.Retry/Some.Movie.bin").exists(),
        "job left in place"
    );
    assert!(!env.complete.join("Short.Retry").exists());
}

#[tokio::test]
async fn too_few_blocks_without_postponed_volumes_fails() {
    let env = Env::new();
    let mut job = env.job("Short.Fail");
    let (_, par2) = par2_fixture(&job.work_dir, "Some.Movie.bin", 2, 2);
    let bad = corrupt(&job.work_dir.join("Some.Movie.bin"), &[1, 5, 9, 13]);
    register(
        &mut job,
        "Some.Movie.bin",
        bad.len() as u64,
        Some(crc32fast::hash(&bad)),
    );
    register_par2(&mut job, &par2);
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(out.retry, None);
    assert_eq!(
        out.fail_message,
        "Repair failed, not enough repair blocks (2 short)"
    );
    assert_eq!(out.pp_status, PpStatus::RepairFailed);
    assert!(stage_has(
        &out,
        "Repair",
        "not enough repair blocks (2 short)"
    ));
    // safe_postproc: nothing is moved.
    assert_eq!(out.storage, env.incomplete.join("Short.Fail"));
    assert!(env.incomplete.join("Short.Fail/Some.Movie.bin").exists());
    assert!(!env.complete.join("Short.Fail").exists());
}

#[tokio::test]
async fn unsafe_postproc_moves_files_despite_repair_failure() {
    let env = Env::new();
    let mut job = env.job("Unsafe");
    let (_, par2) = par2_fixture(&job.work_dir, "Some.Movie.bin", 2, 2);
    let bad = corrupt(&job.work_dir.join("Some.Movie.bin"), &[1, 5, 9, 13]);
    register(
        &mut job,
        "Some.Movie.bin",
        bad.len() as u64,
        Some(crc32fast::hash(&bad)),
    );
    register_par2(&mut job, &par2);
    let mut cfg = env.config();
    cfg.safe_postproc = false;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.pp_status, PpStatus::RepairFailed);
    assert!(env.complete.join("Unsafe/Some.Movie.bin").exists());
}

#[tokio::test]
async fn pp0_skips_repair() {
    let env = Env::new();
    let mut job = env.job("No.Repair");
    job.pp = PostProcessing::Nothing;
    let (data, par2) = par2_fixture(&job.work_dir, "Some.Movie.bin", 2, 2);
    let bad = corrupt(&job.work_dir.join("Some.Movie.bin"), &[1]);
    register(
        &mut job,
        "Some.Movie.bin",
        bad.len() as u64,
        Some(crc32fast::hash(&bad)),
    );
    register_par2(&mut job, &par2);
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed);
    assert!(stage_lines(&out, "Repair").is_empty());
    assert_ne!(
        fs::read(env.complete.join("No.Repair/Some.Movie.bin")).unwrap(),
        data
    );
}

#[tokio::test]
async fn sfv_verification() {
    let env = Env::new();
    let mut job = env.job("Sfv.Ok");
    let data = blob(3000, 5);
    add_file(&mut job, "Some.File.bin", &data);
    let sfv = format!(
        "; made by test\nSome.File.bin {:08X}\n",
        crc32fast::hash(&data)
    );
    add_file(&mut job, "set.sfv", sfv.as_bytes());
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(
        stage_lines(&out, "Repair"),
        [
            "[Sfv.Ok] No par2 sets",
            "Trying SFV verification",
            "Verified successfully using SFV files"
        ]
    );

    let env = Env::new();
    let mut job = env.job("Sfv.Bad");
    add_file(&mut job, "Some.File.bin", &data);
    add_file(&mut job, "set.sfv", b"Some.File.bin 00000001\n");
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(
        out.fail_message,
        "Some files failed to verify against \"set.sfv\""
    );
}

#[tokio::test]
async fn missing_articles_without_par2_fail() {
    let env = Env::new();
    let mut job = env.job("Missing");
    add_file(&mut job, "Some.Movie.bin", &blob(500, 3));
    job.missing_articles = 3;
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(
        out.fail_message,
        "Download failed - Not on your server(s) - https://sabnzbd.org/not-complete"
    );
}
