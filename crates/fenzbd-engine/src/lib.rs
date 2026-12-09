//! The fenzbd download engine: queue, dispatch, job bookkeeping, persistence.
//!
//! One actor task owns all queue state (see `docs/design/core.md`). Everything else talks to
//! it through an [`EngineHandle`] (commands with replies, a `watch` channel of
//! [`QueueSnapshot`]s, a `broadcast` channel of [`fenzbd_core::Event`]s) or, for the
//! downloader, through [`EngineWork`], which implements [`fenzbd_core::work::WorkSource`].
//!
//! # Usage
//!
//! ```no_run
//! # async fn demo(store: fenzbd_store::Store,
//! #     downloader: std::sync::Arc<dyn fenzbd_engine::DownloaderControl>,
//! #     post: std::sync::Arc<dyn fenzbd_engine::PostProcessor>) -> Result<(), Box<dyn std::error::Error>> {
//! use fenzbd_engine::{AddOptions, Engine, EngineConfig, EngineDeps};
//!
//! let deps = EngineDeps::new(store, EngineConfig::default(), downloader, post);
//! let (engine, work) = Engine::start(deps).await?;
//! // Hand `work` to fenzbd-downloader; serve the API from `engine`.
//! let ids = engine.add_nzb(std::fs::read("x.nzb")?, "x.nzb", AddOptions::default()).await?;
//! let snapshot = engine.snapshot().borrow().clone();
//! assert_eq!(snapshot.slots[0].nzo_id, ids[0]);
//! engine.shutdown().await?;
//! # Ok(()) }
//! ```
//!
//! # Structure
//!
//! Rules are pure, unit-tested modules; the actor is a thin shell around them:
//! - `queue`: ordering (priority groups, switch, sort, moves),
//! - `dispatch`: which article goes to which server (priority/try-set eligibility,
//!   retention, first-article phase, per-server "nothing left" caches),
//! - `job`: applying outcomes, hopeless detection, par2 postponing / on-demand promotion,
//!   final file names,
//! - `ingest`: NZB → job (naming, password, category, duplicates, limits),
//! - `snapshot`: API queue fields,
//! - `persist`: the batched store-writer task,
//! - `meter`: statistics and quota.

mod actor;
mod article_map;
pub mod clock;
pub mod config;
mod deps;
mod dispatch;
mod format;
mod handle;
mod ingest;
mod job;
mod meter;
mod model;
mod naming;
mod par2;
mod persist;
mod queue;
mod records;
mod snapshot;
#[cfg(test)]
mod testutil;
mod types;
mod work;

pub use actor::SwitchWith;
pub use article_map::{
    ArchiveType, ArticleCounts, ArticleMapData, MapServer, RepairOutlook,
};
pub use clock::{Clock, ManualClock, SystemClock};
pub use config::{
    Category, DupeAction, EngineConfig, QuotaConfig, QuotaPeriod, SortDirection, SortField,
    UnwantedAction,
};
pub use deps::{
    BoxFuture, CancellationToken, DiskSpace, DownloaderControl, DuplicateKeyFn, EngineDeps,
    PostProcessor, PreQueueHook, ServerConnections, SystemDiskSpace,
};
pub use format::{calc_age, format_time_string, to_units};
pub use handle::{Engine, EngineHandle};
pub use naming::is_probably_obfuscated;
pub use queue::FileMove;
pub use types::{
    AddError, AddOptions, EngineError, FileSlot, FileStatus, PpSlot, PreQueueInput,
    PreQueueVerdict, QueueSlot, QueueSnapshot, QueueStatus, RetryResult, ServerSlot, SpeedLimit,
    Warning,
};
pub use work::EngineWork;
