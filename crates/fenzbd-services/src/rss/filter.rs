//! RSS filter rules and category/option resolution.
//!
//! A faithful port of sabnzbd's `FeedRule.matches` and `FeedConfig.evaluate` (including the
//! quirks that are observable in which jobs get downloaded and with what options):
//!
//! * rules run in order, disabled ones are skipped, the first rule that returns a verdict
//!   (`Some(true)` accept / `Some(false)` reject) ends evaluation;
//! * patterns are wildcards (`*`, `?`) unless they start with `re:`; both are lower-cased
//!   first (so `re:\D` means `\d`, as in sabnzbd) and searched case-insensitively with
//!   `fancy-regex` (look-around and back-references work; a pattern that fails to compile
//!   logs a warning and the rule never matches, like sabnzbd).

use std::sync::LazyLock;

use chrono::{DateTime, Duration, Months, Utc};
use fenzbd_config::units::from_units;
use fenzbd_config::{Config, FilterType, PostProc, Priority as CfgPriority, RssFeed, RssFilter};
use regex::{Regex, RegexBuilder};

/// What a rule looks at.
#[derive(Debug, Clone, Copy)]
pub struct Facts<'a> {
    /// Release title.
    pub title: &'a str,
    /// Indexer category.
    pub category: Option<&'a str>,
    /// Size in bytes (0 = unknown).
    pub size: u64,
    /// Season (0 = unknown).
    pub season: i64,
    /// Episode (0 = unknown).
    pub episode: i64,
    /// Posting time, unix seconds.
    pub age: Option<i64>,
}

/// Result of running a feed's rules over one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evaluation {
    /// A rule accepted the entry.
    pub matched: bool,
    /// Index of the deciding rule (0 when none decided).
    pub rule_index: usize,
    /// Season, possibly derived from the title.
    pub season: i64,
    /// Episode, possibly derived from the title.
    pub episode: i64,
    /// Resolved user category (`None` = default).
    pub cat: Option<String>,
    /// Resolved post-processing level 0..=3.
    pub pp: Option<u8>,
    /// Resolved script.
    pub script: Option<String>,
    /// Resolved priority (`None` = default).
    pub priority: Option<i8>,
}

fn norm_str(v: &str) -> Option<String> {
    let t = v.trim();
    (!t.is_empty() && !matches!(t.to_lowercase().as_str(), "*" | "default")).then(|| t.to_owned())
}

fn norm_priority(p: CfgPriority) -> Option<i8> {
    match p.as_i64() {
        -100 => None,
        n => i8::try_from(n).ok(),
    }
}

fn norm_pp(p: &PostProc) -> Option<u8> {
    p.as_str()
        .trim()
        .parse::<u8>()
        .ok()
        .filter(|n| (0..=3).contains(n))
}

/// Lowercased wildcard to regex source (`misc.wildcard_to_re`).
fn wildcard_to_re(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str(r"\\"),
            '^' => out.push_str(r"\^"),
            '$' => out.push_str(r"\$"),
            '.' => out.push_str(r"\."),
            '[' => out.push_str(r"\["),
            ']' => out.push_str(r"\]"),
            '(' => out.push_str(r"\("),
            ')' => out.push_str(r"\)"),
            '+' => out.push_str(r"\+"),
            '?' => out.push('.'),
            '|' => out.push_str(r"\|"),
            '{' => out.push_str(r"\{"),
            '}' => out.push_str(r"\}"),
            '*' => out.push_str(".*"),
            c => out.push(c),
        }
    }
    out
}

/// Compile a filter pattern (`misc.convert_filter`). `None` when it does not compile.
pub fn convert_filter(text: &str) -> Option<fancy_regex::Regex> {
    let text = text.trim().to_lowercase();
    let src = match text.strip_prefix("re:") {
        Some(rest) => rest.trim().to_owned(),
        None => wildcard_to_re(&text),
    };
    match fancy_regex::Regex::new(&format!("(?i){src}")) {
        Ok(r) => Some(r),
        Err(e) => {
            tracing::warn!("Could not compile RSS filter regex {text:?}: {e}");
            None
        }
    }
}

static RE_SP: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    RegexBuilder::new(r"s*(\d+)[ex](\d+)")
        .case_insensitive(true)
        .build()
        .expect("static regex")
});
static RE_AGE: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    RegexBuilder::new(r"^\s*(<=|>=|=<|=>|[<>])?\s*(\d+)\s*(mo|[ywdhms])?\s*$")
        .case_insensitive(true)
        .build()
        .expect("static regex")
});
static RE_GUESS: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"(?i)(?:^|[^a-z0-9])s(\d{1,3})[ ._-]?e(\d{1,4})|(?:^|[^0-9])(\d{1,2})x(\d{2,3})(?:[^0-9]|$)")
        .expect("static regex")
});

/// Best-effort season/episode from a release name (sabnzbd asks its sorting analyser; this
/// covers `S01E02` and `1x02`, the forms RSS `F`/`S` filters care about).
pub fn guess_season_episode(title: &str) -> (i64, i64) {
    RE_GUESS
        .captures(title)
        .and_then(|c| {
            let (s, e) = c.get(1).zip(c.get(2)).or_else(|| c.get(3).zip(c.get(4)))?;
            Some((s.as_str().parse().ok()?, e.as_str().parse().ok()?))
        })
        .unwrap_or((0, 0))
}

/// One compiled filter line.
#[derive(Debug, Clone)]
pub struct Rule {
    kind: FilterType,
    value: String,
    regex: Option<fancy_regex::Regex>,
    category: Option<String>,
    priority: Option<i8>,
    pp: Option<u8>,
    script: Option<String>,
    enabled: bool,
}

impl Rule {
    /// Compile a configured filter.
    pub fn new(f: &RssFilter) -> Self {
        let numeric = matches!(
            f.filter_type,
            FilterType::AtMost
                | FilterType::AtLeast
                | FilterType::From
                | FilterType::FromShow
                | FilterType::Age
        );
        Rule {
            kind: f.filter_type.clone(),
            value: f.value.clone(),
            regex: (!numeric).then(|| convert_filter(&f.value)).flatten(),
            category: norm_str(&f.category),
            priority: norm_priority(f.priority),
            pp: norm_pp(&f.pp),
            script: norm_str(&f.script),
            enabled: f.enabled,
        }
    }

    /// The filter type.
    pub fn kind(&self) -> &FilterType {
        &self.kind
    }

    /// `Some(true)` accept, `Some(false)` reject, `None` rule does not decide.
    pub fn matches(&self, f: &Facts<'_>, now: i64) -> Option<bool> {
        match &self.kind {
            FilterType::Category => {
                if let Some(cat) = f.category.filter(|c| !c.is_empty()) {
                    let found = self
                        .regex
                        .as_ref()
                        .is_some_and(|r| r.is_match(cat).unwrap_or(false));
                    if !found {
                        return Some(false);
                    }
                }
            }
            FilterType::AtMost if f.size > 0 => {
                if from_units(&self.value) < size_f64(f.size) {
                    return Some(false);
                }
            }
            FilterType::AtLeast if f.size > 0 => {
                if from_units(&self.value) > size_f64(f.size) {
                    return Some(false);
                }
            }
            FilterType::Age => {
                if let Some(age) = f.age
                    && !age_matches(age, &self.value, now)
                {
                    return Some(false);
                }
            }
            FilterType::From if !episode_matches(f.season, f.episode, &self.value, None) => {
                return Some(false);
            }
            FilterType::FromShow
                if episode_matches(f.season, f.episode, &self.value, Some(f.title)) =>
            {
                return Some(true);
            }
            _ => {}
        }

        let found = self
            .regex
            .as_ref()
            .is_some_and(|r| r.is_match(f.title).unwrap_or(false));
        match self.kind {
            FilterType::MustMatch if !found => Some(false),
            FilterType::Accept if found => Some(true),
            FilterType::Reject if found => Some(false),
            _ => None,
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn size_f64(v: u64) -> f64 {
    v as f64
}

/// Does `age` satisfy the age bound `expr` (`>3d`, `<=12h`, `1y`, `6mo`)? Unparseable
/// expressions pass.
pub fn age_matches(age: i64, expr: &str, now: i64) -> bool {
    let Some(m) = RE_AGE.captures(expr) else {
        return true;
    };
    let comparator = m.get(1).map_or("<", |c| c.as_str());
    let Ok(amount) = m[2].parse::<u32>() else {
        return true;
    };
    let unit = m
        .get(3)
        .map_or_else(|| "d".to_owned(), |u| u.as_str().to_lowercase());
    let now_dt: DateTime<Utc> = DateTime::from_timestamp(now, 0).unwrap_or_default();
    let amount_i = i64::from(amount);
    let cutoff = match unit.as_str() {
        "y" => amount
            .checked_mul(12)
            .and_then(|m| now_dt.checked_sub_months(Months::new(m))),
        "mo" => now_dt.checked_sub_months(Months::new(amount)),
        "w" => now_dt.checked_sub_signed(Duration::weeks(amount_i)),
        "h" => now_dt.checked_sub_signed(Duration::hours(amount_i)),
        "m" => now_dt.checked_sub_signed(Duration::minutes(amount_i)),
        "s" => now_dt.checked_sub_signed(Duration::seconds(amount_i)),
        _ => now_dt.checked_sub_signed(Duration::days(amount_i)),
    };
    let Some(cutoff) = cutoff else {
        return true;
    };
    match comparator {
        ">" | ">=" | "=>" => age <= cutoff.timestamp(),
        _ => age >= cutoff.timestamp(),
    }
}

/// `F`/`S` filters: is `season`/`episode` at or beyond the `SxxEyy` in `expr`? With a `title`
/// the show name (the text before `SxxEyy`) must also match.
pub fn episode_matches(season: i64, episode: i64, expr: &str, title: Option<&str>) -> bool {
    let Some(m) = RE_SP.captures(expr) else {
        return true;
    };
    let (Ok(req_season), Ok(req_episode)) = (m[1].parse::<i64>(), m[2].parse::<i64>()) else {
        return true;
    };
    if season > req_season || (season == req_season && episode >= req_episode) {
        let Some(title) = title else {
            return true;
        };
        let start = m.get(0).map_or(0, |g| g.start());
        let show = expr[..start]
            .replace(['.', '_'], " ")
            .trim()
            .replace(' ', "[._ ]+");
        RegexBuilder::new(&show)
            .case_insensitive(true)
            .build()
            .is_ok_and(|r| r.is_match(title))
    } else {
        false
    }
}

#[derive(Debug, Clone)]
struct Cat {
    name: String,
    tags: Vec<String>,
    pp: Option<u8>,
    script: String,
    priority: i64,
}

/// Snapshot of the category table, for `cat_convert` and `cat_to_opts`.
#[derive(Debug, Clone)]
pub struct CategoryTable {
    cats: Vec<Cat>,
    star: Cat,
}

impl CategoryTable {
    /// Build from the configuration (ordered like sabnzbd's category list, `*` first).
    pub fn from_config(cfg: &Config) -> Self {
        let conv = |c: &fenzbd_config::Category| Cat {
            name: c.name.clone(),
            tags: c.newzbin.clone(),
            pp: norm_pp(&c.pp),
            script: c.script.clone(),
            priority: c.priority.as_i64(),
        };
        let star = conv(cfg.category(fenzbd_config::Category::DEFAULT_NAME));
        let cats = cfg
            .categories_sorted()
            .into_iter()
            .filter(|c| c.name != fenzbd_config::Category::DEFAULT_NAME)
            .map(conv)
            .collect();
        Self { cats, star }
    }

    /// Is `name` a configured category other than `*`?
    pub fn contains(&self, name: &str) -> bool {
        self.find(name).is_some()
    }

    fn find(&self, name: &str) -> Option<&Cat> {
        self.cats.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Map an indexer category to a user category (`misc.cat_convert`): newznab tags
    /// (wildcards, whole-string), then exact name, then prefix.
    pub fn convert(&self, indexer: &str) -> Option<String> {
        if indexer.trim().is_empty() || indexer.eq_ignore_ascii_case("none") {
            return None;
        }
        let lower = indexer.to_lowercase();
        for c in &self.cats {
            for tag in &c.tags {
                let pat = format!("^{}$", wildcard_to_re(tag));
                if RegexBuilder::new(&pat)
                    .case_insensitive(true)
                    .build()
                    .is_ok_and(|r| r.is_match(indexer))
                {
                    return Some(c.name.clone());
                }
            }
        }
        if let Some(c) = self.cats.iter().find(|c| c.name.to_lowercase() == lower) {
            return Some(c.name.clone());
        }
        self.cats
            .iter()
            .find(|c| lower.starts_with(&c.name.to_lowercase()))
            .map(|c| c.name.clone())
    }

    /// Options a category supplies (`misc.cat_to_opts`): `(category or "*", pp, script,
    /// priority)`; unknown categories resolve to `*`.
    fn to_opts(&self, cat: &str) -> (String, Option<u8>, String, i64) {
        let lower = cat.trim().to_lowercase();
        let my = if matches!(lower.as_str(), "" | "none" | "default") {
            None
        } else {
            self.find(&lower)
        };
        let name = my.map_or_else(|| "*".to_owned(), |c| c.name.clone());
        let c = my.unwrap_or(&self.star);
        let pp = c.pp.or(self.star.pp);
        let script = if matches!(c.script.to_lowercase().as_str(), "" | "default") {
            self.star.script.clone()
        } else {
            c.script.clone()
        };
        let priority = if c.priority == -100 {
            self.star.priority
        } else {
            c.priority
        };
        (name, pp, script, priority)
    }
}

/// A feed's rules and defaults, ready to evaluate entries.
#[derive(Debug, Clone)]
pub struct FeedFilter {
    rules: Vec<Rule>,
    default_cat: Option<String>,
    default_pp: Option<u8>,
    default_script: Option<String>,
    default_priority: Option<i8>,
    cats: CategoryTable,
    /// Do not reject downloads that duplicate existing jobs.
    pub fetch_duplicates: bool,
}

impl FeedFilter {
    /// Compile a configured feed against the current categories.
    pub fn from_config(feed: &RssFeed, cfg: &Config) -> Self {
        let cats = CategoryTable::from_config(cfg);
        let default_cat = norm_str(&feed.cat).filter(|c| cats.contains(c));
        Self {
            rules: feed.filters.iter().map(Rule::new).collect(),
            default_cat,
            default_pp: norm_pp(&feed.pp),
            default_script: norm_str(&feed.script),
            default_priority: norm_priority(feed.priority),
            cats,
            fetch_duplicates: feed.fetch_duplicates,
        }
    }

    fn has_type(&self, types: &[FilterType]) -> bool {
        self.rules.iter().any(|r| types.contains(&r.kind))
    }

    /// Run the rules. `now` is the current unix time (for age rules).
    pub fn evaluate(&self, f: &Facts<'_>, now: i64) -> Evaluation {
        let entry_cat = f.category.filter(|c| !c.trim().is_empty());
        let (mut season, mut episode) = (f.season, f.episode);
        if self.has_type(&[FilterType::From, FilterType::FromShow]) && (season == 0 || episode == 0)
        {
            (season, episode) = guess_season_episode(f.title);
        }
        let facts = Facts {
            season,
            episode,
            ..*f
        };

        let mut matched = false;
        let mut last: Option<(usize, &Rule)> = None;
        for (idx, rule) in self.rules.iter().enumerate() {
            if !rule.enabled {
                continue;
            }
            if let Some(outcome) = rule.matches(&facts, now) {
                last = Some((idx, rule));
                matched = outcome;
                break;
            }
        }
        let rule_cat = last.and_then(|(_, r)| r.category.clone());

        let effective: Option<String> = if !matched && self.default_cat.is_some() {
            self.default_cat.clone()
        } else if matched && rule_cat.is_some() {
            rule_cat.clone()
        } else if let (Some(ec), None) = (entry_cat, &self.default_cat) {
            self.cats.convert(ec)
        } else {
            self.default_cat.clone()
        };

        let (resolved_cat, cat_pp, cat_script, cat_prio) = match &effective {
            Some(ec) => {
                let (name, pp, script, prio) = self.cats.to_opts(ec);
                (
                    norm_str(&name),
                    pp,
                    norm_str(&script),
                    i8::try_from(prio).ok().filter(|p| *p != -100),
                )
            }
            None => (None, None, None, None),
        };

        let rule_has_category = rule_cat.is_some();
        let no_category = !(rule_has_category || entry_cat.is_some());

        let pp = match last {
            Some((_, r)) if r.pp.is_some() => r.pp,
            _ if no_category => cat_pp,
            _ => self.default_pp,
        };
        let script = match last {
            Some((_, r)) if r.script.is_some() => r.script.clone(),
            _ if no_category => cat_script,
            _ => self.default_script.clone(),
        };
        // Quirk kept from sabnzbd: once any rule decided, the category priority is not used.
        let priority = match last {
            Some((_, r)) if r.priority.is_some() => r.priority,
            None if entry_cat.is_none() => cat_prio,
            _ => self.default_priority,
        };

        Evaluation {
            matched,
            rule_index: last.map_or(0, |(i, _)| i),
            season,
            episode,
            cat: resolved_cat,
            pp,
            script,
            priority,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fenzbd_config::{Category, PostProc};

    const NOW: i64 = 1_796_000_000; // 2026-11-30
    const OLD: i64 = 1_747_765_261; // 20 May 2025

    fn f(kind: &str, value: &str) -> RssFilter {
        RssFilter {
            filter_type: FilterType::parse(kind),
            value: value.to_owned(),
            ..RssFilter::default()
        }
    }

    fn facts(title: &str) -> Facts<'_> {
        Facts {
            title,
            category: None,
            size: 1000,
            season: 0,
            episode: 0,
            age: Some(OLD),
        }
    }

    #[test]
    fn wildcard_and_regex() {
        let m = |pat: &str, title: &str| {
            Rule::new(&f("A", pat)).matches(&facts(title), NOW) == Some(true)
        };
        assert!(m("*", "anything"));
        assert!(m("show*720p", "My.Show.S01E01.720p.x264"));
        assert!(m("S?ow", "the show"));
        assert!(!m("a.b", "axb"), "dot is literal in wildcards");
        assert!(m("a.b", "a.b"));
        assert!(m("(x)", "a (x) b"));
        assert!(m("re:^my\\.show\\.s\\d+", "My.Show.S01E01"));
        assert!(m("re:  foo|bar  ", "xbarx"));
        assert!(!m("re:(unclosed", "x"), "bad regex never matches");
        assert!(m("re:x(?=y)", "xy"), "look-around works (fancy-regex)");
        assert!(!m("re:x(?=y)", "xz"));
        assert!(m("re:(a)\\1", "aa"), "back-references work");
    }

    #[test]
    fn rule_types() {
        let t = "Title";
        let rule = |k: &str, v: &str| Rule::new(&f(k, v));
        assert_eq!(rule("R", "tit*").matches(&facts(t), NOW), Some(false));
        assert_eq!(rule("R", "xyz").matches(&facts(t), NOW), None);
        assert_eq!(rule("M", "xyz").matches(&facts(t), NOW), Some(false));
        assert_eq!(rule("M", "tit*").matches(&facts(t), NOW), None);
        assert_eq!(rule("A", "xyz").matches(&facts(t), NOW), None);

        // sizes
        assert_eq!(rule(">", "500").matches(&facts(t), NOW), None);
        assert_eq!(rule(">", "2K").matches(&facts(t), NOW), Some(false));
        assert_eq!(rule("<", "500").matches(&facts(t), NOW), Some(false));
        assert_eq!(rule("<", "1K").matches(&facts(t), NOW), None);
        let mut nosize = facts(t);
        nosize.size = 0;
        assert_eq!(
            rule(">", "2K").matches(&nosize, NOW),
            None,
            "unknown size passes"
        );
        assert_eq!(rule("<", "1").matches(&nosize, NOW), None);

        // category
        let mut with_cat = facts(t);
        with_cat.category = Some("TV > HD");
        assert_eq!(rule("C", "tv*").matches(&with_cat, NOW), None);
        assert_eq!(rule("C", "movies*").matches(&with_cat, NOW), Some(false));
        assert_eq!(
            rule("C", "movies*").matches(&facts(t), NOW),
            None,
            "no category -> rule does not apply"
        );
    }

    #[test]
    fn from_and_from_show() {
        let rule = |k: &str, v: &str| Rule::new(&f(k, v));
        let mut e = facts("My Show S05E02");
        e.season = 5;
        e.episode = 2;
        assert_eq!(rule("F", "S03E08").matches(&e, NOW), None);
        e.season = 1;
        assert_eq!(rule("F", "S03E08").matches(&e, NOW), Some(false));
        assert_eq!(rule("F", "").matches(&e, NOW), None, "unparsable passes");
        assert_eq!(rule("F", "garbage").matches(&e, NOW), None);

        let mut e = facts("My.Show.S05E02.720p");
        e.season = 5;
        e.episode = 2;
        assert_eq!(rule("S", "my show s03e08").matches(&e, NOW), Some(true));
        assert_eq!(rule("S", "My.Show.S06E01").matches(&e, NOW), None);
        assert_eq!(rule("S", "other show S01E01").matches(&e, NOW), None);
        assert_eq!(rule("S", "my_show S05E02").matches(&e, NOW), Some(true));
    }

    #[test]
    fn age_comparators() {
        let recent = NOW - 2 * 86_400;
        let old = NOW - 66 * 86_400;
        for v in [">30d", ">=30d", "=>30d", ">30", ">=30", "=>30"] {
            assert!(age_matches(old, v, NOW), "{v} old");
            assert!(!age_matches(recent, v, NOW), "{v} recent");
        }
        for v in ["<30d", "<=30d", "=<30d", "30d", "<30", "<=30", "=<30", "30"] {
            assert!(age_matches(recent, v, NOW), "{v} recent");
            assert!(!age_matches(old, v, NOW), "{v} old");
        }
        // units
        assert!(age_matches(NOW - 13 * 3600, ">12h", NOW));
        assert!(!age_matches(NOW - 11 * 3600, ">12h", NOW));
        assert!(
            age_matches(OLD, ">1y", NOW),
            "20 May 2025 is over a year before Nov 2026"
        );
        assert!(!age_matches(NOW - 300 * 86_400, ">1y", NOW));
        assert!(age_matches(NOW - 400 * 86_400, ">1y", NOW));
    }

    #[test]
    fn age_units_calendar() {
        // Calendar units: from 2025-03-01T00:00:00Z, one month back is 2025-02-01 (28 days)
        // and one year back is 2024-03-01 (a leap year: 365 days).
        let now = 1_740_787_200;
        assert!(age_matches(1_738_368_000, ">1mo", now));
        assert!(!age_matches(1_738_368_001, ">1mo", now));
        assert!(age_matches(1_709_251_200, ">1y", now));
        assert!(!age_matches(1_709_251_201, ">1y", now));
        assert!(age_matches(NOW - 40 * 86_400, ">1mo", NOW));
        assert!(!age_matches(NOW - 20 * 86_400, ">1mo", NOW));
        assert!(age_matches(NOW - 15 * 86_400, ">2w", NOW));
        assert!(age_matches(NOW - 90, ">1m", NOW));
        assert!(age_matches(NOW - 30, ">20s", NOW));
        // unparseable ignored
        assert!(age_matches(NOW, "soon", NOW));
        assert!(age_matches(NOW, "", NOW));
    }

    #[test]
    fn age_rule_without_age_does_not_apply() {
        let mut e = facts("T");
        e.age = None;
        assert_eq!(Rule::new(&f("G", ">10d")).matches(&e, NOW), None);
    }

    #[test]
    fn guess() {
        assert_eq!(guess_season_episode("Show.S04E03.720p"), (4, 3));
        assert_eq!(guess_season_episode("Show s1e12"), (1, 12));
        assert_eq!(guess_season_episode("Show 3x07 HDTV"), (3, 7));
        assert_eq!(guess_season_episode("Movie.2018.1080p"), (0, 0));
    }

    fn config() -> Config {
        let mut cfg = Config::default();
        let tv = Category {
            name: "tv".into(),
            newzbin: vec!["TV > *".into(), "tv.groups.x".into()],
            pp: PostProc::Unpack,
            script: "tv.sh".into(),
            priority: CfgPriority::High,
            order: 1,
            ..Category::default()
        };
        let movies = Category {
            name: "movies".into(),
            newzbin: vec!["Movies > *".into()],
            order: 2,
            ..Category::default()
        };
        let evaluator = Category {
            name: "evaluator".into(),
            pp: PostProc::Delete,
            script: "evaluator.py".into(),
            priority: CfgPriority::Force,
            order: 3,
            ..Category::default()
        };
        cfg.categories.extend([tv, movies, evaluator]);
        cfg
    }

    fn feed(cat: &str, pp: &str, script: &str, prio: i64, filters: Vec<RssFilter>) -> RssFeed {
        RssFeed {
            cat: cat.into(),
            pp: PostProc::parse(pp),
            script: script.into(),
            priority: CfgPriority::from_i64(prio),
            filters,
            ..RssFeed::default()
        }
    }

    fn filt(cat: &str, pp: &str, script: &str, kind: &str, val: &str, prio: i64) -> RssFilter {
        RssFilter {
            category: cat.into(),
            pp: PostProc::parse(pp),
            script: script.into(),
            filter_type: FilterType::parse(kind),
            value: val.into(),
            priority: CfgPriority::from_i64(prio),
            enabled: true,
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    fn eval(
        feed: RssFeed,
        title: &str,
        category: Option<&str>,
        size: u64,
        se: (i64, i64),
    ) -> Evaluation {
        let cfg = config();
        let ff = FeedFilter::from_config(&feed, &cfg);
        ff.evaluate(
            &Facts {
                title,
                category,
                size,
                season: se.0,
                episode: se.1,
                age: Some(OLD),
            },
            NOW,
        )
    }

    // The matrix below is ported from sabnzbd tests/test_rss.py::test_feedconfig_evaluator.

    #[test]
    fn evaluator_default_accept() {
        let e = eval(
            feed("", "", "", -100, vec![RssFilter::default()]),
            "Title",
            None,
            1000,
            (0, 0),
        );
        assert!(e.matched);
        assert_eq!((e.rule_index, e.season, e.episode), (0, 0, 0));
    }

    #[test]
    fn evaluator_size_rule_falls_through() {
        let filters = vec![
            filt("", "", "", ">", "500", -100),
            filt("", "", "", "A", "*", -100),
        ];
        let e = eval(feed("", "", "", -100, filters), "Title", None, 1000, (0, 0));
        assert_eq!(e.rule_index, 1);
        assert!(e.matched);
    }

    #[test]
    fn evaluator_age_rules() {
        let run = |v: &str| {
            let filters = vec![
                filt("", "", "", "G", v, -100),
                filt("", "", "", "A", "*", -100),
            ];
            eval(feed("", "", "", -100, filters), "Title", None, 1000, (0, 0))
        };
        for v in [">30d", ">12h", ">=1y"] {
            let e = run(v);
            assert!(e.matched, "{v}");
            assert_eq!(e.rule_index, 1, "{v}");
        }
        for v in ["<1y", "<=30d", "<30d", "30d"] {
            let e = run(v);
            assert!(!e.matched, "{v}");
            assert_eq!(e.rule_index, 0, "{v}");
        }
        let filters = vec![
            filt("", "", "", "G", ">30d", -100),
            filt("", "", "", "G", "<36500d", -100),
            filt("", "", "", "A", "*", -100),
        ];
        let e = eval(feed("", "", "", -100, filters), "Title", None, 1000, (0, 0));
        assert_eq!((e.matched, e.rule_index), (true, 2));
    }

    #[test]
    fn evaluator_from_rule_derives_season_episode_from_title() {
        let filters = vec![
            filt("", "", "", "F", "S03E08", -100),
            filt("", "", "", "A", "*", -100),
        ];
        let e = eval(
            feed("", "", "", -100, filters.clone()),
            "Title S05E02",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(
            (e.matched, e.rule_index, e.season, e.episode),
            (true, 1, 5, 2)
        );
        let e = eval(
            feed("", "", "", -100, filters),
            "Title S01E02",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(
            (e.matched, e.rule_index, e.season, e.episode),
            (false, 0, 1, 2)
        );
    }

    #[test]
    fn evaluator_priority_resolution() {
        let low = -1;
        let e = eval(
            feed("", "", "", low, vec![filt("", "", "", "A", "*", -100)]),
            "Title",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.priority, Some(-1), "feed default priority");
        let e = eval(
            feed("", "", "", low, vec![filt("", "", "", "A", "*", 1)]),
            "Title",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.priority, Some(1), "rule priority wins");
        let e = eval(
            feed("", "", "", -2, vec![filt("", "", "", "A", "*", -100)]),
            "Title",
            Some("TV > HD"),
            1000,
            (0, 0),
        );
        assert_eq!((e.cat.as_deref(), e.priority), (Some("tv"), Some(-2)));
    }

    #[test]
    fn evaluator_pp_resolution() {
        // feed pp=1 and no category anywhere: the category-derived pp (none) replaces it
        let e = eval(
            feed("", "1", "", -100, vec![RssFilter::default()]),
            "Title",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.pp, None);
        // a rule pp overrides
        let e = eval(
            feed("", "1", "", -100, vec![filt("", "3", "", "A", "*", -100)]),
            "Title",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.pp, Some(3));
    }

    #[test]
    fn evaluator_category_overrides() {
        // feed default category tv, rule category evaluator, rule has no pp/script
        let e = eval(
            feed(
                "tv",
                "1",
                "",
                -100,
                vec![filt("evaluator", "", "", "A", "*", -100)],
            ),
            "Title",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.cat.as_deref(), Some("evaluator"));
        assert_eq!(e.pp, Some(1), "rule has a category: feed default pp stays");
        assert_eq!(e.script, None);
        assert_eq!(e.priority, None);
        // with rule overrides
        let e = eval(
            feed(
                "tv",
                "1",
                "",
                -100,
                vec![filt("evaluator", "2", "override.py", "A", "*", -100)],
            ),
            "Title",
            None,
            1000,
            (0, 0),
        );
        assert_eq!((e.pp, e.script.as_deref()), (Some(2), Some("override.py")));
    }

    #[test]
    fn evaluator_indexer_category_conversion() {
        let e = eval(
            feed("", "", "", -2, vec![filt("", "", "", "A", "*", -100)]),
            "Title",
            Some("TV > HD"),
            1000,
            (0, 0),
        );
        assert_eq!(e.cat.as_deref(), Some("tv"));
        assert_eq!(e.priority, Some(-2));
        // F rule with empty value passes; explicit season/episode are kept
        let e = eval(
            feed("", "", "", -2, vec![filt("", "", "", "F", "", -100)]),
            "Title",
            Some("TV > HD"),
            1000,
            (3, 5),
        );
        assert_eq!((e.rule_index, e.season, e.episode), (0, 3, 5));
        assert_eq!(e.cat.as_deref(), Some("tv"));
    }

    #[test]
    fn category_conversion_rules() {
        let cfg = config();
        let t = CategoryTable::from_config(&cfg);
        assert_eq!(t.convert("TV > HD").as_deref(), Some("tv"));
        assert_eq!(t.convert("tv.groups.x").as_deref(), Some("tv"));
        assert_eq!(
            t.convert("MOVIES").as_deref(),
            Some("movies"),
            "exact name, any case"
        );
        assert_eq!(t.convert("movies-hd").as_deref(), Some("movies"), "prefix");
        assert_eq!(t.convert("Books"), None);
        assert_eq!(t.convert(""), None);
    }

    #[test]
    fn unknown_default_category_is_dropped() {
        let cfg = config();
        let ff = FeedFilter::from_config(&feed("nonexistent", "", "", -100, vec![]), &cfg);
        assert!(ff.default_cat.is_none());
        let ff = FeedFilter::from_config(&feed("tv", "", "", -100, vec![]), &cfg);
        assert_eq!(ff.default_cat.as_deref(), Some("tv"));
    }

    #[test]
    fn disabled_rules_are_skipped_and_nothing_decided_is_unmatched() {
        let mut off = filt("", "", "", "A", "*", -100);
        off.enabled = false;
        let e = eval(
            feed("", "", "", -100, vec![off]),
            "Title",
            None,
            1000,
            (0, 0),
        );
        assert!(!e.matched);
        assert_eq!(e.rule_index, 0);
    }
}
