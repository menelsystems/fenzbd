//! Post-processing for fenzbd: turns a finished download ([`PostJob`]) into a finished job
//! ([`PostOutcome`]).
//!
//! The pipeline follows sabnzbd's `process_job`, gated by the job's pp level:
//!
//! 1. **Checks**: a failed download (or an empty job folder) skips straight to the failure
//!    path.
//! 2. **Verify / repair** (pp ≥ 1): quick check of the engine's whole-file CRCs against the
//!    par2 file hashes, then par2 verify and repair per recovery set (misnamed files are
//!    renamed through par2). Without par2 data, SFV files are checked. When too few recovery
//!    blocks exist but postponed volumes could supply them, the outcome carries a
//!    [`RetryRequest::FetchMoreBlocks`](fenzbd_core::post::RetryRequest) instead.
//! 3. **Unpack** (pp ≥ 2): split files are joined, RAR/7z/zip sets extracted (passwords tried
//!    in order) and nested archives unpacked recursively into `_UNPACK_<name>`.
//! 4. **Cleanup** (pp = 3 deletes the archives after a successful unpack), `cleanup_list`,
//!    unwanted extensions, samples, NZB-only downloads.
//! 5. **Deobfuscation**, folder rename, **sorting** into the complete folder, permissions.
//! 6. **User script** with sabnzbd's `SAB_*` environment.
//!
//! Heavy work runs on a blocking thread; [`PostProcessor::process`] is async, reports
//! [`PostProgress`] and stops promptly when its [`CancellationToken`] fires.
//!
//! ```no_run
//! use fenzbd_config::{Config, PathRoots};
//! use fenzbd_postproc::{PostConfig, PostProcessor};
//!
//! # async fn demo(job: fenzbd_core::post::PostJob) {
//! let cfg = Config::default();
//! let roots = PathRoots::for_ini(std::path::Path::new("/config/sabnzbd.ini"));
//! let pp = PostProcessor::new(PostConfig::from_config(&cfg, &roots));
//! let (tx, mut rx) = tokio::sync::mpsc::channel::<fenzbd_core::post::PostProgress>(32);
//! tokio::spawn(async move { while let Some(p) = rx.recv().await { println!("{}", p.action_line); } });
//! let outcome = pp.process(job, tx, Default::default()).await;
//! println!("{:?}", outcome.status);
//! # }
//! ```

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod cleanup;
mod config;
mod deobf;
mod fsutil;
mod par;
mod pipeline;
mod script;
mod state;
mod unpack;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use fenzbd_core::JobStatus;
use fenzbd_core::post::{PostJob, PostOutcome, PostProgress, PpStatus};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub use config::{CategoryDir, PostConfig, ScriptEnv};

/// Runs the post-processing pipeline. Cheap to clone; share one per application.
#[derive(Debug, Clone)]
pub struct PostProcessor {
    cfg: Arc<PostConfig>,
}

impl PostProcessor {
    /// A post-processor using `cfg`.
    #[must_use]
    pub fn new(cfg: PostConfig) -> Self {
        Self { cfg: Arc::new(cfg) }
    }

    /// The settings in use.
    #[must_use]
    pub fn config(&self) -> &PostConfig {
        &self.cfg
    }

    /// A post-processor with other settings (e.g. after the configuration changed).
    #[must_use]
    pub fn with_config(&self, cfg: PostConfig) -> Self {
        Self::new(cfg)
    }

    /// Post-process `job`.
    ///
    /// Progress updates go to `progress` (dropped when the channel is full). Cancelling
    /// `cancel` aborts between and within stages: the outcome is then `Failed` with
    /// `"Post-processing was aborted"`.
    pub async fn process(
        &self,
        job: PostJob,
        progress: mpsc::Sender<PostProgress>,
        cancel: CancellationToken,
    ) -> PostOutcome {
        let flag = Arc::new(AtomicBool::new(cancel.is_cancelled()));
        let _watcher = AbortOnDrop({
            let flag = Arc::clone(&flag);
            let cancel = cancel.clone();
            tokio::spawn(async move {
                cancel.cancelled().await;
                flag.store(true, Ordering::Relaxed);
            })
        });
        let cfg = Arc::clone(&self.cfg);
        let fallback = crashed(&job);
        let result =
            tokio::task::spawn_blocking(move || pipeline::run(&cfg, &job, progress, flag)).await;
        result.unwrap_or_else(|e| {
            tracing::error!(error = %e, "post-processing task failed");
            fallback
        })
    }
}

/// Aborts the cancel-watcher task when `process` returns or is dropped.
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Outcome reported when the pipeline thread panicked.
fn crashed(job: &PostJob) -> PostOutcome {
    PostOutcome {
        nzo_id: job.nzo_id.clone(),
        status: JobStatus::Failed,
        fail_message: "Post-processing was aborted".into(),
        storage: job.work_dir.clone(),
        stages: Vec::new(),
        post_proc_time: std::time::Duration::ZERO,
        script_line: None,
        script_log: None,
        final_name: job.name.clone(),
        pp_status: PpStatus::DownloadFailed,
        retry: None,
        new_nzbs: Vec::new(),
    }
}
