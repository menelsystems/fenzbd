#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Scheduler with a fake clock and paused tokio time: a week passes in microseconds.

mod common;

use std::sync::Arc;
use std::time::Duration;

use chrono::{NaiveDate, NaiveDateTime};
use fenzbd_core::Priority;
use fenzbd_services::control::{HistoryRemoval, Housekeeping};
use fenzbd_services::scheduler::Scheduler;
use fenzbd_services::testing::{Call, RecordingControl};
use fenzbd_services::{Clock, ConfigCell, FakeClock};

fn at(d: u32, h: u32, m: u32, s: u32) -> NaiveDateTime {
    // 2025-01-06 is a Monday
    NaiveDate::from_ymd_opt(2025, 1, d)
        .unwrap()
        .and_hms_opt(h, m, s)
        .unwrap()
}

struct Rig {
    control: Arc<RecordingControl>,
    cell: ConfigCell,
    clock: Arc<FakeClock>,
    scheduler: Scheduler,
}

fn rig(start: NaiveDateTime, lines: &[&str], builtin: bool) -> Rig {
    let control = Arc::new(RecordingControl::new());
    let mut cfg = fenzbd_config::Config::default();
    cfg.misc.schedlines = lines.iter().map(|s| (*s).to_owned()).collect();
    let cell = ConfigCell::new(cfg);
    let clock = Arc::new(FakeClock::new(start));
    let mut scheduler =
        Scheduler::with_builtin(control.clone(), cell.source(), clock.clone(), builtin);
    // Tests advance time in steps of up to 10 minutes; a long poll keeps those from looking
    // like clock jumps.
    scheduler = scheduler.with_poll(Duration::from_secs(3600));
    Rig {
        control,
        cell,
        clock,
        scheduler,
    }
}

async fn settle() {
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
}

async fn advance(d: Duration) {
    advance_by(d, Duration::from_secs(600)).await;
}

/// Advance in steps so every timer is re-armed like in real time.
async fn advance_by(d: Duration, step: Duration) {
    let mut left = d;
    while !left.is_zero() {
        let step = left.min(step);
        tokio::time::advance(step).await;
        settle().await;
        left -= step;
    }
}

#[tokio::test(start_paused = true)]
async fn fires_on_time_not_before() {
    let r = rig(
        at(6, 7, 59, 30),
        &["1 0 8 * pause", "1 0 18 * resume"],
        false,
    );
    let _task = r.scheduler.spawn();
    settle().await;
    advance(Duration::from_secs(29)).await;
    assert!(r.control.calls().is_empty(), "08:00 has not come yet");
    advance(Duration::from_secs(2)).await;
    assert_eq!(r.control.take_calls(), [Call::Pause]);

    advance(Duration::from_secs(10 * 3600 - 40)).await; // 17:59:59-ish
    assert!(r.control.calls().is_empty());
    advance(Duration::from_secs(60)).await;
    assert_eq!(r.control.take_calls(), [Call::Resume]);

    // next day again
    advance(Duration::from_secs(14 * 3600)).await; // 08:00 + a bit
    assert_eq!(r.control.take_calls(), [Call::Pause]);
}

#[tokio::test(start_paused = true)]
async fn weekday_only_lines_skip_the_weekend() {
    // Friday 2025-01-10 07:59:50
    let r = rig(at(10, 7, 59, 50), &["1 0 8 12345 pause"], false);
    let _task = r.scheduler.spawn();
    settle().await;
    advance(Duration::from_secs(20)).await;
    assert_eq!(r.control.take_calls(), [Call::Pause], "Friday fires");
    advance(Duration::from_secs(3 * 86_400 - 20)).await; // Monday 07:59:50
    assert!(
        r.control.calls().is_empty(),
        "Saturday and Sunday are skipped"
    );
    advance(Duration::from_secs(20)).await;
    assert_eq!(r.control.take_calls(), [Call::Pause], "Monday fires");
}

#[tokio::test(start_paused = true)]
async fn single_weekday_and_multi_day_strings() {
    let r = rig(at(6, 0, 0, 0), &["1 30 6 17 resume"], false); // Mondays and Sundays 06:30
    let _task = r.scheduler.spawn();
    settle().await;
    advance(Duration::from_secs(6 * 3600 + 31 * 60)).await;
    assert_eq!(r.control.take_calls(), [Call::Resume], "Monday");
    advance(Duration::from_secs(5 * 86_400)).await; // Saturday 06:31
    assert!(r.control.calls().is_empty());
    advance(Duration::from_secs(86_400)).await; // Sunday 06:31
    assert_eq!(r.control.take_calls(), [Call::Resume], "Sunday");
}

#[tokio::test(start_paused = true)]
async fn disabled_and_bad_lines_are_ignored() {
    let r = rig(
        at(6, 7, 59, 0),
        &[
            "0 0 8 * pause",
            "garbage",
            "1 99 8 * pause",
            "1 0 8 * speedlimit",
            "1 0 8 * nonsense",
            "1 0 8 * resume",
        ],
        false,
    );
    let _task = r.scheduler.spawn();
    settle().await;
    advance(Duration::from_secs(90)).await;
    assert_eq!(r.control.take_calls(), [Call::Resume]);
}

#[tokio::test(start_paused = true)]
async fn short_delays_replay_the_events_that_came_due_in_order() {
    // poll 1 h: a 90 minute stall is within 2 x poll, so both events still run, in order
    let r = rig(at(6, 7, 30, 0), &["1 0 8 * pause", "1 0 9 * resume"], false);
    let _task = r.scheduler.spawn();
    settle().await;
    tokio::time::advance(Duration::from_secs(90 * 60)).await;
    settle().await;
    assert_eq!(r.control.take_calls(), [Call::Pause, Call::Resume]);
}

#[tokio::test(start_paused = true)]
async fn a_long_gap_applies_the_state_but_replays_nothing() {
    let lines = [
        "1 0 8 * pause",
        "1 30 8 * create_backup",
        "1 0 9 * resume",
        "1 0 9 * speedlimit 2M",
        "1 0 10 * shutdown",
        "1 5 9 * restart",
    ];
    // default 30 s poll: a 3 hour jump (suspend / clock set) is a gap
    let control = Arc::new(RecordingControl::new());
    let mut cfg = fenzbd_config::Config::default();
    cfg.misc.schedlines = lines.iter().map(|s| (*s).to_owned()).collect();
    let cell = ConfigCell::new(cfg);
    let clock = Arc::new(FakeClock::new(at(6, 7, 0, 0)));
    let scheduler = Scheduler::with_builtin(control.clone(), cell.source(), clock.clone(), false);
    let _task = scheduler.spawn();
    settle().await;

    tokio::time::advance(Duration::from_secs(3 * 3600 + 30)).await; // 10:00:30
    settle().await;
    let calls = control.take_calls();
    assert!(
        !calls.contains(&Call::Shutdown),
        "shutdown is never replayed: {calls:?}"
    );
    assert!(!calls.contains(&Call::Restart));
    assert!(!calls.contains(&Call::Backup));
    assert!(
        !calls.contains(&Call::Pause),
        "no intermediate states: {calls:?}"
    );
    // only the resulting state: resumed at 09:00, speed limit 2M
    assert_eq!(
        calls,
        [
            Call::Resume,
            Call::ResumePost,
            Call::SpeedLimit("2M".into()),
            Call::Quota(true)
        ]
    );

    // the scheduler keeps working afterwards: next occurrences fire normally
    let before = control.calls().len();
    for _ in 0..60 {
        advance_by(Duration::from_secs(30), Duration::from_secs(30)).await;
    }
    assert_eq!(
        control.calls().len(),
        before,
        "nothing due in the next 30 minutes"
    );
}

#[tokio::test(start_paused = true)]
async fn shutdown_is_not_replayed_after_a_suspend() {
    let control = Arc::new(RecordingControl::new());
    let mut cfg = fenzbd_config::Config::default();
    cfg.misc.schedlines = vec!["1 0 3 * shutdown".into()];
    let cell = ConfigCell::new(cfg);
    let clock = Arc::new(FakeClock::new(at(6, 2, 0, 0)));
    let scheduler = Scheduler::with_builtin(control.clone(), cell.source(), clock.clone(), false);
    let _task = scheduler.spawn();
    settle().await;
    // machine sleeps through 03:00 and wakes at 07:00
    tokio::time::advance(Duration::from_secs(5 * 3600)).await;
    settle().await;
    assert!(!control.calls().contains(&Call::Shutdown));
    // the next 03:00 is honoured
    advance_by(
        Duration::from_secs(20 * 3600 + 120),
        Duration::from_secs(30),
    )
    .await;
    assert!(control.calls().contains(&Call::Shutdown));
}

#[tokio::test(start_paused = true)]
async fn clock_set_backwards_is_a_gap_too() {
    let r = rig(at(6, 12, 0, 0), &["1 0 13 * pause"], false);
    let r = Rig {
        scheduler: r.scheduler.clone().with_poll(Duration::from_secs(30)),
        ..r
    };
    let _task = r.scheduler.spawn();
    settle().await;
    r.clock.set(at(6, 9, 0, 0));
    advance_by(Duration::from_secs(40), Duration::from_secs(30)).await;
    r.control.take_calls();
    // 13:00 is four hours away on the corrected clock: nothing fires early
    advance_by(Duration::from_secs(600), Duration::from_secs(30)).await;
    assert!(!r.control.calls().contains(&Call::Pause));
}
#[tokio::test(start_paused = true)]
async fn every_action_dispatches_to_the_engine() {
    let lines = [
        "1 0 1 * pause_all",
        "1 0 2 * pause_post",
        "1 0 3 * resume_post",
        "1 0 4 * speedlimit 50%",
        "1 0 5 * enable_server Main Server",
        "1 0 6 * disable_server Main Server",
        "1 0 7 * scan_folder",
        "1 0 8 * rss_scan",
        "1 0 9 * create_backup",
        "1 0 10 * remove_failed",
        "1 0 11 * remove_completed",
        "1 0 12 * enable_quota",
        "1 0 13 * disable_quota",
        "1 0 14 * pause_all_low",
        "1 0 15 * pause_all_normal",
        "1 0 16 * pause_all_high",
        "1 0 17 * resume_all_low",
        "1 0 18 * resume_all_normal",
        "1 0 19 * resume_all_high",
        "1 0 20 * pause_cat my movies",
        "1 0 21 * resume_cat my movies",
        "1 0 22 * restart",
        "1 0 23 * shutdown",
    ];
    let r = rig(at(6, 0, 30, 0), &lines, false);
    let _task = r.scheduler.spawn();
    settle().await;
    advance(Duration::from_secs(24 * 3600)).await;
    assert_eq!(
        r.control.take_calls(),
        [
            Call::PauseAll,
            Call::PausePost,
            Call::ResumePost,
            Call::SpeedLimit("50%".into()),
            Call::Server("Main Server".into(), true),
            Call::Server("Main Server".into(), false),
            Call::ScanFolder,
            Call::RssNow,
            Call::Backup,
            Call::RemoveHistory(HistoryRemoval::Failed),
            Call::RemoveHistory(HistoryRemoval::Completed),
            Call::Quota(true),
            Call::Quota(false),
            Call::PausePriority(Priority::Low),
            Call::PausePriority(Priority::Normal),
            Call::PausePriority(Priority::High),
            Call::ResumePriority(Priority::Low),
            Call::ResumePriority(Priority::Normal),
            Call::ResumePriority(Priority::High),
            Call::PauseCategory("my movies".into()),
            Call::ResumeCategory("my movies".into()),
            Call::Restart,
            Call::Shutdown,
        ]
    );
}

#[tokio::test(start_paused = true)]
async fn simultaneous_lines_run_in_line_order() {
    let r = rig(
        at(6, 7, 59, 0),
        &[
            "1 0 8 * pause_post",
            "1 0 8 * speedlimit 0",
            "1 0 8 * pause",
        ],
        false,
    );
    let _task = r.scheduler.spawn();
    settle().await;
    advance(Duration::from_secs(90)).await;
    assert_eq!(
        r.control.take_calls(),
        [Call::PausePost, Call::SpeedLimit("0".into()), Call::Pause]
    );
}

#[tokio::test(start_paused = true)]
async fn config_changes_are_picked_up() {
    let r = rig(at(6, 7, 0, 0), &["1 0 8 * pause"], false);
    let _ = r.scheduler.clone().with_poll(Duration::from_secs(30));
    let step = Duration::from_secs(30);
    let _task = r.scheduler.spawn();
    settle().await;
    // edit the schedule: pause is replaced by a resume at 09:00
    r.cell
        .update(|c| c.misc.schedlines = vec!["1 0 9 * resume".into()]);
    r.scheduler.reload();
    settle().await;
    advance_by(Duration::from_secs(3600 + 60), step).await; // 08:01
    assert!(r.control.calls().is_empty(), "old line is gone");
    advance_by(Duration::from_secs(3600), step).await; // 09:01
    assert_eq!(r.control.take_calls(), [Call::Resume]);

    // without reload the change is found within the 30 s poll
    r.cell
        .update(|c| c.misc.schedlines = vec!["1 30 9 * pause".into()]);
    advance_by(Duration::from_secs(40), step).await;
    advance_by(Duration::from_secs(30 * 60), step).await;
    assert_eq!(r.control.take_calls(), [Call::Pause]);
}

#[tokio::test(start_paused = true)]
async fn builtin_housekeeping() {
    let r = rig(at(6, 23, 55, 0), &[], true);
    let _task = r.scheduler.spawn();
    settle().await;
    advance(Duration::from_secs(1)).await;
    // the quota check starts immediately
    assert_eq!(
        r.control.take_calls(),
        [Call::Housekeeping(Housekeeping::ServerQuotaCheck)]
    );
    advance(Duration::from_secs(300)).await; // 00:00:01 next day
    let calls = r.control.take_calls();
    assert!(calls.contains(&Call::Housekeeping(Housekeeping::HistoryPurge)));
    assert!(calls.contains(&Call::Housekeeping(Housekeeping::BpsRollover)));
    assert!(calls.contains(&Call::Housekeeping(Housekeeping::ServerExpiration)));
    advance(Duration::from_secs(600)).await;
    let quota_checks = r
        .control
        .take_calls()
        .into_iter()
        .filter(|c| *c == Call::Housekeeping(Housekeeping::ServerQuotaCheck))
        .count();
    assert!(quota_checks >= 1);
}

#[tokio::test(start_paused = true)]
async fn timed_pause_resumes_on_schedule() {
    let r = rig(at(6, 12, 0, 0), &[], false);
    assert_eq!(r.scheduler.pause_int(), "0");
    r.scheduler.pause_for(2).await;
    assert_eq!(r.control.take_calls(), [Call::Pause]);
    assert_eq!(r.scheduler.pause_int(), "2:00");
    advance(Duration::from_secs(61)).await;
    assert_eq!(r.scheduler.pause_int(), "0:59");
    assert!(r.control.calls().is_empty());
    advance(Duration::from_secs(60)).await;
    assert_eq!(r.control.take_calls(), [Call::Resume]);
    assert_eq!(r.scheduler.pause_int(), "0");
}

#[tokio::test(start_paused = true)]
async fn timed_pause_can_be_replaced_or_cancelled() {
    let r = rig(at(6, 12, 0, 0), &[], false);
    r.scheduler.pause_for(1).await;
    r.scheduler.pause_for(5).await; // replaces: the 1 minute timer must not resume
    r.control.take_calls();
    advance(Duration::from_secs(90)).await;
    assert!(r.control.calls().is_empty(), "stale timer ignored");
    advance(Duration::from_secs(5 * 60)).await;
    assert_eq!(r.control.take_calls(), [Call::Resume]);

    r.scheduler.pause_for(1).await;
    r.scheduler.cancel_timed_pause();
    r.control.take_calls();
    advance(Duration::from_secs(120)).await;
    assert!(
        r.control.calls().is_empty(),
        "cancelled pause never resumes"
    );

    r.scheduler.pause_for(10).await;
    r.control.take_calls();
    r.scheduler.pause_for(0).await;
    assert_eq!(r.control.take_calls(), [Call::Resume]);
    assert_eq!(r.scheduler.pause_int(), "0");
    advance(Duration::from_secs(11 * 60)).await;
    assert!(r.control.calls().is_empty());
}

#[tokio::test(start_paused = true)]
async fn scheduled_resume_waits_for_a_running_timed_pause() {
    let r = rig(at(6, 7, 59, 0), &["1 0 8 * resume"], false);
    let _task = r.scheduler.spawn();
    settle().await;
    r.scheduler.pause_for(30).await;
    r.control.take_calls();
    advance(Duration::from_secs(90)).await;
    assert!(
        r.control.calls().is_empty(),
        "the timed pause owns the resume"
    );
    advance(Duration::from_secs(30 * 60)).await;
    assert_eq!(r.control.take_calls(), [Call::Resume], "timed pause ended");
}

#[tokio::test(start_paused = true)]
async fn overdue_pause_is_detected() {
    let r = rig(at(6, 12, 0, 0), &[], false);
    r.scheduler.pause_for(1).await;
    r.control.take_calls();
    // the wall clock jumps (laptop sleep) without tokio timers firing
    r.clock.set(at(6, 12, 5, 0));
    assert_eq!(r.scheduler.pause_int(), "-4:00");
    r.scheduler.pause_check().await;
    assert_eq!(r.control.take_calls(), [Call::Resume]);
    assert_eq!(r.scheduler.pause_int(), "0");
}

#[tokio::test(start_paused = true)]
async fn startup_state_is_applied() {
    let lines = [
        "1 0 8 12345 pause",
        "1 0 17 12345 resume",
        "1 0 22 * speedlimit 1M",
        "1 0 6 * disable_server Backup",
        "1 0 5 * pause_post",
        "1 0 5 * disable_quota",
    ];
    // Wednesday 2025-01-08 09:00 -> paused
    let r = rig(at(8, 9, 0, 0), &lines, false);
    let st = r.scheduler.apply_startup_state(false).await;
    assert!(st.downloader_paused());
    let calls = r.control.take_calls();
    assert_eq!(
        calls,
        [
            Call::Pause,
            Call::PausePost,
            Call::SpeedLimit("1M".into()),
            Call::Quota(false),
            Call::Server("Backup".into(), false),
        ]
    );

    // was_paused (started with -p) leaves the downloader alone
    let r = rig(at(8, 9, 0, 0), &lines, false);
    r.scheduler.apply_startup_state(true).await;
    assert!(!r.control.calls().contains(&Call::Pause));

    // Saturday: last event was Friday's resume
    let r = rig(at(11, 12, 0, 0), &lines, false);
    r.scheduler.apply_startup_state(false).await;
    assert!(r.control.calls().contains(&Call::Resume));

    // pause_all wins over pause
    let r = rig(at(8, 9, 0, 0), &["1 0 8 * pause_all"], false);
    let st = r.scheduler.apply_startup_state(false).await;
    assert!(st.paused_all);
    assert_eq!(r.control.calls()[0], Call::PauseAll);
}

#[tokio::test(start_paused = true)]
async fn priority_pause_state_from_schedule() {
    let r = rig(
        at(8, 9, 0, 0),
        &[
            "1 0 8 * pause_all_low",
            "1 0 8 * pause_all_high",
            "1 0 8 * resume_all_high",
        ],
        false,
    );
    let st = r.scheduler.current_state();
    assert!(st.priority_paused(Priority::Low));
    assert!(!st.priority_paused(Priority::High));
    assert_eq!(r.clock.now_local(), at(8, 9, 0, 0));
}
