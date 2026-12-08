//! Adapters that let the engine drive the downloader and the post-processor.
//!
//! The engine and the downloader need each other: `Engine::start` wants a
//! [`DownloaderControl`] and returns the work source the downloader is started with. The
//! [`DownloaderGlue`] breaks the cycle: it is handed to the engine empty and filled with the
//! running [`Downloader`] right after; calls made before that are no-ops (the engine only
//! touches the downloader once work flows).

use std::io;
use std::sync::{Arc, PoisonError, RwLock};

use fenzbd_core::post::{PostJob, PostOutcome, PostProgress};
use fenzbd_core::work::{FileTarget, ServerSpec};
use fenzbd_downloader::{Downloader, ServerLiveStats};
use fenzbd_engine::{
    BoxFuture, CancellationToken, DownloaderControl, PostProcessor, ServerConnections,
};
use fenzbd_postproc::PostConfig;
use tokio::sync::mpsc;

/// [`DownloaderControl`] over a late-bound [`Downloader`].
#[derive(Debug, Default)]
pub struct DownloaderGlue {
    inner: RwLock<Option<Arc<Downloader>>>,
}

impl DownloaderGlue {
    /// Binds the running downloader.
    pub fn bind(&self, dl: Arc<Downloader>) {
        *self.inner.write().unwrap_or_else(PoisonError::into_inner) = Some(dl);
    }

    /// Unbinds and returns the downloader (for shutdown).
    pub fn take(&self) -> Option<Arc<Downloader>> {
        self.inner
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
    }

    fn get(&self) -> Option<Arc<Downloader>> {
        self.inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Live per-server statistics (empty before the downloader is bound).
    pub fn live_stats(&self) -> Vec<ServerLiveStats> {
        self.get().map(|d| d.server_stats()).unwrap_or_default()
    }
}

impl DownloaderControl for DownloaderGlue {
    fn set_speed_limit(&self, limit: Option<u64>) {
        if let Some(d) = self.get() {
            d.set_speed_limit(limit);
        }
    }

    fn reconfigure(&self, servers: Vec<ServerSpec>) {
        if let Some(d) = self.get() {
            d.reconfigure(servers);
        }
    }

    fn close_file<'a>(&'a self, target: &'a FileTarget) -> BoxFuture<'a, io::Result<()>> {
        Box::pin(async move {
            match self.get() {
                Some(d) => d.close_file(target).await,
                None => Ok(()),
            }
        })
    }

    fn disconnect_all(&self) {
        if let Some(d) = self.get() {
            d.disconnect_all();
        }
    }

    fn speed(&self) -> u64 {
        self.get().map_or(0, |d| d.speed())
    }

    fn server_stats(&self) -> Vec<ServerConnections> {
        self.live_stats()
            .into_iter()
            .map(|s| ServerConnections {
                idx: s.idx,
                active_connections: s.active_connections,
            })
            .collect()
    }
}

/// [`PostProcessor`] over `fenzbd-postproc`, with live-swappable settings.
#[derive(Debug)]
pub struct PostGlue {
    inner: RwLock<fenzbd_postproc::PostProcessor>,
}

impl PostGlue {
    /// A post-processor using `cfg`.
    #[must_use]
    pub fn new(cfg: PostConfig) -> Self {
        Self {
            inner: RwLock::new(fenzbd_postproc::PostProcessor::new(cfg)),
        }
    }

    /// Replaces the settings; jobs already running keep theirs.
    pub fn set_config(&self, cfg: PostConfig) {
        *self.inner.write().unwrap_or_else(PoisonError::into_inner) =
            fenzbd_postproc::PostProcessor::new(cfg);
    }

    fn current(&self) -> fenzbd_postproc::PostProcessor {
        self.inner
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl PostProcessor for PostGlue {
    fn process(
        &self,
        job: PostJob,
        progress: mpsc::Sender<PostProgress>,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, PostOutcome> {
        let pp = self.current();
        Box::pin(async move { pp.process(job, progress, cancel).await })
    }
}
