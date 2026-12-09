//! Schedule lines: parsing, next-fire computation and the startup state analysis.
//!
//! A line in `[misc] schedlines` reads
//!
//! ```text
//! <enabled 0|1> <minute> <hour> <days> <action> [argument...]
//! ```
//!
//! `days` is a string of digits `1..=7` (Monday = 1), e.g. `12345`, or `*` (every day). The
//! argument is the rest of the line (category and server names may contain spaces).

use std::collections::BTreeMap;

use chrono::{Datelike, Duration, NaiveDateTime, NaiveTime, Timelike};
use fenzbd_core::Priority;

use crate::error::Error;

/// What a schedule line does.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    /// Resume downloading (unless a timed pause is running).
    Resume,
    /// Pause the downloader.
    Pause,
    /// Pause downloader and post-processing.
    PauseAll,
    /// Shut down.
    Shutdown,
    /// Restart.
    Restart,
    /// Pause post-processing.
    PausePost,
    /// Resume post-processing.
    ResumePost,
    /// Set the speed limit (`50`, `50%`, `1M`, `0`).
    SpeedLimit(String),
    /// Enable a server.
    EnableServer(String),
    /// Disable a server.
    DisableServer(String),
    /// Scan the watched folder.
    ScanFolder,
    /// Scan the RSS feeds (replaces the interval scan).
    RssScan,
    /// Write a configuration backup.
    CreateBackup,
    /// Remove failed jobs from history.
    RemoveFailed,
    /// Remove completed jobs from history.
    RemoveCompleted,
    /// Enforce the quota.
    EnableQuota,
    /// Stop enforcing the quota.
    DisableQuota,
    /// `pause_all_low|normal|high`.
    PausePriority(Priority),
    /// `resume_all_low|normal|high`.
    ResumePriority(Priority),
    /// Pause a category.
    PauseCat(String),
    /// Resume a category.
    ResumeCat(String),
}

impl Action {
    /// The action name as written in the schedule.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Resume => "resume",
            Self::Pause => "pause",
            Self::PauseAll => "pause_all",
            Self::Shutdown => "shutdown",
            Self::Restart => "restart",
            Self::PausePost => "pause_post",
            Self::ResumePost => "resume_post",
            Self::SpeedLimit(_) => "speedlimit",
            Self::EnableServer(_) => "enable_server",
            Self::DisableServer(_) => "disable_server",
            Self::ScanFolder => "scan_folder",
            Self::RssScan => "rss_scan",
            Self::CreateBackup => "create_backup",
            Self::RemoveFailed => "remove_failed",
            Self::RemoveCompleted => "remove_completed",
            Self::EnableQuota => "enable_quota",
            Self::DisableQuota => "disable_quota",
            Self::PausePriority(Priority::Low) => "pause_all_low",
            Self::PausePriority(Priority::High) => "pause_all_high",
            Self::PausePriority(_) => "pause_all_normal",
            Self::ResumePriority(Priority::Low) => "resume_all_low",
            Self::ResumePriority(Priority::High) => "resume_all_high",
            Self::ResumePriority(_) => "resume_all_normal",
            Self::PauseCat(_) => "pause_cat",
            Self::ResumeCat(_) => "resume_cat",
        }
    }

    /// The action's argument, if it has one.
    pub fn argument(&self) -> Option<&str> {
        match self {
            Self::SpeedLimit(a)
            | Self::EnableServer(a)
            | Self::DisableServer(a)
            | Self::PauseCat(a)
            | Self::ResumeCat(a) => Some(a),
            _ => None,
        }
    }

    /// Build from the action word and the rest of the line. `None` for unknown actions and
    /// for actions that need an argument and have none.
    pub fn parse(name: &str, args: &str) -> Option<Self> {
        let args = args.trim();
        let need = |f: fn(String) -> Action| (!args.is_empty()).then(|| f(args.to_owned()));
        Some(match name.to_lowercase().as_str() {
            "resume" => Self::Resume,
            "pause" => Self::Pause,
            "pause_all" => Self::PauseAll,
            "shutdown" => Self::Shutdown,
            "restart" => Self::Restart,
            "pause_post" => Self::PausePost,
            "resume_post" => Self::ResumePost,
            // Only the first word counts as the limit.
            "speedlimit" => {
                return args
                    .split_whitespace()
                    .next()
                    .map(|v| Self::SpeedLimit(v.to_owned()));
            }
            "enable_server" => return need(Self::EnableServer),
            "disable_server" => return need(Self::DisableServer),
            "scan_folder" => Self::ScanFolder,
            "rss_scan" => Self::RssScan,
            "create_backup" => Self::CreateBackup,
            "remove_failed" => Self::RemoveFailed,
            "remove_completed" => Self::RemoveCompleted,
            "enable_quota" => Self::EnableQuota,
            "disable_quota" => Self::DisableQuota,
            "pause_all_low" => Self::PausePriority(Priority::Low),
            "pause_all_normal" => Self::PausePriority(Priority::Normal),
            "pause_all_high" => Self::PausePriority(Priority::High),
            "resume_all_low" => Self::ResumePriority(Priority::Low),
            "resume_all_normal" => Self::ResumePriority(Priority::Normal),
            "resume_all_high" => Self::ResumePriority(Priority::High),
            "pause_cat" => return need(Self::PauseCat),
            "resume_cat" => return need(Self::ResumeCat),
            _ => return None,
        })
    }
}

/// One parsed schedule line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleEntry {
    /// `false` for lines switched off in the UI.
    pub enabled: bool,
    /// Hour of day (0..=23).
    pub hour: u32,
    /// Minute (0..=59).
    pub minute: u32,
    /// Days of the week, Monday = 1, ascending, no duplicates.
    pub days: Vec<u32>,
    /// What to do.
    pub action: Action,
}

/// The weekdays a `days` field names: a string of digits picks days (Monday = 1; other
/// digits are ignored), anything else means every day. `None` for "anything else".
fn named_days(field: &str) -> Option<Vec<u32>> {
    if !field.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut picked = [false; 8];
    for digit in field.chars().filter_map(|c| c.to_digit(10)) {
        if let Some(slot) = picked.get_mut(digit as usize) {
            *slot = true;
        }
    }
    Some((1..=7).filter(|&d| picked[d as usize]).collect())
}

impl ScheduleEntry {
    /// Parse one `schedlines` entry. Days that are not all digits (including `*`) mean every
    /// day; digits outside `1..=7` are ignored.
    ///
    /// # Errors
    /// [`Error::Schedule`] for lines that are too short, have non-numeric or out-of-range
    /// times, or an unknown action.
    pub fn parse(line: &str) -> Result<Self, Error> {
        let bad = |why: &str| Error::Schedule(format!("{why}: {line:?}"));
        let fields: Vec<&str> = line.split_whitespace().take(5).collect();
        let &[switch, minute, hour, days, verb] = fields.as_slice() else {
            return Err(bad("expected 5 or more fields"));
        };
        let number = |text: &str, what: &str, max: u32| -> Result<u32, Error> {
            let n: u32 = text
                .parse()
                .map_err(|_| bad(&format!("{what} is not a number")))?;
            if n > max {
                return Err(bad("time out of range"));
            }
            Ok(n)
        };
        let minute = number(minute, "minute", 59)?;
        let hour = number(hour, "hour", 23)?;
        let action =
            Action::parse(verb, text_after_fields(line, 5)).ok_or_else(|| bad("unknown action"))?;
        Ok(Self {
            enabled: switch == "1",
            hour,
            minute,
            days: named_days(days).unwrap_or_else(|| (1..=7).collect()),
            action,
        })
    }

    /// The first fire time strictly after `after` (local time), if the line fires at all.
    pub fn next_after(&self, after: NaiveDateTime) -> Option<NaiveDateTime> {
        next_fire(&self.days, self.hour, self.minute, after)
    }
}

/// First time strictly after `after` that falls on one of `days` (Monday = 1) at `hour:minute`.
pub fn next_fire(
    days: &[u32],
    hour: u32,
    minute: u32,
    after: NaiveDateTime,
) -> Option<NaiveDateTime> {
    let time = NaiveTime::from_hms_opt(hour, minute, 0)?;
    (0..=7)
        .filter_map(|offset| {
            let date = after.date() + Duration::days(offset);
            days.contains(&date.weekday().number_from_monday())
                .then(|| date.and_time(time))
        })
        .find(|t| *t > after)
}

/// The text after the first `n` whitespace-separated fields, trimmed.
fn text_after_fields(line: &str, n: usize) -> &str {
    let mut rest = line;
    for _ in 0..n {
        rest = rest.trim_start();
        rest = &rest[rest.find(char::is_whitespace).unwrap_or(rest.len())..];
    }
    rest.trim()
}

/// Parse all lines, logging and skipping bad ones.
pub fn parse_lines(lines: &[String]) -> Vec<ScheduleEntry> {
    lines
        .iter()
        .filter_map(|l| match ScheduleEntry::parse(l) {
            Ok(e) => Some(e),
            Err(e) => {
                tracing::warn!("{e}");
                None
            }
        })
        .collect()
}

/// The pause/speed/server state the schedule says should be in effect right now.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScheduleState {
    /// `pause` seen last (`None`: no pause/resume event at all).
    pub paused: Option<bool>,
    /// `pause_all` in effect.
    pub paused_all: bool,
    /// Post-processing should be paused.
    pub pause_post: bool,
    /// A pause_all/pause_post/resume_post event exists.
    pub pp_pause_event: bool,
    /// Priority pauses `[low, normal, high]`.
    pub pause_priority: [bool; 3],
    /// Last speed limit set.
    pub speedlimit: Option<String>,
    /// Quota enforcement (default on).
    pub quota: bool,
    /// Servers the schedule enables (`true`) or disables.
    pub servers: BTreeMap<String, bool>,
}

impl ScheduleState {
    /// Is jobs of `priority` paused by the schedule? (Force/Repair/Paused never are.)
    pub fn priority_paused(&self, priority: Priority) -> bool {
        match priority {
            Priority::Low => self.pause_priority[0],
            Priority::Normal => self.pause_priority[1],
            Priority::High => self.pause_priority[2],
            _ => false,
        }
    }

    /// Should the downloader be paused (`pause` or `pause_all`)?
    pub fn downloader_paused(&self) -> bool {
        self.paused.unwrap_or(false) || self.paused_all
    }
}

const MINUTES_PER_DAY: i64 = 24 * 60;
const MINUTES_PER_WEEK: i64 = 7 * MINUTES_PER_DAY;

/// Minutes since Monday 00:00 of the week.
fn week_minute(weekday_from_monday: u32, hour: u32, minute: u32) -> i64 {
    i64::from(weekday_from_monday) * MINUTES_PER_DAY + i64::from(hour) * 60 + i64::from(minute)
}

/// Work out the state at `now` by replaying, oldest first, the most recent past occurrence of
/// every enabled event; the last one applied is the latest. An event due in the current
/// minute has not run yet, so it counts as a full week old. Events equally old apply in line
/// order.
///
/// Unlike [`ScheduleEntry::parse`], a `days` field that is neither digits nor `*` makes the
/// line ignored here.
pub fn analyse(lines: &[String], now: NaiveDateTime) -> ScheduleState {
    let now_at = week_minute(
        now.weekday().num_days_from_monday(),
        now.hour(),
        now.minute(),
    );
    let mut history: Vec<(i64, Action)> = Vec::new();
    for line in lines {
        let days_field = line.split_whitespace().nth(3).unwrap_or("");
        if days_field != "*" && named_days(days_field).is_none() {
            continue;
        }
        let Ok(entry) = ScheduleEntry::parse(line) else {
            continue;
        };
        if !entry.enabled {
            continue;
        }
        for &day in &entry.days {
            let at = week_minute(day - 1, entry.hour, entry.minute);
            let ago = (now_at - at).rem_euclid(MINUTES_PER_WEEK);
            let ago = if ago == 0 { MINUTES_PER_WEEK } else { ago };
            history.push((ago, entry.action.clone()));
        }
    }
    // Oldest first; the sort is stable, so equal ages keep line order.
    history.sort_by_key(|(ago, _)| std::cmp::Reverse(*ago));

    let mut st = ScheduleState {
        quota: true,
        ..ScheduleState::default()
    };
    for (_, action) in history {
        apply_to_state(&mut st, action);
    }
    st
}

/// The effect of one schedule action on the state.
fn apply_to_state(st: &mut ScheduleState, action: Action) {
    match action {
        Action::Pause => st.paused = Some(true),
        Action::Resume => {
            st.paused = Some(false);
            st.paused_all = false;
        }
        Action::PauseAll => {
            st.paused_all = true;
            st.pp_pause_event = true;
        }
        Action::PausePost | Action::ResumePost => {
            st.pause_post = action == Action::PausePost;
            st.pp_pause_event = true;
        }
        Action::SpeedLimit(v) => st.speedlimit = Some(v),
        Action::PausePriority(p) => set_prio(st, p, true),
        Action::ResumePriority(p) => set_prio(st, p, false),
        Action::EnableQuota | Action::DisableQuota => st.quota = action == Action::EnableQuota,
        Action::EnableServer(name) => {
            st.servers.insert(name, true);
        }
        Action::DisableServer(name) => {
            st.servers.insert(name, false);
        }
        _ => {}
    }
}

fn set_prio(st: &mut ScheduleState, p: Priority, paused: bool) {
    let idx = match p {
        Priority::Low => 0,
        Priority::Normal => 1,
        Priority::High => 2,
        _ => return,
    };
    st.pause_priority[idx] = paused;
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn at(y: i32, m: u32, d: u32, h: u32, mi: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d)
            .unwrap()
            .and_hms_opt(h, mi, 0)
            .unwrap()
    }

    // 2025-01-06 is a Monday.
    const MON: (i32, u32, u32) = (2025, 1, 6);

    fn mon(h: u32, m: u32) -> NaiveDateTime {
        at(MON.0, MON.1, MON.2, h, m)
    }

    #[test]
    fn parse_basic() {
        let e = ScheduleEntry::parse("1 30 7 12345 pause").unwrap();
        assert_eq!(
            e,
            ScheduleEntry {
                enabled: true,
                hour: 7,
                minute: 30,
                days: vec![1, 2, 3, 4, 5],
                action: Action::Pause
            }
        );
        let e = ScheduleEntry::parse("0 0 0 * resume").unwrap();
        assert!(!e.enabled);
        assert_eq!(e.days, vec![1, 2, 3, 4, 5, 6, 7]);
        let e = ScheduleEntry::parse("1 5 23 1234567 speedlimit 50%").unwrap();
        assert_eq!(e.action, Action::SpeedLimit("50%".into()));
        let e = ScheduleEntry::parse("1 5 23 67 pause_cat my movies").unwrap();
        assert_eq!(e.action, Action::PauseCat("my movies".into()));
        assert_eq!(e.days, vec![6, 7]);
        let e = ScheduleEntry::parse("1 5 23 1 disable_server News Server 2").unwrap();
        assert_eq!(e.action, Action::DisableServer("News Server 2".into()));
        // action names are case-insensitive, extra spaces are fine
        let e = ScheduleEntry::parse("  1  5  23  1  PAUSE_ALL  ").unwrap();
        assert_eq!(e.action, Action::PauseAll);
    }

    #[test]
    fn parse_all_actions() {
        for (word, arg) in [
            ("resume", ""),
            ("pause", ""),
            ("pause_all", ""),
            ("shutdown", ""),
            ("restart", ""),
            ("speedlimit", "1M"),
            ("pause_post", ""),
            ("resume_post", ""),
            ("enable_server", "s"),
            ("disable_server", "s"),
            ("scan_folder", ""),
            ("rss_scan", ""),
            ("create_backup", ""),
            ("remove_failed", ""),
            ("remove_completed", ""),
            ("enable_quota", ""),
            ("disable_quota", ""),
            ("pause_all_low", ""),
            ("pause_all_normal", ""),
            ("pause_all_high", ""),
            ("resume_all_low", ""),
            ("resume_all_normal", ""),
            ("resume_all_high", ""),
            ("pause_cat", "tv"),
            ("resume_cat", "tv"),
        ] {
            let line = format!("1 0 0 1234567 {word} {arg}");
            let e = ScheduleEntry::parse(&line).unwrap_or_else(|e| panic!("{line}: {e}"));
            assert_eq!(e.action.name(), word);
        }
    }

    #[test]
    fn parse_rejects() {
        for bad in [
            "",
            "1 0 0 1",
            "1 0 0 1234567",
            "1 x 0 1 pause",
            "1 0 y 1 pause",
            "1 60 0 1 pause",
            "1 0 24 1 pause",
            "1 0 0 1 bogus",
            "1 0 0 1 speedlimit",
            "1 0 0 1 enable_server",
            "1 0 0 1 pause_cat",
        ] {
            assert!(ScheduleEntry::parse(bad).is_err(), "{bad:?}");
        }
        // lines parsed leniently
        assert_eq!(
            ScheduleEntry::parse("1 0 0 1 pause extra words ignored")
                .unwrap()
                .action,
            Action::Pause
        );
        assert!(
            ScheduleEntry::parse("1 0 0 0 pause")
                .unwrap()
                .days
                .is_empty()
        );
    }

    #[test]
    fn next_fire_single_day() {
        let e = ScheduleEntry::parse("1 30 7 1 pause").unwrap(); // Mondays 07:30
        assert_eq!(e.next_after(mon(7, 0)), Some(mon(7, 30)));
        assert_eq!(
            e.next_after(mon(7, 30)),
            Some(at(2025, 1, 13, 7, 30)),
            "strictly after"
        );
        assert_eq!(e.next_after(mon(8, 0)), Some(at(2025, 1, 13, 7, 30)));
        assert_eq!(
            e.next_after(at(2025, 1, 8, 12, 0)),
            Some(at(2025, 1, 13, 7, 30))
        );
    }

    #[test]
    fn next_fire_multi_day_and_wrap() {
        let e = ScheduleEntry::parse("1 0 22 1357 resume").unwrap(); // Mon Wed Fri Sun 22:00
        assert_eq!(e.next_after(mon(23, 0)), Some(at(2025, 1, 8, 22, 0))); // Wed
        assert_eq!(
            e.next_after(at(2025, 1, 10, 22, 1)),
            Some(at(2025, 1, 12, 22, 0))
        ); // Sun
        assert_eq!(
            e.next_after(at(2025, 1, 12, 22, 1)),
            Some(at(2025, 1, 13, 22, 0))
        ); // Mon
        let daily = ScheduleEntry::parse("1 59 23 * pause").unwrap();
        assert_eq!(daily.next_after(mon(23, 59)), Some(at(2025, 1, 7, 23, 59)));
        assert_eq!(
            daily.next_after(at(2025, 1, 31, 23, 59)),
            Some(at(2025, 2, 1, 23, 59))
        );
        let never = ScheduleEntry::parse("1 0 0 0 pause").unwrap();
        assert_eq!(never.next_after(mon(0, 0)), None);
    }

    fn lines(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn analyse_most_recent_event_wins() {
        // pause every day 08:00, resume every day 18:00
        let l = lines(&["1 0 8 * pause", "1 0 18 * resume"]);
        assert_eq!(
            analyse(&l, mon(7, 0)).paused,
            Some(false),
            "before 08:00: last was yesterday's resume"
        );
        assert_eq!(analyse(&l, mon(12, 0)).paused, Some(true));
        assert_eq!(analyse(&l, mon(19, 0)).paused, Some(false));
        assert!(analyse(&l, mon(12, 0)).downloader_paused());
        assert!(!analyse(&l, mon(19, 0)).downloader_paused());
    }

    #[test]
    fn analyse_weekday_only_schedule() {
        // pause Mon-Fri 08:00 ; resume Mon-Fri 17:00
        let l = lines(&["1 0 8 12345 pause", "1 0 17 12345 resume"]);
        // Saturday 12:00: last event was Friday 17:00 resume
        let sat = at(2025, 1, 11, 12, 0);
        assert_eq!(analyse(&l, sat).paused, Some(false));
        // Wednesday 09:00: paused
        assert_eq!(analyse(&l, at(2025, 1, 8, 9, 0)).paused, Some(true));
        // Monday 07:00: after weekend, last event Friday 17:00 resume
        assert_eq!(analyse(&l, mon(7, 0)).paused, Some(false));
    }

    #[test]
    fn analyse_disabled_and_no_events() {
        let l = lines(&["0 0 8 * pause"]);
        assert_eq!(analyse(&l, mon(12, 0)).paused, None);
        let st = analyse(&[], mon(12, 0));
        assert_eq!(
            st,
            ScheduleState {
                quota: true,
                ..ScheduleState::default()
            }
        );
        assert!(!st.downloader_paused());
    }

    #[test]
    fn analyse_pause_all_resume_clears() {
        let l = lines(&["1 0 1 * pause_all", "1 0 6 * resume"]);
        let st = analyse(&l, mon(3, 0));
        assert!(st.paused_all && st.pp_pause_event && st.downloader_paused());
        let st = analyse(&l, mon(9, 0));
        assert!(!st.paused_all);
        assert_eq!(st.paused, Some(false));
        assert!(st.pp_pause_event, "pp_pause_event stays set once seen");
    }

    #[test]
    fn analyse_speed_post_quota_servers_priorities() {
        let l = lines(&[
            "1 0 1 * speedlimit 50%",
            "1 0 2 * speedlimit 0",
            "1 0 3 * pause_post",
            "1 0 4 * disable_quota",
            "1 0 5 * disable_server Main",
            "1 0 6 * enable_server Backup",
            "1 0 7 * pause_all_low",
            "1 0 8 * pause_all_high",
            "1 0 9 * resume_all_high",
            "1 0 10 * pause_cat tv",
        ]);
        let st = analyse(&l, mon(12, 0));
        assert_eq!(st.speedlimit.as_deref(), Some("0"));
        assert!(st.pause_post);
        assert!(!st.quota);
        assert_eq!(st.servers.get("Main"), Some(&false));
        assert_eq!(st.servers.get("Backup"), Some(&true));
        assert!(st.priority_paused(Priority::Low));
        assert!(!st.priority_paused(Priority::High));
        assert!(!st.priority_paused(Priority::Normal));
        assert!(!st.priority_paused(Priority::Force));
        // earlier in the day only the first events happened
        let st = analyse(&l, mon(2, 30));
        assert_eq!(st.speedlimit.as_deref(), Some("0"));
        let st = analyse(&l, mon(1, 30));
        assert_eq!(st.speedlimit.as_deref(), Some("50%"));
    }

    #[test]
    fn analyse_skips_junk_days_but_accepts_star() {
        let l = lines(&["1 0 8 weekdays pause", "1 0 9 * resume"]);
        let st = analyse(&l, mon(12, 0));
        assert_eq!(st.paused, Some(false));
        let l = lines(&["1 0 8 weekdays pause"]);
        assert_eq!(analyse(&l, mon(12, 0)).paused, None);
        // ...while the scheduler itself treats junk as daily
        assert_eq!(ScheduleEntry::parse(&l[0]).unwrap().days.len(), 7);
    }

    #[test]
    fn dst_days_keep_wall_clock_times() {
        // Times are naive local wall-clock times, so a day with a DST switch still fires at
        // 02:30 (when the hour exists) and at 03:30 on the wall clock.
        let e = ScheduleEntry::parse("1 30 2 * pause").unwrap();
        // 2025-03-08 (Saturday) -> 2025-03-09 (US spring-forward day) -> 2025-03-10
        assert_eq!(
            e.next_after(at(2025, 3, 8, 12, 0)),
            Some(at(2025, 3, 9, 2, 30))
        );
        assert_eq!(
            e.next_after(at(2025, 3, 9, 2, 30)),
            Some(at(2025, 3, 10, 2, 30))
        );
        // fall-back day 2025-11-02: still exactly one occurrence per calendar day
        assert_eq!(
            e.next_after(at(2025, 11, 1, 12, 0)),
            Some(at(2025, 11, 2, 2, 30))
        );
        assert_eq!(
            e.next_after(at(2025, 11, 2, 2, 30)),
            Some(at(2025, 11, 3, 2, 30))
        );
    }

    #[test]
    fn analyse_event_exactly_now_is_next_not_past() {
        // An event due this very minute has not happened yet: the other event (the
        // most recent one in the past) decides.
        let l = lines(&["1 0 12 * pause", "1 0 18 * resume"]);
        assert_eq!(analyse(&l, mon(12, 0)).paused, Some(false));
    }
}
