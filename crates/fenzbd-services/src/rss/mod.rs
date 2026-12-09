//! RSS reader: fetch feeds, run the filter rules, keep the dedupe state, queue matches.
//!
//! * [`feed`] parses RSS/Atom (with newznab attributes) into [`feed::FeedEntry`]s.
//! * [`filter`] holds the filter rules (types `A M R C < > F S G`) and the category/option
//!   resolution, see `docs/spec/ancillary.md` §2.
//! * [`RssService`] ties them to the store: per `(feed, url)` it keeps the `G`ood / `B`ad /
//!   `D`ownloaded / e`X`pired state ([`fenzbd_store::Store::rss_upsert`] and friends), starts
//!   downloads through a [`UrlSubmit`], and runs on an interval
//!   (`rss_rate` minutes, 15 s between feeds) or on demand ([`RssService::run_now`]).
//!
//! The very first scan of a feed only *stars* matches (shown with `*`, never downloaded), so
//! adding a feed does not flood the queue with its back catalogue.

pub mod feed;
pub mod filter;
mod listing;

use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fenzbd_config::{Config, RssFeed};
use fenzbd_core::{PostProcessing, Priority};
use fenzbd_store::model::{RssItem, RssState};
use fenzbd_store::{RssQuery, Store};
use tokio::sync::mpsc;

pub use listing::{FeedListing, RssListItem};

use crate::TaskHandle;
use crate::clock::Clock;
use crate::config::ConfigSource;
use crate::control::{JobOptions, NzoInfo, QueueControl};
use crate::error::{Error, Result};
use crate::notify::Notifier;
use crate::urlgrab::UrlSubmit;
use crate::util;
use feed::FeedEntry;
use filter::{Facts, FeedFilter};

/// How a scan treats the entries it finds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessOptions {
    /// Queue matching entries.
    pub download: bool,
    /// The first ever scan of a feed only stars matches.
    pub ignore_first: bool,
    /// Queue matching entries even if starred or `download` is off.
    pub force: bool,
    /// Fetch the feeds (`false` re-evaluates stored items against the current filters).
    pub readout: bool,
}

impl ProcessOptions {
    /// The periodic scan.
    pub const SCHEDULED: Self = Self {
        download: true,
        ignore_first: true,
        force: false,
        readout: true,
    };
    /// Adding or testing a feed: evaluate and record, download nothing.
    pub const PREVIEW: Self = Self {
        download: false,
        ignore_first: true,
        force: false,
        readout: true,
    };
    /// "Download all matches now".
    pub const FORCE_DOWNLOAD: Self = Self {
        download: true,
        ignore_first: false,
        force: true,
        readout: true,
    };
    /// Re-run the filters over what is stored, without network access.
    pub const REEVALUATE: Self = Self {
        download: false,
        ignore_first: false,
        force: false,
        readout: false,
    };
}

/// Outcome of scanning one feed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeedReport {
    /// Problems, de-duplicated, in sabnzbd's wording.
    pub errors: Vec<String>,
    /// Titles of entries sent to the URL grabber.
    pub downloaded: Vec<String>,
}

/// Timing knobs for the interval loop.
#[derive(Debug, Clone, Copy)]
pub struct RssOptions {
    /// Delay before the first scan (sabnzbd: random 0..rss_rate minutes).
    pub initial_delay: Option<Duration>,
    /// Pause between two feeds of one run.
    pub feed_gap: Duration,
}

impl Default for RssOptions {
    fn default() -> Self {
        Self {
            initial_delay: None,
            feed_gap: Duration::from_secs(15),
        }
    }
}

enum Command {
    RunAll,
    RunFeed(String),
}

struct Inner {
    store: Store,
    urls: Arc<dyn UrlSubmit>,
    control: Arc<dyn QueueControl>,
    config: ConfigSource,
    clock: Arc<dyn Clock>,
    notifier: Option<Arc<Notifier>>,
    options: RssOptions,
    verified: reqwest::Client,
    unverified: reqwest::Client,
    scan_lock: tokio::sync::Mutex<()>,
    tx: mpsc::UnboundedSender<Command>,
    rx: Mutex<Option<mpsc::UnboundedReceiver<Command>>>,
    next_run: AtomicI64,
}

/// The RSS service. Cheap to clone.
#[derive(Clone)]
pub struct RssService {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for RssService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("RssService")
    }
}

/// Everything [`RssService::new`] needs.
pub struct RssDeps {
    /// Dedupe store.
    pub store: Store,
    /// Where matched URLs go.
    pub urls: Arc<dyn UrlSubmit>,
    /// Engine access (pause state).
    pub control: Arc<dyn QueueControl>,
    /// Live configuration.
    pub config: ConfigSource,
    /// Time source.
    pub clock: Arc<dyn Clock>,
    /// Optional notifier for the "jobs added from RSS" email.
    pub notifier: Option<Arc<Notifier>>,
    /// Timing knobs.
    pub options: RssOptions,
}

impl std::fmt::Debug for RssDeps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RssDeps").finish_non_exhaustive()
    }
}

impl RssService {
    /// Create the service (not yet running).
    pub fn new(deps: RssDeps) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        Self {
            inner: Arc::new(Inner {
                store: deps.store,
                urls: deps.urls,
                control: deps.control,
                config: deps.config,
                clock: deps.clock,
                notifier: deps.notifier,
                options: deps.options,
                verified: util::http_client(true),
                unverified: util::http_client(false),
                scan_lock: tokio::sync::Mutex::new(()),
                tx,
                rx: Mutex::new(Some(rx)),
                next_run: AtomicI64::new(0),
            }),
        }
    }

    /// Unix time of the next scheduled scan (0 if none planned).
    pub fn next_run(&self) -> i64 {
        self.inner.next_run.load(Ordering::Relaxed)
    }

    /// Scan all enabled feeds now (or just `feed`), asynchronously, like `mode=rss_now`.
    /// A full run also restarts the interval.
    pub fn run_now(&self, feed: Option<&str>) {
        let cmd = feed.map_or(Command::RunAll, |f| Command::RunFeed(f.to_owned()));
        let _ = self.inner.tx.send(cmd);
    }

    /// Start the interval loop. Returns `None` when it is already running.
    pub fn spawn(&self) -> Option<TaskHandle> {
        let mut rx = self.inner.rx.lock().ok()?.take()?;
        let me = self.clone();
        Some(TaskHandle::spawn(|mut stop| async move {
            // A fixed deadline: on-demand single-feed runs must not postpone the interval.
            let mut deadline = tokio::time::Instant::now()
                + me.inner.options.initial_delay.unwrap_or_else(|| me.rate());
            loop {
                let interval_on = !crate::scheduler::has_rss_scan(&me.inner.config.get());
                me.inner.next_run.store(
                    if interval_on {
                        me.inner.clock.unix()
                            + i64::try_from(
                                deadline
                                    .saturating_duration_since(tokio::time::Instant::now())
                                    .as_secs(),
                            )
                            .unwrap_or(0)
                    } else {
                        0
                    },
                    Ordering::Relaxed,
                );
                let cmd = tokio::select! {
                    () = stop.stopped() => break,
                    c = rx.recv() => match c {
                        Some(c) => Some(c),
                        None => break,
                    },
                    () = tokio::time::sleep_until(deadline) => None,
                };
                match cmd {
                    // Interval fired. A configured `rss_scan` schedule replaces it.
                    None if !interval_on => {}
                    None | Some(Command::RunAll) => {
                        if !me.run_all(&mut stop).await {
                            break;
                        }
                    }
                    Some(Command::RunFeed(f)) => {
                        let _ = me.process_feed(&f, ProcessOptions::SCHEDULED).await;
                        continue;
                    }
                }
                deadline = tokio::time::Instant::now() + me.rate();
            }
        }))
    }

    fn rate(&self) -> Duration {
        let minutes = self.inner.config.get().misc.rss_rate.max(1);
        Duration::from_secs(u64::try_from(minutes).unwrap_or(60) * 60)
    }

    /// Scan every enabled feed. Returns `false` if stopped midway.
    async fn run_all(&self, stop: &mut crate::StopSignal) -> bool {
        if self.inner.control.is_paused_all().await {
            tracing::debug!("RSS scan skipped: downloads are paused");
            return true;
        }
        let names: Vec<String> = self
            .inner
            .config
            .get()
            .rss
            .iter()
            .filter(|f| f.enable)
            .map(|f| f.name.clone())
            .collect();
        for (i, name) in names.iter().enumerate() {
            if i > 0 {
                tokio::select! {
                    () = stop.stopped() => return false,
                    () = tokio::time::sleep(self.inner.options.feed_gap) => {}
                }
            }
            let _ = self.process_feed(name, ProcessOptions::SCHEDULED).await;
        }
        true
    }

    /// Scan one feed (serialised with other scans). Never fails: problems are reported in
    /// [`FeedReport::errors`].
    pub async fn process_feed(&self, feed: &str, opts: ProcessOptions) -> FeedReport {
        let inner = &self.inner;
        let _guard = inner.scan_lock.lock().await;
        let cfg = inner.config.get();
        let Some(feed_cfg) = cfg.rss.iter().find(|f| f.name == feed).cloned() else {
            tracing::error!("Incorrect RSS feed description \"{feed}\"");
            return FeedReport {
                errors: vec![format!("Incorrect RSS feed description \"{feed}\"")],
                downloaded: Vec::new(),
            };
        };

        let mut errors: Vec<String> = Vec::new();
        let mut entries: Vec<FeedEntry> = Vec::new();
        if opts.readout {
            let client = if cfg.misc.enable_https_verification {
                &inner.verified
            } else {
                &inner.unverified
            };
            for uri in &feed_cfg.uri {
                match listing::fetch_uri(client, uri).await {
                    Ok(mut e) => entries.append(&mut e),
                    Err(msg) => {
                        tracing::warn!("{}", percent_decode(&msg));
                        errors.push(msg);
                    }
                }
            }
        }

        let had_errors = !errors.is_empty();
        let scan = Scan {
            store: inner.store.clone(),
            cfg: Arc::clone(&cfg),
            feed: feed_cfg.clone(),
            opts,
            entries,
            had_errors,
            now: inner.clock.unix(),
        };
        let out = match tokio::task::spawn_blocking(move || scan.run()).await {
            Ok(Ok(out)) => out,
            Ok(Err(e)) => {
                tracing::error!("RSS scan of {feed} failed: {e}");
                errors.push(format!("Failed to process RSS feed {feed}: {e}"));
                return FeedReport {
                    errors: dedup(errors),
                    downloaded: Vec::new(),
                };
            }
            Err(e) => {
                tracing::error!("RSS scan task failed: {e}");
                return FeedReport {
                    errors: dedup(errors),
                    downloaded: Vec::new(),
                };
            }
        };

        // Only items the grabber accepted are marked Downloaded.
        let mut accepted: Vec<&Download> = Vec::new();
        for job in &out.downloads {
            tracing::info!("Adding {} ({}) to queue", job.link, job.title);
            match inner.urls.add_url(&job.link, job.options.clone()).await {
                Ok(_) => accepted.push(job),
                Err(e) => tracing::warn!("Could not queue {}: {e}", job.link),
            }
        }
        if !accepted.is_empty() {
            let store = inner.store.clone();
            let flags: Vec<String> = accepted.iter().map(|d| d.link.clone()).collect();
            let (name, now) = (feed.to_owned(), inner.clock.unix());
            let res = tokio::task::spawn_blocking(move || {
                flags
                    .iter()
                    .try_for_each(|u| store.rss_flag_downloaded(&name, u, now).map(|_| ()))
            })
            .await;
            if !matches!(res, Ok(Ok(()))) {
                tracing::error!("Could not record RSS downloads for {feed}");
            }
        }

        let downloaded: Vec<String> = accepted.iter().map(|d| d.title.clone()).collect();
        if !downloaded.is_empty()
            && cfg.misc.email_rss
            && !opts.force
            && let Some(n) = &inner.notifier
        {
            n.rss_mail(feed, &downloaded).await;
        }
        FeedReport {
            errors: dedup(errors),
            downloaded,
        }
    }

    /// Queue one stored item with the options recorded for it (the UI "download" button).
    ///
    /// # Errors
    /// Store failures and unknown items.
    pub async fn download_item(&self, feed: &str, url: &str) -> Result<()> {
        let cfg = self.inner.config.get();
        let fetch_dups = cfg
            .rss
            .iter()
            .find(|f| f.name == feed)
            .is_some_and(|f| f.fetch_duplicates);
        let store = self.inner.store.clone();
        let (f, u) = (feed.to_owned(), url.to_owned());
        let item = tokio::task::spawn_blocking(move || store.rss_get(&f, &u))
            .await
            .map_err(|e| Error::Io(std::io::Error::other(e)))??
            .ok_or_else(|| Error::Feed(format!("no such item {url}")))?;
        let options = job_options(&cfg, &item, feed, fetch_dups);
        self.inner.urls.add_url(&item.url, options).await?;
        let store = self.inner.store.clone();
        let (f, u, now) = (feed.to_owned(), url.to_owned(), self.inner.clock.unix());
        tokio::task::spawn_blocking(move || store.rss_flag_downloaded(&f, &u, now))
            .await
            .map_err(|e| Error::Io(std::io::Error::other(e)))??;
        Ok(())
    }

    /// The three lists the RSS page shows (downloaded, matched, unmatched).
    ///
    /// # Errors
    /// Store failures.
    pub fn listing(&self, feed: &str) -> Result<FeedListing> {
        let cfg = self.inner.config.get();
        listing::build(&self.inner.store, &cfg, feed, self.inner.clock.unix())
    }

    /// Hide a feed's downloaded items from the list.
    ///
    /// # Errors
    /// Store failures.
    pub fn clear_downloaded(&self, feed: &str) -> Result<usize> {
        Ok(self
            .inner
            .store
            .rss_clear_downloaded(feed, self.inner.clock.unix())?)
    }

    /// Forget everything stored about a feed (before re-adding it, or when it is deleted).
    ///
    /// # Errors
    /// Store failures.
    pub fn clear_feed(&self, feed: &str) -> Result<usize> {
        Ok(self.inner.store.rss_clear_feed(feed)?)
    }

    /// Move stored items to a new feed name.
    ///
    /// # Errors
    /// Store failures.
    pub fn rename_feed(&self, old: &str, new: &str) -> Result<()> {
        Ok(self.inner.store.rss_rename_feed(old, new)?)
    }

    /// Drop rows of feeds that are no longer configured (call at startup).
    ///
    /// # Errors
    /// Store failures.
    pub fn purge_removed_feeds(&self) -> Result<usize> {
        let keep: Vec<String> = self
            .inner
            .config
            .get()
            .rss
            .iter()
            .map(|f| f.name.clone())
            .collect();
        Ok(self.inner.store.rss_purge_removed_feeds(&keep)?)
    }
}

fn dedup(v: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    v.into_iter().filter(|s| seen.insert(s.clone())).collect()
}

fn percent_decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

/// Job options for an item that was matched, in the shape the URL grabber wants.
fn job_options(cfg: &Config, item: &RssItem, feed: &str, fetch_duplicates: bool) -> JobOptions {
    let special = special_site(cfg, &item.url);
    JobOptions {
        nzbname: (!special).then(|| item.title.clone()),
        password: None,
        cat: item.cat.clone(),
        pp: item.pp.map(|p| PostProcessing::from_level(i64::from(p))),
        script: item.script.clone(),
        priority: item.priority.and_then(Priority::from_i8),
        info: NzoInfo {
            rss: Some(feed.to_owned()),
            ..NzoInfo::default()
        },
        dup_check: !fetch_duplicates,
    }
}

/// Sites whose titles are useless as job names (`rss_odd_titles`, `rss_filenames`).
pub fn special_site(cfg: &Config, url: &str) -> bool {
    cfg.misc.rss_filenames || util::contains_any(url, &cfg.misc.rss_odd_titles)
}

struct Download {
    link: String,
    title: String,
    options: JobOptions,
}

struct ScanOutput {
    downloads: Vec<Download>,
}

struct Candidate {
    entry: FeedEntry,
    state: Option<RssState>,
    initial_scan: bool,
}

/// One scan's synchronous part (evaluation and store updates).
struct Scan {
    store: Store,
    cfg: Arc<Config>,
    feed: RssFeed,
    opts: ProcessOptions,
    entries: Vec<FeedEntry>,
    had_errors: bool,
    now: i64,
}

impl Scan {
    fn run(self) -> Result<ScanOutput> {
        let Scan {
            store,
            cfg,
            feed,
            opts,
            entries,
            had_errors,
            now,
        } = self;
        let feed_name = feed.name.as_str();
        let filter = FeedFilter::from_config(&feed, &cfg);
        let first = opts.ignore_first && !store.rss_has_feed(feed_name)?;

        let candidates: Vec<Candidate> = if opts.readout {
            let mut v = Vec::with_capacity(entries.len());
            for entry in entries {
                let existing = store.rss_get(feed_name, &entry.link)?;
                v.push(Candidate {
                    state: existing.map(|e| e.state),
                    // sabnzbd re-creates fetched entries with `initial_scan = True`, so an
                    // already-known *good* item counts as starred and is not auto-downloaded.
                    initial_scan: true,
                    entry,
                });
            }
            v
        } else {
            store
                .rss_items(&RssQuery {
                    feed: Some(feed_name.to_owned()),
                    ..RssQuery::default()
                })?
                .into_iter()
                .map(|r| Candidate {
                    state: Some(r.state),
                    initial_scan: r.initial_scan,
                    entry: FeedEntry {
                        title: r.title,
                        link: r.url,
                        infourl: r.infourl,
                        category: r.category,
                        size: r.size,
                        age: Some(r.age),
                        season: r.season,
                        episode: r.episode,
                    },
                })
                .collect()
        };

        let mut seen: HashSet<String> = HashSet::new();
        let mut downloads = Vec::new();
        for cand in candidates {
            let e = &cand.entry;
            if seen.contains(&e.link)
                || (feed.uri.len() > 1 && store.rss_is_duplicate(&e.title, &e.link, e.size)?)
            {
                tracing::info!("Ignoring job {} from other feed", e.title);
                continue;
            }
            seen.insert(e.link.clone());

            // Items already downloaded (or expired, unless we just read the feed) stay as is.
            if matches!(cand.state, Some(RssState::Downloaded))
                || (matches!(cand.state, Some(RssState::Expired)) && !opts.readout)
            {
                continue;
            }

            let ev = filter.evaluate(
                &Facts {
                    title: &e.title,
                    category: e.category.as_deref(),
                    size: e.size,
                    season: e.season,
                    episode: e.episode,
                    age: e.age,
                },
                now,
            );
            let was_starred = cand.initial_scan && cand.state == Some(RssState::Good);
            let is_starred = first || was_starred;
            let should_download = (opts.download && !first && !was_starred) || opts.force;
            let state = match (should_download, ev.matched) {
                (true, true) => RssState::Downloaded,
                (_, true) => RssState::Good,
                _ => RssState::Bad,
            };

            // A match is stored as `Bad` until the URL grabber accepted it, so a failed
            // hand-over is simply retried by the next scan; see `process_feed`.
            let stored = if state == RssState::Downloaded {
                RssState::Bad
            } else {
                state
            };
            let mut item = RssItem::new(feed_name, &e.link, &e.title, stored, now);
            item.infourl.clone_from(&e.infourl);
            item.category.clone_from(&e.category);
            item.cat.clone_from(&ev.cat);
            item.pp = ev.pp.and_then(|p| i8::try_from(p).ok());
            item.script.clone_from(&ev.script);
            item.priority = ev.priority;
            item.season = ev.season;
            item.episode = ev.episode;
            item.size = e.size;
            item.rule = i64::try_from(ev.rule_index).ok();
            item.age = e.age.unwrap_or(now);
            item.initial_scan = is_starred && state == RssState::Good;
            store.rss_upsert(&item)?;

            if state == RssState::Downloaded {
                downloads.push(Download {
                    link: e.link.clone(),
                    title: e.title.clone(),
                    options: job_options(&cfg, &item, feed_name, feed.fetch_duplicates),
                });
            }
        }

        if opts.readout && !had_errors {
            let urls: Vec<String> = seen.into_iter().collect();
            store.rss_remove_obsolete(feed_name, &urls, now)?;
        }
        Ok(ScanOutput { downloads })
    }
}
