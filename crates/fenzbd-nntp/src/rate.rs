//! Hook for bandwidth limiting.

use std::time::Duration;

/// A token bucket (or any other limiter) implemented by the owner of the connection.
///
/// The connection calls [`consume`](RateLimiter::consume) after every socket read with the
/// number of bytes just received and sleeps for the returned duration before reading
/// again. Because the debt is paid *after* the read, the limiter may overshoot by at
/// most one read (up to 64 KiB) -- fine for a speed limit, and it keeps the trait
/// synchronous and allocation-free. One limiter is typically shared (`Arc`) by all
/// connections, so `consume` must be cheap and thread-safe.
pub trait RateLimiter: Send + Sync + std::fmt::Debug {
    /// Account for `bytes` just received; return how long the caller should pause
    /// (zero for "no pause").
    fn consume(&self, bytes: usize) -> Duration;
}
