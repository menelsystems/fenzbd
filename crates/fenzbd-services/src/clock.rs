//! Injectable wall clock.
//!
//! Services that care about time of day (scheduler, RSS age filters) read the clock through
//! [`Clock`] so tests can run a whole week in milliseconds. Sleeping is always done with
//! `tokio::time`, which tests pause; [`FakeClock`] follows tokio's (paused) time so the two
//! stay consistent.

use std::fmt;
use std::sync::Mutex;

use chrono::NaiveDateTime;

/// A source of local wall-clock time.
pub trait Clock: Send + Sync + fmt::Debug + 'static {
    /// Local date and time (no zone: schedules are written in local time).
    fn now_local(&self) -> NaiveDateTime;
    /// Seconds since the Unix epoch.
    fn unix(&self) -> i64;
}

/// The real clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_local(&self) -> NaiveDateTime {
        chrono::Local::now().naive_local()
    }
    fn unix(&self) -> i64 {
        chrono::Utc::now().timestamp()
    }
}

/// A clock that starts at a fixed time and advances with `tokio::time`.
///
/// Use it with `#[tokio::test(start_paused = true)]`: `tokio::time::advance(d)` moves this clock
/// by exactly `d`. The local time is treated as UTC for [`Clock::unix`].
#[derive(Debug)]
pub struct FakeClock {
    state: Mutex<(NaiveDateTime, tokio::time::Instant)>,
}

impl FakeClock {
    /// A clock showing `start` right now.
    pub fn new(start: NaiveDateTime) -> Self {
        Self {
            state: Mutex::new((start, tokio::time::Instant::now())),
        }
    }

    /// Jump to `time` (does not move tokio's clock).
    pub fn set(&self, time: NaiveDateTime) {
        if let Ok(mut s) = self.state.lock() {
            *s = (time, tokio::time::Instant::now());
        }
    }

    fn current(&self) -> NaiveDateTime {
        let Ok(s) = self.state.lock() else {
            return NaiveDateTime::default();
        };
        let elapsed = tokio::time::Instant::now().saturating_duration_since(s.1);
        s.0 + chrono::Duration::from_std(elapsed).unwrap_or_default()
    }
}

impl Clock for FakeClock {
    fn now_local(&self) -> NaiveDateTime {
        self.current()
    }
    fn unix(&self) -> i64 {
        self.current().and_utc().timestamp()
    }
}
