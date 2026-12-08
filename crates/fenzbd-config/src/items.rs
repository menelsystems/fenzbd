//! Multi-item sections: servers, categories, RSS feeds, sorters and indexers.
//!
//! Each item is a `[[name]]` sub-section. On disk every item starts with a
//! `name = <section name>` key (ignored on read); the section header is the
//! identity.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde_json::{Map, Value as Json};

use crate::consts;
use crate::error::Result;
use crate::ini::{Section, Value};
use crate::kind::SetOutcome;
use crate::types::{PostProc, Priority, RssFilter, SortType, SslVerify};

/// Common behaviour of the five item kinds (used by the generic API helpers).
pub(crate) trait Item: Clone + Sized {
    /// Top-level section holding the items.
    const SECTION: &'static str;
    /// The identity (sub-section name).
    fn item_name(&self) -> &str;
    /// A fresh item with defaults; `existing` is the number of items already present.
    fn create(name: &str, existing: usize) -> Self;
    /// Read from the sub-section.
    fn read(sec: &Section) -> Self;
    /// Write into the sub-section (see `write_options` for the `all` rule).
    fn write(&self, sec: &mut Section, all: bool) -> Result<()>;
    /// API dictionary: `name` first, then every keyword.
    fn to_json(&self, mask: bool) -> Map<String, Json>;
    /// Apply API parameters (keywords not present are left alone).
    fn apply_params(&mut self, params: &BTreeMap<String, String>);
    /// Re-apply clamps and validators.
    fn normalize(&mut self);
    /// Item-level validation messages.
    fn problems(&self) -> Vec<String> {
        Vec::new()
    }
}

/// `name.strip("[]")`; `None` when nothing is left.
#[must_use]
pub fn clean_section_name(name: &str) -> Option<String> {
    let n = name.trim_matches(['[', ']']);
    (!n.is_empty()).then(|| n.to_owned())
}

/// A name not yet in `existing`: `name`, `name@1`, `name@2`, ...
#[must_use]
pub fn unique_name<'a>(name: &str, existing: impl IntoIterator<Item = &'a str>) -> String {
    let taken: Vec<&str> = existing.into_iter().collect();
    let mut candidate = name.to_owned();
    let mut n = 0;
    while taken.contains(&candidate.as_str()) {
        n += 1;
        candidate = format!("{name}@{n}");
    }
    candidate
}

fn write_name(name: &str, sec: &mut Section, all: bool) -> Result<()> {
    if all || sec.contains_key("name") {
        sec.set("name", Value::Str(name.to_owned()))?;
    }
    Ok(())
}

fn apply_option_params<F>(keys: &[&str], params: &BTreeMap<String, String>, mut set: F)
where
    F: FnMut(&str, &Value) -> Option<SetOutcome>,
{
    for key in keys {
        if let Some(v) = params.get(*key) {
            let _ = set(key, &Value::Str(v.clone()));
        }
    }
}

option_struct! {
    /// A news server (`[servers]` -> `[[id]]`). The `name` is the stable id used
    /// for statistics; `displayname` is what users see.
    pub struct ServerConfig {
        extra {
            /// Section name / stable identifier.
            pub name: String,
        }
        options {
            /// Human readable name; empty means "same as `name`" (see [`ServerConfig::display_name`]).
            displayname: Str = "";
            /// Host name, lowercased.
            host: Str = "", lower();
            /// TCP port (0..=65535).
            port: Int = 119, min(0), max(65535);
            /// Socket timeout in seconds (20..=240).
            timeout: Int = 60, min(20), max(240);
            /// Login name.
            username: Str = "";
            /// Login password (plaintext in memory and on disk).
            password: Password = "";
            /// Maximum connections (0..=500).
            connections: Int = 1, min(0), max(500);
            /// Use TLS.
            ssl: Bool = false;
            /// Certificate verification level.
            ssl_verify: SslVerifyK = SslVerify::Strict;
            /// Custom TLS cipher string.
            ssl_ciphers: Str = "";
            /// Server is enabled.
            enable: Bool = true;
            /// Downloads pause when this server is unavailable.
            required: Bool = false;
            /// Only used when other servers lack the article.
            optional: Bool = false;
            /// Pipelined requests per connection (1..=20).
            pipelining_requests: Int = consts::DEF_PIPELINING_REQUESTS, min(1), max(20);
            /// Retention in days (0 = unknown).
            retention: Int = 0;
            /// Account expiry date text.
            expire_date: Str = "";
            /// Quota with units (`100G`).
            quota: Str = "";
            /// Bytes downloaded when the quota was last set.
            usage_at_start: Int = 0;
            /// Priority group (0..=99, lower is tried first).
            priority: Int = 0, min(0), max(99);
            /// Free-form notes.
            notes: Str = "";
        }
    }
}

impl ServerConfig {
    /// The name to show: `displayname`, or the id when empty.
    #[must_use]
    pub fn display_name(&self) -> &str {
        if self.displayname.is_empty() {
            &self.name
        } else {
            &self.displayname
        }
    }
}

impl Item for ServerConfig {
    const SECTION: &'static str = "servers";
    fn item_name(&self) -> &str {
        &self.name
    }
    fn create(name: &str, _existing: usize) -> Self {
        ServerConfig {
            name: name.to_owned(),
            ..Default::default()
        }
    }
    fn read(sec: &Section) -> Self {
        let mut s = Self::create(sec.name(), 0);
        s.read_options(sec);
        s
    }
    fn write(&self, sec: &mut Section, all: bool) -> Result<()> {
        write_name(&self.name, sec, all)?;
        self.write_options(sec, all)
    }
    fn to_json(&self, mask: bool) -> Map<String, Json> {
        let mut m = Map::new();
        m.insert("name".into(), Json::from(self.name.as_str()));
        self.json_options(mask, false, &mut m);
        m.insert("displayname".into(), Json::from(self.display_name()));
        m
    }
    fn apply_params(&mut self, params: &BTreeMap<String, String>) {
        apply_option_params(Self::KEYS, params, |k, v| self.set_option(k, v));
        if self.displayname.is_empty() {
            self.displayname = self.name.clone();
        }
    }
    fn normalize(&mut self) {
        self.normalize_options();
    }
}

option_struct! {
    /// A newznab search indexer (`[indexers]` -> `[[name]]`).
    pub struct Indexer {
        extra {
            /// Section name.
            pub name: String,
        }
        options {
            /// Indexer host.
            host: Str = "";
            /// API key (plaintext; masked in the API).
            api_key: Password = "";
            /// API path on the host.
            api_path: Str = "/api";
            /// Indexer is enabled.
            enable: Bool = true;
            /// Free-form notes.
            notes: Str = "";
        }
    }
}

impl Item for Indexer {
    const SECTION: &'static str = "indexers";
    fn item_name(&self) -> &str {
        &self.name
    }
    fn create(name: &str, _existing: usize) -> Self {
        Indexer {
            name: name.to_owned(),
            ..Default::default()
        }
    }
    fn read(sec: &Section) -> Self {
        let mut s = Self::create(sec.name(), 0);
        s.read_options(sec);
        s
    }
    fn write(&self, sec: &mut Section, all: bool) -> Result<()> {
        write_name(&self.name, sec, all)?;
        self.write_options(sec, all)
    }
    fn to_json(&self, mask: bool) -> Map<String, Json> {
        let mut m = Map::new();
        m.insert("name".into(), Json::from(self.name.as_str()));
        self.json_options(mask, false, &mut m);
        m
    }
    fn apply_params(&mut self, params: &BTreeMap<String, String>) {
        apply_option_params(Self::KEYS, params, |k, v| self.set_option(k, v));
    }
    fn normalize(&mut self) {
        self.normalize_options();
    }
}

option_struct! {
    /// A download category (`[categories]` -> `[[name]]`).
    pub struct Category {
        extra {
            /// Section name.
            pub name: String,
        }
        options {
            /// Display order (0..=100).
            order: Int = 0, min(0), max(100);
            /// Post-processing level (`Inherit` = use the `*` category's).
            pp: PpK = PostProc::Inherit;
            /// Script name, `Default` (use `*`'s) or `None`.
            script: Str = "Default";
            /// Folder relative to the complete dir; a trailing `*` means no per-job folder.
            dir: Dir = "";
            /// Indexer tags (written as one `", "`-joined string).
            newzbin: TagList = &[], single_tag();
            /// Default priority for jobs in this category.
            priority: PriorityK = Priority::Default;
        }
    }
}

impl Category {
    /// Name of the catch-all category.
    pub const DEFAULT_NAME: &'static str = "*";

    /// The `*` category sabnzbd creates when missing.
    #[must_use]
    pub fn default_star() -> Self {
        Category {
            name: Self::DEFAULT_NAME.to_owned(),
            order: 0,
            pp: PostProc::Delete,
            script: "None".to_owned(),
            priority: Priority::Normal,
            ..Category::create(Self::DEFAULT_NAME, 0)
        }
    }

    /// Does jobs of this category skip the per-job sub-folder (`dir` ends in `*`)?
    #[must_use]
    pub fn no_job_folder(&self) -> bool {
        self.dir.to_string_lossy().ends_with('*')
    }
}

impl Item for Category {
    const SECTION: &'static str = "categories";
    fn item_name(&self) -> &str {
        &self.name
    }
    fn create(name: &str, _existing: usize) -> Self {
        Category {
            name: name.to_owned(),
            ..Default::default()
        }
    }
    fn read(sec: &Section) -> Self {
        let mut s = Self::create(sec.name(), 0);
        s.read_options(sec);
        s
    }
    fn write(&self, sec: &mut Section, all: bool) -> Result<()> {
        write_name(&self.name, sec, all)?;
        self.write_options(sec, all)
    }
    fn to_json(&self, mask: bool) -> Map<String, Json> {
        let mut m = Map::new();
        m.insert("name".into(), Json::from(self.name.as_str()));
        self.json_options(mask, false, &mut m);
        m
    }
    fn apply_params(&mut self, params: &BTreeMap<String, String>) {
        apply_option_params(Self::KEYS, params, |k, v| self.set_option(k, v));
    }
    fn normalize(&mut self) {
        self.normalize_options();
    }
}

option_struct! {
    /// A sorter (`[sorters]` -> `[[name]]`).
    pub struct Sorter {
        extra {
            /// Section name.
            pub name: String,
        }
        options {
            /// Evaluation order (0..=100); new sorters default to the number of existing ones.
            order: Int = 0, min(0), max(100);
            /// Minimum file size with units.
            min_size: Str = consts::DEF_SORTER_RENAME_SIZE;
            /// Label for multipart releases.
            multipart_label: Str = "";
            /// Sort string template.
            sort_string: Str = "";
            /// Categories the sorter applies to.
            sort_cats: List = &[];
            /// Release types the sorter applies to.
            sort_type: SortTypes = Vec::<SortType>::new();
            /// Sorter is active.
            is_active: Bool = false;
        }
    }
}

impl Item for Sorter {
    const SECTION: &'static str = "sorters";
    fn item_name(&self) -> &str {
        &self.name
    }
    fn create(name: &str, existing: usize) -> Self {
        Sorter {
            name: name.to_owned(),
            order: i64::try_from(existing).unwrap_or(100).min(100),
            ..Default::default()
        }
    }
    fn read(sec: &Section) -> Self {
        let mut s = Self::create(sec.name(), 0);
        s.read_options(sec);
        s
    }
    fn write(&self, sec: &mut Section, all: bool) -> Result<()> {
        write_name(&self.name, sec, all)?;
        self.write_options(sec, all)
    }
    fn to_json(&self, mask: bool) -> Map<String, Json> {
        let mut m = Map::new();
        m.insert("name".into(), Json::from(self.name.as_str()));
        self.json_options(mask, false, &mut m);
        m
    }
    fn apply_params(&mut self, params: &BTreeMap<String, String>) {
        apply_option_params(Self::KEYS, params, |k, v| self.set_option(k, v));
    }
    fn normalize(&mut self) {
        self.normalize_options();
    }
}

option_struct! {
    /// An RSS feed (`[rss]` -> `[[name]]`).
    pub struct RssFeed {
        extra {
            /// Section name.
            pub name: String,
            /// Filters, stored as `filter0..filterN`.
            pub filters: Vec<RssFilter>,
        }
        options {
            /// Feed URLs (at least one required).
            uri: List = &[], feed_uris();
            /// Default category.
            cat: Str = "";
            /// Default post-processing.
            pp: PpK = PostProc::Inherit;
            /// Default script.
            script: Str = "";
            /// Feed is enabled.
            enable: Bool = false;
            /// Default priority (-100..=2).
            priority: PriorityK = Priority::Default, min(-100), max(2);
            /// Also fetch duplicates.
            fetch_duplicates: Bool = false;
        }
    }
}

impl RssFeed {
    fn filter_key(n: usize) -> String {
        format!("filter{n}")
    }

    /// Filters from `filter0..filterN-1` where N is the number of keys in the section.
    fn read_filters(sec: &Section) -> Option<Vec<RssFilter>> {
        let found: Vec<RssFilter> = (0..sec.len())
            .filter_map(|n| sec.get(&Self::filter_key(n)))
            .map(|v| match v {
                Value::List(l) => RssFilter::from_fields(l),
                Value::Str(s) => RssFilter::from_fields(&crate::kind::split_list_string(s)),
            })
            .collect();
        (!found.is_empty()).then_some(found)
    }

    fn write_filters(&self, sec: &mut Section, all: bool) -> Result<()> {
        let existing = Self::read_filters(sec);
        let current_default = self.filters == [RssFilter::default()];
        // Drop stale filterN keys.
        let stale: Vec<String> = sec
            .keys()
            .filter(|k| {
                k.strip_prefix("filter")
                    .and_then(|n| n.parse::<usize>().ok())
                    .is_some_and(|n| n >= self.filters.len())
            })
            .map(str::to_owned)
            .collect();
        for k in stale {
            sec.remove(&k);
        }
        if existing.is_none() && current_default && !all {
            return Ok(());
        }
        for (n, f) in self.filters.iter().enumerate() {
            let key = Self::filter_key(n);
            let value = Value::List(f.to_fields());
            let unchanged = sec.get(&key).is_some_and(|ev| {
                ev == &value || existing.as_ref().and_then(|e| e.get(n)) == Some(f)
            });
            if !unchanged {
                sec.set(&key, value)?;
            }
        }
        Ok(())
    }
}

impl Item for RssFeed {
    const SECTION: &'static str = "rss";
    fn item_name(&self) -> &str {
        &self.name
    }
    fn create(name: &str, _existing: usize) -> Self {
        RssFeed {
            name: name.to_owned(),
            filters: vec![RssFilter::default()],
            ..Default::default()
        }
    }
    fn read(sec: &Section) -> Self {
        let mut s = Self::create(sec.name(), 0);
        s.read_options(sec);
        if let Some(f) = Self::read_filters(sec) {
            s.filters = f;
        }
        s
    }
    fn write(&self, sec: &mut Section, all: bool) -> Result<()> {
        write_name(&self.name, sec, all)?;
        self.write_options(sec, all)?;
        self.write_filters(sec, all)
    }
    fn to_json(&self, mask: bool) -> Map<String, Json> {
        let mut m = Map::new();
        m.insert("name".into(), Json::from(self.name.as_str()));
        self.json_options(mask, false, &mut m);
        for (n, f) in self.filters.iter().enumerate() {
            m.insert(Self::filter_key(n), Json::from(f.to_fields()));
        }
        m
    }
    fn apply_params(&mut self, params: &BTreeMap<String, String>) {
        apply_option_params(Self::KEYS, params, |k, v| self.set_option(k, v));
        let n_params = params.len();
        let mut filters = Vec::new();
        for n in 0..n_params {
            if let Some(v) = params.get(&Self::filter_key(n)) {
                // Filter strings use ini list syntax (quotes removed), unlike plain
                // list options which keep quotes in sabnzbd's `RE_PARAMFINDER` path.
                let fields = match crate::ini::parse_value(v) {
                    Ok((Value::List(l), _)) => l,
                    Ok((Value::Str(s), _)) => vec![s],
                    Err(()) => Vec::new(),
                };
                filters.push(RssFilter::from_fields(&fields));
            }
        }
        if !filters.is_empty() {
            self.filters = filters;
        }
    }
    fn normalize(&mut self) {
        self.normalize_options();
        if self.filters.is_empty() {
            self.filters = vec![RssFilter::default()];
        }
    }
    fn problems(&self) -> Vec<String> {
        if self.uri.is_empty() {
            vec![format!("rss feed {:?} needs at least one URL", self.name)]
        } else {
            Vec::new()
        }
    }
}

/// Shorthand used by tests and callers building paths from categories.
impl Category {
    /// `dir` without a trailing `*`.
    #[must_use]
    pub fn dir_without_star(&self) -> PathBuf {
        let s = self.dir.to_string_lossy();
        PathBuf::from(s.strip_suffix('*').unwrap_or(&s).to_owned())
    }
}
