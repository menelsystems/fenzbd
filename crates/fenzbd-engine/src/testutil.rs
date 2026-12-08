//! Builders for unit tests.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use fenzbd_core::work::{FileTarget, ServerSpec, TlsVerify};
use fenzbd_core::{JobKey, JobStatus, NzoId, PostProcessing, Priority, ServerIdx, ServerSet};

use crate::model::{Article, FilePhase, Job, JobFile, Par2State};

pub(crate) fn spec(idx: u16, priority: u8) -> ServerSpec {
    ServerSpec {
        idx: ServerIdx(idx),
        name: format!("server{idx}"),
        display_name: format!("Server {idx}"),
        host: "localhost".into(),
        port: 119,
        tls: false,
        tls_verify: TlsVerify::Strict,
        username: None,
        password: None,
        connections: 1,
        priority,
        timeout: Duration::from_secs(30),
        pipelining: 1,
        retention: None,
        ssl_ciphers: None,
        required: false,
        optional: false,
        bind_ip: None,
    }
}

/// A job with one file per entry, each with that many 1000-byte articles.
pub(crate) fn job_with_files(articles: &[u32]) -> Job {
    let files: Vec<JobFile> = articles
        .iter()
        .enumerate()
        .map(|(fi, n)| {
            let arts: Vec<Article> = (0..*n)
                .map(|i| Article::new(i + 1, 1000, Arc::from(format!("f{fi}a{i}@x"))))
                .collect();
            let bytes = u64::from(*n) * 1000;
            JobFile {
                subject: format!("file{fi}.bin"),
                subject_name: format!("file{fi}.bin"),
                date: 0,
                bytes,
                bytes_left: bytes,
                unsettled: *n,
                articles: arts,
                first_settled: false,
                cursor: 0,
                in_flight: 0,
                exhausted: ServerSet::new(),
                par2: None,
                postponed: false,
                phase: FilePhase::Downloading,
                encoded_name: None,
                yenc_size: None,
                md5_16k: None,
                final_name: None,
                final_size: 0,
                crc32: None,
                failed_articles: 0,
                failed_bytes: 0,
                target: Arc::new(FileTarget {
                    job: JobKey(1),
                    file: fi as u32,
                    part_path: PathBuf::from(format!("{fi}.part")),
                    expected_size: None,
                }),
                removed: false,
                server_cursor: Vec::new(),
                retry: Vec::new(),
                finalize_attempts: 0,
            }
        })
        .collect();
    let bytes = files.iter().map(|f| f.bytes).sum();
    Job {
        key: JobKey(1),
        nzo_id: NzoId::new("SABnzbd_nzo_test"),
        name: "job".into(),
        nzb_name: "job.nzb".into(),
        password: None,
        category: "*".into(),
        script: None,
        priority: Priority::Normal,
        pp: PostProcessing::Delete,
        status: JobStatus::Queued,
        time_added: 0,
        avg_stamp: 0,
        url: None,
        md5sum: None,
        duplicate_key: None,
        duplicate: None,
        oversized: false,
        unwanted: false,
        fail_message: String::new(),
        work_dir: PathBuf::from("work"),
        nzb_path: None,
        meta: BTreeMap::new(),
        order: (0..files.len() as u32).collect(),
        first_pending: files.len() as u32,
        first_count: files.len() as u32,
        files,
        bytes,
        bytes_par2: 0,
        bytes_downloaded: 0,
        bytes_missing: 0,
        bad_articles: 0,
        missing_articles: 0,
        malformed_articles: 0,
        duplicate_articles: 0,
        in_flight: 0,
        exhausted: ServerSet::new(),
        retention_excluded: ServerSet::new(),
        precheck: false,
        reuse: false,
        propagate_until: None,
        par2: Par2State::default(),
        server_bytes: BTreeMap::new(),
        download_ms: 0,
        finalizing: 0,
        last_prospective: None,
        renames: BTreeMap::new(),
        used_names: HashSet::new(),
        refetches: 0,
        ending: false,
        alive: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        prospective_pending: false,
        unwanted_override: false,
    }
}
