//! The engine's own configuration.
//!
//! [`EngineConfig`] is a plain struct holding only what the engine needs. The `fenzbd` binary
//! maps `fenzbd-config`'s typed `Config` onto it and pushes changes with
//! [`EngineHandle::set_config`](crate::EngineHandle::set_config); the engine applies them live.

use std::path::PathBuf;
use std::time::Duration;

use fenzbd_core::{PostProcessing, Priority};
use fenzbd_nzb::FsRules;

/// What to do with a duplicate job (`no_dupes` / `no_smart_dupes`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DupeAction {
    /// `0`: no duplicate check.
    #[default]
    Off,
    /// `1`: discard the new job.
    Discard,
    /// `2`: add it paused.
    Pause,
    /// `3`: send it straight to history as failed.
    FailToHistory,
    /// `4`: only add a label.
    Tag,
}

impl DupeAction {
    /// Maps sabnzbd's numeric option; unknown values mean [`Self::Off`].
    pub fn from_level(v: i64) -> Self {
        match v {
            1 => Self::Discard,
            2 => Self::Pause,
            3 => Self::FailToHistory,
            4 => Self::Tag,
            _ => Self::Off,
        }
    }
}

/// What to do when an NZB contains a file with an unwanted extension
/// (`action_on_unwanted_extensions`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UnwantedAction {
    /// `0`: nothing.
    #[default]
    Off,
    /// `1`: pause the job.
    Pause,
    /// `2`: abort it (to history as failed).
    Abort,
}

impl UnwantedAction {
    /// Maps sabnzbd's numeric option; unknown values mean [`Self::Off`].
    pub fn from_level(v: i64) -> Self {
        match v {
            1 => Self::Pause,
            2 => Self::Abort,
            _ => Self::Off,
        }
    }
}

/// A user category (`[categories]` section).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Category {
    /// Name; `*` is the default category.
    pub name: String,
    /// Post-processing level; `None` = use the default category's.
    pub pp: Option<PostProcessing>,
    /// Script; `None` (or `Default`) = use the default category's.
    pub script: Option<String>,
    /// Priority; [`Priority::Default`] = use the default category's.
    pub priority: Priority,
    /// Output sub-directory (used by post-processing; carried for completeness).
    pub dir: String,
    /// Indexer category / newsgroup patterns (`newzbin`), with `*`/`?` wildcards.
    pub newzbin: Vec<String>,
}

impl Category {
    /// A category with only a name set (everything else inherited from `*`).
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            pp: None,
            script: None,
            priority: Priority::Default,
            dir: String::new(),
            newzbin: Vec::new(),
        }
    }

    /// The built-in default category `*` (pp 3, no script, Normal priority).
    pub fn default_category() -> Self {
        Self {
            name: "*".to_owned(),
            pp: Some(PostProcessing::Delete),
            script: None,
            priority: Priority::Normal,
            dir: String::new(),
            newzbin: Vec::new(),
        }
    }
}

/// How often the download quota resets (`quota_period`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuotaPeriod {
    /// Daily.
    Day,
    /// Weekly.
    Week,
    /// Monthly (default).
    #[default]
    Month,
}

/// Download quota settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuotaConfig {
    /// Bytes allowed per period.
    pub size: u64,
    /// Reset period.
    pub period: QuotaPeriod,
    /// Day of the reset: weekday 1..=7 (Mon..Sun) for weekly, day of month 1..=31 for monthly.
    pub day: u32,
    /// Hour of the reset (local time).
    pub hour: u32,
    /// Minute of the reset.
    pub minute: u32,
    /// Resume downloading automatically after a reset.
    pub resume: bool,
}

/// Sort field for [`EngineHandle::sort`](crate::EngineHandle::sort) and `auto_sort`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortField {
    /// Job name (case-insensitive).
    Name,
    /// Total size.
    Size,
    /// Average article age (oldest first for "ascending").
    AvgAge,
    /// Fraction remaining.
    Remaining,
    /// Bytes remaining.
    RemainingBytes,
}

impl SortField {
    /// Parses the API/config spelling (`name`, `size`/`bytes`, `avg_age`, `remaining`,
    /// `remaining_bytes`), case-insensitively.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            "name" => Self::Name,
            "size" | "bytes" => Self::Size,
            "avg_age" => Self::AvgAge,
            "remaining" => Self::Remaining,
            "remaining_bytes" => Self::RemainingBytes,
            _ => return None,
        })
    }
}

/// Sort direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortDirection {
    /// Ascending (default).
    #[default]
    Asc,
    /// Descending.
    Desc,
}

impl SortDirection {
    /// `desc` (case-insensitive) is descending, anything else ascending.
    pub fn parse(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("desc") {
            Self::Desc
        } else {
            Self::Asc
        }
    }
}

/// Everything the engine needs from the configuration.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Incomplete (download) directory; job work dirs are created here.
    pub incomplete_dir: PathBuf,
    /// Complete directory (only used for free-space accounting; post-processing moves).
    pub complete_dir: PathBuf,
    /// Admin directory (for the database and global state; informational here).
    pub admin_dir: PathBuf,
    /// Categories, including the default `*` (added automatically if absent).
    pub categories: Vec<Category>,
    /// Name/MD5 duplicate detection.
    pub no_dupes: DupeAction,
    /// Smart (series/movie key) duplicate detection.
    pub no_smart_dupes: DupeAction,
    /// Jobs are held back until `avg_age + propagation_delay` (0 = off).
    pub propagation_delay: Duration,
    /// Jobs larger than this are added paused at Low priority (0 = off).
    pub size_limit: u64,
    /// Unwanted file extensions (lowercase, without dot).
    pub unwanted_extensions: Vec<String>,
    /// Action for unwanted extensions.
    pub action_on_unwanted: UnwantedAction,
    /// `pause_on_pwrar` (1 = pause encrypted jobs, else abort). Encryption is detected by
    /// post-processing in fenzbd; kept here so the binary can pass it through.
    pub pause_on_pwrar: u8,
    /// Abort jobs that can no longer be completed.
    pub fail_hopeless: bool,
    /// Required completion rate in percent (100..=200, default 100.2).
    pub req_completion_rate: f64,
    /// Abort early when most first articles are missing.
    pub fast_fail: bool,
    /// Connection failures tolerated per article before it counts as tried on that server.
    pub max_art_tries: u8,
    /// Only download the first job of the queue.
    pub top_only: bool,
    /// Re-sort the queue after each add.
    pub auto_sort: Option<(SortField, SortDirection)>,
    /// Check availability (STAT) before downloading.
    pub pre_check: bool,
    /// Download all par2 files up front.
    pub enable_all_par: bool,
    /// Delete par2 files after successful repair (affects par2 postponing).
    pub enable_par_cleanup: bool,
    /// Pause when free space in the incomplete dir drops below this (0 = off).
    pub download_free: u64,
    /// Replace spaces in job names with underscores.
    pub replace_spaces: bool,
    /// Replace dots in job names with spaces.
    pub replace_dots: bool,
    /// Replace underscores in job names with spaces.
    pub replace_underscores: bool,
    /// File/folder name sanitising rules.
    pub fs_rules: FsRules,
    /// Download quota.
    pub quota: Option<QuotaConfig>,
    /// Disconnect from servers when paused or idle.
    pub autodisconnect: bool,
    /// Remember the paused state across restarts.
    pub preserve_paused_state: bool,
    /// Start paused.
    pub start_paused: bool,
    /// Maximum line speed (bytes/s), the base for percentage speed limits (0 = unknown).
    pub bandwidth_max: u64,
    /// Default speed limit percentage of `bandwidth_max` (`bandwidth_perc`, 0/100 = none).
    pub bandwidth_perc: u8,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            incomplete_dir: PathBuf::from("Downloads/incomplete"),
            complete_dir: PathBuf::from("Downloads/complete"),
            admin_dir: PathBuf::from("admin"),
            categories: vec![Category::default_category()],
            no_dupes: DupeAction::Off,
            no_smart_dupes: DupeAction::Off,
            propagation_delay: Duration::ZERO,
            size_limit: 0,
            unwanted_extensions: Vec::new(),
            action_on_unwanted: UnwantedAction::Off,
            pause_on_pwrar: 1,
            fail_hopeless: true,
            req_completion_rate: 100.2,
            fast_fail: true,
            max_art_tries: 3,
            top_only: false,
            auto_sort: None,
            pre_check: false,
            enable_all_par: false,
            enable_par_cleanup: true,
            download_free: 0,
            replace_spaces: false,
            replace_dots: false,
            replace_underscores: false,
            fs_rules: FsRules::default(),
            quota: None,
            autodisconnect: true,
            preserve_paused_state: false,
            start_paused: false,
            bandwidth_max: 0,
            bandwidth_perc: 100,
        }
    }
}

impl EngineConfig {
    /// The default category `*` (synthesised if the list lacks one).
    pub fn default_category(&self) -> Category {
        self.categories
            .iter()
            .find(|c| c.name == "*")
            .cloned()
            .unwrap_or_else(Category::default_category)
    }

    /// A category by name (case-insensitive).
    pub fn category(&self, name: &str) -> Option<&Category> {
        self.categories
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Whether par2 volume files should be postponed (fetched only on demand).
    pub(crate) fn postpone_par2_volumes(&self, pp: PostProcessing) -> bool {
        pp.repair() && !(self.enable_all_par && !self.enable_par_cleanup)
    }

    /// `max_art_tries` with sabnzbd's minimum of 2.
    pub(crate) fn max_art_tries(&self) -> u8 {
        self.max_art_tries.max(2)
    }
}

/// Category, pp, script and priority after resolving defaults (sabnzbd `cat_to_opts`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ResolvedOpts {
    pub category: String,
    pub pp: PostProcessing,
    pub script: Option<String>,
    pub priority: Priority,
}

/// sabnzbd's `cat_to_opts`: unknown / empty / `none` / `default` categories become `*`;
/// explicit pp/script/priority win over the category's, which win over `*`'s.
pub(crate) fn cat_to_opts(
    config: &EngineConfig,
    cat: Option<&str>,
    pp: Option<PostProcessing>,
    script: Option<&str>,
    priority: Priority,
) -> ResolvedOpts {
    let def = config.default_category();
    let cat_name = match cat.map(str::trim) {
        None => "*",
        Some(c)
            if c.is_empty()
                || c.eq_ignore_ascii_case("none")
                || c.eq_ignore_ascii_case("default") =>
        {
            "*"
        }
        Some(c) => c,
    };
    let my = config
        .category(cat_name)
        .cloned()
        .unwrap_or_else(|| def.clone());
    let category = if my.name == "*" {
        "*".to_owned()
    } else {
        my.name.clone()
    };
    let pp = pp.or(my.pp).or(def.pp).unwrap_or_default();
    let is_default_script =
        |s: &str| s.trim().is_empty() || s.trim().eq_ignore_ascii_case("default");
    let script = match script.filter(|s| !is_default_script(s)) {
        Some(s) => Some(s.to_owned()),
        None => match my.script.as_deref().filter(|s| !is_default_script(s)) {
            Some(s) => Some(s.to_owned()),
            None => def.script.clone().filter(|s| !is_default_script(s)),
        },
    };
    let script = script.filter(|s| !s.eq_ignore_ascii_case("none"));
    let priority = if priority == Priority::Default {
        if my.priority == Priority::Default {
            if def.priority == Priority::Default {
                Priority::Normal
            } else {
                def.priority
            }
        } else {
            my.priority
        }
    } else {
        priority
    };
    ResolvedOpts {
        category,
        pp,
        script,
        priority,
    }
}

/// sabnzbd's `cat_convert`: map an indexer category or newsgroup to a user category.
/// Patterns first (whole-string wildcard match, case-insensitive), then an exact name match,
/// then a user category the value starts with.
pub(crate) fn cat_convert(config: &EngineConfig, value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return None;
    }
    let user = || config.categories.iter().filter(|c| c.name != "*");
    for c in user() {
        if c.newzbin
            .iter()
            .any(|p| crate::naming::wildcard_match(p, value))
        {
            return Some(c.name.clone());
        }
    }
    if let Some(c) = user().find(|c| c.name.eq_ignore_ascii_case(value)) {
        return Some(c.name.clone());
    }
    let lower = value.to_lowercase();
    user()
        .find(|c| lower.starts_with(&c.name.to_lowercase()))
        .map(|c| c.name.clone())
}

/// The first of the category's and the default category's priority that is neither Paused
/// nor Force, else Normal (sabnzbd `set_stateless_priority`).
pub(crate) fn stateless_priority(config: &EngineConfig, category: &str) -> Priority {
    let ok = |p: Priority| !matches!(p, Priority::Paused | Priority::Force | Priority::Default);
    config
        .category(category)
        .map(|c| c.priority)
        .filter(|p| ok(*p))
        .or_else(|| Some(config.default_category().priority).filter(|p| ok(*p)))
        .unwrap_or(Priority::Normal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config() -> EngineConfig {
        let mut tv = Category::new("tv");
        tv.priority = Priority::High;
        tv.script = Some("tv.py".into());
        tv.newzbin = vec!["alt.binaries.tv*".into(), "TV > HD".into()];
        let mut movies = Category::new("movies");
        movies.pp = Some(PostProcessing::Unpack);
        movies.priority = Priority::Paused;
        EngineConfig {
            categories: vec![Category::default_category(), tv, movies],
            ..EngineConfig::default()
        }
    }

    #[test]
    fn cat_to_opts_resolution() {
        let c = config();
        let r = cat_to_opts(&c, Some("TV"), None, None, Priority::Default);
        assert_eq!(r.category, "tv");
        assert_eq!(r.pp, PostProcessing::Delete);
        assert_eq!(r.script.as_deref(), Some("tv.py"));
        assert_eq!(r.priority, Priority::High);

        let r = cat_to_opts(
            &c,
            Some("unknown"),
            Some(PostProcessing::Nothing),
            Some("Default"),
            Priority::Low,
        );
        assert_eq!(r.category, "*");
        assert_eq!(r.pp, PostProcessing::Nothing);
        assert_eq!(r.script, None);
        assert_eq!(r.priority, Priority::Low);

        let r = cat_to_opts(&c, Some("none"), None, Some("x.sh"), Priority::Default);
        assert_eq!(
            (r.category.as_str(), r.script.as_deref()),
            ("*", Some("x.sh"))
        );
        assert_eq!(r.priority, Priority::Normal);
    }

    #[test]
    fn cat_convert_rules() {
        let c = config();
        assert_eq!(cat_convert(&c, "alt.binaries.tv.hd").as_deref(), Some("tv"));
        assert_eq!(cat_convert(&c, "tv > hd").as_deref(), Some("tv"));
        assert_eq!(cat_convert(&c, "Movies").as_deref(), Some("movies"));
        assert_eq!(cat_convert(&c, "movies > 4k").as_deref(), Some("movies"));
        assert_eq!(cat_convert(&c, "books"), None);
        assert_eq!(cat_convert(&c, ""), None);
    }

    #[test]
    fn stateless() {
        let c = config();
        assert_eq!(stateless_priority(&c, "movies"), Priority::Normal);
        assert_eq!(stateless_priority(&c, "tv"), Priority::High);
    }

    #[test]
    fn postpone_rule() {
        let mut c = EngineConfig::default();
        assert!(c.postpone_par2_volumes(PostProcessing::Delete));
        assert!(!c.postpone_par2_volumes(PostProcessing::Nothing));
        c.enable_all_par = true;
        assert!(c.postpone_par2_volumes(PostProcessing::Repair));
        c.enable_par_cleanup = false;
        assert!(!c.postpone_par2_volumes(PostProcessing::Repair));
    }
}
