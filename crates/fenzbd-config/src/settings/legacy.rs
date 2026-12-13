//! Conversion between [`Settings`] and the SABnzbd-shaped [`Config`].
//!
//! [`from_legacy`] imports a `sabnzbd.ini` and defines the defaults (SABnzbd's). [`to_legacy`]
//! gives the rest of fenzbd the `Config` it still reads, until those readers move over.
//! SABnzbd options fenzbd doesn't use have no settings and fall back to their defaults.

use std::collections::BTreeMap;
use std::path::PathBuf;

use fenzbd_core::Secret;

use super::model::{
    Category, Downloads, DuplicateAction, Duplicates, Email, EmailOnJob, EncryptedAction,
    ExternalAccess, Feed, FeedFilter, FilterKind, History, HistoryKeep, Indexer, LogLevel, Logging,
    Notifications, NotifyEvent, NotifyScript, Paths, PostProcessing, PostProcessingLevel, Priority,
    Prowl, Pushbullet, Pushover, Quota, QuotaPeriod, Rss, Schedule, Server, Settings, SortMedia,
    Sorter, Tls, TlsVerify, Unwanted, UnwantedAction, UnwantedMode, Web, Webhook,
};
use super::size::Size;
use crate::config::Config;
use crate::types::{FilterType, PostProc, Priority as LPriority, RssFilter, SortType, SslVerify};

/// The name the default category (`*` in SABnzbd) has in settings.
pub const DEFAULT_CATEGORY: &str = "default";

/// An environment-safe name for `name`: lower case, with anything but letters and digits
/// turned into single `_`. Imported names are kept as they are (Sonarr and Radarr send
/// category names, and schedules refer to servers); this is for suggesting new names.
#[must_use]
pub fn key(name: &str) -> String {
    let k: String = name
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let mut k = k.trim_matches('_').to_owned();
    while k.contains("__") {
        k = k.replace("__", "_");
    }
    if k.is_empty() { "item".to_owned() } else { k }
}

/// Paths in settings use `/` on every platform (Windows accepts it), so defaults and files
/// read the same everywhere.
fn path(p: &std::path::Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn u<T: TryFrom<i64> + Default>(v: i64) -> T {
    T::try_from(v.max(0)).unwrap_or_default()
}

fn size(text: &str) -> Size {
    Size::parse(text).unwrap_or_default()
}

fn size_text(s: Size) -> String {
    if s.0 == 0 {
        String::new()
    } else {
        s.0.to_string()
    }
}

fn priority(p: &LPriority) -> Priority {
    match p {
        LPriority::Paused => Priority::Paused,
        LPriority::Low => Priority::Low,
        LPriority::Normal => Priority::Normal,
        LPriority::High => Priority::High,
        LPriority::Force => Priority::Force,
        _ => Priority::Default,
    }
}

fn l_priority(p: Priority) -> LPriority {
    match p {
        Priority::Default => LPriority::Default,
        Priority::Paused => LPriority::Paused,
        Priority::Low => LPriority::Low,
        Priority::Normal => LPriority::Normal,
        Priority::High => LPriority::High,
        Priority::Force => LPriority::Force,
    }
}

fn pp(p: &PostProc) -> PostProcessingLevel {
    match p {
        PostProc::None => PostProcessingLevel::None,
        PostProc::Repair => PostProcessingLevel::Repair,
        PostProc::Unpack => PostProcessingLevel::Unpack,
        PostProc::Delete => PostProcessingLevel::Delete,
        _ => PostProcessingLevel::Default,
    }
}

fn l_pp(p: PostProcessingLevel) -> PostProc {
    match p {
        PostProcessingLevel::Default => PostProc::Inherit,
        PostProcessingLevel::None => PostProc::None,
        PostProcessingLevel::Repair => PostProc::Repair,
        PostProcessingLevel::Unpack => PostProc::Unpack,
        PostProcessingLevel::Delete => PostProc::Delete,
    }
}

fn dupe(level: i64) -> DuplicateAction {
    match level {
        1 => DuplicateAction::Discard,
        2 => DuplicateAction::Pause,
        3 => DuplicateAction::Fail,
        4 => DuplicateAction::Tag,
        _ => DuplicateAction::Off,
    }
}

fn l_dupe(a: DuplicateAction) -> i64 {
    match a {
        DuplicateAction::Off => 0,
        DuplicateAction::Discard => 1,
        DuplicateAction::Pause => 2,
        DuplicateAction::Fail => 3,
        DuplicateAction::Tag => 4,
    }
}

/// The SABnzbd suffix of each event's options.
fn event_suffix(e: NotifyEvent) -> &'static str {
    match e {
        NotifyEvent::Startup => "startup",
        NotifyEvent::Download => "download",
        NotifyEvent::PauseResume => "pause_resume",
        NotifyEvent::PostProcessing => "pp",
        NotifyEvent::Complete => "complete",
        NotifyEvent::Failed => "failed",
        NotifyEvent::DiskFull => "disk_full",
        NotifyEvent::Quota => "quota",
        NotifyEvent::NewLogin => "new_login",
        NotifyEvent::Warning => "warning",
        NotifyEvent::Error => "error",
        NotifyEvent::QueueDone => "queue_done",
        NotifyEvent::Other => "other",
    }
}

/// Reads per-event options from a section's JSON form (`<prefix>_<suffix>`).
fn per_event(
    section: &serde_json::Value,
    prefix: &str,
) -> BTreeMap<NotifyEvent, serde_json::Value> {
    NotifyEvent::ALL
        .iter()
        .filter_map(|e| {
            section
                .get(format!("{prefix}_{}", event_suffix(*e)))
                .map(|v| (*e, v.clone()))
        })
        .collect()
}

fn truthy(v: &serde_json::Value) -> bool {
    v.as_bool()
        .or_else(|| v.as_i64().map(|n| n != 0))
        .or_else(|| {
            v.as_str()
                .and_then(|s| s.parse::<i64>().ok())
                .map(|n| n != 0)
        })
        .unwrap_or(false)
}

fn int(v: &serde_json::Value) -> Option<i64> {
    v.as_i64()
        .or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// Settings equal to `cfg`.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn from_legacy(cfg: &Config) -> Settings {
    let m = &cfg.misc;
    let (keep, archive) = match m.history_retention_option.trim() {
        "number-archive" => (HistoryKeep::Number, true),
        "number-delete" => (HistoryKeep::Number, false),
        "days-archive" => (HistoryKeep::Days, true),
        "days-delete" => (HistoryKeep::Days, false),
        "all-archive" => (HistoryKeep::Failed, true),
        "all-delete" => (HistoryKeep::Failed, false),
        _ => (HistoryKeep::All, false),
    };
    let section = |name: &str| {
        cfg.get_config_json(Some(name), None, false)
            .get(name)
            .cloned()
            .unwrap_or_default()
    };
    let prowl_s = section("prowl");
    let pushover_s = section("pushover");
    let pushbullet_s = section("pushbullet");
    let apprise_s = section("apprise");
    let nscript_s = section("nscript");
    let prios = |s: &serde_json::Value, prefix: &str| -> BTreeMap<NotifyEvent, i8> {
        per_event(s, prefix)
            .into_iter()
            .filter_map(|(e, v)| {
                let p = int(&v)?;
                (p > -3).then(|| (e, i8::try_from(p.clamp(-2, 2)).unwrap_or(0)))
            })
            .collect()
    };
    let flags = |s: &serde_json::Value, prefix: &str| -> Vec<NotifyEvent> {
        per_event(s, prefix)
            .into_iter()
            .filter(|(_, v)| truthy(v))
            .map(|(e, _)| e)
            .collect()
    };
    let urls = |text: &str| -> Vec<String> {
        text.split(|c: char| c == ',' || c.is_whitespace())
            .map(str::trim)
            .filter(|u| !u.is_empty())
            .map(str::to_owned)
            .collect()
    };
    let apprise_enabled = per_event(&apprise_s, "apprise_target");
    let apprise_events: Vec<NotifyEvent> = NotifyEvent::ALL
        .iter()
        .copied()
        .filter(|e| {
            apprise_s
                .get(format!("apprise_target_{}_enable", event_suffix(*e)))
                .is_some_and(truthy)
        })
        .collect();
    let event_urls: BTreeMap<NotifyEvent, Vec<String>> = apprise_enabled
        .into_iter()
        .filter_map(|(e, v)| {
            let list = urls(v.as_str()?);
            (!list.is_empty()).then_some((e, list))
        })
        .collect();

    Settings {
        web: Web {
            host: m.host.clone(),
            port: u(m.port),
            url_base: m.url_base.clone(),
            tls: Tls {
                enabled: m.enable_https,
                port: m.https_port.trim().parse().ok(),
                cert: path(&m.https_cert),
                key: path(&m.https_key),
                chain: path(&m.https_chain),
            },
            api_key: m.api_key.expose().to_owned(),
            nzb_key: m.nzb_key.expose().to_owned(),
            username: m.username.clone(),
            password: m.password.expose().to_owned(),
            external_access: match m.inet_exposure {
                1 => ExternalAccess::Add,
                2 => ExternalAccess::Queue,
                3 => ExternalAccess::Api,
                4 => ExternalAccess::Web,
                5 => ExternalAccess::WebNoLogin,
                _ => ExternalAccess::None,
            },
            local_ranges: m.local_ranges.clone(),
            allowed_hosts: m.host_whitelist.clone(),
            trust_forwarded_for: m.verify_xff_header,
            block_framing: m.x_frame_options,
            api_warnings: m.api_warnings,
        },
        paths: Paths {
            incomplete: path(&m.download_dir),
            complete: path(&m.complete_dir),
            watch: path(&m.dirscan_dir),
            scripts: path(&m.script_dir),
            nzb_backups: path(&m.nzb_backup_dir),
            data: path(&m.admin_dir),
            logs: path(&m.log_dir),
            email_templates: path(&m.email_dir),
            passwords: path(&m.password_file),
            backups: path(&m.backup_dir),
            permissions: m.permissions.clone(),
        },
        downloads: Downloads {
            line_speed_bps: size(&m.bandwidth_max),
            // 0 is SABnzbd's "no limit", like 100.
            speed_limit_percent: match m.bandwidth_perc {
                1..=100 => u8::try_from(m.bandwidth_perc).unwrap_or(100),
                _ => 100,
            },
            min_free_bytes: size(&m.download_free),
            max_job_bytes: size(&m.size_limit),
            propagation_delay_mins: u(m.propagation_delay),
            pre_check: m.pre_check,
            top_only: m.top_only,
            auto_sort: m.auto_sort.clone(),
            max_article_tries: u8::try_from(m.max_art_tries.clamp(2, 255)).unwrap_or(3),
            fail_hopeless: m.fail_hopeless_jobs,
            required_completion_percent: m.req_completion_rate,
            fast_fail: m.fast_fail,
            disconnect_when_idle: m.auto_disconnect,
            keep_paused_on_restart: m.preserve_paused_state,
            verify_https: m.enable_https_verification,
            watch_interval_secs: u(m.dirscan_speed),
            url_tries: u(m.max_url_retries),
            encrypted: if m.pause_on_pwrar == 1 {
                EncryptedAction::Pause
            } else {
                EncryptedAction::Abort
            },
            duplicates: Duplicates {
                nzb: dupe(m.no_dupes),
                smart: dupe(m.no_smart_dupes),
                proper_is_new: m.dupes_propercheck,
            },
            unwanted: Unwanted {
                extensions: m.unwanted_extensions.clone(),
                mode: if m.unwanted_extensions_mode == 1 {
                    UnwantedMode::Allow
                } else {
                    UnwantedMode::Block
                },
                action: match m.action_on_unwanted_extensions {
                    1 => UnwantedAction::Pause,
                    2 => UnwantedAction::Abort,
                    _ => UnwantedAction::Off,
                },
            },
        },
        quota: Quota {
            size_bytes: size(&m.quota_size),
            period: match m.quota_period.trim().to_ascii_lowercase().as_str() {
                "d" => QuotaPeriod::Day,
                "w" => QuotaPeriod::Week,
                _ => QuotaPeriod::Month,
            },
            reset: m.quota_day.clone(),
            resume: m.quota_resume,
        },
        post_processing: PostProcessing {
            unrar: m.enable_unrar,
            sevenzip: m.enable_7zip,
            join_files: m.enable_filejoin,
            join_ts: m.enable_tsjoin,
            recursive_unpack: m.enable_recursive,
            flat_unpack: m.flat_unpack,
            cleanup_extensions: m.cleanup_list.clone(),
            ignore_samples: m.ignore_samples,
            deobfuscate: m.deobfuscate_final_filenames,
            rename_folder: m.folder_rename,
            overwrite_files: m.overwrite_files,
            safe: m.safe_postproc,
            sfv_check: m.sfv_check,
            script_can_fail: m.script_can_fail,
            all_par2: m.enable_all_par,
            par2_cleanup: m.enable_par_cleanup,
            unpacked_par2: m.process_unpacked_par2,
            par2_threads: u(m.par2_threads),
            par2_file_threads: u(m.par2_file_threads),
            quick_check_ignore: m.quick_check_ext_ignore.clone(),
            rename_ignore: m.ext_rename_ignore.clone(),
            marker_file: m.nomedia_marker.clone(),
            nice: m.nice.clone(),
            ionice: m.ionice.clone(),
            replace_spaces: m.replace_spaces,
            replace_dots: m.replace_dots,
            replace_underscores: m.replace_underscores,
            windows_safe_names: m.sanitize_safe,
            season_sorting: cfg.misc.enable_season_sorting,
            max_folder_length: u(m.max_foldername_length),
        },
        history: History {
            keep,
            keep_count: u::<u32>(m.history_retention_number).max(1),
            archive,
        },
        rss: Rss {
            interval_mins: u(m.rss_rate),
            use_filenames: m.rss_filenames,
            odd_titles: m.rss_odd_titles.clone(),
        },
        logging: Logging {
            level: match cfg.logging.log_level {
                ..=-1 => LogLevel::Off,
                0 => LogLevel::Warning,
                1 => LogLevel::Info,
                _ => LogLevel::Debug,
            },
            max_bytes: Size(u(cfg.logging.max_log_size)),
            backups: u(cfg.logging.log_backups),
        },
        email: Email {
            server: m.email_server.clone(),
            from: m.email_from.clone(),
            to: m.email_to.clone(),
            username: m.email_account.clone(),
            password: m.email_pwd.expose().to_owned(),
            on_job: match m.email_endjob {
                1 => EmailOnJob::Always,
                2 => EmailOnJob::Failed,
                _ => EmailOnJob::Never,
            },
            on_rss: m.email_rss,
            on_problems: m.email_full,
            categories: m.email_cats.clone(),
        },
        notifications: Notifications {
            prowl: Prowl {
                enabled: cfg.prowl.prowl_enable,
                api_key: cfg.prowl.prowl_apikey.expose().to_owned(),
                categories: cfg.prowl.prowl_cats.clone(),
                events: prios(&prowl_s, "prowl_prio"),
            },
            pushover: Pushover {
                enabled: cfg.pushover.pushover_enable,
                token: cfg.pushover.pushover_token.expose().to_owned(),
                user_key: cfg.pushover.pushover_userkey.expose().to_owned(),
                device: cfg.pushover.pushover_device.clone(),
                categories: cfg.pushover.pushover_cats.clone(),
                events: prios(&pushover_s, "pushover_prio"),
                emergency_expire_secs: u(cfg.pushover.pushover_emergency_expire),
                emergency_retry_secs: u(cfg.pushover.pushover_emergency_retry),
            },
            pushbullet: Pushbullet {
                enabled: cfg.pushbullet.pushbullet_enable,
                api_key: cfg.pushbullet.pushbullet_apikey.expose().to_owned(),
                device: cfg.pushbullet.pushbullet_device.clone(),
                categories: cfg.pushbullet.pushbullet_cats.clone(),
                events: flags(&pushbullet_s, "pushbullet_prio"),
            },
            webhook: Webhook {
                enabled: cfg.apprise.apprise_enable,
                urls: urls(cfg.apprise.apprise_urls.expose()),
                categories: cfg.apprise.apprise_cats.clone(),
                events: apprise_events,
                event_urls,
            },
            script: NotifyScript {
                enabled: cfg.nscript.nscript_enable,
                script: cfg.nscript.nscript_script.clone(),
                arguments: cfg.nscript.nscript_parameters.clone(),
                categories: cfg.nscript.nscript_cats.clone(),
                events: flags(&nscript_s, "nscript_prio"),
            },
        },
        servers: cfg
            .servers
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    Server {
                        display_name: s.displayname.clone(),
                        host: s.host.clone(),
                        port: u(s.port),
                        tls: s.ssl,
                        tls_verify: match s.ssl_verify {
                            SslVerify::No => TlsVerify::None,
                            SslVerify::Minimal => TlsVerify::Minimal,
                            SslVerify::Medium => TlsVerify::Medium,
                            _ => TlsVerify::Strict,
                        },
                        tls_ciphers: s.ssl_ciphers.clone(),
                        username: s.username.clone(),
                        password: s.password.expose().to_owned(),
                        connections: u(s.connections),
                        priority: u8::try_from(s.priority.clamp(0, 99)).unwrap_or(0),
                        enabled: s.enable,
                        required: s.required,
                        optional: s.optional,
                        timeout_secs: u(s.timeout),
                        pipelining: u8::try_from(s.pipelining_requests.clamp(1, 20)).unwrap_or(1),
                        retention_days: u(s.retention),
                        notes: s.notes.clone(),
                    },
                )
            })
            .collect(),
        categories: cfg
            .categories
            .iter()
            .map(|c| {
                let k = if c.name == "*" {
                    DEFAULT_CATEGORY.to_owned()
                } else {
                    c.name.to_lowercase()
                };
                (
                    k,
                    Category {
                        dir: path(&c.dir),
                        priority: priority(&c.priority),
                        post_processing: pp(&c.pp),
                        script: if c.script == "Default" {
                            String::new()
                        } else {
                            c.script.clone()
                        },
                        aliases: c.newzbin.clone(),
                        order: u(c.order),
                    },
                )
            })
            .collect(),
        feeds: cfg
            .rss
            .iter()
            .map(|f| {
                (
                    f.name.clone(),
                    Feed {
                        urls: f.uri.clone(),
                        enabled: f.enable,
                        category: f.cat.clone(),
                        priority: priority(&f.priority),
                        post_processing: pp(&f.pp),
                        script: f.script.clone(),
                        fetch_duplicates: f.fetch_duplicates,
                        filters: f.filters.iter().map(filter).collect(),
                    },
                )
            })
            .collect(),
        schedules: m
            .schedlines
            .iter()
            .enumerate()
            .filter_map(|(i, line)| Some((schedule_name(i), schedule(line)?)))
            .collect(),
        sorters: cfg
            .sorters
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    Sorter {
                        enabled: s.is_active,
                        pattern: s.sort_string.clone(),
                        categories: s.sort_cats.clone(),
                        media: s
                            .sort_type
                            .iter()
                            .filter_map(|t| match t {
                                SortType::Tv => Some(SortMedia::Tv),
                                SortType::Date => Some(SortMedia::Date),
                                SortType::Movie => Some(SortMedia::Movie),
                                SortType::Unknown => Some(SortMedia::Unknown),
                                _ => None,
                            })
                            .collect(),
                        min_size: s.min_size.clone(),
                        part_label: s.multipart_label.clone(),
                        order: u(s.order),
                    },
                )
            })
            .collect(),
        indexers: cfg
            .indexers
            .iter()
            .map(|i| {
                (
                    i.name.clone(),
                    Indexer {
                        enabled: i.enable,
                        host: i.host.clone(),
                        api_key: i.api_key.expose().to_owned(),
                        api_path: i.api_path.clone(),
                        notes: i.notes.clone(),
                    },
                )
            })
            .collect(),
    }
}

fn filter(f: &RssFilter) -> FeedFilter {
    FeedFilter {
        enabled: f.enabled,
        kind: match f.filter_type {
            FilterType::MustMatch => FilterKind::MustMatch,
            FilterType::Reject => FilterKind::Reject,
            FilterType::Category => FilterKind::Category,
            FilterType::AtMost => FilterKind::AtMost,
            FilterType::AtLeast => FilterKind::AtLeast,
            FilterType::From => FilterKind::From,
            FilterType::FromShow => FilterKind::FromShow,
            _ => FilterKind::Accept,
        },
        value: f.value.clone(),
        category: f.category.clone(),
        priority: priority(&f.priority),
        post_processing: pp(&f.pp),
        script: f.script.clone(),
    }
}

fn l_filter(f: &FeedFilter) -> RssFilter {
    RssFilter {
        enabled: f.enabled,
        filter_type: match f.kind {
            FilterKind::Accept => FilterType::Accept,
            FilterKind::MustMatch => FilterType::MustMatch,
            FilterKind::Reject => FilterType::Reject,
            FilterKind::Category => FilterType::Category,
            FilterKind::AtMost => FilterType::AtMost,
            FilterKind::AtLeast => FilterType::AtLeast,
            FilterKind::From => FilterType::From,
            FilterKind::FromShow => FilterType::FromShow,
        },
        value: f.value.clone(),
        category: f.category.clone(),
        priority: l_priority(f.priority),
        pp: l_pp(f.post_processing),
        script: f.script.clone(),
    }
}

/// The name an imported schedule gets: `schedule_01`, … so they sort in order.
#[must_use]
pub fn schedule_name(i: usize) -> String {
    format!("schedule_{:02}", i + 1)
}

/// A SABnzbd schedule line (`<on> <minute> <hour> <days> <action> [argument]`).
fn schedule(line: &str) -> Option<Schedule> {
    let fields: Vec<&str> = line.split_whitespace().collect();
    let [on, minute, hour, days, action, rest @ ..] = fields.as_slice() else {
        return None;
    };
    let minute: u32 = minute.parse().ok()?;
    let hour: u32 = hour.parse().ok()?;
    let days: Vec<u8> = if days.chars().all(|c| c.is_ascii_digit()) {
        let mut d: Vec<u8> = days
            .chars()
            .filter_map(|c| c.to_digit(10))
            .filter_map(|d| u8::try_from(d).ok())
            .filter(|d| (1..=7).contains(d))
            .collect();
        d.sort_unstable();
        d.dedup();
        if d.len() == 7 { Vec::new() } else { d }
    } else {
        Vec::new()
    };
    Some(Schedule {
        enabled: *on == "1",
        days,
        time: format!("{hour:02}:{minute:02}"),
        action: (*action).to_owned(),
        argument: rest.join(" "),
    })
}

fn schedule_line(s: &Schedule) -> String {
    let (hour, minute) = s
        .time
        .split_once(':')
        .map_or(("0", "0"), |(h, m)| (h.trim(), m.trim()));
    let days = if s.days.is_empty() {
        "1234567".to_owned()
    } else {
        s.days.iter().map(u8::to_string).collect()
    };
    let hour: u32 = hour.parse().unwrap_or(0);
    let minute: u32 = minute.parse().unwrap_or(0);
    let line = format!(
        "{} {minute} {hour} {days} {}",
        u8::from(s.enabled),
        s.action
    );
    if s.argument.is_empty() {
        line
    } else {
        format!("{line} {}", s.argument)
    }
}

/// `cfg` with every setting from `s`; options settings don't cover keep their values.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn to_legacy(s: &Settings, base: &Config) -> Config {
    let mut cfg = base.clone();
    let m = &mut cfg.misc;
    let w = &s.web;
    m.host.clone_from(&w.host);
    m.port = i64::from(w.port);
    m.url_base.clone_from(&w.url_base);
    m.enable_https = w.tls.enabled;
    m.https_port = w.tls.port.map(|p| p.to_string()).unwrap_or_default();
    m.https_cert = PathBuf::from(&w.tls.cert);
    m.https_key = PathBuf::from(&w.tls.key);
    m.https_chain = PathBuf::from(&w.tls.chain);
    m.api_key = Secret::new(w.api_key.clone());
    m.nzb_key = Secret::new(w.nzb_key.clone());
    m.username.clone_from(&w.username);
    m.password = Secret::new(w.password.clone());
    m.inet_exposure = match w.external_access {
        ExternalAccess::None => 0,
        ExternalAccess::Add => 1,
        ExternalAccess::Queue => 2,
        ExternalAccess::Api => 3,
        ExternalAccess::Web => 4,
        ExternalAccess::WebNoLogin => 5,
    };
    m.local_ranges.clone_from(&w.local_ranges);
    m.host_whitelist.clone_from(&w.allowed_hosts);
    m.verify_xff_header = w.trust_forwarded_for;
    m.x_frame_options = w.block_framing;
    m.api_warnings = w.api_warnings;

    let p = &s.paths;
    m.download_dir = PathBuf::from(&p.incomplete);
    m.complete_dir = PathBuf::from(&p.complete);
    m.dirscan_dir = PathBuf::from(&p.watch);
    m.script_dir = PathBuf::from(&p.scripts);
    m.nzb_backup_dir = PathBuf::from(&p.nzb_backups);
    m.admin_dir = PathBuf::from(&p.data);
    m.log_dir = PathBuf::from(&p.logs);
    m.email_dir = PathBuf::from(&p.email_templates);
    m.password_file = PathBuf::from(&p.passwords);
    m.backup_dir = PathBuf::from(&p.backups);
    m.permissions.clone_from(&p.permissions);

    let d = &s.downloads;
    m.bandwidth_max = size_text(d.line_speed_bps);
    m.bandwidth_perc = i64::from(d.speed_limit_percent);
    m.download_free = size_text(d.min_free_bytes);
    m.size_limit = if d.max_job_bytes.0 == 0 {
        "0".to_owned()
    } else {
        d.max_job_bytes.0.to_string()
    };
    m.propagation_delay = i64::from(d.propagation_delay_mins);
    m.pre_check = d.pre_check;
    m.top_only = d.top_only;
    m.auto_sort.clone_from(&d.auto_sort);
    m.max_art_tries = i64::from(d.max_article_tries);
    m.fail_hopeless_jobs = d.fail_hopeless;
    m.req_completion_rate = d.required_completion_percent;
    m.fast_fail = d.fast_fail;
    m.auto_disconnect = d.disconnect_when_idle;
    m.preserve_paused_state = d.keep_paused_on_restart;
    m.enable_https_verification = d.verify_https;
    m.dirscan_speed = i64::from(d.watch_interval_secs);
    m.max_url_retries = i64::from(d.url_tries);
    m.pause_on_pwrar = match d.encrypted {
        EncryptedAction::Pause => 1,
        EncryptedAction::Abort => 2,
    };
    m.no_dupes = l_dupe(d.duplicates.nzb);
    m.no_smart_dupes = l_dupe(d.duplicates.smart);
    m.dupes_propercheck = d.duplicates.proper_is_new;
    m.unwanted_extensions.clone_from(&d.unwanted.extensions);
    m.unwanted_extensions_mode = match d.unwanted.mode {
        UnwantedMode::Block => 0,
        UnwantedMode::Allow => 1,
    };
    m.action_on_unwanted_extensions = match d.unwanted.action {
        UnwantedAction::Off => 0,
        UnwantedAction::Pause => 1,
        UnwantedAction::Abort => 2,
    };

    m.quota_size = size_text(s.quota.size_bytes);
    m.quota_period = match s.quota.period {
        QuotaPeriod::Day => "d",
        QuotaPeriod::Week => "w",
        QuotaPeriod::Month => "m",
    }
    .to_owned();
    m.quota_day.clone_from(&s.quota.reset);
    m.quota_resume = s.quota.resume;

    let pp_ = &s.post_processing;
    m.enable_unrar = pp_.unrar;
    m.enable_7zip = pp_.sevenzip;
    m.enable_filejoin = pp_.join_files;
    m.enable_tsjoin = pp_.join_ts;
    m.enable_recursive = pp_.recursive_unpack;
    m.flat_unpack = pp_.flat_unpack;
    m.cleanup_list.clone_from(&pp_.cleanup_extensions);
    m.ignore_samples = pp_.ignore_samples;
    m.deobfuscate_final_filenames = pp_.deobfuscate;
    m.folder_rename = pp_.rename_folder;
    m.overwrite_files = pp_.overwrite_files;
    m.safe_postproc = pp_.safe;
    m.sfv_check = pp_.sfv_check;
    m.script_can_fail = pp_.script_can_fail;
    m.enable_all_par = pp_.all_par2;
    m.enable_par_cleanup = pp_.par2_cleanup;
    m.process_unpacked_par2 = pp_.unpacked_par2;
    m.par2_threads = i64::from(pp_.par2_threads);
    m.par2_file_threads = i64::from(pp_.par2_file_threads);
    m.quick_check_ext_ignore.clone_from(&pp_.quick_check_ignore);
    m.ext_rename_ignore.clone_from(&pp_.rename_ignore);
    m.nomedia_marker.clone_from(&pp_.marker_file);
    m.nice.clone_from(&pp_.nice);
    m.ionice.clone_from(&pp_.ionice);
    m.replace_spaces = pp_.replace_spaces;
    m.replace_dots = pp_.replace_dots;
    m.replace_underscores = pp_.replace_underscores;
    m.sanitize_safe = pp_.windows_safe_names;
    m.enable_season_sorting = pp_.season_sorting;
    m.max_foldername_length = i64::from(pp_.max_folder_length);

    let suffix = if s.history.archive {
        "archive"
    } else {
        "delete"
    };
    m.history_retention_option = match s.history.keep {
        HistoryKeep::All => "all".to_owned(),
        HistoryKeep::Number => format!("number-{suffix}"),
        HistoryKeep::Days => format!("days-{suffix}"),
        HistoryKeep::Failed => format!("all-{suffix}"),
    };
    m.history_retention_number = i64::from(s.history.keep_count);

    m.rss_rate = i64::from(s.rss.interval_mins);
    m.rss_filenames = s.rss.use_filenames;
    m.rss_odd_titles.clone_from(&s.rss.odd_titles);

    let e = &s.email;
    m.email_server.clone_from(&e.server);
    m.email_from.clone_from(&e.from);
    m.email_to.clone_from(&e.to);
    m.email_account.clone_from(&e.username);
    m.email_pwd = Secret::new(e.password.clone());
    m.email_endjob = match e.on_job {
        EmailOnJob::Never => 0,
        EmailOnJob::Always => 1,
        EmailOnJob::Failed => 2,
    };
    m.email_rss = e.on_rss;
    m.email_full = e.on_problems;
    m.email_cats.clone_from(&e.categories);

    m.schedlines = s.schedules.values().map(schedule_line).collect();

    cfg.logging.log_level = match s.logging.level {
        LogLevel::Off => -1,
        LogLevel::Warning => 0,
        LogLevel::Info => 1,
        LogLevel::Debug => 2,
    };
    cfg.logging.max_log_size = i64::try_from(s.logging.max_bytes.0).unwrap_or(i64::MAX);
    cfg.logging.log_backups = i64::from(s.logging.backups);

    set_notifications(&mut cfg, &s.notifications);

    // Named servers are listed by priority, then name.
    let mut servers: Vec<(&String, &Server)> = s.servers.iter().collect();
    servers.sort_by_key(|(name, v)| (v.priority, (*name).clone()));
    cfg.servers = servers
        .into_iter()
        .map(|(name, v)| {
            let mut c = crate::ServerConfig {
                name: name.clone(),
                ..crate::ServerConfig::default()
            };
            c.displayname.clone_from(&v.display_name);
            c.host.clone_from(&v.host);
            c.port = i64::from(v.port);
            c.ssl = v.tls;
            c.ssl_verify = match v.tls_verify {
                TlsVerify::None => SslVerify::No,
                TlsVerify::Minimal => SslVerify::Minimal,
                TlsVerify::Medium => SslVerify::Medium,
                TlsVerify::Strict => SslVerify::Strict,
            };
            c.ssl_ciphers.clone_from(&v.tls_ciphers);
            c.username.clone_from(&v.username);
            c.password = Secret::new(v.password.clone());
            c.connections = i64::from(v.connections);
            c.priority = i64::from(v.priority);
            c.enable = v.enabled;
            c.required = v.required;
            c.optional = v.optional;
            c.timeout = i64::from(v.timeout_secs);
            c.pipelining_requests = i64::from(v.pipelining);
            c.retention = i64::from(v.retention_days);
            c.notes.clone_from(&v.notes);
            c
        })
        .collect();
    let mut categories: Vec<(&String, &Category)> = s.categories.iter().collect();
    categories.sort_by_key(|(name, v)| (v.order, (*name).clone()));
    cfg.categories = categories
        .into_iter()
        .map(|(name, v)| {
            let mut c = crate::Category {
                name: if name == DEFAULT_CATEGORY {
                    "*".to_owned()
                } else {
                    name.clone()
                },
                ..crate::Category::default()
            };
            c.dir = PathBuf::from(&v.dir);
            c.priority = l_priority(v.priority);
            c.pp = l_pp(v.post_processing);
            c.script = if v.script.is_empty() {
                "Default".to_owned()
            } else {
                v.script.clone()
            };
            c.newzbin.clone_from(&v.aliases);
            c.order = i64::from(v.order);
            c
        })
        .collect();
    cfg.rss = s
        .feeds
        .iter()
        .map(|(name, v)| {
            let mut f = crate::RssFeed {
                name: name.clone(),
                ..crate::RssFeed::default()
            };
            f.uri.clone_from(&v.urls);
            f.enable = v.enabled;
            f.cat.clone_from(&v.category);
            f.priority = l_priority(v.priority);
            f.pp = l_pp(v.post_processing);
            f.script.clone_from(&v.script);
            f.fetch_duplicates = v.fetch_duplicates;
            f.filters = v.filters.iter().map(l_filter).collect();
            f
        })
        .collect();
    let mut sorters: Vec<(&String, &Sorter)> = s.sorters.iter().collect();
    sorters.sort_by_key(|(name, v)| (v.order, (*name).clone()));
    cfg.sorters = sorters
        .into_iter()
        .map(|(name, v)| {
            let mut o = crate::Sorter {
                name: name.clone(),
                ..crate::Sorter::default()
            };
            o.is_active = v.enabled;
            o.sort_string.clone_from(&v.pattern);
            o.sort_cats.clone_from(&v.categories);
            o.sort_type = v
                .media
                .iter()
                .map(|t| match t {
                    SortMedia::Tv => SortType::Tv,
                    SortMedia::Date => SortType::Date,
                    SortMedia::Movie => SortType::Movie,
                    SortMedia::Unknown => SortType::Unknown,
                })
                .collect();
            o.min_size.clone_from(&v.min_size);
            o.multipart_label.clone_from(&v.part_label);
            o.order = i64::from(v.order);
            o
        })
        .collect();
    cfg.indexers = s
        .indexers
        .iter()
        .map(|(name, v)| {
            let mut i = crate::Indexer {
                name: name.clone(),
                ..crate::Indexer::default()
            };
            i.enable = v.enabled;
            i.host.clone_from(&v.host);
            i.api_key = Secret::new(v.api_key.clone());
            i.api_path.clone_from(&v.api_path);
            i.notes.clone_from(&v.notes);
            i
        })
        .collect();
    cfg
}

/// Writes notification settings into the per-event SABnzbd options, through their JSON form.
fn set_notifications(cfg: &mut Config, n: &Notifications) {
    let p = &mut cfg.prowl;
    p.prowl_enable = n.prowl.enabled;
    p.prowl_apikey = Secret::new(n.prowl.api_key.clone());
    p.prowl_cats.clone_from(&n.prowl.categories);
    let o = &mut cfg.pushover;
    o.pushover_enable = n.pushover.enabled;
    o.pushover_token = Secret::new(n.pushover.token.clone());
    o.pushover_userkey = Secret::new(n.pushover.user_key.clone());
    o.pushover_device.clone_from(&n.pushover.device);
    o.pushover_cats.clone_from(&n.pushover.categories);
    o.pushover_emergency_expire = i64::from(n.pushover.emergency_expire_secs);
    o.pushover_emergency_retry = i64::from(n.pushover.emergency_retry_secs);
    let b = &mut cfg.pushbullet;
    b.pushbullet_enable = n.pushbullet.enabled;
    b.pushbullet_apikey = Secret::new(n.pushbullet.api_key.clone());
    b.pushbullet_device.clone_from(&n.pushbullet.device);
    b.pushbullet_cats.clone_from(&n.pushbullet.categories);
    let a = &mut cfg.apprise;
    a.apprise_enable = n.webhook.enabled;
    a.apprise_urls = Secret::new(n.webhook.urls.join(","));
    a.apprise_cats.clone_from(&n.webhook.categories);
    let s = &mut cfg.nscript;
    s.nscript_enable = n.script.enabled;
    s.nscript_script.clone_from(&n.script.script);
    s.nscript_parameters.clone_from(&n.script.arguments);
    s.nscript_cats.clone_from(&n.script.categories);

    let flag = |on: bool| if on { "1" } else { "0" }.to_owned();
    for e in NotifyEvent::ALL {
        let x = event_suffix(e);
        let prio =
            |m: &BTreeMap<NotifyEvent, i8>| m.get(&e).map_or(-3, |p| i64::from(*p)).to_string();
        let sets = [
            ("prowl", format!("prowl_prio_{x}"), prio(&n.prowl.events)),
            (
                "pushover",
                format!("pushover_prio_{x}"),
                prio(&n.pushover.events),
            ),
            (
                "pushbullet",
                format!("pushbullet_prio_{x}"),
                flag(n.pushbullet.events.contains(&e)),
            ),
            (
                "nscript",
                format!("nscript_prio_{x}"),
                flag(n.script.events.contains(&e)),
            ),
            (
                "apprise",
                format!("apprise_target_{x}_enable"),
                flag(n.webhook.events.contains(&e)),
            ),
            (
                "apprise",
                format!("apprise_target_{x}"),
                n.webhook
                    .event_urls
                    .get(&e)
                    .map(|u| u.join(","))
                    .unwrap_or_default(),
            ),
        ];
        for (section, key, value) in sets {
            // Every key exists in the schema; a failure would be a bug in this table.
            let _ = cfg.set_option(section, &key, &value);
        }
    }
}

/// A feed filter with SABnzbd's defaults.
pub(super) fn default_filter() -> FeedFilter {
    filter(&RssFilter::default())
}
