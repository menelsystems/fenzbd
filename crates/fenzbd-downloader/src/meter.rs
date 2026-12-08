//! Moving-window speed meter (like sabnzbd's `BPSMeter`, ~5 s window).

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

const WINDOW: Duration = Duration::from_secs(5);

#[derive(Debug, Default)]
pub(crate) struct SpeedMeter {
    samples: Mutex<VecDeque<(Instant, u64)>>,
}

impl SpeedMeter {
    /// Record the running byte total at `now`.
    pub(crate) fn record(&self, now: Instant, total: u64) {
        let mut s = self.samples.lock().unwrap_or_else(PoisonError::into_inner);
        s.push_back((now, total));
        while s.len() > 2 && now.duration_since(s[1].0) >= WINDOW {
            s.pop_front();
        }
    }

    /// Average bytes per second over the window.
    pub(crate) fn speed(&self) -> u64 {
        let s = self.samples.lock().unwrap_or_else(PoisonError::into_inner);
        let (Some(first), Some(last)) = (s.front(), s.back()) else {
            return 0;
        };
        let dt = last.0.duration_since(first.0).as_secs_f64();
        if dt < 0.05 {
            return 0;
        }
        (last.1.saturating_sub(first.1) as f64 / dt) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_average() {
        let m = SpeedMeter::default();
        let t0 = Instant::now();
        assert_eq!(m.speed(), 0);
        for i in 0..=10u64 {
            m.record(t0 + Duration::from_millis(i * 500), i * 500_000);
        }
        let sp = m.speed();
        assert!((990_000..=1_010_000).contains(&sp), "{sp}");
        // Idle: totals stop growing and the window slides past the busy period.
        for i in 11..=30u64 {
            m.record(t0 + Duration::from_millis(i * 500), 5_000_000);
        }
        assert_eq!(m.speed(), 0);
    }
}
