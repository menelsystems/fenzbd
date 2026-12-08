//! Events broadcast by the engine (consumed by notifications, scheduler, UI push, logs).

use crate::{JobStatus, NzoId};

/// Something notable happened. Mirrors sabnzbd's notification types
/// (`startup`, `download`, `pp`, `complete`, `failed`, `warning`, `error`, `queue_done`,
/// `disk_full`, `new_login`, `other`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The application started.
    Startup,
    /// The application is shutting down.
    Shutdown,
    /// A job was added to the queue.
    JobAdded {
        /// Job id.
        nzo_id: NzoId,
        /// Job name.
        name: String,
        /// Category.
        category: String,
    },
    /// A job finished downloading and entered post-processing.
    PostProcessingStarted {
        /// Job id.
        nzo_id: NzoId,
        /// Job name.
        name: String,
    },
    /// A job finished post-processing.
    JobFinished {
        /// Job id.
        nzo_id: NzoId,
        /// Job name.
        name: String,
        /// Category.
        category: String,
        /// `Completed` or `Failed`.
        status: JobStatus,
        /// Failure message (empty on success).
        fail_message: String,
    },
    /// The queue became empty after downloading.
    QueueFinished,
    /// Downloads were paused because a disk is full.
    DiskFull,
    /// Downloads were paused or resumed.
    PauseChanged {
        /// New state.
        paused: bool,
    },
    /// A warning was logged (shown in the API `warnings` mode).
    Warning(String),
    /// An error was logged.
    Error(String),
    /// A user logged in to the web UI.
    Login {
        /// Remote address.
        remote: String,
    },
}
