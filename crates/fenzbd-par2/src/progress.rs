//! Progress reporting and cancellation.

use crate::error::{Error, Result};
use std::path::Path;

/// The phase an event belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Stage {
    /// Scanning files for slices.
    Verifying,
    /// Computing missing slices.
    Repairing,
    /// Checking repaired files.
    VerifyingRepair,
    /// Hashing input files and computing recovery data.
    Creating,
}

/// A progress notification.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum ProgressEvent<'a> {
    /// A file (or joined group of files) is about to be scanned or checked.
    FileStarted {
        /// Current stage.
        stage: Stage,
        /// The (first) file.
        path: &'a Path,
        /// 0-based index among `total`.
        index: usize,
        /// Number of files in this stage.
        total: usize,
    },
    /// A file has been scanned; `slices_found` slices of the set were found in it.
    FileScanned {
        /// The (first) file.
        path: &'a Path,
        /// Slices of the set found in the file.
        slices_found: u32,
    },
    /// Bulk progress of a compute stage, in bytes of slice data.
    Advanced {
        /// Current stage.
        stage: Stage,
        /// Work done.
        done: u64,
        /// Total work.
        total: u64,
    },
}

/// Receives progress events from verify/repair/create, possibly from several
/// threads at once, and can request cancellation.
pub trait Progress: Sync {
    /// Called for every event. The default does nothing.
    fn event(&self, event: &ProgressEvent<'_>) {
        let _ = event;
    }

    /// Polled regularly; returning `true` aborts the operation with
    /// [`Error::Cancelled`].
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// A progress sink that ignores everything.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoProgress;

impl Progress for NoProgress {}

pub(crate) fn check_cancel(p: &dyn Progress) -> Result<()> {
    if p.is_cancelled() {
        Err(Error::Cancelled)
    } else {
        Ok(())
    }
}
