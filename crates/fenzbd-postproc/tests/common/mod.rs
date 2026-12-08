//! Shared helpers for the integration tests.
#![allow(
    dead_code,
    unreachable_pub,
    clippy::print_stdout,
    clippy::unwrap_used,
    clippy::expect_used
)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fenzbd_core::post::{FileInfo, PostJob, PostOutcome, PostProgress};
use fenzbd_core::{NzoId, PostProcessing, Priority, Secret};
use fenzbd_postproc::{PostConfig, PostProcessor};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

/// Temp directories for one test: `incomplete/`, `complete/`, `scripts/`.
pub struct Env {
    pub tmp: tempfile::TempDir,
    pub incomplete: PathBuf,
    pub complete: PathBuf,
    pub scripts: PathBuf,
}

impl Env {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let env = Env {
            incomplete: root.join("incomplete"),
            complete: root.join("complete"),
            scripts: root.join("scripts"),
            tmp,
        };
        for d in [&env.incomplete, &env.complete, &env.scripts] {
            fs::create_dir_all(d).unwrap();
        }
        env
    }

    /// Default settings pointing at this environment.
    pub fn config(&self) -> PostConfig {
        let mut cfg = PostConfig::new(&self.complete);
        cfg.script_dir = Some(self.scripts.clone());
        cfg
    }

    /// A job whose folder exists (with `__ADMIN__`) but has no files yet.
    pub fn job(&self, name: &str) -> PostJob {
        let work_dir = self.incomplete.join(name);
        fs::create_dir_all(work_dir.join("__ADMIN__")).unwrap();
        PostJob {
            nzo_id: NzoId::new("SABnzbd_nzo_test0001"),
            name: name.to_owned(),
            nzb_name: format!("{name}.nzb"),
            work_dir,
            category: "*".into(),
            pp: PostProcessing::Delete,
            priority: Priority::Normal,
            script: None,
            passwords: Vec::new(),
            nzb_path: None,
            files: Vec::new(),
            meta: BTreeMap::new(),
            direct_unpacked: Vec::new(),
            download_failure: None,
            download_log: vec!["Downloaded in 1 sec at an average of 1 MB/s".into()],
            bytes_downloaded: 1000,
            download_time: Duration::from_secs(1),
            url: None,
            missing_articles: 0,
            precheck: false,
            unwanted_ext_override: false,
        }
    }
}

/// Write `data` as `rel` in the job folder and register it like the engine would (with the
/// whole-file CRC).
pub fn add_file(job: &mut PostJob, rel: &str, data: &[u8]) -> PathBuf {
    let path = job.work_dir.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, data).unwrap();
    register(job, rel, data.len() as u64, Some(crc32fast::hash(data)));
    path
}

/// Add a `FileInfo` for a file already on disk (or postponed).
pub fn register(job: &mut PostJob, rel: &str, size: u64, crc32: Option<u32>) {
    job.files.push(FileInfo {
        path: PathBuf::from(rel),
        original_name: rel.to_owned(),
        size,
        crc32,
        md5_16k: None,
        missing_articles: 0,
        is_par2: rel.to_lowercase().contains(".par2"),
    });
}

/// Deterministic pseudo-random test data.
pub fn blob(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

/// Run the pipeline, collecting progress updates.
pub async fn run(cfg: PostConfig, job: PostJob) -> (PostOutcome, Vec<PostProgress>) {
    run_with_cancel(cfg, job, CancellationToken::new()).await
}

pub async fn run_with_cancel(
    cfg: PostConfig,
    job: PostJob,
    cancel: CancellationToken,
) -> (PostOutcome, Vec<PostProgress>) {
    let (tx, mut rx) = mpsc::channel(1024);
    let outcome = PostProcessor::new(cfg).process(job, tx, cancel).await;
    let mut progress = Vec::new();
    while let Ok(p) = rx.try_recv() {
        progress.push(p);
    }
    (outcome, progress)
}

/// All lines of a stage.
pub fn stage_lines(outcome: &PostOutcome, name: &str) -> Vec<String> {
    outcome
        .stages
        .iter()
        .find(|s| s.name == name)
        .map(|s| s.actions.clone())
        .unwrap_or_default()
}

/// Whether any line of `stage` contains `needle`.
pub fn stage_has(outcome: &PostOutcome, name: &str, needle: &str) -> bool {
    stage_lines(outcome, name)
        .iter()
        .any(|l| l.contains(needle))
}

/// Names of the entries directly inside `dir`, sorted.
pub fn ls(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn secret(s: &str) -> Secret {
    Secret::new(s)
}

/// The `unrar` binary, or `None` (test skipped) with `FENZBD_SKIP_UNRAR_TESTS=1`.
pub fn require_unrar() -> Option<PathBuf> {
    if let Some(p) = fenzbd_archive::find_unrar() {
        return Some(p);
    }
    if std::env::var("FENZBD_SKIP_UNRAR_TESTS").as_deref() == Ok("1") {
        assert!(
            std::env::var_os("CI").is_none(),
            "FENZBD_SKIP_UNRAR_TESTS=1 is not allowed when CI is set"
        );
        println!("NOTICE: SKIPPED, unrar not found (FENZBD_SKIP_UNRAR_TESTS=1)");
        return None;
    }
    panic!(
        "unrar is required for this test but was not found. Install it, point FENZBD_UNRAR at \
         it, or set FENZBD_SKIP_UNRAR_TESTS=1 to skip the tests that need it."
    );
}
