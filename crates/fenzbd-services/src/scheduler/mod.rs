//! The scheduler: runs `schedlines` actions on time, plus timed pauses and housekeeping.
//!
//! * [`schedule`] parses lines (`"1 30 7 12345 pause"`), computes fire times and replays the
//!   schedule to find the state that should be in effect at startup ([`analyse`]).
//! * [`Scheduler`] is the running service. It reads `schedlines` live (changes are picked up
//!   within 30 s, or at once after [`Scheduler::reload`]), sleeps until the next event with
//!   `tokio::time`, and executes actions through [`QueueControl`]. Time of day comes from an
//!   injected [`Clock`]. Events that came due during a short stall (less than twice the poll
//!   interval) are executed in order. After a longer wall-clock gap (suspend, clock set)
//!   nothing is replayed: the loop skips ahead and only applies the state the schedule implies
//!   ([`analyse`]); one-shot actions (shutdown, restart, backup) are never run late.
//! * Built in, like sabnzbd: midnight history purge, bandwidth-meter rollover and server
//!   expiration check, and the 10 minute server quota check, delivered as
//!   [`Housekeeping`] tasks.
//! * Timed pauses (`mode=config&name=set_pause`): [`Scheduler::pause_for`] pauses now and
//!   resumes when the time is up, unless the pause was cancelled or replaced meanwhile.
//!   [`Scheduler::pause_int`] renders the remaining time as the API's `M:SS`.

pub mod schedule;

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::NaiveDateTime;
use fenzbd_config::Config;
use tokio::sync::Notify;

pub use schedule::{Action, ScheduleEntry, ScheduleState, analyse, parse_lines};

use crate::TaskHandle;
use crate::clock::Clock;
use crate::config::ConfigSource;
use crate::control::{HistoryRemoval, Housekeeping, QueueControl};

/// Does the configuration contain an enabled `rss_scan` schedule line? When it does, the RSS
/// reader's own interval is off.
pub fn has_rss_scan(cfg: &Config) -> bool {
    parse_lines(&cfg.misc.schedlines)
        .iter()
        .any(|e| e.enabled && e.action == Action::RssScan)
}

/// How often the loop looks for changed schedule lines.
const DEFAULT_POLL_MS: u64 = 30_000;

#[derive(Debug, Clone)]
enum Fire {
    Action(Action),
    House(Housekeeping),
}

#[derive(Debug, Clone)]
enum When {
    Weekly {
        days: Vec<u32>,
        hour: u32,
        minute: u32,
    },
    Every {
        every: chrono::Duration,
        next: NaiveDateTime,
    },
}

#[derive(Debug, Clone)]
struct Item {
    when: When,
    fire: Fire,
}

impl Item {
    fn next(&self, cursor: NaiveDateTime) -> Option<NaiveDateTime> {
        match &self.when {
            When::Weekly { days, hour, minute } => {
                schedule::next_fire(days, *hour, *minute, cursor)
            }
            When::Every { next, .. } => Some(*next),
        }
    }

    /// Move an interval item past `fired`.
    fn advance(&mut self, fired: NaiveDateTime) {
        if let When::Every { every, next } = &mut self.when {
            while *next <= fired {
                *next += *every;
            }
        }
    }
}

fn build_items(lines: &[String], builtin: bool, start: NaiveDateTime) -> Vec<Item> {
    let mut items: Vec<Item> = parse_lines(lines)
        .into_iter()
        .filter(|e| e.enabled)
        .map(|e| Item {
            when: When::Weekly {
                days: e.days,
                hour: e.hour,
                minute: e.minute,
            },
            fire: Fire::Action(e.action),
        })
        .collect();
    if builtin {
        let daily: Vec<u32> = (1..=7).collect();
        for task in [
            Housekeeping::HistoryPurge,
            Housekeeping::BpsRollover,
            Housekeeping::ServerExpiration,
        ] {
            items.push(Item {
                when: When::Weekly {
                    days: daily.clone(),
                    hour: 0,
                    minute: 0,
                },
                fire: Fire::House(task),
            });
        }
        items.push(Item {
            when: When::Every {
                every: chrono::Duration::seconds(600),
                next: start,
            },
            fire: Fire::House(Housekeeping::ServerQuotaCheck),
        });
    }
    items
}

struct Inner {
    control: Arc<dyn QueueControl>,
    config: ConfigSource,
    clock: Arc<dyn Clock>,
    builtin: bool,
    pause_end: Mutex<Option<i64>>,
    /// Called whenever `pause_end` changes.
    on_pause_change: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    pause_gen: AtomicU64,
    poll_ms: AtomicU64,
    reload: Notify,
}

/// The scheduler service. Cheap to clone.
#[derive(Clone)]
pub struct Scheduler {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Scheduler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scheduler")
    }
}

impl Scheduler {
    /// A scheduler with the built-in housekeeping tasks enabled.
    pub fn new(
        control: Arc<dyn QueueControl>,
        config: ConfigSource,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self::with_builtin(control, config, clock, true)
    }

    /// Like [`Scheduler::new`], choosing whether the built-in housekeeping tasks run.
    pub fn with_builtin(
        control: Arc<dyn QueueControl>,
        config: ConfigSource,
        clock: Arc<dyn Clock>,
        builtin: bool,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                control,
                config,
                clock,
                builtin,
                pause_end: Mutex::new(None),
                on_pause_change: Mutex::new(None),
                pause_gen: AtomicU64::new(0),
                poll_ms: AtomicU64::new(DEFAULT_POLL_MS),
                reload: Notify::new(),
            }),
        }
    }

    /// Change how often the loop wakes to look for changed schedule lines (default 30 s).
    /// A wall-clock gap of more than twice this between two wake-ups counts as a clock jump
    /// or suspend: missed events are skipped and only the resulting state is applied.
    #[must_use]
    pub fn with_poll(self, poll: Duration) -> Self {
        let ms = u64::try_from(poll.as_millis()).unwrap_or(30_000).max(1);
        self.inner.poll_ms.store(ms, Ordering::Relaxed);
        self
    }

    fn poll(&self) -> Duration {
        Duration::from_millis(self.inner.poll_ms.load(Ordering::Relaxed))
    }

    /// Re-read `schedlines` immediately (call after the configuration changed).
    pub fn reload(&self) {
        self.inner.reload.notify_one();
    }

    /// The state the schedule says should be in effect right now.
    pub fn current_state(&self) -> ScheduleState {
        analyse(
            &self.inner.config.get().misc.schedlines,
            self.inner.clock.now_local(),
        )
    }

    /// Apply the schedule's state at startup: pause/resume, post-processing, speed limit,
    /// quota and server switches. With `was_paused` (started with `-p`) the downloader state
    /// is left alone. Returns the state for the caller (the queue asks it which priorities
    /// are paused).
    pub async fn apply_startup_state(&self, was_paused: bool) -> ScheduleState {
        let st = self.current_state();
        self.apply_state(&st, !was_paused).await;
        st
    }

    /// Put the engine in the state `st` describes. Never runs one-shot actions such as
    /// shutdown, restart or backups.
    async fn apply_state(&self, st: &ScheduleState, downloader: bool) {
        let c = &self.inner.control;
        if downloader {
            if st.paused_all {
                c.pause_all().await;
            } else if st.paused == Some(true) {
                c.pause().await;
            } else {
                c.resume().await;
            }
        }
        if st.pause_post {
            c.pause_post().await;
        } else {
            c.resume_post().await;
        }
        if let Some(limit) = &st.speedlimit {
            c.set_speed_limit(limit).await;
        }
        c.set_quota_enabled(st.quota).await;
        for (name, enable) in &st.servers {
            c.set_server_enabled(name, *enable).await;
        }
    }

    /// Execute one action now.
    pub async fn dispatch(&self, action: &Action) {
        let c = &self.inner.control;
        tracing::info!("Scheduler: {}", action.name());
        match action {
            Action::Resume => {
                // A running timed pause owns the resume.
                if self.pause_end().is_none() {
                    c.resume().await;
                }
            }
            Action::Pause => c.pause().await,
            Action::PauseAll => c.pause_all().await,
            Action::Shutdown => c.shutdown().await,
            Action::Restart => c.restart().await,
            Action::PausePost => c.pause_post().await,
            Action::ResumePost => c.resume_post().await,
            Action::SpeedLimit(v) => c.set_speed_limit(v).await,
            Action::EnableServer(n) => c.set_server_enabled(n, true).await,
            Action::DisableServer(n) => c.set_server_enabled(n, false).await,
            Action::ScanFolder => c.scan_folder().await,
            Action::RssScan => c.rss_now().await,
            Action::CreateBackup => c.create_backup().await,
            Action::RemoveFailed => c.remove_history(HistoryRemoval::Failed).await,
            Action::RemoveCompleted => c.remove_history(HistoryRemoval::Completed).await,
            Action::EnableQuota => c.set_quota_enabled(true).await,
            Action::DisableQuota => c.set_quota_enabled(false).await,
            Action::PausePriority(p) => c.pause_priority(*p).await,
            Action::ResumePriority(p) => c.resume_priority(*p).await,
            Action::PauseCat(cat) => c.pause_category(cat).await,
            Action::ResumeCat(cat) => c.resume_category(cat).await,
        }
    }

    // ---- timed pause -------------------------------------------------------------------

    fn pause_end(&self) -> Option<i64> {
        self.inner.pause_end.lock().map_or(None, |g| *g)
    }

    fn set_pause_end(&self, v: Option<i64>) {
        let changed = match self.inner.pause_end.lock() {
            Ok(mut g) => std::mem::replace(&mut *g, v) != v,
            Err(_) => false,
        };
        if changed
            && let Ok(f) = self.inner.on_pause_change.lock()
            && let Some(f) = f.as_ref()
        {
            f();
        }
    }

    /// Calls `f` whenever the timed pause's end changes (set, extended or cancelled). `f`
    /// must be quick and must not call back into the scheduler.
    pub fn on_pause_change(&self, f: impl Fn() + Send + Sync + 'static) {
        if let Ok(mut g) = self.inner.on_pause_change.lock() {
            *g = Some(Box::new(f));
        }
    }

    /// Pause now and resume after `minutes`. `minutes <= 0` resumes immediately and cancels
    /// any timed pause.
    pub async fn pause_for(&self, minutes: i64) {
        let generation = self.inner.pause_gen.fetch_add(1, Ordering::SeqCst) + 1;
        if minutes <= 0 {
            self.set_pause_end(None);
            self.inner.control.resume().await;
            return;
        }
        let secs = minutes.saturating_mul(60);
        let end = self.inner.clock.unix().saturating_add(secs);
        self.set_pause_end(Some(end));
        tracing::debug!("Schedule resume at {end}");
        self.inner.control.pause().await;
        let me = self.clone();
        // Fix the deadline now: the spawned task may first run a little later.
        let deadline =
            tokio::time::Instant::now() + Duration::from_secs(u64::try_from(secs).unwrap_or(0));
        tokio::spawn(async move {
            tokio::time::sleep_until(deadline).await;
            if me.inner.pause_gen.load(Ordering::SeqCst) == generation
                && me.pause_end() == Some(end)
            {
                me.set_pause_end(None);
                tracing::debug!("Resume after pause-interval");
                me.inner.control.resume().await;
            } else {
                tracing::debug!("Ignoring cancelled resume");
            }
        });
    }

    /// Forget a timed pause without resuming (a manual `pause` replaces it).
    pub fn cancel_timed_pause(&self) {
        self.inner.pause_gen.fetch_add(1, Ordering::SeqCst);
        self.set_pause_end(None);
    }

    /// When the timed pause ends (Unix seconds), `None` when there is none.
    pub fn pause_until(&self) -> Option<i64> {
        self.pause_end()
    }

    /// Seconds left of the timed pause (negative once overdue), `None` when there is none.
    pub fn pause_remaining(&self) -> Option<i64> {
        self.pause_end().map(|end| end - self.inner.clock.unix())
    }

    /// The API's `pause_int`: `"0"` or `"M:SS"` (`-` prefix when overdue).
    pub fn pause_int(&self) -> String {
        let Some(left) = self.pause_remaining() else {
            return "0".to_owned();
        };
        let sign = if left < 0 { "-" } else { "" };
        let abs = left.abs();
        format!("{sign}{}:{:02}", abs / 60, abs % 60)
    }

    /// Resume if a timed pause ran out without its timer firing (clock jumps).
    pub async fn pause_check(&self) {
        if self.pause_remaining().is_some_and(|left| left < 0) {
            self.cancel_timed_pause();
            self.inner.control.resume().await;
        }
    }

    // ---- main loop ---------------------------------------------------------------------

    /// Start the scheduler task.
    pub fn spawn(&self) -> TaskHandle {
        let me = self.clone();
        TaskHandle::spawn(|mut stop| async move {
            let inner = &me.inner;
            let mut lines: Option<Vec<String>> = None;
            let mut items: Vec<Item> = Vec::new();
            let mut cursor = inner.clock.now_local();
            let mut last_tick = cursor;
            loop {
                let poll = me.poll();
                let cfg = inner.config.get();
                if lines.as_ref() != Some(&cfg.misc.schedlines) {
                    let now = inner.clock.now_local();
                    cursor = now;
                    last_tick = now;
                    items = build_items(&cfg.misc.schedlines, inner.builtin, now);
                    lines = Some(cfg.misc.schedlines.clone());
                }

                let next = items.iter().filter_map(|i| i.next(cursor)).min();
                let wait = next
                    .map_or(poll, |t| {
                        (t - inner.clock.now_local()).to_std().unwrap_or_default()
                    })
                    .min(poll);
                tokio::select! {
                    () = stop.stopped() => break,
                    () = inner.reload.notified() => {
                        lines = None;
                        continue;
                    }
                    () = tokio::time::sleep(wait) => {}
                }

                // The loop wakes at least every `poll`. If much more (or less) wall-clock
                // time passed than that, the machine slept or the clock was set: do not replay
                // what was missed (that could shut the program down hours late). Skip ahead
                // and only bring the pause/speed/server state in line with the schedule.
                let now = inner.clock.now_local();
                let gap = now - last_tick;
                last_tick = now;
                let limit = chrono::Duration::from_std(poll * 2).unwrap_or(chrono::Duration::MAX);
                if gap > limit || gap < chrono::Duration::zero() {
                    tracing::info!("Scheduler: clock jumped by {gap}, skipping missed events");
                    cursor = now;
                    for i in &mut items {
                        i.advance(now);
                    }
                    let st = me.current_state();
                    me.apply_state(&st, true).await;
                    continue;
                }

                // Fire everything that is due, one instant at a time, in order.
                while let Some(t) = items.iter().filter_map(|i| i.next(cursor)).min() {
                    if t > inner.clock.now_local() {
                        break;
                    }
                    let due: Vec<Fire> = items
                        .iter()
                        .filter(|i| i.next(cursor) == Some(t))
                        .map(|i| i.fire.clone())
                        .collect();
                    cursor = t;
                    for i in &mut items {
                        i.advance(t);
                    }
                    for f in due {
                        match f {
                            Fire::Action(a) => me.dispatch(&a).await,
                            Fire::House(h) => inner.control.housekeeping(h).await,
                        }
                    }
                }
            }
        })
    }
}
