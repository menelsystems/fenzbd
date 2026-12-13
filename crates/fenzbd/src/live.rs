//! Change notifications for live updates ([`fenzbd_api::Backend::changes`]).
//!
//! Everything a client shows changes through a handful of channels, and each sends a
//! [`Change`] as it happens:
//! - the engine's snapshot `watch` (queue, progress, pause, servers, warnings, post-processing),
//!   classified by [`classify`];
//! - history writes ([`Core::bump_history`]);
//! - configuration saves (the config store's change hook);
//! - the speed sampler, only while something is downloading;
//! - local midnight, when "today" starts over.
//!
//! Nothing here runs on a clock except the midnight wake-up.

use std::sync::Arc;
use std::time::Duration;

use chrono::{Local, TimeDelta};
use fenzbd_api::backend::Change;
use fenzbd_engine::QueueSnapshot;

use crate::app::Core;

/// Change notifications not yet read by the live hub. It catches up after a lag, so this only
/// has to absorb a burst.
pub(crate) const CAPACITY: usize = 256;

/// What differs between two engine snapshots.
pub(crate) fn classify(old: &QueueSnapshot, new: &QueueSnapshot) -> Change {
    if old == new {
        return Change::default();
    }
    let (a, b) = (without_progress(old), without_progress(new));
    let c = Change {
        queue: a.slots != b.slots,
        history: a.post_processing != b.post_processing,
        status: a.paused != b.paused
            || a.pp_paused != b.pp_paused
            || a.paused_until != b.paused_until
            || a.speed_limit_abs != b.speed_limit_abs
            || a.speed_limit_pct != b.speed_limit_pct
            || a.quota != b.quota
            || a.servers != b.servers
            || a.warnings != b.warnings,
        // Anything else that moved is progress (bytes, speed, connections, post-processing %).
        progress: progress_differs(old, new),
    };
    // Anything not classified above (totals, queue status) still counts.
    if c.any() { c } else { Change::PROGRESS }
}

/// Whether the fields that move while downloading or post-processing differ.
fn progress_differs(old: &QueueSnapshot, new: &QueueSnapshot) -> bool {
    old.speed_bps != new.speed_bps
        || old.bytes_left != new.bytes_left
        || old.quota_left != new.quota_left
        || old.timeleft_secs != new.timeleft_secs
        || old.slots.len() != new.slots.len()
        || old.slots.iter().zip(&new.slots).any(|(a, b)| {
            (a.bytes_left, a.bytes_missing, a.articles_done)
                != (b.bytes_left, b.bytes_missing, b.articles_done)
        })
        || old.servers.len() != new.servers.len()
        || old.servers.iter().zip(&new.servers).any(|(a, b)| {
            (a.bps, a.active_connections, a.in_flight) != (b.bps, b.active_connections, b.in_flight)
        })
        || old.post_processing.len() != new.post_processing.len()
        || old
            .post_processing
            .iter()
            .zip(&new.post_processing)
            .any(|(a, b)| (&a.action_line, a.progress) != (&b.action_line, b.progress))
}

/// `s` with the fields that move while downloading or post-processing zeroed.
fn without_progress(s: &QueueSnapshot) -> QueueSnapshot {
    let mut s = s.clone();
    s.speed_bps = 0;
    s.bytes_left = 0;
    s.quota_left = 0;
    s.timeleft_secs = 0;
    s.status = None;
    for j in &mut s.slots {
        j.bytes_left = 0;
        j.bytes_missing = 0;
        j.percentage = 0;
        j.timeleft_secs = 0;
        j.articles_done = 0;
    }
    for sv in &mut s.servers {
        sv.bps = 0;
        sv.active_connections = 0;
        sv.in_flight = 0;
    }
    for p in &mut s.post_processing {
        p.action_line.clear();
        p.progress = None;
    }
    s
}

/// Turns engine snapshot changes into [`Change`]s until the engine stops.
pub(crate) async fn follow_engine(core: Arc<Core>) {
    let mut rx = core.engine.snapshot();
    let mut last = rx.borrow_and_update().clone();
    while rx.changed().await.is_ok() {
        let new = rx.borrow_and_update().clone();
        let change = classify(&last, &new);
        last = new;
        if change.any() {
            let _ = core.changes.send(change);
        }
    }
}

/// Sends a status change when the local date changes, when "today" starts over. Wakes at
/// most every [`MIDNIGHT_RECHECK`] to compare dates, because a timer alone runs late after
/// the machine sleeps.
pub(crate) async fn midnight(core: Arc<Core>) {
    let mut today = Local::now().date_naive();
    loop {
        let now = Local::now();
        let until_midnight = (now.date_naive() + TimeDelta::days(1))
            .and_hms_opt(0, 0, 1)
            .and_then(|t| t.and_local_timezone(Local).earliest())
            .and_then(|t| (t - now).to_std().ok())
            .unwrap_or(MIDNIGHT_RECHECK);
        tokio::time::sleep(until_midnight.min(MIDNIGHT_RECHECK)).await;
        let date = Local::now().date_naive();
        if date != today {
            today = date;
            let _ = core.changes.send(Change::STATUS.merge(Change::HISTORY));
        }
    }
}

/// Longest sleep between date checks.
const MIDNIGHT_RECHECK: Duration = Duration::from_secs(15 * 60);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_snapshot_changes() {
        let idle = QueueSnapshot::default();
        assert_eq!(classify(&idle, &idle.clone()), Change::default());

        let moving = QueueSnapshot {
            speed_bps: 1000,
            bytes_left: 5,
            ..QueueSnapshot::default()
        };
        assert_eq!(classify(&idle, &moving), Change::PROGRESS);

        let counted = QueueSnapshot {
            counted_jobs: 2,
            ..QueueSnapshot::default()
        };
        assert_eq!(classify(&idle, &counted), Change::PROGRESS);

        let paused = QueueSnapshot {
            paused: true,
            paused_until: Some(1_700_000_000),
            ..QueueSnapshot::default()
        };
        assert_eq!(classify(&idle, &paused), Change::STATUS);
    }
}
