//! Extraction options, progress events and the result report.

use std::fmt;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::error::ExtractError;

/// What to do when an extracted file already exists in the destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverwritePolicy {
    /// Replace the existing file.
    #[default]
    Overwrite,
    /// Keep the existing file and drop the extracted one.
    Skip,
    /// Keep both; the new file gets a `name(1).ext` style suffix.
    Rename,
}

/// A progress notification emitted while extracting.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Progress {
    /// Extraction moved on to another volume (RAR only; 1-based `index`).
    Volume {
        /// 1-based number of the volume being read.
        index: usize,
        /// Total number of volumes in the set.
        total: usize,
        /// File name of the volume.
        name: String,
    },
    /// An entry was extracted (path relative to the destination, as stored in the archive).
    File {
        /// Entry path.
        path: PathBuf,
    },
}

/// Shared progress callback. Cheap to clone; called from the extracting thread.
#[derive(Clone)]
pub struct ProgressCallback(Arc<dyn Fn(&Progress) + Send + Sync>);

impl ProgressCallback {
    /// Wrap a closure.
    pub fn new(f: impl Fn(&Progress) + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    pub(crate) fn call(&self, p: &Progress) {
        (self.0)(p);
    }
}

impl fmt::Debug for ProgressCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ProgressCallback(..)")
    }
}

/// Options for [`extract`](crate::extract).
#[derive(Debug, Clone)]
pub struct ExtractOptions {
    /// Candidate passwords, tried in order after an attempt without a password.
    pub passwords: Vec<String>,
    /// Conflict handling for files that already exist in the destination.
    pub overwrite: OverwritePolicy,
    /// Keep the directory structure stored in the archive (`false` flattens into `dest`).
    pub keep_paths: bool,
    /// Raise to abort a running extraction ([`ExtractError::Cancelled`]).
    pub cancel: Option<Arc<AtomicBool>>,
    /// Receives progress events.
    pub progress: Option<ProgressCallback>,
    /// Explicit `unrar` binary; otherwise `FENZBD_UNRAR`, then `PATH`.
    pub unrar: Option<PathBuf>,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        Self {
            passwords: Vec::new(),
            overwrite: OverwritePolicy::default(),
            keep_paths: true,
            cancel: None,
            progress: None,
            unrar: None,
        }
    }
}

impl ExtractOptions {
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed))
    }

    pub(crate) fn check_cancel(&self) -> Result<(), ExtractError> {
        if self.is_cancelled() {
            Err(ExtractError::Cancelled)
        } else {
            Ok(())
        }
    }

    pub(crate) fn emit(&self, p: &Progress) {
        if let Some(cb) = &self.progress {
            cb.call(p);
        }
    }
}

/// Outcome of a successful extraction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractReport {
    /// Files written into the destination (final paths; directories are not listed).
    pub files: Vec<PathBuf>,
    /// Volumes that were read.
    pub volumes_used: Vec<PathBuf>,
    /// The password that unlocked the archive, `None` if it was not encrypted.
    pub password_used: Option<String>,
}
