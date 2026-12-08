//! Wall-clock abstraction.
//!
//! The engine reads wall time only through [`Clock`], so tests can control job ages,
//! propagation delays and statistics days. Timers (flush intervals, timed pause) use
//! `tokio::time`, which tests drive with a paused runtime.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use chrono::{Datelike, Local, LocalResult, NaiveDate, TimeZone, Timelike};

/// Source of wall-clock time.
pub trait Clock: Send + Sync + 'static {
    /// Current unix time in seconds.
    fn now(&self) -> i64;

    /// Local calendar date of `unix` as `YYYY-MM-DD` (statistics day key).
    fn local_day(&self, unix: i64) -> String {
        local_datetime(unix).map_or_else(
            || "1970-01-01".to_owned(),
            |d| d.format("%Y-%m-%d").to_string(),
        )
    }

    /// Local `(year, month, day, weekday 1..=7 Mon..Sun, hour, minute)` of `unix`.
    fn local_parts(&self, unix: i64) -> LocalParts {
        local_datetime(unix).map_or(LocalParts::EPOCH, |d| LocalParts {
            year: d.year(),
            month: d.month(),
            day: d.day(),
            weekday: d.weekday().number_from_monday(),
            hour: d.hour(),
            minute: d.minute(),
        })
    }

    /// Unix time of the given local date and time (first match on DST ambiguity).
    fn local_to_unix(
        &self,
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
    ) -> Option<i64> {
        let naive = NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, 0)?;
        match Local.from_local_datetime(&naive) {
            LocalResult::Single(d) | LocalResult::Ambiguous(d, _) => Some(d.timestamp()),
            LocalResult::None => None,
        }
    }
}

/// Broken-down local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalParts {
    /// Year.
    pub year: i32,
    /// Month 1..=12.
    pub month: u32,
    /// Day of month 1..=31.
    pub day: u32,
    /// Weekday 1..=7, Monday = 1.
    pub weekday: u32,
    /// Hour 0..=23.
    pub hour: u32,
    /// Minute 0..=59.
    pub minute: u32,
}

impl LocalParts {
    const EPOCH: Self = Self {
        year: 1970,
        month: 1,
        day: 1,
        weekday: 4,
        hour: 0,
        minute: 0,
    };
}

fn local_datetime(unix: i64) -> Option<chrono::DateTime<Local>> {
    match Local.timestamp_opt(unix, 0) {
        LocalResult::Single(d) | LocalResult::Ambiguous(d, _) => Some(d),
        LocalResult::None => None,
    }
}

/// The real system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
    }
}

/// A manually advanced clock for tests and simulations.
#[derive(Clone, Default)]
pub struct ManualClock(Arc<AtomicI64>);

impl ManualClock {
    /// A clock showing `unix`.
    pub fn new(unix: i64) -> Self {
        Self(Arc::new(AtomicI64::new(unix)))
    }

    /// Sets the time.
    pub fn set(&self, unix: i64) {
        self.0.store(unix, Ordering::SeqCst);
    }

    /// Advances the time by `secs`.
    pub fn advance(&self, secs: i64) {
        self.0.fetch_add(secs, Ordering::SeqCst);
    }
}

impl fmt::Debug for ManualClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ManualClock").field(&self.now()).finish()
    }
}

impl Clock for ManualClock {
    fn now(&self) -> i64 {
        self.0.load(Ordering::SeqCst)
    }
}
