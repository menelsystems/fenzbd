//! Shared, runtime-adjustable speed limit and wire-byte accounting.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fenzbd_nntp::RateLimiter;

/// Burst credit: a connection that has been idle may read this much time worth of data
/// at full speed before pauses start.
const BURST: Duration = Duration::from_millis(50);

#[derive(Debug)]
struct BucketState {
    limit: Option<u64>,
    /// Instant at which all bytes consumed so far have been "paid for".
    ready_at: Instant,
}

/// Token bucket shared by every connection of every server.
#[derive(Debug)]
pub(crate) struct TokenBucket {
    state: Mutex<BucketState>,
}

impl TokenBucket {
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(BucketState {
                limit: None,
                ready_at: Instant::now(),
            }),
        }
    }

    /// Set the limit in bytes per second; `None` or `Some(0)` means unlimited.
    pub(crate) fn set_limit(&self, limit: Option<u64>) {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.limit = limit.filter(|l| *l > 0);
        st.ready_at = Instant::now();
    }

    #[cfg(test)]
    pub(crate) fn limit(&self) -> Option<u64> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .limit
    }
}

impl RateLimiter for TokenBucket {
    fn consume(&self, bytes: usize) -> Duration {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(limit) = st.limit else {
            return Duration::ZERO;
        };
        let now = Instant::now();
        let floor = now.checked_sub(BURST).unwrap_or(now);
        let base = st.ready_at.max(floor);
        st.ready_at = base + Duration::from_secs_f64(bytes as f64 / limit as f64);
        st.ready_at.saturating_duration_since(now)
    }
}

/// Per-server limiter: counts every received byte (server and global totals) and then
/// defers to the shared bucket.
#[derive(Debug)]
pub(crate) struct ServerLimiter {
    pub(crate) bucket: Arc<TokenBucket>,
    pub(crate) server_bytes: Arc<AtomicU64>,
    pub(crate) total_bytes: Arc<AtomicU64>,
}

impl RateLimiter for ServerLimiter {
    fn consume(&self, bytes: usize) -> Duration {
        self.server_bytes.fetch_add(bytes as u64, Ordering::Relaxed);
        self.total_bytes.fetch_add(bytes as u64, Ordering::Relaxed);
        self.bucket.consume(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlimited_never_pauses() {
        let b = TokenBucket::new();
        assert_eq!(b.consume(10_000_000), Duration::ZERO);
    }

    #[test]
    fn pause_grows_with_debt() {
        let b = TokenBucket::new();
        b.set_limit(Some(1_000_000));
        let p1 = b.consume(500_000);
        let p2 = b.consume(500_000);
        assert!(p1 > Duration::from_millis(400) && p1 <= Duration::from_millis(500));
        assert!(p2 > Duration::from_millis(900) && p2 <= Duration::from_secs(1));
        b.set_limit(None);
        assert_eq!(b.consume(1_000_000), Duration::ZERO);
        b.set_limit(Some(0));
        assert_eq!(b.limit(), None);
    }
}
