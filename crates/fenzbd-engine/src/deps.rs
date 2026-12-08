//! What the engine needs from the rest of the program.
//!
//! Async trait methods return [`BoxFuture`] so the traits stay object-safe without an
//! `async-trait` dependency; implementors write `Box::pin(async move { ... })`.

use std::future::Future;
use std::io;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;

use fenzbd_core::ServerIdx;
use fenzbd_core::post::{PostJob, PostOutcome, PostProgress};
use fenzbd_core::work::{FileTarget, ServerSpec};
use fenzbd_store::Store;
use tokio::sync::mpsc;
pub use tokio_util::sync::CancellationToken;

use crate::clock::Clock;
use crate::config::EngineConfig;
use crate::types::{PreQueueInput, PreQueueVerdict};

/// A boxed, sendable future.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Live per-server numbers reported by the downloader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerConnections {
    /// Server index.
    pub idx: ServerIdx,
    /// Established connections.
    pub active_connections: usize,
}

/// Control surface of the downloader (implemented by the binary over `fenzbd-downloader`).
pub trait DownloaderControl: Send + Sync + 'static {
    /// Limits total speed (bytes/s); `None` removes the limit.
    fn set_speed_limit(&self, limit: Option<u64>);
    /// Applies a new server table.
    fn reconfigure(&self, servers: Vec<ServerSpec>);
    /// Flushes and closes the part file of `target`; called once every article of the file
    /// has reported, before the engine renames it.
    fn close_file<'a>(&'a self, target: &'a FileTarget) -> BoxFuture<'a, io::Result<()>>;
    /// Drops every connection (autodisconnect).
    fn disconnect_all(&self);
    /// Current download speed in bytes/s.
    fn speed(&self) -> u64;
    /// Live connection counts per server.
    fn server_stats(&self) -> Vec<ServerConnections> {
        Vec::new()
    }
}

/// Runs post-processing for one job (implemented by `fenzbd-postproc`).
pub trait PostProcessor: Send + Sync + 'static {
    /// Processes `job`, sending progress updates, and returns the outcome. `cancel` aborts it
    /// (the outcome is then a failure, "Post-processing was aborted").
    fn process(
        &self,
        job: PostJob,
        progress: mpsc::Sender<PostProgress>,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, PostOutcome>;
}

/// The pre-queue user script (sabnzbd `pre_script`).
pub trait PreQueueHook: Send + Sync + 'static {
    /// Decides whether and how a job is queued.
    fn check(&self, input: PreQueueInput) -> BoxFuture<'_, PreQueueVerdict>;
}

/// Computes the smart-duplicate key of a job name (provided by `fenzbd-sorting`).
pub type DuplicateKeyFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Free disk space lookup (overridable for tests).
pub trait DiskSpace: Send + Sync + 'static {
    /// Bytes available to unprivileged users on the filesystem holding `path`.
    fn available(&self, path: &Path) -> io::Result<u64>;
}

/// [`DiskSpace`] backed by `statvfs`/`GetDiskFreeSpaceEx`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemDiskSpace;

impl DiskSpace for SystemDiskSpace {
    fn available(&self, path: &Path) -> io::Result<u64> {
        fs4::available_space(path)
    }
}

/// Everything [`Engine::start`](crate::Engine::start) needs.
pub struct EngineDeps {
    /// Database.
    pub store: Store,
    /// Initial configuration.
    pub config: EngineConfig,
    /// Downloader control.
    pub downloader: Arc<dyn DownloaderControl>,
    /// Post-processor.
    pub post: Arc<dyn PostProcessor>,
    /// Wall clock.
    pub clock: Arc<dyn Clock>,
    /// Initial server table.
    pub servers: Vec<ServerSpec>,
    /// Optional pre-queue script.
    pub pre_queue: Option<Arc<dyn PreQueueHook>>,
    /// Optional smart-duplicate key function.
    pub duplicate_key: Option<DuplicateKeyFn>,
    /// Disk space lookup.
    pub disk: Arc<dyn DiskSpace>,
}

impl EngineDeps {
    /// Deps with the system clock, no servers, no hooks and the system disk-space lookup.
    pub fn new(
        store: Store,
        config: EngineConfig,
        downloader: Arc<dyn DownloaderControl>,
        post: Arc<dyn PostProcessor>,
    ) -> Self {
        Self {
            store,
            config,
            downloader,
            post,
            clock: Arc::new(crate::clock::SystemClock),
            servers: Vec::new(),
            pre_queue: None,
            duplicate_key: None,
            disk: Arc::new(SystemDiskSpace),
        }
    }
}

impl std::fmt::Debug for EngineDeps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineDeps")
            .field("config", &self.config)
            .field("servers", &self.servers.len())
            .finish_non_exhaustive()
    }
}
