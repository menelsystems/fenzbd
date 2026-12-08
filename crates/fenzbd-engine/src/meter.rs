//! Byte accounting: per-server daily statistics, per-server speed and the download quota
//! (sabnzbd `bpsmeter.py`, §8). Overall speed comes from the downloader.

use std::collections::{BTreeMap, HashMap};

use fenzbd_store::{QuotaState, StatDelta};

use crate::clock::Clock;
use crate::config::{QuotaConfig, QuotaPeriod};

/// Accumulates statistics between store flushes.
#[derive(Debug, Default)]
pub(crate) struct StatsAccum {
    pending: BTreeMap<(String, String), (u64, u64, u64)>,
    window: HashMap<String, u64>,
    bps: HashMap<String, f64>,
}

impl StatsAccum {
    /// Records one article attempt on `server` on local day `day`.
    pub(crate) fn record(
        &mut self,
        server: &str,
        day: &str,
        bytes: u64,
        tried: bool,
        failed: bool,
    ) {
        let e = self
            .pending
            .entry((server.to_owned(), day.to_owned()))
            .or_default();
        e.0 += bytes;
        e.1 += u64::from(tried);
        e.2 += u64::from(failed);
        *self.window.entry(server.to_owned()).or_default() += bytes;
    }

    /// Takes the pending deltas.
    pub(crate) fn take(&mut self) -> Vec<StatDelta> {
        std::mem::take(&mut self.pending)
            .into_iter()
            .map(|((server, day), (bytes, tried, failed))| StatDelta {
                server,
                day,
                bytes,
                tried,
                failed,
            })
            .collect()
    }

    /// Updates per-server speeds from the bytes seen during the last `secs` seconds
    /// (exponential smoothing over roughly five seconds).
    pub(crate) fn tick(&mut self, secs: f64) {
        if secs <= 0.0 {
            return;
        }
        let alpha = (secs / 5.0).min(1.0);
        let window = std::mem::take(&mut self.window);
        for v in self.bps.values_mut() {
            *v *= 1.0 - alpha;
        }
        for (server, bytes) in window {
            let e = self.bps.entry(server).or_default();
            *e += alpha * bytes as f64 / secs;
        }
        self.bps.retain(|_, v| *v >= 1.0);
    }

    /// Smoothed bytes/s of a server.
    pub(crate) fn bps(&self, server: &str) -> u64 {
        self.bps.get(server).map_or(0, |v| *v as u64)
    }
}

/// What a quota update asks the engine to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum QuotaEvent {
    /// Usage crossed this percentage (75, 90).
    Warn(u8),
    /// Quota spent: pause.
    Exhausted,
}

/// Quota bookkeeping.
#[derive(Debug, Clone, Default)]
pub(crate) struct Quota {
    pub config: Option<QuotaConfig>,
    pub state: QuotaState,
    /// Downloads were paused by the quota.
    pub paused_by_quota: bool,
    pub enabled: bool,
}

impl Quota {
    pub(crate) fn new(
        config: Option<QuotaConfig>,
        saved: Option<QuotaState>,
        clock: &dyn Clock,
    ) -> Self {
        let mut q = Self {
            config,
            state: saved.unwrap_or_default(),
            paused_by_quota: false,
            enabled: true,
        };
        q.reconfigure(q.config.clone(), clock);
        q
    }

    /// Applies new settings (sabnzbd `change_quota`).
    pub(crate) fn reconfigure(&mut self, config: Option<QuotaConfig>, clock: &dyn Clock) {
        match &config {
            None => {
                self.state = QuotaState::default();
            }
            Some(c) => {
                if self.state.quota != c.size {
                    let used =
                        i64::try_from(self.state.quota).unwrap_or(i64::MAX) - self.state.left;
                    self.state.left = if self.state.quota == 0 {
                        i64::try_from(c.size).unwrap_or(i64::MAX)
                    } else {
                        i64::try_from(c.size).unwrap_or(i64::MAX) - used
                    };
                    self.state.quota = c.size;
                }
                if self.state.reset_at == 0 {
                    self.state.reset_at = next_reset(c, clock.now(), clock).unwrap_or(0);
                }
            }
        }
        self.config = config;
    }

    /// Counts downloaded bytes; returns an event when a threshold is crossed.
    pub(crate) fn consume(&mut self, bytes: u64) -> Option<QuotaEvent> {
        if self.config.is_none() || !self.enabled || bytes == 0 {
            return None;
        }
        self.state.left -= i64::try_from(bytes).unwrap_or(i64::MAX);
        let quota = self.state.quota.max(1) as f64;
        let used_pct = ((quota - self.state.left as f64) / quota * 100.0).max(0.0);
        if self.state.left <= 0 {
            if self.state.notified < 100 {
                self.state.notified = 100;
                return Some(QuotaEvent::Exhausted);
            }
            return None;
        }
        for level in [90u8, 75] {
            if used_pct >= f64::from(level) && self.state.notified < level {
                self.state.notified = level;
                return Some(QuotaEvent::Warn(level));
            }
        }
        None
    }

    /// Resets the period when due (or `force`). Returns `true` if a reset happened.
    pub(crate) fn maybe_reset(&mut self, now: i64, force: bool, clock: &dyn Clock) -> bool {
        let Some(c) = self.config.clone() else {
            return false;
        };
        if !force && (self.state.reset_at == 0 || now < self.state.reset_at - 50) {
            return false;
        }
        self.state.left = i64::try_from(c.size).unwrap_or(i64::MAX);
        self.state.notified = 0;
        self.state.reset_at = next_reset(&c, now + 60, clock).unwrap_or(0);
        true
    }
}

/// Next reset time strictly after `now` (sabnzbd `next_reset`).
pub(crate) fn next_reset(c: &QuotaConfig, now: i64, clock: &dyn Clock) -> Option<i64> {
    let p = clock.local_parts(now);
    let (h, m) = (c.hour.min(23), c.minute.min(59));
    match c.period {
        QuotaPeriod::Day => {
            let today = clock.local_to_unix(p.year, p.month, p.day, h, m)?;
            if today > now {
                Some(today)
            } else {
                Some(today + 86_400)
            }
        }
        QuotaPeriod::Week => {
            let target = c.day.clamp(1, 7);
            let mut days_ahead = (i64::from(target) - i64::from(p.weekday)).rem_euclid(7);
            let today = clock.local_to_unix(p.year, p.month, p.day, h, m)?;
            if days_ahead == 0 && today <= now {
                days_ahead = 7;
            }
            Some(today + days_ahead * 86_400)
        }
        QuotaPeriod::Month => {
            let at = |y: i32, mo: u32| -> Option<i64> {
                let mut d = c.day.clamp(1, 31);
                loop {
                    if let Some(t) = clock.local_to_unix(y, mo, d, h, m) {
                        return Some(t);
                    }
                    if d <= 28 {
                        return None;
                    }
                    d -= 1;
                }
            };
            let this = at(p.year, p.month)?;
            if this > now {
                return Some(this);
            }
            let (y, mo) = if p.month == 12 {
                (p.year + 1, 1)
            } else {
                (p.year, p.month + 1)
            };
            at(y, mo)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clock::ManualClock;

    fn cfg(period: QuotaPeriod, day: u32) -> QuotaConfig {
        QuotaConfig {
            size: 1000,
            period,
            day,
            hour: 0,
            minute: 0,
            resume: true,
        }
    }

    #[test]
    fn quota_thresholds() {
        let clock = ManualClock::new(1_700_000_000);
        let mut q = Quota::new(Some(cfg(QuotaPeriod::Month, 1)), None, &clock);
        assert_eq!(q.state.left, 1000);
        assert_eq!(q.consume(700), None);
        assert_eq!(q.consume(60), Some(QuotaEvent::Warn(75)));
        assert_eq!(q.consume(150), Some(QuotaEvent::Warn(90)));
        assert_eq!(q.consume(100), Some(QuotaEvent::Exhausted));
        assert_eq!(q.consume(100), None);
        assert!(q.maybe_reset(clock.now(), true, &clock));
        assert_eq!(q.state.left, 1000);
        // Raising the quota keeps usage.
        q.consume(400);
        q.reconfigure(
            Some(QuotaConfig {
                size: 2000,
                ..cfg(QuotaPeriod::Month, 1)
            }),
            &clock,
        );
        assert_eq!(q.state.left, 1600);
    }

    #[test]
    fn reset_times_are_in_the_future() {
        let clock = ManualClock::new(1_700_000_000);
        for period in [QuotaPeriod::Day, QuotaPeriod::Week, QuotaPeriod::Month] {
            for day in [1, 3, 7, 31] {
                let t = next_reset(&cfg(period, day), clock.now(), &clock).unwrap();
                assert!(t > clock.now());
                let limit = match period {
                    QuotaPeriod::Day => 86_400 + 3600,
                    QuotaPeriod::Week => 7 * 86_400 + 3600,
                    QuotaPeriod::Month => 32 * 86_400,
                };
                assert!(t - clock.now() <= limit, "{period:?} {day}");
            }
        }
    }

    #[test]
    fn speed_smoothing() {
        let mut s = StatsAccum::default();
        s.record("a", "2024-01-01", 5000, true, false);
        s.record("a", "2024-01-01", 0, true, true);
        s.tick(1.0);
        assert_eq!(s.bps("a"), 1000);
        let d = s.take();
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].bytes, d[0].tried, d[0].failed), (5000, 2, 1));
        assert!(s.take().is_empty());
    }
}
