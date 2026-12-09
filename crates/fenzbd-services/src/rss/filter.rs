//! RSS filter rules and category/option resolution.
//!
//! Behaviour (see `docs/spec/ancillary.md` §2.3):
//!
//! * rules run in order, disabled ones are skipped, and the first rule that reaches a
//!   verdict (accept or reject) ends evaluation; an entry no rule accepts is not matched;
//! * text patterns are wildcards (`*`, `?`) unless they start with `re:`. The whole
//!   pattern is lower-cased before compiling (so in a `re:` pattern `\D` means `\d`) and
//!   searched case-insensitively with `fancy-regex`, so look-around and back-references
//!   work. A pattern that does not compile logs a warning and never matches;
//! * the job's category, post-processing, script and priority come from the deciding
//!   rule, the feed defaults and the category table, in the order described on
//!   [`FeedFilter::evaluate`].

use chrono::{DateTime, Duration, Months, Utc};
use fenzbd_config::units::from_units;
use fenzbd_config::{Config, FilterType, PostProc, Priority as CfgPriority, RssFeed, RssFilter};
use regex::RegexBuilder;
use std::sync::LazyLock;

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

/// A configured text value, or `None` when blank or one of the "use the default" spellings.
fn explicit(v: &str) -> Option<String> {
    let t = v.trim();
    let is_default = t.is_empty() || t == "*" || t.eq_ignore_ascii_case("default");
    (!is_default).then(|| t.to_owned())
}

/// A configured priority, or `None` for "default" (-100).
fn explicit_priority(p: CfgPriority) -> Option<i8> {
    Some(p.as_i64())
        .filter(|&n| n != -100)
        .and_then(|n| i8::try_from(n).ok())
}

/// A configured post-processing level 0..=3, or `None`.
fn explicit_pp(p: &PostProc) -> Option<u8> {
    p.as_str().trim().parse::<u8>().ok().filter(|n| *n <= 3)
}

/// Regex source for a wildcard pattern: `*` is any run, `?` any one character, everything
/// else is literal.
fn wildcard_source(pattern: &str) -> String {
    let mut src = String::with_capacity(pattern.len() * 2);
    for piece in pattern.split_inclusive(['*', '?']) {
        let (text, wild) = match piece.chars().last() {
            Some(c @ ('*' | '?')) => (&piece[..piece.len() - 1], Some(c)),
            _ => (piece, None),
        };
        src.push_str(&regex::escape(text));
        match wild {
            Some('*') => src.push_str(".*"),
            Some(_) => src.push('.'),
            None => {}
        }
    }
    src
}

/// Compile a rule pattern (wildcard, or regex after `re:`). `None` when it does not compile.
pub fn convert_filter(text: &str) -> Option<fancy_regex::Regex> {
    let lowered = text.trim().to_lowercase();
    let source = lowered
        .strip_prefix("re:")
        .map_or_else(|| wildcard_source(&lowered), |re| re.trim().to_owned());
    fancy_regex::Regex::new(&format!("(?i){source}"))
        .inspect_err(|e| tracing::warn!("Could not compile RSS filter regex {lowered:?}: {e}"))
        .ok()
}

#[allow(clippy::expect_used)]
static SEASON_EPISODE_IN_TITLE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(?:^|[^a-z0-9])s(\d{1,3})[ ._-]?e(\d{1,4})|(?:^|[^0-9])(\d{1,2})x(\d{2,3})(?:[^0-9]|$)",
    )
    .expect("static regex")
});

/// Best-effort season/episode from a release name (`S01E02` and `1x02` forms, which is what
/// the `F`/`S` rules need); `(0, 0)` when neither is found.
pub fn guess_season_episode(title: &str) -> (i64, i64) {
    SEASON_EPISODE_IN_TITLE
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
    pattern: Option<fancy_regex::Regex>,
    category: Option<String>,
    priority: Option<i8>,
    pp: Option<u8>,
    script: Option<String>,
    enabled: bool,
}

impl Rule {
    /// Compile a configured filter.
    pub fn new(f: &RssFilter) -> Self {
        let textual = !matches!(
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
            pattern: if textual {
                convert_filter(&f.value)
            } else {
                None
            },
            category: explicit(&f.category),
            priority: explicit_priority(f.priority),
            pp: explicit_pp(&f.pp),
            script: explicit(&f.script),
            enabled: f.enabled,
        }
    }

    /// The filter type.
    pub fn kind(&self) -> &FilterType {
        &self.kind
    }

    fn pattern_finds(&self, text: &str) -> bool {
        self.pattern
            .as_ref()
            .is_some_and(|p| p.is_match(text).unwrap_or(false))
    }

    /// `Some(true)` accept, `Some(false)` reject, `None` when this rule does not decide.
    ///
    /// Only accept rules (`A`) and show rules (`S`) can accept; every other kind can only
    /// reject or pass the entry on. Size, age and category rules do not apply when the entry
    /// lacks that information.
    pub fn matches(&self, f: &Facts<'_>, now: i64) -> Option<bool> {
        const ACCEPT: Option<bool> = Some(true);
        const REJECT: Option<bool> = Some(false);
        let decide = |cond: bool, verdict: Option<bool>| if cond { verdict } else { None };
        let size = || size_f64(f.size);
        match self.kind {
            FilterType::Accept => decide(self.pattern_finds(f.title), ACCEPT),
            FilterType::Reject => decide(self.pattern_finds(f.title), REJECT),
            FilterType::MustMatch => decide(!self.pattern_finds(f.title), REJECT),
            FilterType::Category => {
                let cat = f.category.filter(|c| !c.is_empty());
                decide(cat.is_some_and(|c| !self.pattern_finds(c)), REJECT)
            }
            FilterType::AtMost => decide(f.size > 0 && from_units(&self.value) < size(), REJECT),
            FilterType::AtLeast => decide(f.size > 0 && from_units(&self.value) > size(), REJECT),
            FilterType::Age => decide(
                f.age.is_some_and(|age| !age_matches(age, &self.value, now)),
                REJECT,
            ),
            FilterType::From => decide(
                !episode_matches(f.season, f.episode, &self.value, None),
                REJECT,
            ),
            FilterType::FromShow => decide(
                episode_matches(f.season, f.episode, &self.value, Some(f.title)),
                ACCEPT,
            ),
            _ => None,
        }
    }
}

#[allow(clippy::cast_precision_loss)]
fn size_f64(v: u64) -> f64 {
    v as f64
}

/// A parsed age bound such as `>3d`, `<=12h`, `1y` or `6mo`.
#[derive(Debug, PartialEq, Eq)]
struct AgeBound {
    /// `true` for "older than" (`>`, `>=`, `=>`), `false` for "newer than" (the default).
    older: bool,
    amount: u32,
    unit: AgeUnit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AgeUnit {
    Years,
    Months,
    Weeks,
    Days,
    Hours,
    Minutes,
    Seconds,
}

impl AgeBound {
    /// Parse `[comparator] number [unit]` with optional spaces; unit defaults to days.
    fn parse(expr: &str) -> Option<Self> {
        let rest = expr.trim();
        let (older, rest) = [">=", "=>", "<=", "=<", ">", "<"]
            .iter()
            .find_map(|op| {
                rest.strip_prefix(op)
                    .map(|r| (op.starts_with('>') || op.ends_with('>'), r))
            })
            .unwrap_or((false, rest));
        let rest = rest.trim_start();
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if digits == 0 {
            return None;
        }
        let amount = rest[..digits].parse().ok()?;
        let unit_text = rest[digits..].trim().to_lowercase();
        let unit = match unit_text.as_str() {
            "" | "d" => AgeUnit::Days,
            "y" => AgeUnit::Years,
            "mo" => AgeUnit::Months,
            "w" => AgeUnit::Weeks,
            "h" => AgeUnit::Hours,
            "m" => AgeUnit::Minutes,
            "s" => AgeUnit::Seconds,
            _ => return None,
        };
        Some(Self {
            older,
            amount,
            unit,
        })
    }

    /// The moment `amount` units before `now` (calendar months and years).
    fn cutoff(&self, now: DateTime<Utc>) -> Option<i64> {
        let n = self.amount;
        let back = |d: Duration| now.checked_sub_signed(d);
        let t = match self.unit {
            AgeUnit::Years => n
                .checked_mul(12)
                .and_then(|m| now.checked_sub_months(Months::new(m))),
            AgeUnit::Months => now.checked_sub_months(Months::new(n)),
            AgeUnit::Weeks => back(Duration::weeks(n.into())),
            AgeUnit::Days => back(Duration::days(n.into())),
            AgeUnit::Hours => back(Duration::hours(n.into())),
            AgeUnit::Minutes => back(Duration::minutes(n.into())),
            AgeUnit::Seconds => back(Duration::seconds(n.into())),
        };
        t.map(|t| t.timestamp())
    }
}

/// Does `age` satisfy the age bound `expr` (`>3d`, `<=12h`, `1y`, `6mo`)? Unparseable
/// expressions pass. The comparator only says older or newer; equality counts either way.
pub fn age_matches(age: i64, expr: &str, now: i64) -> bool {
    let Some(bound) = AgeBound::parse(expr) else {
        return true;
    };
    let now: DateTime<Utc> = DateTime::from_timestamp(now, 0).unwrap_or_default();
    match bound.cutoff(now) {
        None => true,
        Some(cutoff) if bound.older => age <= cutoff,
        Some(cutoff) => age >= cutoff,
    }
}

/// Locate a `[s…]<season>(e|x)<episode>` reference in a rule value: the byte offset where
/// it starts (including any run of `s` right before the season) and the two numbers.
fn find_episode_reference(expr: &str) -> Option<(usize, &str, &str)> {
    let bytes = expr.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let season_end = i + bytes[i..].iter().take_while(|b| b.is_ascii_digit()).count();
        let sep_ok = bytes
            .get(season_end)
            .is_some_and(|b| matches!(b.to_ascii_lowercase(), b'e' | b'x'));
        let ep_len = bytes
            .get(season_end + 1..)
            .map_or(0, |r| r.iter().take_while(|b| b.is_ascii_digit()).count());
        if sep_ok && ep_len > 0 {
            let start = expr[..i].trim_end_matches(['s', 'S']).len();
            return Some((
                start,
                &expr[i..season_end],
                &expr[season_end + 1..season_end + 1 + ep_len],
            ));
        }
        i = season_end;
    }
    None
}

/// `F`/`S` rules: is `season`/`episode` at or beyond the episode named in `expr`? With a
/// `title`, the show name written before the episode in `expr` must also be found in it
/// (dots, underscores and spaces in the name match any run of those).
pub fn episode_matches(season: i64, episode: i64, expr: &str, title: Option<&str>) -> bool {
    let Some((start, s, e)) = find_episode_reference(expr) else {
        return true;
    };
    let (Ok(want_season), Ok(want_episode)) = (s.parse::<i64>(), e.parse::<i64>()) else {
        return true;
    };
    if (season, episode) < (want_season, want_episode) {
        return false;
    }
    let Some(title) = title else {
        return true;
    };
    // Every single separator becomes "one or more separators"; the name is not escaped.
    let name = expr[..start].replace(['.', '_'], " ");
    let pattern = name.trim().split(' ').collect::<Vec<_>>().join("[._ ]+");
    RegexBuilder::new(&pattern)
        .case_insensitive(true)
        .build()
        .is_ok_and(|r| r.is_match(title))
}

/// What a category supplies to a job.
#[derive(Debug, Clone)]
struct CategoryEntry {
    name: String,
    /// Indexer category patterns (the `newzbin` option).
    indexer_tags: Vec<String>,
    pp: Option<u8>,
    script: String,
    priority: i64,
}

/// Options resolved through the category table.
#[derive(Debug, Clone, PartialEq, Eq)]
struct CategoryOptions {
    name: String,
    pp: Option<u8>,
    script: String,
    priority: i64,
}

/// Snapshot of the category table: indexer-category conversion and per-category options.
#[derive(Debug, Clone)]
pub struct CategoryTable {
    named: Vec<CategoryEntry>,
    fallback: CategoryEntry,
}

impl CategoryTable {
    /// Build from the configuration, in configured order, with `*` kept apart as fallback.
    pub fn from_config(cfg: &Config) -> Self {
        let entry = |c: &fenzbd_config::Category| CategoryEntry {
            name: c.name.clone(),
            indexer_tags: c.newzbin.clone(),
            pp: explicit_pp(&c.pp),
            script: c.script.clone(),
            priority: c.priority.as_i64(),
        };
        let star = fenzbd_config::Category::DEFAULT_NAME;
        Self {
            named: cfg
                .categories_sorted()
                .into_iter()
                .filter(|c| c.name != star)
                .map(entry)
                .collect(),
            fallback: entry(cfg.category(star)),
        }
    }

    /// Is `name` a configured category other than `*`?
    pub fn contains(&self, name: &str) -> bool {
        self.lookup(name).is_some()
    }

    fn lookup(&self, name: &str) -> Option<&CategoryEntry> {
        self.named
            .iter()
            .find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// Map an indexer category to a user category. Tried in turn: a category whose indexer
    /// patterns (wildcards, whole string, any case) match; a category with that exact name;
    /// a category whose name starts the indexer category. Blank and `none` map to nothing.
    pub fn convert(&self, indexer: &str) -> Option<String> {
        if indexer.trim().is_empty() || indexer.eq_ignore_ascii_case("none") {
            return None;
        }
        let lower = indexer.to_lowercase();
        let tag_hit = |c: &&CategoryEntry| {
            c.indexer_tags.iter().any(|tag| {
                RegexBuilder::new(&format!("^{}$", wildcard_source(tag)))
                    .case_insensitive(true)
                    .build()
                    .is_ok_and(|r| r.is_match(indexer))
            })
        };
        let by_tag = || self.named.iter().find(tag_hit);
        let by_name = || self.named.iter().find(|c| c.name.to_lowercase() == lower);
        let by_prefix = || {
            self.named
                .iter()
                .find(|c| lower.starts_with(&c.name.to_lowercase()))
        };
        by_tag()
            .or_else(by_name)
            .or_else(by_prefix)
            .map(|c| c.name.clone())
    }

    /// Options for a user category; unknown, blank, `none` and `default` resolve to `*`.
    /// Settings the category leaves at "default" come from `*`.
    fn options(&self, cat: &str) -> CategoryOptions {
        let key = cat.trim().to_lowercase();
        let own = if matches!(key.as_str(), "" | "none" | "default") {
            None
        } else {
            self.lookup(&key)
        };
        let src = own.unwrap_or(&self.fallback);
        let star = &self.fallback;
        let script_is_default = src.script.is_empty() || src.script.eq_ignore_ascii_case("default");
        CategoryOptions {
            name: own.map_or_else(|| "*".to_owned(), |c| c.name.clone()),
            pp: src.pp.or(star.pp),
            script: if script_is_default {
                star.script.clone()
            } else {
                src.script.clone()
            },
            priority: if src.priority == -100 {
                star.priority
            } else {
                src.priority
            },
        }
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
        Self {
            rules: feed.filters.iter().map(Rule::new).collect(),
            default_cat: explicit(&feed.cat).filter(|c| cats.contains(c)),
            default_pp: explicit_pp(&feed.pp),
            default_script: explicit(&feed.script),
            default_priority: explicit_priority(feed.priority),
            cats,
            fetch_duplicates: feed.fetch_duplicates,
        }
    }

    /// The first enabled rule with a verdict: `(index, rule, accepted)`.
    fn decide(&self, f: &Facts<'_>, now: i64) -> Option<(usize, &Rule, bool)> {
        self.rules
            .iter()
            .enumerate()
            .filter(|(_, r)| r.enabled)
            .find_map(|(i, r)| r.matches(f, now).map(|v| (i, r, v)))
    }

    /// Run the rules. `now` is the current unix time (for age rules).
    ///
    /// When the feed has `F`/`S` rules and the entry lacks a season or episode, both are
    /// taken from the title. The job's category is: the feed default for an entry no rule
    /// accepted; else the accepting rule's category; else, without a feed default, the
    /// indexer category converted through the category table; else the feed default.
    ///
    /// Post-processing and script come from the deciding rule when it sets them; otherwise
    /// from the category when neither the rule nor the entry names a category, else from the
    /// feed. Priority comes from the deciding rule when it sets one; from the category only
    /// when no rule decided and the entry has no indexer category; else from the feed.
    pub fn evaluate(&self, f: &Facts<'_>, now: i64) -> Evaluation {
        let entry_cat = f.category.filter(|c| !c.trim().is_empty());
        let wants_numbers = self
            .rules
            .iter()
            .any(|r| matches!(r.kind, FilterType::From | FilterType::FromShow));
        let (season, episode) = if wants_numbers && (f.season == 0 || f.episode == 0) {
            guess_season_episode(f.title)
        } else {
            (f.season, f.episode)
        };
        let facts = Facts {
            season,
            episode,
            ..*f
        };

        let decision = self.decide(&facts, now);
        let matched = decision.is_some_and(|(_, _, accepted)| accepted);
        let rule = decision.map(|(_, r, _)| r);
        let rule_cat = rule.and_then(|r| r.category.clone());

        let job_cat = match (matched, &rule_cat, entry_cat, &self.default_cat) {
            (false, _, _, Some(default)) => Some(default.clone()),
            (true, Some(from_rule), _, _) => Some(from_rule.clone()),
            (_, _, Some(indexer), None) => self.cats.convert(indexer),
            _ => self.default_cat.clone(),
        };
        let opts = job_cat.as_deref().map(|c| self.cats.options(c));

        let use_category = rule_cat.is_none() && entry_cat.is_none();
        let pp = rule.and_then(|r| r.pp).or_else(|| {
            if use_category {
                opts.as_ref().and_then(|o| o.pp)
            } else {
                self.default_pp
            }
        });
        let script = rule.and_then(|r| r.script.clone()).or_else(|| {
            if use_category {
                opts.as_ref().and_then(|o| explicit(&o.script))
            } else {
                self.default_script.clone()
            }
        });
        let priority = rule.and_then(|r| r.priority).or_else(|| {
            if rule.is_none() && entry_cat.is_none() {
                opts.as_ref()
                    .and_then(|o| i8::try_from(o.priority).ok())
                    .filter(|p| *p != -100)
            } else {
                self.default_priority
            }
        });

        Evaluation {
            matched,
            rule_index: decision.map_or(0, |(i, _, _)| i),
            season,
            episode,
            cat: opts.as_ref().and_then(|o| explicit(&o.name)),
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
        assert!(m("show*1080i", "Other.Show.S02E09.1080i.x264"));
        assert!(m("Sh?w", "a show"));
        assert!(!m("a.b", "axb"), "dot is literal in wildcards");
        assert!(m("a.b", "a.b"));
        assert!(m("(x)", "a (x) b"));
        assert!(m("re:^other\\.show\\.s\\d+", "Other.Show.S02E09"));
        assert!(m("re:  foo|bar  ", "xbarx"));
        assert!(!m("re:(unclosed", "x"), "bad regex never matches");
        assert!(m("re:x(?=y)", "xy"), "look-around works (fancy-regex)");
        assert!(!m("re:x(?=y)", "xz"));
        assert!(m("re:(a)\\1", "aa"), "back-references work");
    }

    #[test]
    fn rule_types() {
        let t = "Some Program";
        let rule = |k: &str, v: &str| Rule::new(&f(k, v));
        assert_eq!(rule("R", "some*").matches(&facts(t), NOW), Some(false));
        assert_eq!(rule("R", "xyz").matches(&facts(t), NOW), None);
        assert_eq!(rule("M", "xyz").matches(&facts(t), NOW), Some(false));
        assert_eq!(rule("M", "some*").matches(&facts(t), NOW), None);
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
        with_cat.category = Some("Series > UHD");
        assert_eq!(rule("C", "series*").matches(&with_cat, NOW), None);
        assert_eq!(rule("C", "films*").matches(&with_cat, NOW), Some(false));
        assert_eq!(
            rule("C", "films*").matches(&facts(t), NOW),
            None,
            "no category -> rule does not apply"
        );
    }

    #[test]
    fn from_and_from_show() {
        let rule = |k: &str, v: &str| Rule::new(&f(k, v));
        let mut e = facts("Other Show S06E04");
        e.season = 6;
        e.episode = 4;
        assert_eq!(rule("F", "S04E09").matches(&e, NOW), None);
        e.season = 2;
        assert_eq!(rule("F", "S04E09").matches(&e, NOW), Some(false));
        assert_eq!(rule("F", "").matches(&e, NOW), None, "unparsable passes");
        assert_eq!(rule("F", "garbage").matches(&e, NOW), None);

        let mut e = facts("Other.Show.S06E04.720p");
        e.season = 6;
        e.episode = 4;
        assert_eq!(rule("S", "other show s04e09").matches(&e, NOW), Some(true));
        assert_eq!(rule("S", "Other.Show.S07E01").matches(&e, NOW), None);
        assert_eq!(rule("S", "third show S01E01").matches(&e, NOW), None);
        assert_eq!(rule("S", "other_show S06E04").matches(&e, NOW), Some(true));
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
        assert_eq!(guess_season_episode("Program.S07E01.720p"), (7, 1));
        assert_eq!(guess_season_episode("Program s2e15"), (2, 15));
        assert_eq!(guess_season_episode("Program 4x09 HDTV"), (4, 9));
        assert_eq!(guess_season_episode("Film.2017.1080p"), (0, 0));
    }

    fn config() -> Config {
        let mut cfg = Config::default();
        let tv = Category {
            name: "tv".into(),
            newzbin: vec!["Series > *".into(), "alt.series.z".into()],
            pp: PostProc::Unpack,
            script: "tv.sh".into(),
            priority: CfgPriority::High,
            order: 1,
            ..Category::default()
        };
        let movies = Category {
            name: "movies".into(),
            newzbin: vec!["Films > *".into()],
            order: 2,
            ..Category::default()
        };
        let special = Category {
            name: "special".into(),
            pp: PostProc::Delete,
            script: "special.sh".into(),
            priority: CfgPriority::Force,
            order: 3,
            ..Category::default()
        };
        cfg.categories.extend([tv, movies, special]);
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

    #[test]
    fn evaluator_default_accept() {
        let e = eval(
            feed("", "", "", -100, vec![RssFilter::default()]),
            "Some Program",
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
        let e = eval(
            feed("", "", "", -100, filters),
            "Some Program",
            None,
            1000,
            (0, 0),
        );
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
            eval(
                feed("", "", "", -100, filters),
                "Some Program",
                None,
                1000,
                (0, 0),
            )
        };
        for v in [">45d", ">6h", ">=1y"] {
            let e = run(v);
            assert!(e.matched, "{v}");
            assert_eq!(e.rule_index, 1, "{v}");
        }
        for v in ["<=1y", "<=45d", "<45d", "45d"] {
            let e = run(v);
            assert!(!e.matched, "{v}");
            assert_eq!(e.rule_index, 0, "{v}");
        }
        let filters = vec![
            filt("", "", "", "G", ">45d", -100),
            filt("", "", "", "G", "<40000d", -100),
            filt("", "", "", "A", "*", -100),
        ];
        let e = eval(
            feed("", "", "", -100, filters),
            "Some Program",
            None,
            1000,
            (0, 0),
        );
        assert_eq!((e.matched, e.rule_index), (true, 2));
    }

    #[test]
    fn evaluator_from_rule_derives_season_episode_from_title() {
        let filters = vec![
            filt("", "", "", "F", "S04E09", -100),
            filt("", "", "", "A", "*", -100),
        ];
        let e = eval(
            feed("", "", "", -100, filters.clone()),
            "Some Program S06E04",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(
            (e.matched, e.rule_index, e.season, e.episode),
            (true, 1, 6, 4)
        );
        let e = eval(
            feed("", "", "", -100, filters),
            "Some Program S02E01",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(
            (e.matched, e.rule_index, e.season, e.episode),
            (false, 0, 2, 1)
        );
    }

    #[test]
    fn evaluator_priority_resolution() {
        let low = -1;
        let e = eval(
            feed("", "", "", low, vec![filt("", "", "", "A", "*", -100)]),
            "Some Program",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.priority, Some(-1), "feed default priority");
        let e = eval(
            feed("", "", "", low, vec![filt("", "", "", "A", "*", 1)]),
            "Some Program",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.priority, Some(1), "rule priority wins");
        let e = eval(
            feed("", "", "", -2, vec![filt("", "", "", "A", "*", -100)]),
            "Some Program",
            Some("Series > UHD"),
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
            "Some Program",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.pp, None);
        // a rule pp overrides
        let e = eval(
            feed("", "1", "", -100, vec![filt("", "3", "", "A", "*", -100)]),
            "Some Program",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.pp, Some(3));
    }

    #[test]
    fn evaluator_category_overrides() {
        // feed default category tv, rule category special, rule has no pp/script
        let e = eval(
            feed(
                "tv",
                "1",
                "",
                -100,
                vec![filt("special", "", "", "A", "*", -100)],
            ),
            "Some Program",
            None,
            1000,
            (0, 0),
        );
        assert_eq!(e.cat.as_deref(), Some("special"));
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
                vec![filt("special", "2", "custom.sh", "A", "*", -100)],
            ),
            "Some Program",
            None,
            1000,
            (0, 0),
        );
        assert_eq!((e.pp, e.script.as_deref()), (Some(2), Some("custom.sh")));
    }

    #[test]
    fn evaluator_indexer_category_conversion() {
        let e = eval(
            feed("", "", "", -2, vec![filt("", "", "", "A", "*", -100)]),
            "Some Program",
            Some("Series > UHD"),
            1000,
            (0, 0),
        );
        assert_eq!(e.cat.as_deref(), Some("tv"));
        assert_eq!(e.priority, Some(-2));
        // F rule with empty value passes; explicit season/episode are kept
        let e = eval(
            feed("", "", "", -2, vec![filt("", "", "", "F", "", -100)]),
            "Some Program",
            Some("Series > UHD"),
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
        assert_eq!(t.convert("Series > UHD").as_deref(), Some("tv"));
        assert_eq!(t.convert("alt.series.z").as_deref(), Some("tv"));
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
            "Some Program",
            None,
            1000,
            (0, 0),
        );
        assert!(!e.matched);
        assert_eq!(e.rule_index, 0);
    }

    #[test]
    fn wildcards_escape_everything_but_star_and_question_mark() {
        let m = |pat: &str, title: &str| {
            Rule::new(&f("A", pat)).matches(&facts(title), NOW) == Some(true)
        };
        assert!(m("a-b#c&d~e", "x a-b#c&d~e y"));
        assert!(m("[x]{2}", "[x]{2}"));
        assert!(!m("[x]{2}", "xx"));
        assert!(m("1+1=2", "1+1=2"));
        assert!(m("^a$", "^a$"));
    }

    #[test]
    fn show_name_separators() {
        assert!(episode_matches(
            3,
            1,
            "night..owl S03E01",
            Some("Night..Owl.S03E01")
        ));
        assert!(!episode_matches(
            3,
            1,
            "night..owl S03E01",
            Some("Night.Owl.S03E01")
        ));
        assert!(episode_matches(3, 1, "ss03x01", Some("anything")));
        assert!(!episode_matches(2, 9, "S03E01", None));
    }
}
