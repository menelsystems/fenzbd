//! Unpacking, cleanup, deobfuscation and NZB-only downloads.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;

use common::*;
use fenzbd_archive::fixtures::{rar, sevenz, zip};
use fenzbd_core::JobStatus;
use fenzbd_core::PostProcessing;
use fenzbd_core::post::PpStatus;

fn register_existing(job: &mut fenzbd_core::post::PostJob, rel: &str) {
    let data = fs::read(job.work_dir.join(rel)).unwrap();
    register(job, rel, data.len() as u64, Some(crc32fast::hash(&data)));
}

#[tokio::test]
async fn zip_is_unpacked_and_deleted_at_pp3() {
    let env = Env::new();
    let mut job = env.job("Zip.Job");
    let doc = blob(3000, 1);
    zip::write(
        &job.work_dir.join("Zip.Job.zip"),
        &[("Some.Doc.pdf", &doc), ("notes/Readme.txt", b"hi")],
        None,
    )
    .unwrap();
    register_existing(&mut job, "Zip.Job.zip");
    let (out, progress) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    let dest = env.complete.join("Zip.Job");
    assert_eq!(fs::read(dest.join("Some.Doc.pdf")).unwrap(), doc);
    assert_eq!(fs::read(dest.join("notes/Readme.txt")).unwrap(), b"hi");
    assert!(
        !dest.join("Zip.Job.zip").exists(),
        "archive deleted at pp=3"
    );
    let lines = stage_lines(&out, "Unpack");
    assert_eq!(lines.len(), 1);
    assert!(
        lines[0].starts_with("[Zip.Job] Unpacked 2 files/folders in "),
        "{lines:?}"
    );
    assert!(progress.iter().any(|p| p.status == JobStatus::Extracting));
}

#[tokio::test]
async fn archive_kept_at_pp2() {
    let env = Env::new();
    let mut job = env.job("Keep.Archive");
    job.pp = PostProcessing::Unpack;
    zip::write(
        &job.work_dir.join("Keep.Archive.zip"),
        &[("Inner.File.bin", b"data")],
        None,
    )
    .unwrap();
    register_existing(&mut job, "Keep.Archive.zip");
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    let dest = env.complete.join("Keep.Archive");
    assert_eq!(ls(&dest), ["Inner.File.bin", "Keep.Archive.zip"]);
}

#[tokio::test]
async fn pp1_does_not_unpack() {
    let env = Env::new();
    let mut job = env.job("Repair.Only");
    job.pp = PostProcessing::Repair;
    zip::write(
        &job.work_dir.join("Repair.Only.zip"),
        &[("Inner.File.bin", b"data")],
        None,
    )
    .unwrap();
    register_existing(&mut job, "Repair.Only.zip");
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed);
    assert_eq!(
        out.storage,
        env.complete.join("Repair.Only/Repair.Only.zip")
    );
}

#[tokio::test]
async fn password_protected_zip_and_7z() {
    for (kind, secret_pw) in [("zip", "s3cret"), ("7z", "hunter2")] {
        let env = Env::new();
        let name = format!("Locked.{kind}");
        let mut job = env.job(&name);
        let payload = blob(2000, 9);
        let archive = format!("{name}.{kind}");
        let files: [(&str, &[u8]); 1] = [("Locked.Content.bin", &payload)];
        if kind == "zip" {
            zip::write(&job.work_dir.join(&archive), &files, Some(secret_pw)).unwrap();
        } else {
            sevenz::write(&job.work_dir.join(&archive), &files, Some(secret_pw), false).unwrap();
        }
        register_existing(&mut job, &archive);
        // The right password is not the first candidate.
        job.passwords = vec![secret("wrong"), secret(secret_pw)];
        let (out, _) = run(env.config(), job).await;
        assert_eq!(out.status, JobStatus::Completed, "{kind}: {out:?}");
        assert_eq!(
            fs::read(env.complete.join(&name).join("Locked.Content.bin")).unwrap(),
            payload
        );
    }
}

#[tokio::test]
async fn password_from_password_file() {
    let env = Env::new();
    let mut job = env.job("Pw.File");
    zip::write(
        &job.work_dir.join("Pw.File.zip"),
        &[("Inner.File.bin", b"data")],
        Some("filepw"),
    )
    .unwrap();
    register_existing(&mut job, "Pw.File.zip");
    let pwfile = env.tmp.path().join("passwords.txt");
    fs::write(&pwfile, "nope\n\nfilepw\n").unwrap();
    let mut cfg = env.config();
    cfg.password_file = Some(pwfile);
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
}

#[tokio::test]
async fn wrong_password_fails_and_marks_folder_failed() {
    let env = Env::new();
    let mut job = env.job("Bad.Password");
    zip::write(
        &job.work_dir.join("Bad.Password.zip"),
        &[("Inner.File.bin", b"data")],
        Some("right"),
    )
    .unwrap();
    register_existing(&mut job, "Bad.Password.zip");
    job.passwords = vec![secret("wrong")];
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(
        out.fail_message,
        "Unpacking failed, archive requires a password"
    );
    assert_eq!(out.pp_status, PpStatus::UnpackFailed);
    assert_eq!(out.storage, env.complete.join("_FAILED_Bad.Password"));
    // Nothing was moved; the archive is still in the job folder.
    assert!(
        env.incomplete
            .join("Bad.Password/Bad.Password.zip")
            .exists()
    );
}

#[tokio::test]
async fn nested_archives_unpack_recursively() {
    let env = Env::new();
    let mut job = env.job("Nested.Job");
    let inner_dir = env.tmp.path().join("inner");
    fs::create_dir_all(&inner_dir).unwrap();
    zip::write(
        &inner_dir.join("inner.zip"),
        &[("Deep.Content.txt", b"deep")],
        None,
    )
    .unwrap();
    let inner = fs::read(inner_dir.join("inner.zip")).unwrap();
    zip::write(
        &job.work_dir.join("Nested.Job.zip"),
        &[("inner.zip", &inner), ("Top.Level.txt", b"top")],
        None,
    )
    .unwrap();
    register_existing(&mut job, "Nested.Job.zip");
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    let dest = env.complete.join("Nested.Job");
    assert_eq!(
        ls(&dest),
        ["Deep.Content.txt", "Top.Level.txt"],
        "inner archive deleted"
    );
    assert_eq!(stage_lines(&out, "Unpack").len(), 2);
}

#[tokio::test]
async fn recursion_can_be_disabled() {
    let env = Env::new();
    let mut job = env.job("No.Recursion");
    let inner_dir = env.tmp.path().join("inner");
    fs::create_dir_all(&inner_dir).unwrap();
    zip::write(
        &inner_dir.join("inner.zip"),
        &[("Deep.Content.txt", b"deep")],
        None,
    )
    .unwrap();
    let inner = fs::read(inner_dir.join("inner.zip")).unwrap();
    zip::write(
        &job.work_dir.join("No.Recursion.zip"),
        &[("inner.zip", &inner)],
        None,
    )
    .unwrap();
    register_existing(&mut job, "No.Recursion.zip");
    let mut cfg = env.config();
    cfg.enable_recursive = false;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed);
    // The lone archive is "deobfuscated" to the job name but not unpacked.
    assert_eq!(
        out.storage,
        env.complete.join("No.Recursion/No.Recursion.zip")
    );
}

#[tokio::test]
async fn direct_unpacked_sets_are_skipped() {
    let env = Env::new();
    let mut job = env.job("Direct.Job");
    zip::write(
        &job.work_dir.join("Direct.Job.zip"),
        &[("Inner.File.bin", b"data")],
        None,
    )
    .unwrap();
    register_existing(&mut job, "Direct.Job.zip");
    job.direct_unpacked = vec!["Direct.Job".into()];
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed);
    assert!(stage_lines(&out, "Unpack").is_empty());
    assert_eq!(out.storage, env.complete.join("Direct.Job/Direct.Job.zip"));
}

#[tokio::test]
async fn rar_set_is_unpacked_and_deleted() {
    let Some(unrar) = require_unrar() else {
        return;
    };
    let env = Env::new();
    let mut job = env.job("Rar.Job");
    let data = blob(30_000, 4);
    let vols = rar::write_stored(
        &job.work_dir,
        "Rar.Job",
        &[("Rar.Content.bin", &data)],
        &rar::StoredOptions {
            volume_size: Some(12_000),
        },
    )
    .unwrap();
    assert!(vols.len() > 1);
    for v in &vols {
        register_existing(&mut job, &v.file_name().unwrap().to_string_lossy());
    }
    let mut cfg = env.config();
    cfg.unrar = Some(unrar);
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(out.storage, env.complete.join("Rar.Job/Rar.Content.bin"));
    assert_eq!(fs::read(&out.storage).unwrap(), data);
}

#[tokio::test]
async fn split_files_are_joined() {
    let env = Env::new();
    let mut job = env.job("Split.Job");
    let data = blob(3000, 6);
    add_file(&mut job, "Joined.Movie.mkv.001", &data[..1000]);
    add_file(&mut job, "Joined.Movie.mkv.002", &data[1000..2000]);
    add_file(&mut job, "Joined.Movie.mkv.003", &data[2000..]);
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(
        stage_lines(&out, "Filejoin"),
        ["[Joined.Movie.mkv] Joined 3 files"]
    );
    assert_eq!(out.storage, env.complete.join("Split.Job/Joined.Movie.mkv"));
    assert_eq!(fs::read(&out.storage).unwrap(), data);
}

#[tokio::test]
async fn incomplete_split_sequence_fails() {
    let env = Env::new();
    let mut job = env.job("Split.Gap");
    add_file(&mut job, "Joined.Movie.mkv.001", &[1; 100]);
    add_file(&mut job, "Joined.Movie.mkv.003", &[3; 100]);
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(out.fail_message, "File join of Joined.Movie.mkv failed");
    assert!(stage_has(
        &out,
        "Filejoin",
        "Incomplete sequence of joinable files"
    ));
}

#[tokio::test]
async fn cleanup_list_removes_listed_extensions() {
    let env = Env::new();
    let mut job = env.job("Clean.Job");
    add_file(&mut job, "Some.Movie.mkv", &blob(4000, 1));
    add_file(&mut job, "info.nfo", b"nfo");
    add_file(&mut job, "cover.jpg", b"jpg");
    let mut cfg = env.config();
    cfg.cleanup_list = vec!["nfo".into(), "jpg".into()];
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed);
    assert_eq!(out.storage, env.complete.join("Clean.Job/Some.Movie.mkv"));
}

#[tokio::test]
async fn unwanted_extensions_are_removed_and_can_fail_the_job() {
    let env = Env::new();
    let mut job = env.job("Unwanted.Job");
    add_file(&mut job, "Some.Movie.mkv", &blob(4000, 1));
    add_file(&mut job, "virus.exe", b"MZ");
    let mut cfg = env.config();
    cfg.unwanted_extensions = vec!["exe".into()];
    cfg.action_on_unwanted_extensions = 1;
    let (out, _) = run(cfg.clone(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(
        out.storage,
        env.complete.join("Unwanted.Job/Some.Movie.mkv")
    );
    assert!(stage_has(
        &out,
        "Unpack",
        "Removed 1 files with unwanted extensions"
    ));

    let env = Env::new();
    let mut job = env.job("Unwanted.Abort");
    add_file(&mut job, "Some.Movie.mkv", &blob(4000, 1));
    add_file(&mut job, "virus.exe", b"MZ");
    cfg.complete_dir = env.complete.clone();
    cfg.action_on_unwanted_extensions = 2;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Failed);
    assert_eq!(out.fail_message, "Aborted, unwanted extension detected");
    assert_eq!(out.pp_status, PpStatus::DownloadFailed);
    assert_eq!(out.storage, env.complete.join("_FAILED_Unwanted.Abort"));
}

#[tokio::test]
async fn samples_are_removed_when_configured() {
    let env = Env::new();
    let mut job = env.job("Sample.Job");
    add_file(&mut job, "Some.Movie.mkv", &blob(4000, 1));
    add_file(&mut job, "Sample/Some.Movie-sample.mkv", &blob(500, 2));
    let mut cfg = env.config();
    cfg.ignore_samples = true;
    // Keep the main file's name: not obfuscated.
    cfg.deobfuscate_final_filenames = false;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(out.storage, env.complete.join("Sample.Job/Some.Movie.mkv"));
}

#[tokio::test]
async fn obfuscated_names_are_replaced_by_the_job_name() {
    let env = Env::new();
    let mut job = env.job("Great.Movie.2020");
    add_file(
        &mut job,
        "599c1c9e2bdfb5114044bf25152b7eaa.mkv",
        &blob(20_000, 1),
    );
    add_file(&mut job, "599c1c9e2bdfb5114044bf25152b7eaa.srt", b"sub");
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    let dest = env.complete.join("Great.Movie.2020");
    assert_eq!(ls(&dest), ["Great.Movie.2020.mkv", "Great.Movie.2020.srt"]);
    assert!(stage_has(
        &out,
        "Deobfuscate",
        "Deobfuscate renamed 2 file(s)"
    ));
}

#[tokio::test]
async fn deobfuscation_can_be_disabled() {
    let env = Env::new();
    let mut job = env.job("Great.Movie.2020");
    add_file(
        &mut job,
        "599c1c9e2bdfb5114044bf25152b7eaa.mkv",
        &blob(20_000, 1),
    );
    let mut cfg = env.config();
    cfg.deobfuscate_final_filenames = false;
    let (out, _) = run(cfg, job).await;
    assert_eq!(
        out.storage.file_name().unwrap().to_string_lossy(),
        "599c1c9e2bdfb5114044bf25152b7eaa.mkv"
    );
}

#[tokio::test]
async fn nzb_only_downloads_become_new_jobs() {
    let env = Env::new();
    let mut job = env.job("Just.An.Nzb");
    add_file(&mut job, "other.nzb", b"<nzb/>");
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(out.new_nzbs.len(), 1);
    assert_eq!(fs::read(&out.new_nzbs[0]).unwrap(), b"<nzb/>");
    assert!(stage_has(&out, "Download", "Sent Just.An.Nzb to queue"));
    assert!(
        ls(&env.complete).is_empty(),
        "no folder left behind: {:?}",
        ls(&env.complete)
    );
}

#[cfg(unix)]
#[tokio::test]
async fn permissions_are_applied_and_exec_bits_stripped() {
    use std::os::unix::fs::PermissionsExt;
    let env = Env::new();
    let mut job = env.job("Perms.Job");
    let p = add_file(&mut job, "Run.Me.sh", b"#!/bin/sh\n");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    add_file(&mut job, "Some.Movie.mkv", &blob(4000, 1));
    let mut cfg = env.config();
    cfg.permissions = Some(0o750);
    cfg.deobfuscate_final_filenames = false;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    let f = env.complete.join("Perms.Job/Run.Me.sh");
    assert_eq!(
        fs::metadata(&f).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert_eq!(
        fs::metadata(env.complete.join("Perms.Job"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o750
    );
}

#[tokio::test]
async fn unique_folder_when_destination_exists() {
    let env = Env::new();
    fs::create_dir_all(env.complete.join("Dup.Job")).unwrap();
    let mut job = env.job("Dup.Job");
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "b.txt", b"b");
    let (out, _) = run(env.config(), job).await;
    assert_eq!(out.status, JobStatus::Completed);
    assert_eq!(out.storage, env.complete.join("Dup.Job.1"));
}

#[tokio::test]
async fn category_folders_and_flat_categories() {
    let env = Env::new();
    let mut cfg = env.config();
    cfg.categories = vec![
        fenzbd_postproc::CategoryDir {
            name: "*".into(),
            dir: "".into(),
            no_job_folder: false,
        },
        fenzbd_postproc::CategoryDir {
            name: "movies".into(),
            dir: "Movies".into(),
            no_job_folder: false,
        },
        fenzbd_postproc::CategoryDir {
            name: "flat".into(),
            dir: "Flat".into(),
            no_job_folder: true,
        },
    ];
    let mut job = env.job("In.Movies");
    job.category = "movies".into();
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "b.txt", b"b");
    let (out, _) = run(cfg.clone(), job).await;
    assert_eq!(out.storage, env.complete.join("Movies/In.Movies"));

    let mut job = env.job("Flat.Job");
    job.category = "flat".into();
    add_file(&mut job, "Some.Other.File.mkv", &blob(100, 1));
    add_file(&mut job, "c.txt", b"c");
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.status, JobStatus::Completed, "{out:?}");
    assert_eq!(
        ls(&env.complete.join("Flat")),
        ["Some.Other.File.mkv", "c.txt"]
    );
}

#[tokio::test]
async fn folder_rename_off_works_in_place() {
    let env = Env::new();
    let mut job = env.job("No.Rename");
    add_file(&mut job, "Some.Movie.mkv", &blob(100, 1));
    add_file(&mut job, "b.txt", b"b");
    let mut cfg = env.config();
    cfg.folder_rename = false;
    let (out, _) = run(cfg, job).await;
    assert_eq!(out.storage, env.complete.join("No.Rename"));
    assert_eq!(ls(&env.complete), ["No.Rename"]);
}
