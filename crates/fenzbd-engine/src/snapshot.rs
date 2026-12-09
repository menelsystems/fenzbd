//! Building [`QueueSnapshot`]s (pure; sabnzbd `build_queue` / `build_header` rules).

use std::time::Duration;

use fenzbd_core::{JobStatus, Priority};

use crate::model::Job;
use crate::types::{PpSlot, QueueSlot, QueueSnapshot, QueueStatus, ServerSlot, Warning};

/// Global inputs to a snapshot.
#[derive(Debug, Clone, Default)]
pub(crate) struct Globals {
    pub paused: bool,
    pub pp_paused: bool,
    pub pause_remaining: Option<Duration>,
    pub speed_bps: u64,
    pub speed_limit_abs: u64,
    pub speed_limit_pct: u8,
    pub quota: Option<u64>,
    pub quota_left: i64,
    pub servers: Vec<ServerSlot>,
    pub warnings: Vec<Warning>,
    pub now: i64,
}

/// Display status of a queue slot.
pub(crate) fn slot_status(job: &Job, paused: bool, now: i64) -> JobStatus {
    let raw = job.status;
    if !paused
        && !matches!(
            raw,
            JobStatus::Paused | JobStatus::Fetching | JobStatus::Grabbing
        )
    {
        if job.propagation_left_min(now).is_some() && job.priority != Priority::Force {
            JobStatus::Propagating
        } else if job.precheck {
            JobStatus::Checking
        } else {
            JobStatus::Downloading
        }
    } else if job.priority == Priority::Force
        && !matches!(
            raw,
            JobStatus::Paused | JobStatus::Grabbing | JobStatus::Fetching
        )
    {
        JobStatus::Downloading
    } else {
        raw
    }
}

fn eta(bytes: u64, bps: u64) -> u64 {
    if bytes == 0 || bps == 0 {
        0
    } else {
        bytes / bps
    }
}

/// Builds the snapshot from the queue (in order) and the post-processing list.
pub(crate) fn build(queue: &[&Job], pp: Vec<PpSlot>, g: Globals) -> QueueSnapshot {
    let mut slots = Vec::with_capacity(queue.len());
    let mut running = 0u64;
    let mut bytes_total = 0u64;
    let mut bytes_left = 0u64;
    let mut counted = 0usize;
    for (index, job) in queue.iter().enumerate() {
        let total = job.active_bytes();
        let left = job.remaining();
        let forced = job.priority == Priority::Force;
        if forced
            || !matches!(
                job.status,
                JobStatus::Paused | JobStatus::Checking | JobStatus::Grabbing
            )
        {
            counted += 1;
            bytes_total += total;
            bytes_left += left;
        }
        let status = slot_status(job, g.paused, g.now);
        let downloading = matches!(
            status,
            JobStatus::Downloading | JobStatus::Fetching | JobStatus::Queued
        );
        let propagating = job.propagation_left_min(g.now).is_some() && !forced;
        let timeleft = if (g.paused && !forced) || propagating || !(downloading || forced) {
            0
        } else {
            running += left;
            eta(running, g.speed_bps)
        };
        let percentage = if total != left && total > 0 {
            (((total - left) as f64 / total as f64) * 100.0) as u8
        } else {
            0
        };
        let (article_count, articles_done) = job
            .files
            .iter()
            .filter(|f| !f.postponed && !f.removed)
            .fold((0u64, 0u64), |(n, d), f| {
                let len = f.articles.len() as u64;
                (n + len, d + len.saturating_sub(u64::from(f.unsettled)))
            });
        slots.push(QueueSlot {
            index,
            nzo_id: job.nzo_id.clone(),
            pp: job.pp,
            priority: job.priority,
            script: job.script.clone(),
            name: job.name.clone(),
            nzb_name: job.nzb_name.clone(),
            labels: job.labels(g.now),
            password: job.password.clone().unwrap_or_default(),
            category: job.category.clone(),
            bytes: total,
            bytes_left: left,
            bytes_missing: job.bytes_missing,
            percentage: percentage.min(100),
            status,
            timeleft_secs: timeleft,
            avg_stamp: job.avg_stamp,
            time_added: job.time_added,
            url: job.url.clone(),
            propagation_left_min: job.propagation_left_min(g.now),
            direct_unpack: None,
            file_count: job.files.iter().filter(|f| !f.removed).count(),
            article_count,
            articles_done,
            propagate_until: job
                .propagation_left_min(g.now)
                .and(job.propagate_until)
                .filter(|_| !forced),
        });
    }
    let status = if g.paused {
        QueueStatus::Paused
    } else if g.speed_bps > 0 {
        QueueStatus::Downloading
    } else {
        QueueStatus::Idle
    };
    QueueSnapshot {
        paused: g.paused,
        pp_paused: g.pp_paused,
        pause_remaining: g.pause_remaining,
        speed_bps: g.speed_bps,
        speed_limit_abs: g.speed_limit_abs,
        speed_limit_pct: g.speed_limit_pct,
        quota: g.quota,
        quota_left: g.quota_left,
        bytes_total,
        bytes_left,
        counted_jobs: counted,
        status: Some(status),
        timeleft_secs: eta(bytes_left, g.speed_bps),
        slots,
        servers: g.servers,
        warnings: g.warnings,
        post_processing: pp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::job_with_files;

    #[test]
    fn slots_and_totals() {
        let mut a = job_with_files(&[10]);
        a.files[0].bytes_left = 4000;
        let mut b = job_with_files(&[5]);
        b.status = JobStatus::Paused;
        let mut c = job_with_files(&[2]);
        c.propagate_until = Some(1000 + 120);
        let snap = build(
            &[&a, &b, &c],
            Vec::new(),
            Globals {
                speed_bps: 1000,
                now: 1000,
                ..Globals::default()
            },
        );
        assert_eq!(snap.counted_jobs, 2);
        assert_eq!(snap.bytes_total, 12_000);
        assert_eq!(snap.bytes_left, 4000 + 2000);
        assert_eq!(snap.status, Some(QueueStatus::Downloading));
        let s = &snap.slots;
        assert_eq!(
            (s[0].status, s[0].percentage, s[0].timeleft_secs),
            (JobStatus::Downloading, 60, 4)
        );
        assert_eq!((s[1].status, s[1].timeleft_secs), (JobStatus::Paused, 0));
        assert_eq!(s[2].status, JobStatus::Propagating);
        assert_eq!(s[2].labels, vec!["PROPAGATING 2 min".to_string()]);
        assert_eq!(s[2].timeleft_secs, 0);
        assert_eq!(s[2].propagate_until, Some(1120));
        assert_eq!(s[0].propagate_until, None);
        assert_eq!((s[0].article_count, s[0].articles_done), (10, 0));

        let snap = build(
            &[&a],
            Vec::new(),
            Globals {
                paused: true,
                ..Globals::default()
            },
        );
        assert_eq!(snap.slots[0].status, JobStatus::Queued);
        assert_eq!(snap.status, Some(QueueStatus::Paused));
        a.priority = Priority::Force;
        let snap = build(
            &[&a],
            Vec::new(),
            Globals {
                paused: true,
                ..Globals::default()
            },
        );
        assert_eq!(snap.slots[0].status, JobStatus::Downloading);
    }
}
