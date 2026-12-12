//! The fenzbd downloader: owns NNTP connections, fetches, decodes and writes articles, and
//! reports per-server outcomes to the engine.
//!
//! The engine implements [`WorkSource`] and owns all article bookkeeping (server priority,
//! try-sets, "missing" decisions). The downloader only reports what happened on one server:
//!
//! * connection tasks (one per configured connection) pull batches with
//!   [`WorkSource::next_batch`], fetch them pipelined, decode with `fenzbd-yenc` and write
//!   the decoded bytes at their yEnc offsets into the job's sparse `.part` file;
//! * [`ArticleOutcome`]s are reported in batches (100 outcomes or `report_interval`);
//! * login/connect failures follow sabnzbd's penalty matrix and surface as
//!   [`ServerEvent`]s;
//! * a shared token bucket implements the speed limit, [`Downloader::speed`] a ~5 s moving
//!   average.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # use fenzbd_downloader::{Downloader, DownloaderOptions};
//! # use fenzbd_core::work::WorkSource;
//! # async fn demo<W: WorkSource>(work: Arc<W>) {
//! let dl = Downloader::start(work, vec![], DownloaderOptions::default());
//! dl.set_speed_limit(Some(10 * 1024 * 1024));
//! println!("{} B/s", dl.speed());
//! dl.shutdown().await;
//! # }
//! ```
//!
//! # Behaviour worth knowing
//!
//! * A connect/login failure reports the already-fetched batch as
//!   [`ArticleResult::Cancelled`] (nothing was sent, the articles are not at fault);
//!   failures after requests were sent report [`ArticleResult::ConnectionFailed`].
//! * Decoded bytes in flight to disk are bounded by
//!   [`DownloaderOptions::write_budget_bytes`]; connections wait when the disk is behind.
//! * `Written` outcomes are reported only after the data reached the file (page cache), so
//!   the engine may call [`Downloader::close_file`] once all articles of a file reported.

mod assembler;
mod limiter;
mod meter;
mod penalty;
mod report;
mod server;

use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fenzbd_core::ServerIdx;
use fenzbd_core::work::{ArticleOutcome, FileTarget, ServerSpec, WorkSource};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

#[cfg(doc)]
use fenzbd_core::work::{ArticleResult, ServerEvent};

use crate::assembler::Assembler;
use crate::limiter::TokenBucket;
use crate::meter::SpeedMeter;
use crate::server::{ServerRuntime, Shared, spawn_server};

/// Tuning knobs. All have sensible defaults.
#[derive(Debug, Clone)]
pub struct DownloaderOptions {
    /// Upper bound on decoded bytes queued for writing (sabnzbd's article cache limit acts
    /// as backpressure here). Default 256 MiB; values above 4 GiB are clamped.
    pub write_budget_bytes: usize,
    /// Maximum number of cached open `.part` file handles (default 32).
    pub max_open_files: usize,
    /// Idle connections are closed after this long without work (default 60 s).
    pub idle_disconnect: Duration,
    /// Base delay before reconnecting after a failure; doubles per consecutive failure up
    /// to 60 s (default 5 s, like sabnzbd's reset wait).
    pub reconnect_delay: Duration,
    /// Maximum time an outcome waits for its batch to fill (default 100 ms).
    pub report_interval: Duration,
}

impl Default for DownloaderOptions {
    fn default() -> Self {
        Self {
            write_budget_bytes: 256 * 1024 * 1024,
            max_open_files: 32,
            idle_disconnect: Duration::from_secs(60),
            reconnect_delay: Duration::from_secs(5),
            report_interval: Duration::from_millis(100),
        }
    }
}

/// Server state as seen by the downloader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerState {
    /// Connections are being made as work arrives.
    Active,
    /// Deactivated by a penalty until `until`.
    Inactive {
        /// When connecting resumes.
        until: Instant,
        /// Why.
        reason: String,
    },
    /// Not started (no connections or no host configured).
    Disabled,
}

/// Live statistics of one server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerLiveStats {
    /// Server index from its [`ServerSpec`].
    pub idx: ServerIdx,
    /// Server config name.
    pub name: String,
    /// Currently established connections.
    pub active_connections: usize,
    /// Of those, connections currently fetching a batch.
    pub busy_connections: usize,
    /// Wire bytes received from this server since it was (re)started.
    pub bytes_total: u64,
    /// Current state.
    pub state: ServerState,
}

type Spawner = Box<dyn Fn(ServerSpec, Vec<CancellationToken>) -> ServerRuntime + Send + Sync>;

/// Handle to the running downloader. Dropping it cancels all connection tasks; use
/// [`Downloader::shutdown`] for a graceful stop.
pub struct Downloader {
    spawn: Spawner,
    servers: Mutex<Vec<ServerRuntime>>,
    /// Servers removed or replaced by `reconfigure`; awaited by `shutdown`.
    retired: Mutex<Vec<ServerRuntime>>,
    root: CancellationToken,
    bucket: Arc<TokenBucket>,
    assembler: Arc<Assembler>,
    epoch: watch::Sender<u64>,
    meter: Arc<SpeedMeter>,
    reporter: Mutex<Option<(JoinHandle<()>, CancellationToken)>>,
}

impl std::fmt::Debug for Downloader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Downloader")
            .field("servers", &self.lock_servers().len())
            .finish_non_exhaustive()
    }
}

impl Downloader {
    /// Start the downloader on the current tokio runtime.
    pub fn start<W: WorkSource>(
        work: Arc<W>,
        servers: Vec<ServerSpec>,
        opts: DownloaderOptions,
    ) -> Downloader {
        let root = CancellationToken::new();
        let bucket = Arc::new(TokenBucket::new());
        let assembler = Arc::new(Assembler::new(opts.write_budget_bytes, opts.max_open_files));
        let (tx, rx) = mpsc::unbounded_channel::<ArticleOutcome>();
        let total_bytes = Arc::new(AtomicU64::new(0));
        let epoch = watch::channel(0u64).0;

        let report_close = CancellationToken::new();
        let reporter = tokio::spawn(report::run(
            Arc::clone(&work),
            rx,
            opts.report_interval,
            report_close.clone(),
        ));

        let meter = Arc::new(SpeedMeter::default());
        {
            let meter = Arc::clone(&meter);
            let total = Arc::clone(&total_bytes);
            let cancel = root.clone();
            tokio::spawn(async move {
                let mut tick = tokio::time::interval(Duration::from_millis(250));
                loop {
                    tokio::select! {
                        _ = tick.tick() => meter.record(Instant::now(), total.load(Ordering::Relaxed)),
                        () = cancel.cancelled() => return,
                    }
                }
            });
        }

        let shared = Arc::new(Shared {
            work,
            opts,
            assembler: Arc::clone(&assembler),
            bucket: Arc::clone(&bucket),
            reporter: tx,
            total_bytes,
            epoch: epoch.clone(),
        });
        let spawn_root = root.clone();
        let spawn: Spawner =
            Box::new(move |spec, after| spawn_server(&shared, spec, &spawn_root, &after));
        let runtimes = servers.into_iter().map(|s| spawn(s, vec![])).collect();
        Downloader {
            spawn,
            servers: Mutex::new(runtimes),
            retired: Mutex::default(),
            root,
            bucket,
            assembler,
            epoch,
            meter,
            reporter: Mutex::new(Some((reporter, report_close))),
        }
    }

    fn lock_servers(&self) -> std::sync::MutexGuard<'_, Vec<ServerRuntime>> {
        self.servers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Apply a new server table. A server whose spec is identical to a running one (same
    /// name, index and every other field) keeps its connections. Any other server is
    /// stopped (its in-flight articles report `Cancelled`) and, if still present in the
    /// new table, started fresh, but only once all stopped servers have fully exited so
    /// stale outcomes can't be confused with the replacement's.
    pub fn reconfigure(&self, specs: Vec<ServerSpec>) {
        let mut servers = self.lock_servers();
        let mut old = std::mem::take(&mut *servers);
        let mut fresh = Vec::new();
        for spec in specs {
            if let Some(pos) = old.iter().position(|s| s.ctx.spec == spec) {
                servers.push(old.swap_remove(pos));
            } else {
                fresh.push(spec);
            }
        }
        let stopped: Vec<CancellationToken> = old.iter().map(|s| s.ctx.stopped.clone()).collect();
        for gone in &old {
            gone.ctx.cancel.cancel();
        }
        for spec in fresh {
            servers.push((self.spawn)(spec, stopped.clone()));
        }
        // Keep the handles so `shutdown` can await them (and drop finished ones).
        let mut retired = self.retired.lock().unwrap_or_else(PoisonError::into_inner);
        retired.retain(|r| !r.ctx.stopped.is_cancelled());
        retired.extend(old);
    }

    /// Limit total download speed in bytes per second; `None` removes the limit.
    pub fn set_speed_limit(&self, limit: Option<u64>) {
        self.bucket.set_limit(limit);
    }

    /// Close every connection (sabnzbd's autodisconnect on pause). In-flight articles report
    /// `Cancelled`; connections are re-established when work is available again.
    pub fn disconnect_all(&self) {
        self.epoch.send_modify(|v| *v += 1);
    }

    /// Current download speed in bytes per second (~5 s moving average).
    #[must_use]
    pub fn speed(&self) -> u64 {
        self.meter.speed()
    }

    /// Live per-server statistics, in the order of the last server table.
    #[must_use]
    pub fn server_stats(&self) -> Vec<ServerLiveStats> {
        self.lock_servers().iter().map(|s| s.ctx.stats()).collect()
    }

    /// Flush, fsync and drop the cached handle of `target`'s part file. Call it after every
    /// article of the file has reported and before renaming the file. A missing file is not
    /// an error.
    ///
    /// # Errors
    /// Any I/O error from fsync/open.
    pub async fn close_file(&self, target: &FileTarget) -> io::Result<()> {
        self.assembler.close(target.part_path.clone()).await
    }

    /// Graceful stop: cancels in-flight work (reported as `Cancelled`), waits for queued
    /// writes to finish and for every outcome to be reported.
    pub async fn shutdown(self) {
        self.root.cancel();
        let mut runtimes = std::mem::take(&mut *self.lock_servers());
        runtimes.append(&mut self.retired.lock().unwrap_or_else(PoisonError::into_inner));
        for rt in runtimes {
            for t in rt.tasks {
                let _ = t.await;
            }
        }
        self.assembler.drain().await;
        let reporter = self
            .reporter
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some((handle, close)) = reporter {
            close.cancel();
            let _ = handle.await;
        }
    }
}

impl Drop for Downloader {
    fn drop(&mut self) {
        self.root.cancel();
    }
}

/// Opens one connection to `spec` exactly as downloads do (TCP, TLS, greeting, login) and
/// closes it again. Backs the "Test" button of the server dialog.
///
/// # Errors
/// The NNTP error that stopped the handshake.
pub async fn test_server(spec: &ServerSpec) -> Result<(), fenzbd_nntp::Error> {
    let conn = fenzbd_nntp::Connection::connect(&server::spec_options(spec)).await?;
    conn.quit().await;
    Ok(())
}
