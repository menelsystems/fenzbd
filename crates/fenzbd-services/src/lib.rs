//! Ancillary services of fenzbd: RSS, scheduler, URL grabber, watched folder, notifications.
//!
//! Every service is an independent tokio task that talks to the engine only through the small
//! [`QueueControl`] trait, so each one is testable with [`testing::RecordingControl`] and no
//! real queue. The daemon implements `QueueControl` over its `EngineHandle` and wires the
//! services together:
//!
//! ```text
//!  Event bus ──► Notifier ──► email / apprise / webhook / pushover / pushbullet / prowl / script
//!  RssService ──UrlSubmit──► UrlGrabber ──QueueControl──► engine
//!  Scheduler ──QueueControl──► engine         DirScanner ──QueueControl──► engine
//! ```
//!
//! # Usage
//!
//! ```no_run
//! use std::sync::Arc;
//! use fenzbd_services::{ConfigSource, QueueControl, SystemClock};
//! use fenzbd_services::scheduler::Scheduler;
//!
//! # async fn demo(control: Arc<dyn QueueControl>, config: ConfigSource) {
//! let scheduler = Scheduler::new(control, config, Arc::new(SystemClock));
//! let task = scheduler.spawn();
//! // ... later
//! task.stop().await;
//! # }
//! ```
//!
//! Every long-running service returns a [`TaskHandle`]; dropping it (or calling
//! [`TaskHandle::stop`]) ends the task. Configuration is read live through [`ConfigSource`]
//! on every tick, so API changes apply without restarts.
//!
//! See `docs/decisions/fenzbd-services.md` for the deliberate divergences from sabnzbd.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod clock;
mod config;
pub mod control;
pub mod dirscan;
mod error;
pub mod notify;
pub mod rss;
pub mod scheduler;
pub mod testing;
pub mod urlgrab;
mod util;

use std::future::Future;

use tokio::sync::watch;
use tokio::task::JoinHandle;

pub use clock::{Clock, FakeClock, SystemClock};
pub use config::{ConfigCell, ConfigSource};
pub use control::{
    AddRequest, ControlError, FetchedNzb, HistoryRemoval, Housekeeping, JobOptions, NzoInfo,
    PendingUrl, QueueControl, UrlJobState,
};
pub use error::{Error, Result};
pub use fenzbd_nntp::install_crypto_provider;
pub use util::{SAB_VERSION, base_url, calc_age, to_units, user_agent};

/// Cooperative stop signal handed to a service's main loop.
#[derive(Debug, Clone)]
pub struct StopSignal(watch::Receiver<bool>);

impl StopSignal {
    /// Resolves once the owner asked the task to stop (or dropped its handle).
    pub async fn stopped(&mut self) {
        loop {
            if *self.0.borrow() {
                return;
            }
            if self.0.changed().await.is_err() {
                return;
            }
        }
    }

    /// Has a stop been requested?
    pub fn is_stopped(&self) -> bool {
        *self.0.borrow()
    }
}

/// Handle to a running service task. Dropping it asks the task to stop.
#[derive(Debug)]
pub struct TaskHandle {
    stop: watch::Sender<bool>,
    join: Option<JoinHandle<()>>,
}

impl TaskHandle {
    /// Spawn `f(stop_signal)` on the current tokio runtime.
    pub fn spawn<F, Fut>(f: F) -> Self
    where
        F: FnOnce(StopSignal) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let (tx, rx) = watch::channel(false);
        Self {
            stop: tx,
            join: Some(tokio::spawn(f(StopSignal(rx)))),
        }
    }

    /// Ask the task to stop and wait for it.
    pub async fn stop(mut self) {
        let _ = self.stop.send(true);
        if let Some(j) = self.join.take() {
            let _ = j.await;
        }
    }

    /// Has the task ended?
    pub fn is_finished(&self) -> bool {
        self.join.as_ref().is_none_or(JoinHandle::is_finished)
    }
}

impl Drop for TaskHandle {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}
