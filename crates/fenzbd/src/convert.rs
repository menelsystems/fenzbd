//! Mapping of the typed `sabnzbd.ini` [`Config`] onto the settings structs of the engine,
//! downloader and post-processor.

use std::sync::Arc;
use std::time::Duration;

use fenzbd_config::units::from_units;
use fenzbd_config::{Config, PathRoots, PostProc, ServerConfig, SslVerify};
use fenzbd_core::work::{ServerSpec, TlsVerify};
use fenzbd_core::{PostProcessing, Priority, Secret, ServerIdx};
use fenzbd_engine::{
    Category, DupeAction, DuplicateKeyFn, EngineConfig, QuotaConfig, QuotaPeriod, SortDirection,
    SortField, UnwantedAction,
};
use fenzbd_sorting::{FsRules, MediaKind};

fn bytes(text: &str) -> u64 {
    let v = from_units(text);
    if v.is_finite() && v > 0.0 {
        v as u64
    } else {
        0
    }
}

/// Core priority from the config's.
#[must_use]
pub fn priority(p: fenzbd_config::Priority) -> Priority {
    i8::try_from(p.as_i64())
        .ok()
        .and_then(Priority::from_i8)
        .unwrap_or(Priority::Default)
}

/// Core pp level from the config's (`Inherit` → `None`).
#[must_use]
pub fn pp(p: &PostProc) -> Option<PostProcessing> {
    match p {
        PostProc::Inherit => None,
        PostProc::None => Some(PostProcessing::Nothing),
        PostProc::Repair => Some(PostProcessing::Repair),
        PostProc::Unpack => Some(PostProcessing::Unpack),
        PostProc::Delete => Some(PostProcessing::Delete),
        PostProc::Other(s) => s.trim().parse::<i64>().ok().map(PostProcessing::from_level),
        _ => None,
    }
}

fn categories(cfg: &Config) -> Vec<Category> {
    cfg.categories
        .iter()
        .map(|c| Category {
            name: c.name.clone(),
            pp: pp(&c.pp),
            script: Some(c.script.clone()).filter(|s| !s.trim().is_empty()),
            priority: priority(c.priority),
            dir: c.dir_without_star().to_string_lossy().into_owned(),
            newzbin: c.newzbin.clone(),
        })
        .collect()
}

fn quota(cfg: &Config) -> Option<QuotaConfig> {
    let m = &cfg.misc;
    let size = bytes(&m.quota_size);
    if size == 0 {
        return None;
    }
    let period = match m.quota_period.trim().to_ascii_lowercase().as_str() {
        "d" => QuotaPeriod::Day,
        "w" => QuotaPeriod::Week,
        _ => QuotaPeriod::Month,
    };
    let txt = m.quota_day.trim().to_ascii_lowercase();
    let day: u32 = txt
        .split(|c: char| !c.is_ascii_digit())
        .next()
        .and_then(|d| d.parse().ok())
        .unwrap_or(1);
    let (hour, minute) = txt
        .rsplit_once(':')
        .and_then(|(h, mm)| {
            let h: u32 = h
                .rsplit(|c: char| !c.is_ascii_digit())
                .next()?
                .parse()
                .ok()?;
            Some((h, mm.trim().parse().ok()?))
        })
        .unwrap_or((0, 0));
    let day = match period {
        QuotaPeriod::Week => day.clamp(1, 7),
        QuotaPeriod::Month => day.clamp(1, 31),
        QuotaPeriod::Day => day,
    };
    Some(QuotaConfig {
        size,
        period,
        day,
        hour,
        minute,
        resume: m.quota_resume,
    })
}

fn auto_sort(s: &str) -> Option<(SortField, SortDirection)> {
    let mut it = s.split_whitespace();
    let field = SortField::parse(it.next()?)?;
    Some((field, SortDirection::parse(it.next().unwrap_or("asc"))))
}

/// The engine's settings.
#[must_use]
pub fn engine_config(cfg: &Config, roots: &PathRoots, start_paused: bool) -> EngineConfig {
    let m = &cfg.misc;
    let paths = cfg.resolved_paths(roots);
    let bandwidth_perc = u8::try_from(m.bandwidth_perc.clamp(0, 100)).unwrap_or(100);
    EngineConfig {
        incomplete_dir: paths.download_dir,
        complete_dir: paths.complete_dir,
        admin_dir: paths.admin_dir,
        categories: categories(cfg),
        no_dupes: DupeAction::from_level(m.no_dupes),
        no_smart_dupes: DupeAction::from_level(m.no_smart_dupes),
        propagation_delay: Duration::from_secs(
            u64::try_from(m.propagation_delay).unwrap_or(0) * 60,
        ),
        size_limit: bytes(&m.size_limit),
        unwanted_extensions: m
            .unwanted_extensions
            .iter()
            .map(|e| e.trim().trim_start_matches('.').to_lowercase())
            .filter(|e| !e.is_empty())
            .collect(),
        action_on_unwanted: UnwantedAction::from_level(m.action_on_unwanted_extensions),
        pause_on_pwrar: u8::try_from(m.pause_on_pwrar).unwrap_or(1),
        fail_hopeless: m.fail_hopeless_jobs,
        req_completion_rate: m.req_completion_rate,
        fast_fail: m.fast_fail,
        max_art_tries: u8::try_from(m.max_art_tries.clamp(2, 255)).unwrap_or(3),
        top_only: m.top_only,
        auto_sort: auto_sort(&m.auto_sort),
        pre_check: m.pre_check,
        enable_all_par: m.enable_all_par,
        enable_par_cleanup: m.enable_par_cleanup,
        download_free: bytes(&m.download_free),
        replace_spaces: m.replace_spaces,
        replace_dots: m.replace_dots,
        replace_underscores: m.replace_underscores,
        fs_rules: fs_rules(cfg),
        quota: quota(cfg),
        autodisconnect: m.auto_disconnect,
        preserve_paused_state: m.preserve_paused_state,
        start_paused,
        bandwidth_max: bytes(&m.bandwidth_max),
        bandwidth_perc: if bandwidth_perc == 0 {
            100
        } else {
            bandwidth_perc
        },
    }
}

fn fs_rules(cfg: &Config) -> FsRules {
    FsRules {
        windows_safe: cfg!(windows) || cfg.misc.sanitize_safe,
        max_folder_len: usize::try_from(cfg.misc.max_foldername_length).unwrap_or(246),
        ..FsRules::default()
    }
}

/// One server's downloader view; `i` is its position in the config.
#[must_use]
pub fn server_spec(i: usize, s: &ServerConfig) -> ServerSpec {
    ServerSpec {
        idx: ServerIdx(u16::try_from(i).unwrap_or(u16::MAX)),
        name: s.name.clone(),
        display_name: s.display_name().to_owned(),
        host: s.host.clone(),
        port: u16::try_from(s.port).unwrap_or(119),
        tls: s.ssl,
        tls_verify: match s.ssl_verify {
            SslVerify::No => TlsVerify::None,
            SslVerify::Minimal => TlsVerify::Minimal,
            SslVerify::Medium => TlsVerify::Medium,
            _ => TlsVerify::Strict,
        },
        username: Some(s.username.clone())
            .filter(|u| !u.is_empty())
            .map(Secret::new),
        password: Some(s.password.expose().to_owned())
            .filter(|p| !p.is_empty())
            .map(Secret::new),
        connections: u16::try_from(s.connections).unwrap_or(1),
        priority: u8::try_from(s.priority.clamp(0, 99)).unwrap_or(0),
        timeout: Duration::from_secs(u64::try_from(s.timeout).unwrap_or(60)),
        pipelining: u8::try_from(s.pipelining_requests.clamp(1, 20)).unwrap_or(1),
        retention: (s.retention > 0)
            .then(|| Duration::from_secs(u64::try_from(s.retention).unwrap_or(0) * 86_400)),
        ssl_ciphers: Some(s.ssl_ciphers.clone()).filter(|c| !c.is_empty()),
        required: s.required,
        optional: s.optional,
        bind_ip: None,
    }
}

/// The server table (enabled servers with a host and at least one connection keep their
/// position-based index so statistics stay stable across edits of other servers).
#[must_use]
pub fn server_specs(cfg: &Config) -> Vec<ServerSpec> {
    cfg.servers
        .iter()
        .enumerate()
        .filter(|(_, s)| s.enable && !s.host.trim().is_empty() && s.connections > 0)
        .map(|(i, s)| server_spec(i, s))
        .collect()
}

/// sabnzbd's smart-duplicate key (`NzbObject.set_duplicate_key`): `title[/season/episode]`
/// for TV, `title/year/month/day` for dated shows, `title` for movies, lowercased.
#[must_use]
pub fn duplicate_key_fn(propercheck: bool) -> DuplicateKeyFn {
    Arc::new(move |name: &str| duplicate_key(name, propercheck))
}

fn duplicate_key(name: &str, propercheck: bool) -> Option<String> {
    let g = fenzbd_sorting::guess_release(name).ok()?;
    let title = g.title.clone().unwrap_or_default();
    let mut items = vec![title];
    match g.kind {
        MediaKind::Episode => {
            if let Some(d) = g.date.as_ref().filter(|_| g.seasons.is_empty()) {
                items.push(d.year.to_string());
                items.push(d.month.to_string());
                items.push(d.day.to_string());
            } else {
                items.push(g.seasons.first().map(u32::to_string).unwrap_or_default());
                items.push(g.episodes.first().map(u32::to_string).unwrap_or_default());
            }
        }
        MediaKind::Movie => {}
        MediaKind::Unknown => return None,
    }
    if propercheck && g.other.iter().any(|o| o.eq_ignore_ascii_case("proper")) {
        items.push("proper".to_owned());
    }
    Some(items.join("/").to_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dupe_keys() {
        assert_eq!(
            duplicate_key("Show.Name.S01E02.720p.WEB.x264-GRP", false).as_deref(),
            Some("show name/1/2")
        );
        assert_eq!(duplicate_key("random_garbage_123", false), None);
    }

    #[test]
    fn maps_defaults() {
        let cfg = Config::default();
        let roots = PathRoots::for_ini(std::path::Path::new("/x/sabnzbd.ini"));
        let e = engine_config(&cfg, &roots, false);
        assert!(e.incomplete_dir.ends_with("Downloads/incomplete"));
        assert!(e.categories.iter().any(|c| c.name == "*"));
        assert!(e.quota.is_none());
        assert!(server_specs(&cfg).is_empty());
    }

    #[test]
    fn quota_parsing() {
        let mut cfg = Config::default();
        cfg.misc.quota_size = "10G".into();
        cfg.misc.quota_period = "w".into();
        cfg.misc.quota_day = "3 14:30".into();
        let q = quota(&cfg).unwrap();
        assert_eq!(q.size, 10 * 1024 * 1024 * 1024);
        assert_eq!((q.day, q.hour, q.minute), (3, 14, 30));
    }
}
