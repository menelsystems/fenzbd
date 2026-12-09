//! SQLite persistence for fenzbd: queue, history, RSS dedupe, statistics and misc state.
//!
//! This replaces sabnzbd's pickled admin files and `history1.db` with one transactional
//! database (WAL, foreign keys on, versioned embedded migrations via `PRAGMA user_version`).
//!
//! # Usage
//!
//! ```
//! use fenzbd_store::{Store, JobRecord, FileRecord, ArticleRecord, InsertAt, HistoryQuery};
//!
//! let store = Store::open_in_memory()?;
//! let mut job = JobRecord::new("My.Release", 1_700_000_000);
//! job.files.push(FileRecord::new(
//!     "a.rar",
//!     vec![ArticleRecord::new(1, "abc@example", 700_000), ArticleRecord::new(2, "def@example", 700_000)],
//! ));
//! let file_ids = store.insert_job(&job, InsertAt::Bottom)?;
//! store.mark_articles_done(&[fenzbd_store::ArticleRef { file: file_ids[0], number: 1 }])?;
//!
//! let queue = store.load_queue()?; // after a restart: only pending articles
//! assert_eq!(queue[0].files[0].articles.len(), 1);
//! let (rows, total) = store.history(&HistoryQuery::default())?;
//! assert_eq!((rows.len(), total), (0, 0));
//! # Ok::<(), fenzbd_store::Error>(())
//! ```
//!
//! # Design
//!
//! - [`Store`] is `Clone` and synchronous; async callers use `spawn_blocking`. See the `Store` docs for
//!   the connection strategy (one writer + one WAL reader, documented on the private `db` module).
//! - Queue ([`queue`]): jobs/files/articles; bulk insert in one transaction, batched progress
//!   updates ([`ProgressBatch`]), reorder operations, restart loading of pending work.
//! - History ([`history`]): sabnzbd-compatible rows, search, archive, purge, retention.
//! - RSS ([`rss`]): `(feed, url)` dedupe store with the `G/B/D/X` state machine results.
//! - Stats ([`stats`]): per-server per-day counters; day/week/month sums are derived.
//! - KV ([`kv`]): typed misc state.
//!
//! # Recommended write pattern
//!
//! Keep **one writer task** in the engine that owns a [`ProgressBatch`] accumulator and flushes
//! it every second or so (or every N articles) via [`Store::apply_progress`]. One transaction
//! per flush is far cheaper than one per article, and `synchronous=FULL` is then affordable.
//! Never call store methods from inside another store call's closure; the connections are
//! plain mutexes and nesting `read` in `write` would deadlock.
//!
//! Timestamps are always passed in by the caller (unix seconds / local `YYYY-MM-DD` days), so
//! behaviour is deterministic and the crate has no clock or timezone dependency.
//!
//! The shared API enums and ids come from `fenzbd-core` and are re-exported here.

mod db;
mod error;
pub mod history;
pub mod kv;
pub mod model;
pub mod queue;
pub mod rss;
pub mod stats;

pub use db::{SCHEMA_VERSION, Store};
pub use error::{Error, Result};
pub use fenzbd_core::{JobStatus, NzoId, PostProcessing, Priority, ServerSet};
pub use history::{DoneCounts, HistoryQuery, HistorySizes, PurgeScope, Retention, convert_search};
pub use model::{
    ArticleRecord, ArticleRef, ArticleState, FileId, FileRecord, FileState, HistoryRecord,
    JobRecord, RssItem, RssState, StageLog, new_nzo_id,
};
pub use queue::{InsertAt, JobProgress, ProgressBatch};
pub use rss::{RSS_RETENTION_SECS, RssQuery};
pub use stats::{Periods, QuotaState, ServerStats, StatDelta, StatsSummary};
