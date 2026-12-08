//! Watched folder ("dirscan"): picks up `.nzb`/`.gz`/`.bz2`/`.zip`/`.rar`/`.7z` files.
//!
//! One scan lists the folder (plus first-level sub-folders named like a category, whose name
//! becomes the job's category), then for each new non-empty candidate:
//!
//! 1. waits until its `(inode, size, mtime, ctime)` is unchanged between two polls one second
//!    apart (three tries) so half-copied files are not read;
//! 2. hands the bytes to [`QueueControl::add_nzb`] (archives included; the engine decides what
//!    is inside) with the category folder as `cat`;
//! 3. deletes the file when the job was added. Files the engine could not read stay in place
//!    and are *suspected*: they are retried only when they change. Files with no NZB inside or
//!    a rejected job, and files with other extensions, are *ignored*.
//!
//! Bookkeeping of ignored/suspected files is kept in memory and pruned when files disappear;
//! unlike sabnzbd it is not persisted across restarts (a restart retries bad files once).
//! Scans are skipped while downloads are paused with `pause_all`, and serialised.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use fenzbd_core::NzoId;
use tokio::sync::Notify;
use tokio::task::JoinSet;

use crate::TaskHandle;
use crate::config::ConfigSource;
use crate::control::{AddRequest, ControlError, JobOptions, QueueControl};

/// Largest file the scanner will read into memory.
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;
/// Imports running at once.
const MAX_CONCURRENT_IMPORTS: usize = 8;

const VALID_EXTENSIONS: [&str; 6] = ["nzb", "gz", "bz2", "zip", "rar", "7z"];

/// What changed and what one scan did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanReport {
    /// Jobs created.
    pub added: Vec<NzoId>,
    /// Files that were not stable yet or failed in a retryable way.
    pub deferred: usize,
}

/// Timing of the stability check.
#[derive(Debug, Clone, Copy)]
pub struct DirScanOptions {
    /// Number of polls before giving up on a file that keeps changing.
    pub stable_polls: u32,
    /// Delay between polls.
    pub stable_gap: Duration,
}

impl Default for DirScanOptions {
    fn default() -> Self {
        Self {
            stable_polls: 3,
            stable_gap: Duration::from_secs(1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stat {
    ino: u64,
    size: u64,
    mtime: (i64, i64),
    ctime: (i64, i64),
}

impl Stat {
    fn of(meta: &std::fs::Metadata) -> Self {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            Self {
                ino: meta.ino(),
                size: meta.size(),
                mtime: (meta.mtime(), meta.mtime_nsec()),
                ctime: (meta.ctime(), meta.ctime_nsec()),
            }
        }
        #[cfg(not(unix))]
        {
            let t = meta
                .modified()
                .ok()
                .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or((0, 0), |d| {
                    (
                        i64::try_from(d.as_secs()).unwrap_or(0),
                        i64::from(d.subsec_nanos()),
                    )
                });
            Self {
                ino: 0,
                size: meta.len(),
                mtime: t,
                ctime: (0, 0),
            }
        }
    }
}

#[derive(Debug, Default)]
struct State {
    dir: Option<PathBuf>,
    ignored: HashSet<PathBuf>,
    suspected: HashMap<PathBuf, Stat>,
    error_reported: bool,
}

struct Inner {
    control: Arc<dyn QueueControl>,
    config: ConfigSource,
    options: DirScanOptions,
    state: Mutex<State>,
    scan_lock: tokio::sync::Mutex<()>,
    trigger: Notify,
}

/// The watched-folder service. Cheap to clone.
#[derive(Clone)]
pub struct DirScanner {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for DirScanner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("DirScanner")
    }
}

struct Entry {
    path: PathBuf,
    catdir: Option<String>,
    stat: Option<Stat>,
}

struct Listing {
    entries: Vec<Entry>,
    newly_ignored: Vec<PathBuf>,
    unreadable: bool,
}

fn has_valid_ext(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| VALID_EXTENSIONS.contains(&e.to_lowercase().as_str()))
}

/// List the folder like sabnzbd's `get_suspected_files`.
fn list(dir: &Path, categories: &[String], ignored: &HashSet<PathBuf>) -> Listing {
    let mut out = Listing {
        entries: Vec::new(),
        newly_ignored: Vec::new(),
        unreadable: false,
    };
    list_into(dir, None, categories, ignored, &mut out);
    out
}

fn list_into(
    dir: &Path,
    catdir: Option<&str>,
    categories: &[String],
    ignored: &HashSet<PathBuf>,
    out: &mut Listing,
) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        if catdir.is_none() {
            out.unreadable = true;
        }
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if ignored.contains(&path) {
            out.entries.push(Entry {
                path,
                catdir: catdir.map(str::to_owned),
                stat: None,
            });
            continue;
        }
        let Ok(meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        // Symlinks (files and category folders) are never followed.
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            if catdir.is_none() {
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if let Some(cat) = categories.iter().find(|c| c.to_lowercase() == name) {
                    list_into(&path, Some(cat), categories, ignored, out);
                }
            }
            continue;
        }
        if has_valid_ext(&path) {
            out.entries.push(Entry {
                path,
                catdir: catdir.map(str::to_owned),
                stat: Some(Stat::of(&meta)),
            });
        } else {
            out.newly_ignored.push(path.clone());
            out.entries.push(Entry {
                path,
                catdir: catdir.map(str::to_owned),
                stat: None,
            });
        }
    }
}

enum Outcome {
    /// Job(s) created and the file removed.
    Added(Vec<NzoId>),
    /// Job(s) created but the file could not be removed: never import it again.
    AddedKept(Vec<NzoId>),
    /// Unreadable or failed in a retryable way: retry only when the file changes.
    Suspect,
    /// Nothing usable inside, or rejected: ignore until it goes away.
    Ignore,
    /// Still being written; look again next scan.
    Unstable,
}

impl DirScanner {
    /// Create the scanner (not yet running).
    pub fn new(
        control: Arc<dyn QueueControl>,
        config: ConfigSource,
        options: DirScanOptions,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                control,
                config,
                options,
                state: Mutex::new(State::default()),
                scan_lock: tokio::sync::Mutex::new(()),
                trigger: Notify::new(),
            }),
        }
    }

    /// Ask the running task for an immediate scan (`watched_now`, the `scan_folder` schedule).
    pub fn trigger(&self) {
        self.inner.trigger.notify_one();
    }

    /// Start the periodic scanner (`dirscan_speed` seconds; 0 = only on [`trigger`](Self::trigger)).
    pub fn spawn(&self) -> TaskHandle {
        let me = self.clone();
        TaskHandle::spawn(|mut stop| async move {
            loop {
                let cfg = me.inner.config.get();
                let speed = cfg.misc.dirscan_speed;
                let periodic = speed > 0 && !cfg.misc.dirscan_dir.as_os_str().is_empty();
                if periodic {
                    me.scan_now().await;
                }
                let wait = if periodic {
                    Duration::from_secs(u64::try_from(speed).unwrap_or(5))
                } else {
                    Duration::from_secs(5)
                };
                tokio::select! {
                    () = stop.stopped() => break,
                    () = me.inner.trigger.notified() => {
                        me.scan_now().await;
                    }
                    () = tokio::time::sleep(wait) => {}
                }
            }
        })
    }

    /// Run one scan now and wait for it. Concurrent calls are serialised.
    pub async fn scan_now(&self) -> ScanReport {
        let inner = &self.inner;
        let _guard = inner.scan_lock.lock().await;
        let cfg = inner.config.get();
        let dir = cfg.misc.dirscan_dir.clone();
        if dir.as_os_str().is_empty() {
            return ScanReport::default();
        }
        if inner.control.is_paused_all().await {
            return ScanReport::default();
        }
        let categories: Vec<String> = cfg
            .categories
            .iter()
            .filter(|c| c.name != "*")
            .map(|c| c.name.clone())
            .collect();

        let ignored = {
            let Ok(mut st) = inner.state.lock() else {
                return ScanReport::default();
            };
            if st.dir.as_deref() != Some(dir.as_path()) {
                *st = State {
                    dir: Some(dir.clone()),
                    ..State::default()
                };
            }
            st.ignored.clone()
        };

        let scan_dir = dir.clone();
        let Ok(listing) =
            tokio::task::spawn_blocking(move || list(&scan_dir, &categories, &ignored)).await
        else {
            return ScanReport::default();
        };
        if listing.unreadable {
            if let Ok(mut st) = inner.state.lock()
                && !st.error_reported
            {
                tracing::error!("Cannot read Watched Folder {}", dir.display());
                st.error_reported = true;
            }
            return ScanReport::default();
        }

        let present: HashSet<PathBuf> = listing.entries.iter().map(|e| e.path.clone()).collect();
        let mut todo: Vec<(PathBuf, Option<String>, Stat)> = Vec::new();
        {
            let Ok(mut st) = inner.state.lock() else {
                return ScanReport::default();
            };
            st.ignored.extend(listing.newly_ignored);
            for e in listing.entries {
                let Some(stat) = e.stat else { continue };
                // Changed since it was marked suspicious: give it another chance.
                if st.suspected.get(&e.path).is_some_and(|old| *old != stat) {
                    st.suspected.remove(&e.path);
                }
                if st.ignored.contains(&e.path) || st.suspected.contains_key(&e.path) {
                    continue;
                }
                if stat.size > MAX_FILE_BYTES {
                    tracing::warn!(
                        "Ignoring {}: larger than {} MiB",
                        e.path.display(),
                        MAX_FILE_BYTES / (1024 * 1024)
                    );
                    st.ignored.insert(e.path);
                } else if stat.size > 0 {
                    todo.push((e.path, e.catdir, stat));
                }
            }
        }

        let mut report = ScanReport::default();
        let mut tasks: JoinSet<(PathBuf, Stat, Outcome)> = JoinSet::new();
        for (path, catdir, stat) in todo {
            // Bound concurrency: each import holds its file in memory.
            while tasks.len() >= MAX_CONCURRENT_IMPORTS {
                if let Some(res) = tasks.join_next().await {
                    self.record(res, &mut report);
                }
            }
            let me = self.clone();
            tasks.spawn(async move {
                let (path, outcome, last) = me.import(path, catdir, stat).await;
                (path, last, outcome)
            });
        }
        while let Some(res) = tasks.join_next().await {
            self.record(res, &mut report);
        }

        if let Ok(mut st) = inner.state.lock() {
            st.ignored.retain(|p| present.contains(p));
            st.suspected.retain(|p, _| present.contains(p));
        }
        report
    }

    fn record(
        &self,
        res: std::result::Result<(PathBuf, Stat, Outcome), tokio::task::JoinError>,
        report: &mut ScanReport,
    ) {
        let Ok((path, stat, outcome)) = res else {
            return;
        };
        let Ok(mut st) = self.inner.state.lock() else {
            return;
        };
        match outcome {
            Outcome::Added(ids) => {
                st.error_reported = false;
                report.added.extend(ids);
            }
            Outcome::AddedKept(ids) => {
                st.error_reported = false;
                st.ignored.insert(path);
                report.added.extend(ids);
            }
            Outcome::Suspect => {
                report.deferred += 1;
                st.suspected.insert(path, stat);
            }
            Outcome::Ignore => {
                st.ignored.insert(path);
            }
            Outcome::Unstable => report.deferred += 1,
        }
    }

    /// Wait for the file to stop changing, then add it. Returns the path, the outcome and the
    /// last observed stat.
    async fn import(
        &self,
        path: PathBuf,
        catdir: Option<String>,
        mut stat: Stat,
    ) -> (PathBuf, Outcome, Stat) {
        tracing::info!("Trying to import {}", path.display());
        let opts = self.inner.options;
        let mut stable = false;
        for _ in 0..opts.stable_polls {
            tokio::time::sleep(opts.stable_gap).await;
            let Ok(meta) = tokio::fs::metadata(&path).await else {
                continue;
            };
            let now = Stat::of(&meta);
            if now == stat {
                stable = true;
                break;
            }
            stat = now;
        }
        if !stable {
            return (path, Outcome::Unstable, stat);
        }

        let data = match tokio::fs::read(&path).await {
            Ok(d) => Bytes::from(d),
            Err(e) => {
                tracing::warn!("Cannot read {}: {e}", path.display());
                return (path, Outcome::Suspect, stat);
            }
        };
        let filename = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let req = AddRequest {
            filename,
            options: JobOptions {
                cat: catdir,
                dup_check: true,
                ..JobOptions::default()
            },
            ..AddRequest::default()
        };
        match self.inner.control.add_nzb(data, req).await {
            Ok(ids) => {
                if let Err(e) = tokio::fs::remove_file(&path).await {
                    tracing::error!("Error removing {}: {e}", path.display());
                    return (path, Outcome::AddedKept(ids), stat);
                }
                (path, Outcome::Added(ids), stat)
            }
            // Transient: look again at the next scan, even if the file did not change.
            Err(ControlError::Retry(_) | ControlError::Unavailable(_)) => {
                (path, Outcome::Unstable, stat)
            }
            // Broken for good: retried only when the file changes.
            Err(ControlError::Failed(_)) => (path, Outcome::Suspect, stat),
            Err(_) => (path, Outcome::Ignore, stat),
        }
    }
}
