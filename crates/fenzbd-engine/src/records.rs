//! Conversions between the in-memory [`Job`] and store records / post-processing messages.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use fenzbd_core::post::{FileInfo, PostJob, PostOutcome};
use fenzbd_core::work::FileTarget;
use fenzbd_core::{JobKey, JobStatus, Secret, ServerSet};
use fenzbd_nzb::JOB_ADMIN;
use fenzbd_store::{
    ArticleRecord, ArticleState, FileRecord, FileState, HistoryRecord, JobRecord, StageLog,
};

use crate::format::{calc_age, format_time_string, to_units};
use crate::model::{
    ArtState, Article, FileExtra, FilePhase, Job, JobExtra, JobFile, Par2Name, Par2State,
};

/// The job's engine-private state.
pub(crate) fn job_extra(job: &Job) -> JobExtra {
    JobExtra {
        order: job.order.clone(),
        files: job
            .files
            .iter()
            .map(|f| {
                if job.precheck {
                    // Pre-check progress is not persisted: a restart checks again.
                    return FileExtra {
                        postponed: f.postponed,
                        removed: f.removed,
                        ..FileExtra::default()
                    };
                }
                FileExtra {
                    first_settled: f.first_settled,
                    postponed: f.postponed,
                    phase: Some(f.phase),
                    encoded_name: f.encoded_name.clone(),
                    yenc_size: f.yenc_size,
                    final_name: f.final_name.clone(),
                    final_size: f.final_size,
                    removed: f.removed,
                }
            })
            .collect(),
        duplicate: job.duplicate,
        oversized: job.oversized,
        unwanted: job.unwanted,
        unwanted_override: job.unwanted_override,
        precheck: job.precheck,
        reuse: job.reuse,
        propagate_until: job.propagate_until,
        bad_articles: job.bad_articles,
        missing_articles: job.missing_articles,
        malformed_articles: job.malformed_articles,
        duplicate_articles: job.duplicate_articles,
        first_count: job.first_count,
        server_bytes: job.server_bytes.clone(),
        download_ms: job.download_ms,
        renames: job.renames.clone(),
        work_dir: Some(job.work_dir.clone()),
        nzb_path: job.nzb_path.clone(),
        refetches: job.refetches,
        par2_md5: job
            .par2
            .md5_names
            .iter()
            .map(|(h, n)| (hex(h), n.clone()))
            .collect(),
        par2_slice: job.par2.slice_size,
    }
}

fn hex(b: &[u8; 16]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<[u8; 16]> {
    if s.len() != 32 {
        return None;
    }
    let mut out = [0u8; 16];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Store record of a file (articles included only when `with_articles`).
pub(crate) fn file_record(f: &JobFile, with_articles: bool) -> FileRecord {
    let mut r = FileRecord::new(f.display_name(), Vec::new());
    r.subject.clone_from(&f.subject);
    r.date = f.date;
    r.bytes = f.bytes;
    r.bytes_left = f.bytes_left;
    r.is_par2 = f.is_par2();
    r.par2_set = f.par2.as_ref().map(|p| p.set.clone());
    r.par2_blocks = f.par2.as_ref().and_then(|p| p.blocks);
    r.state = if f.phase == FilePhase::Complete {
        FileState::Done
    } else {
        FileState::Active
    };
    r.crc32 = f.crc32;
    r.md5_16k = f.md5_16k.map(|m| m.to_vec());
    r.obfuscated_name = f.encoded_name.clone();
    r.filename_checked = f.final_name.is_some();
    if with_articles {
        r.articles = f
            .articles
            .iter()
            .map(|a| ArticleRecord {
                number: a.number,
                message_id: a.message_id.to_string(),
                bytes: a.bytes,
                state: match a.state {
                    ArtState::Done => ArticleState::Done,
                    ArtState::Failed => ArticleState::Failed,
                    _ => ArticleState::Pending,
                },
                tried_servers: a.tried.clone(),
            })
            .collect();
    }
    r
}

/// Store record of the job (files only when `with_files`).
pub(crate) fn job_record(job: &Job, with_files: bool) -> JobRecord {
    let mut r = JobRecord::new(job.name.clone(), job.time_added);
    r.nzo_id = job.nzo_id.clone();
    r.filename.clone_from(&job.nzb_name);
    r.password.clone_from(&job.password);
    r.category = Some(job.category.clone());
    r.script.clone_from(&job.script);
    r.priority = job.priority;
    r.pp = job.pp;
    r.status = job.status;
    r.bytes = job.bytes;
    r.bytes_downloaded = job.bytes_downloaded;
    r.bytes_tried = job.bytes.saturating_sub(job.remaining());
    r.bytes_missing = job.bytes_missing;
    r.bytes_par2 = job.bytes_par2;
    r.avg_age = job.avg_stamp;
    r.url.clone_from(&job.url);
    r.duplicate_key.clone_from(&job.duplicate_key);
    r.md5sum.clone_from(&job.md5sum);
    r.fail_message.clone_from(&job.fail_message);
    r.download_path = Some(job.work_dir.clone());
    r.meta.clone_from(&job.meta);
    r.extra = serde_json::to_value(job_extra(job)).unwrap_or_default();
    if with_files {
        r.files = job.files.iter().map(|f| file_record(f, true)).collect();
    }
    r
}

/// Rebuilds a job loaded from the store.
pub(crate) fn restore_job(rec: JobRecord, key: JobKey) -> Job {
    let extra: JobExtra = serde_json::from_value(rec.extra.clone()).unwrap_or_default();
    let work_dir = extra
        .work_dir
        .clone()
        .or_else(|| rec.download_path.clone())
        .unwrap_or_else(|| PathBuf::from(&rec.name));
    let admin = work_dir.join(JOB_ADMIN);
    let mut files = Vec::with_capacity(rec.files.len());
    for (i, fr) in rec.files.into_iter().enumerate() {
        let fx = extra.files.get(i).cloned().unwrap_or_default();
        let articles: Vec<Article> = fr
            .articles
            .iter()
            .map(|a| {
                let mut art = Article::new(a.number, a.bytes, Arc::from(a.message_id.as_str()));
                art.tried = a.tried_servers.clone();
                if a.state == ArticleState::Failed {
                    art.state = ArtState::Failed;
                }
                art
            })
            .collect();
        let complete = fr.state == FileState::Done || fx.phase == Some(FilePhase::Complete);
        let subject_name = if fr.subject.is_empty() {
            fr.filename.clone()
        } else {
            fenzbd_nzb::filename_from_subject(&fr.subject).to_owned()
        };
        let subject_name = {
            let s = fenzbd_nzb::sanitize_filename(&subject_name, &fenzbd_nzb::FsRules::default());
            if s.is_empty() {
                "unknown".to_owned()
            } else {
                s
            }
        };
        let par2 = Par2Name::from_filename(&subject_name).or_else(|| {
            fr.par2_set.clone().map(|set| Par2Name {
                set,
                blocks: fr.par2_blocks,
            })
        });
        let md5_16k = fr
            .md5_16k
            .as_deref()
            .and_then(|m| <[u8; 16]>::try_from(m).ok());
        let mut f = JobFile {
            subject: fr.subject.clone(),
            subject_name,
            date: fr.date,
            bytes: fr.bytes,
            bytes_left: if complete { 0 } else { fr.bytes_left },
            articles,
            first_settled: fx.first_settled || complete,
            cursor: 0,
            unsettled: 0,
            in_flight: 0,
            exhausted: ServerSet::new(),
            par2,
            postponed: fx.postponed && !complete,
            phase: if complete {
                FilePhase::Complete
            } else {
                FilePhase::Downloading
            },
            encoded_name: fx.encoded_name.clone(),
            yenc_size: fx.yenc_size,
            md5_16k,
            // A name chosen (and persisted) before the rename is kept so a restart adopts
            // the renamed file.
            final_name: if complete {
                fx.final_name.clone().or(Some(fr.filename.clone()))
            } else if fr.filename_checked {
                Some(fr.filename.clone())
            } else {
                None
            },
            final_size: fx.final_size,
            crc32: fr.crc32,
            failed_articles: 0,
            failed_bytes: 0,
            target: Arc::new(FileTarget {
                job: key,
                file: i as u32,
                part_path: admin.join(format!("{i}.part")),
                expected_size: fx.yenc_size,
            }),
            removed: fx.removed,
            server_cursor: Vec::new(),
            retry: Vec::new(),
            finalize_attempts: 0,
        };
        if complete {
            f.articles.clear();
        }
        f.recount();
        // A first article that is no longer stored was done before the restart.
        if !f.first_settled && f.articles.first().is_none_or(|a| a.state.settled()) {
            f.first_settled = true;
        }
        files.push(f);
    }
    let mut order = extra.order.clone();
    order.retain(|i| (*i as usize) < files.len());
    for (i, f) in files.iter().enumerate() {
        if !f.postponed && !order.contains(&(i as u32)) {
            order.push(i as u32);
        }
    }
    let used_names: HashSet<String> = files.iter().filter_map(|f| f.final_name.clone()).collect();
    let mut par2 = Par2State {
        slice_size: extra.par2_slice,
        ..Par2State::default()
    };
    for (h, n) in &extra.par2_md5 {
        if let Some(h) = unhex(h) {
            par2.md5_names.insert(h, n.clone());
        }
    }
    let first_pending = files
        .iter()
        .filter(|f| !f.first_settled && !f.removed && f.phase == FilePhase::Downloading)
        .count() as u32;
    let status = if rec.status == JobStatus::Downloading || rec.status == JobStatus::Propagating {
        JobStatus::Queued
    } else {
        rec.status
    };
    Job {
        key,
        nzo_id: rec.nzo_id,
        name: rec.name,
        nzb_name: rec.filename,
        password: rec.password,
        category: rec.category.unwrap_or_else(|| "*".to_owned()),
        script: rec.script,
        priority: rec.priority,
        pp: rec.pp,
        status,
        time_added: rec.time_added,
        avg_stamp: rec.avg_age,
        url: rec.url,
        md5sum: rec.md5sum,
        duplicate_key: rec.duplicate_key,
        duplicate: extra.duplicate,
        oversized: extra.oversized,
        unwanted: extra.unwanted,
        fail_message: rec.fail_message,
        work_dir,
        nzb_path: extra.nzb_path.clone(),
        meta: rec.meta,
        files,
        order,
        bytes: rec.bytes,
        bytes_par2: rec.bytes_par2,
        bytes_downloaded: rec.bytes_downloaded,
        bytes_missing: rec.bytes_missing,
        bad_articles: extra.bad_articles,
        missing_articles: extra.missing_articles,
        malformed_articles: extra.malformed_articles,
        duplicate_articles: extra.duplicate_articles,
        first_pending,
        first_count: extra.first_count,
        in_flight: 0,
        exhausted: ServerSet::new(),
        retention_excluded: ServerSet::new(),
        precheck: extra.precheck,
        reuse: extra.reuse,
        propagate_until: extra.propagate_until,
        par2,
        server_bytes: extra.server_bytes.clone(),
        download_ms: extra.download_ms,
        finalizing: 0,
        last_prospective: None,
        renames: extra.renames.clone(),
        used_names,
        refetches: extra.refetches,
        ending: false,
        alive: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        prospective_pending: false,
        unwanted_override: extra.unwanted_override,
    }
}

/// Download-stage log lines (sabnzbd `set_download_report`).
pub(crate) fn download_report(job: &Job, now: i64) -> Vec<String> {
    let mut lines = Vec::new();
    let secs = job.download_ms / 1000;
    if secs > 0 && job.bytes_downloaded > 0 {
        let avg = job.bytes_downloaded as f64 / secs as f64;
        lines.push(format!(
            "Downloaded in {} at an average of {}B/s",
            format_time_string(secs),
            to_units(avg, "")
        ));
        lines.push(format!("Age: {}", calc_age(job.avg_stamp, now)));
    }
    if job.malformed_articles > 0 {
        lines.push(format!(
            "{} articles were malformed",
            job.malformed_articles
        ));
    }
    if job.missing_articles > 0 {
        lines.push(format!("{} articles were missing", job.missing_articles));
    }
    if job.duplicate_articles > 0 {
        lines.push(format!(
            "{} articles had non-matching duplicates",
            job.duplicate_articles
        ));
    }
    lines
}

/// The message handed to post-processing.
pub(crate) fn post_job(job: &Job, now: i64) -> PostJob {
    let mut files = Vec::new();
    let mut seen = HashSet::new();
    let ordered = job
        .order
        .iter()
        .map(|i| *i as usize)
        .chain(0..job.files.len());
    for fi in ordered {
        if !seen.insert(fi) {
            continue;
        }
        let Some(f) = job.files.get(fi) else { continue };
        if f.removed {
            continue;
        }
        if f.postponed && f.phase != FilePhase::Complete {
            // Not downloaded: post-processing reads the block count from the name and may
            // ask for it with `RetryRequest::FetchMoreBlocks`.
            files.push(FileInfo {
                path: PathBuf::from(&f.subject_name),
                original_name: f.subject_name.clone(),
                size: 0,
                crc32: None,
                md5_16k: None,
                missing_articles: 0,
                is_par2: true,
            });
            continue;
        }
        if f.phase != FilePhase::Complete {
            continue;
        }
        let Some(name) = &f.final_name else { continue };
        files.push(FileInfo {
            path: PathBuf::from(name),
            original_name: f.subject_name.clone(),
            size: f.final_size,
            crc32: f.crc32,
            md5_16k: f.md5_16k,
            missing_articles: f.failed_articles,
            is_par2: f.is_par2() || name.to_lowercase().ends_with(".par2"),
        });
    }
    let mut passwords: Vec<Secret> = Vec::new();
    let candidates = job
        .password
        .iter()
        .chain(job.meta.get("password").into_iter().flatten());
    for p in candidates {
        if !p.is_empty() && !passwords.iter().any(|s| s.expose() == p) {
            passwords.push(Secret::new(p.clone()));
        }
    }
    PostJob {
        nzo_id: job.nzo_id.clone(),
        name: job.name.clone(),
        nzb_name: job.nzb_name.clone(),
        work_dir: job.work_dir.clone(),
        category: job.category.clone(),
        pp: job.pp,
        priority: job.priority,
        script: job.script.clone(),
        passwords,
        nzb_path: job.nzb_path.clone(),
        files,
        meta: job.meta.clone(),
        direct_unpacked: Vec::new(),
        download_failure: Some(job.fail_message.clone()).filter(|m| !m.is_empty()),
        download_log: download_report(job, now),
        bytes_downloaded: job.bytes_downloaded,
        download_time: std::time::Duration::from_millis(job.download_ms),
        url: job.url.clone(),
        missing_articles: u64::from(job.missing_articles),
        precheck: job.precheck,
        unwanted_ext_override: job.unwanted_override,
    }
}

/// History row for a finished job.
pub(crate) fn history_record(job: &Job, outcome: Option<&PostOutcome>, now: i64) -> HistoryRecord {
    let status = outcome.map_or(JobStatus::Failed, |o| o.status);
    let mut r = HistoryRecord::new(job.nzo_id.clone(), job.name.clone(), status, now);
    r.nzb_name.clone_from(&job.nzb_name);
    r.category = Some(job.category.clone());
    r.pp = job.pp;
    r.script.clone_from(&job.script);
    r.url.clone_from(&job.url);
    r.path = job.work_dir.to_string_lossy().into_owned();
    r.download_time = i64::try_from(job.download_ms / 1000).unwrap_or(i64::MAX);
    r.downloaded = job.bytes_downloaded;
    r.bytes = job.bytes;
    r.md5sum.clone_from(&job.md5sum);
    r.password.clone_from(&job.password);
    r.duplicate_key.clone_from(&job.duplicate_key);
    r.time_added = job.time_added;
    r.url_info = job
        .meta
        .get("details")
        .or_else(|| job.meta.get("more_info"))
        .and_then(|v| v.first().cloned())
        .unwrap_or_default();
    match outcome {
        Some(o) => {
            r.name.clone_from(&o.final_name);
            if r.name.is_empty() {
                r.name.clone_from(&job.name);
            }
            r.fail_message.clone_from(&o.fail_message);
            r.storage = o.storage.to_string_lossy().into_owned();
            r.postproc_time = i64::try_from(o.post_proc_time.as_secs()).unwrap_or(i64::MAX);
            r.script_line = o.script_line.clone().unwrap_or_default();
            r.stage_log = o
                .stages
                .iter()
                .map(|s| StageLog {
                    name: s.name.clone(),
                    actions: s.actions.clone(),
                })
                .collect();
        }
        None => {
            r.fail_message.clone_from(&job.fail_message);
            let lines = download_report(job, now);
            if !lines.is_empty() || !job.fail_message.is_empty() {
                let mut actions = lines;
                if !job.fail_message.is_empty() {
                    actions.push(job.fail_message.clone());
                }
                r.stage_log = vec![StageLog {
                    name: "Download".to_owned(),
                    actions,
                }];
            }
        }
    }
    StageLog::sort(&mut r.stage_log);
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::job_with_files;

    #[test]
    fn roundtrip_through_record() {
        let mut job = job_with_files(&[3, 2]);
        job.files[0].articles[0].state = ArtState::Done;
        job.files[0].first_settled = true;
        job.files[0].articles[1].state = ArtState::Failed;
        job.files[0].encoded_name = Some("x.bin".into());
        job.files[1].phase = FilePhase::Complete;
        job.files[1].final_name = Some("y.bin".into());
        job.par2.md5_names.insert([3; 16], "z".into());
        job.order = vec![1, 0];
        let mut rec = job_record(&job, true);
        // Simulate the store: done articles and finished files' articles are not loaded.
        rec.files[0]
            .articles
            .retain(|a| a.state != ArticleState::Done);
        rec.files[1].articles.clear();
        rec.files[1].state = FileState::Done;
        let back = restore_job(rec, JobKey(9));
        assert_eq!(back.order, vec![1, 0]);
        assert_eq!(back.files[0].articles.len(), 2);
        assert_eq!(back.files[0].unsettled, 1);
        assert_eq!(back.files[0].failed_articles, 1);
        assert!(back.files[0].first_settled);
        assert_eq!(back.files[0].encoded_name.as_deref(), Some("x.bin"));
        assert_eq!(back.files[1].phase, FilePhase::Complete);
        assert_eq!(back.files[1].final_name.as_deref(), Some("y.bin"));
        assert_eq!(back.first_pending, 0);
        assert_eq!(
            back.par2.md5_names.get(&[3; 16]).map(String::as_str),
            Some("z")
        );
        assert_eq!(back.files[0].target.job, JobKey(9));
    }

    #[test]
    fn report_lines() {
        let mut job = job_with_files(&[1]);
        job.download_ms = 10_000;
        job.bytes_downloaded = 10 * 1024 * 1024;
        job.missing_articles = 2;
        job.avg_stamp = 0;
        let lines = download_report(&job, 3 * 86_400);
        assert_eq!(
            lines[0],
            "Downloaded in 10 seconds at an average of 1.0 MB/s"
        );
        assert_eq!(lines[1], "Age: 3d");
        assert_eq!(lines[2], "2 articles were missing");
    }
}
