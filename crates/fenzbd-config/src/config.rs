//! The typed [`Config`] and its mapping to and from an ini [`Document`].

use std::collections::BTreeMap;

use serde_json::{Map, Value as Json};

use crate::consts::{CONFIG_CONVERSION_VERSION, CONFIG_VERSION};
use crate::error::{Error, Result};
use crate::ini::{Document, Value};
use crate::items::{
    Category, Indexer, Item, RssFeed, ServerConfig, Sorter, clean_section_name, unique_name,
};
use crate::kind::{SetOutcome, python_int};
use crate::schema::{
    AcenterConfig, AppriseConfig, LoggingConfig, MiscConfig, NcenterConfig, NscriptConfig,
    NtfosdConfig, ProwlConfig, PushbulletConfig, PushoverConfig,
};
use crate::types::{PostProc, Priority, SortType};

/// Names of the multi-item sections.
pub const ITEM_SECTIONS: &[&str] = &["servers", "categories", "rss", "sorters", "indexers"];

/// The complete typed configuration.
///
/// Flat sections are plain structs whose field names equal the ini keywords
/// (e.g. `cfg.misc.complete_dir`, `cfg.logging.log_level`). Multi-item sections
/// are vectors in file order. Unknown keys and sections are not represented
/// here: they live in the [`Document`] and survive saving (see `ConfigStore`).
#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// `[misc]`
    pub misc: MiscConfig,
    /// `[logging]`
    pub logging: LoggingConfig,
    /// `[ncenter]`
    pub ncenter: NcenterConfig,
    /// `[acenter]`
    pub acenter: AcenterConfig,
    /// `[ntfosd]`
    pub ntfosd: NtfosdConfig,
    /// `[prowl]`
    pub prowl: ProwlConfig,
    /// `[pushover]`
    pub pushover: PushoverConfig,
    /// `[pushbullet]`
    pub pushbullet: PushbulletConfig,
    /// `[apprise]`
    pub apprise: AppriseConfig,
    /// `[nscript]`
    pub nscript: NscriptConfig,
    /// `[servers]`
    pub servers: Vec<ServerConfig>,
    /// `[categories]` (always contains `*`).
    pub categories: Vec<Category>,
    /// `[rss]`
    pub rss: Vec<RssFeed>,
    /// `[sorters]`
    pub sorters: Vec<Sorter>,
    /// `[indexers]`
    pub indexers: Vec<Indexer>,
}

impl Default for Config {
    fn default() -> Self {
        let mut c = Config {
            misc: MiscConfig::default(),
            logging: LoggingConfig::default(),
            ncenter: NcenterConfig::default(),
            acenter: AcenterConfig::default(),
            ntfosd: NtfosdConfig::default(),
            prowl: ProwlConfig::default(),
            pushover: PushoverConfig::default(),
            pushbullet: PushbulletConfig::default(),
            apprise: AppriseConfig::default(),
            nscript: NscriptConfig::default(),
            servers: Vec::new(),
            categories: Vec::new(),
            rss: Vec::new(),
            sorters: Vec::new(),
            indexers: Vec::new(),
        };
        c.ensure_default_categories();
        c
    }
}

fn new_key() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn read_items<T: Item>(doc: &Document) -> Vec<T> {
    doc.section(T::SECTION)
        .map(|s| s.sections().map(T::read).collect())
        .unwrap_or_default()
}

fn write_items<T: Item>(items: &[T], doc: &mut Document, all: bool) -> Result<()> {
    if doc.section(T::SECTION).is_none() && items.is_empty() && !all {
        return Ok(());
    }
    let top = doc.ensure_section(T::SECTION)?;
    top.retain_sections(|s| items.iter().any(|i| i.item_name() == s.name()));
    for it in items {
        let existed = top.section(it.item_name()).is_some();
        let sub = top.ensure_section(it.item_name())?;
        it.write(sub, all || !existed)?;
    }
    Ok(())
}

fn find_mut<'a, T: Item>(items: &'a mut [T], name: &str) -> Option<&'a mut T> {
    items.iter_mut().find(|i| i.item_name() == name)
}

/// What [`Config::load`] did besides parsing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoadReport {
    /// Config migrations ran; the file should be saved.
    pub migrated: bool,
    /// `api_key` / `nzb_key` were missing and generated; the file should be saved.
    pub generated_keys: bool,
    /// The `*` category was missing and created; the file should be saved.
    pub repaired_categories: bool,
}

impl LoadReport {
    /// Anything that makes the in-memory state differ from the file.
    #[must_use]
    pub fn needs_save(self) -> bool {
        self.migrated || self.generated_keys || self.repaired_categories
    }
}

impl Config {
    /// Parse ini text into a typed config (migrations and key generation applied).
    ///
    /// # Errors
    /// Syntax errors or an unsupported `__version__`.
    pub fn parse(text: &str) -> Result<Config> {
        let mut doc = Document::parse(text)?;
        Ok(Config::load(&mut doc)?.0)
    }

    /// Build the typed config from a document, running migrations that may
    /// also edit the document (e.g. removing the legacy `par_option` key).
    ///
    /// # Errors
    /// [`Error::UnsupportedVersion`] when `__version__` is newer than supported.
    pub fn load(doc: &mut Document) -> Result<(Config, LoadReport)> {
        if let Some(n) = doc
            .root()
            .get("__version__")
            .and_then(|v| python_int(&v.to_joined()))
            && n > CONFIG_VERSION
        {
            return Err(Error::UnsupportedVersion {
                found: n,
                supported: CONFIG_VERSION,
            });
        }
        let mut cfg = Config::default();
        cfg.read_flat(doc);
        cfg.servers = read_items(doc);
        cfg.categories = read_items(doc);
        cfg.rss = read_items(doc);
        cfg.sorters = read_items(doc);
        cfg.indexers = read_items(doc);
        let mut report = LoadReport {
            repaired_categories: cfg.ensure_default_categories(),
            migrated: cfg.migrate(doc),
            ..LoadReport::default()
        };
        cfg.normalize();
        if cfg.misc.api_key.is_empty() {
            cfg.misc.api_key = new_key().into();
            report.generated_keys = true;
        }
        if cfg.misc.nzb_key.is_empty() {
            cfg.misc.nzb_key = new_key().into();
            report.generated_keys = true;
        }
        Ok((cfg, report))
    }

    /// Write changed values into the document (all options when `all`).
    ///
    /// Only entries whose typed value differs from what the document already
    /// says are touched, so unmodified files stay byte-identical.
    ///
    /// # Errors
    /// [`Error::Unquotable`] for values that cannot be written.
    pub fn write_to(&self, doc: &mut Document, all: bool) -> Result<()> {
        {
            let root = doc.root_mut();
            let current = root
                .get("__version__")
                .and_then(|v| python_int(&v.to_joined()));
            if all || current != Some(CONFIG_VERSION) {
                root.set("__version__", Value::Str(CONFIG_VERSION.to_string()))?;
            }
            if all {
                root.set("__encoding__", Value::Str("utf-8".to_owned()))?;
            }
        }
        self.write_flat(doc, all)?;
        write_items(&self.servers, doc, all)?;
        write_items(&self.categories, doc, all)?;
        write_items(&self.rss, doc, all)?;
        write_items(&self.sorters, doc, all)?;
        write_items(&self.indexers, doc, all)
    }

    /// A complete, fresh ini document with every option written (as sabnzbd does
    /// for a new install, after its first save).
    ///
    /// # Errors
    /// Only on unquotable values.
    pub fn to_new_document(&self) -> Result<Document> {
        let mut doc = Document::new();
        self.write_to(&mut doc, true)?;
        Ok(doc)
    }

    /// Re-apply clamps and validators everywhere (after direct field edits)
    /// and make sure the `*` category exists.
    pub fn normalize(&mut self) {
        self.normalize_flat();
        self.servers.iter_mut().for_each(Item::normalize);
        self.categories.iter_mut().for_each(Item::normalize);
        self.rss.iter_mut().for_each(Item::normalize);
        self.sorters.iter_mut().for_each(Item::normalize);
        self.indexers.iter_mut().for_each(Item::normalize);
        self.ensure_default_categories();
    }

    /// Structural validation: empty or duplicate names, feeds without URL.
    ///
    /// # Errors
    /// [`Error::Invalid`] listing every problem.
    pub fn validate(&self) -> Result<()> {
        let mut problems = Vec::new();
        fn names<'a, T: Item + 'a>(items: &'a [T], problems: &mut Vec<String>) {
            let mut seen: Vec<&str> = Vec::new();
            for i in items {
                let n = i.item_name();
                if clean_section_name(n).as_deref() != Some(n) {
                    problems.push(format!("{}: invalid name {n:?}", T::SECTION));
                }
                if seen.contains(&n) {
                    problems.push(format!("{}: duplicate name {n:?}", T::SECTION));
                }
                seen.push(n);
                problems.extend(i.problems());
            }
        }
        names(&self.servers, &mut problems);
        names(&self.categories, &mut problems);
        names(&self.rss, &mut problems);
        names(&self.sorters, &mut problems);
        names(&self.indexers, &mut problems);
        if !self
            .categories
            .iter()
            .any(|c| c.name == Category::DEFAULT_NAME)
        {
            problems.push("categories: the default `*` category is missing".to_owned());
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Error::Invalid(problems))
        }
    }

    /// Guarantee the `*` category (plus sabnzbd's suggested `movies`, `tv`,
    /// `audio`, `software` when `*` had to be created). Returns true if it
    /// changed anything.
    pub fn ensure_default_categories(&mut self) -> bool {
        if self
            .categories
            .iter()
            .any(|c| c.name == Category::DEFAULT_NAME)
        {
            return false;
        }
        let mut cats = vec![Category::default_star()];
        for (order, name) in ["movies", "tv", "audio", "software"].iter().enumerate() {
            if self.categories.iter().any(|c| c.name == *name) {
                continue;
            }
            let mut c = Category::create(name, 0);
            c.order = i64::try_from(order).unwrap_or(0) + 1;
            cats.push(c);
        }
        cats.append(&mut self.categories);
        self.categories = cats;
        true
    }

    /// Find a category by name (case-sensitive), falling back to `*`.
    #[must_use]
    pub fn category(&self, name: &str) -> &Category {
        self.categories
            .iter()
            .find(|c| c.name == name)
            .or_else(|| {
                self.categories
                    .iter()
                    .find(|c| c.name == Category::DEFAULT_NAME)
            })
            .unwrap_or_else(|| {
                // `*` is guaranteed by normalize/load; this is only reachable after
                // direct mutation, so fall back to a static default.
                static_default_category()
            })
    }

    /// Categories ordered like sabnzbd shows them: `*` first, then by `order`.
    #[must_use]
    pub fn categories_sorted(&self) -> Vec<&Category> {
        let mut v: Vec<&Category> = self.categories.iter().collect();
        v.sort_by_key(|c| (c.name != Category::DEFAULT_NAME, c.order));
        v
    }

    /// Server by id.
    #[must_use]
    pub fn server(&self, name: &str) -> Option<&ServerConfig> {
        self.servers.iter().find(|s| s.name == name)
    }

    /// Sorters ordered by their `order`.
    #[must_use]
    pub fn sorters_sorted(&self) -> Vec<&Sorter> {
        let mut v: Vec<&Sorter> = self.sorters.iter().collect();
        v.sort_by_key(|s| s.order);
        v
    }

    /// Whether `misc.config_lock` blocks saving and API changes.
    #[must_use]
    pub fn is_locked(&self) -> bool {
        self.misc.config_lock
    }

    // ----- migrations --------------------------------------------------

    /// Run the one-time conversions (`cfg.config_conversions`). Returns true if any ran.
    fn migrate(&mut self, doc: &mut Document) -> bool {
        let start = self.misc.config_conversion_version;
        if start >= CONFIG_CONVERSION_VERSION {
            return false;
        }
        if start < 1 {
            self.migrate_v1();
        }
        if start < 4 {
            for s in &mut self.servers {
                if s.ssl_verify == crate::types::SslVerify::Medium {
                    s.ssl_verify = crate::types::SslVerify::Strict;
                }
            }
        }
        if start < 5 {
            for s in &mut self.servers {
                s.pipelining_requests = 1;
            }
        }
        if start < 6 {
            let par_option = doc
                .section_mut("misc")
                .and_then(|m| m.remove("par_option"))
                .map(|v| match v {
                    Value::List(l) => l.join(" "),
                    Value::Str(s) => s,
                })
                .unwrap_or_default();
            if let Some(n) = find_par_threads(&par_option, 't') {
                self.misc.par2_threads = n;
            }
            if let Some(n) = find_par_threads(&par_option, 'T') {
                self.misc.par2_file_threads = n;
            }
        }
        self.misc.config_conversion_version = CONFIG_CONVERSION_VERSION;
        true
    }

    fn migrate_v1(&mut self) {
        let m = &mut self.misc;
        match m.auto_sort.as_str() {
            "0" => m.auto_sort.clear(),
            "1" => m.auto_sort = "avg_age asc".to_owned(),
            _ => {}
        }
        if !m.sorters_converted {
            let mut order = 0;
            let mut converted = Vec::new();
            let mut push = |name: &str,
                            min_size: &str,
                            label: &str,
                            sort_string: &str,
                            cats: &[String],
                            ty: SortType| {
                let mut s = Sorter::create(name, 0);
                s.order = order;
                s.min_size = min_size.to_owned();
                s.multipart_label = label.to_owned();
                s.sort_string = sort_string.to_owned();
                s.sort_cats = cats.to_vec();
                s.sort_type = vec![ty];
                s.is_active = true;
                converted.push(s);
                order += 1;
            };
            if m.enable_tv_sorting && !m.tv_sort_string.is_empty() && !m.tv_categories.is_empty() {
                push(
                    "Series Sorting",
                    &m.episode_rename_limit,
                    "",
                    &m.tv_sort_string,
                    &m.tv_categories,
                    SortType::Tv,
                );
            }
            if m.enable_date_sorting
                && !m.date_sort_string.is_empty()
                && !m.date_categories.is_empty()
            {
                push(
                    "Date Sorting",
                    &m.episode_rename_limit,
                    "",
                    &m.date_sort_string,
                    &m.date_categories,
                    SortType::Date,
                );
            }
            if m.enable_movie_sorting
                && !m.movie_sort_string.is_empty()
                && !m.movie_categories.is_empty()
            {
                push(
                    "Movie Sorting",
                    &m.movie_rename_limit,
                    &m.movie_sort_extra,
                    &m.movie_sort_string,
                    &m.movie_categories,
                    SortType::Movie,
                );
            }
            m.sorters_converted = true;
            self.sorters.extend(converted);
        }
        let m = &mut self.misc;
        if m.no_series_dupes != 0 {
            m.no_smart_dupes = m.no_series_dupes;
            m.no_series_dupes = 0;
        }
        if !m.history_retention.is_empty() {
            let hr = m.history_retention.clone();
            if hr.contains('d') {
                let n = python_int(hr.trim().trim_end_matches('d')).unwrap_or(0);
                m.history_retention_option = "days-delete".to_owned();
                m.history_retention_number = n.max(1);
            } else {
                let n = python_int(&hr).unwrap_or(0);
                if n > 0 {
                    m.history_retention_option = "number-delete".to_owned();
                    m.history_retention_number = n.max(1);
                } else if n < 0 {
                    m.history_retention_option = "all-delete".to_owned();
                }
            }
            m.history_retention.clear();
        }
        if m.host_whitelist.is_empty()
            && let Some(h) = hostname()
        {
            m.host_whitelist = vec![h.to_lowercase()];
        }
        // `cache_limit` stays empty: the engine derives a default from system memory.
        m.config_conversion_version = 1;
    }

    // ----- generic API access ----------------------------------------------

    /// The object shown under `"config"` by `mode=get_config`.
    ///
    /// With `public_api` passwords are masked and options flagged non-public are
    /// omitted. Unknown section or keyword gives an empty object.
    #[must_use]
    pub fn get_config_json(
        &self,
        section: Option<&str>,
        keyword: Option<&str>,
        public_api: bool,
    ) -> Json {
        let mut out = Map::new();
        match section {
            None => {
                for s in Self::FLAT_SECTIONS {
                    if let Some(m) = self.flat_json(s, public_api, public_api) {
                        out.insert((*s).to_owned(), Json::Object(m));
                    }
                }
                for s in ITEM_SECTIONS {
                    if let Some(a) = self.items_json(s, None, public_api) {
                        out.insert((*s).to_owned(), a);
                    }
                }
            }
            Some(sec) => {
                if let Some(mut m) = self.flat_json(sec, public_api, public_api) {
                    if let Some(k) = keyword {
                        m.retain(|key, _| key == k);
                        if m.is_empty() {
                            return Json::Object(out);
                        }
                    }
                    out.insert(sec.to_owned(), Json::Object(m));
                } else if let Some(a) = self.items_json(sec, keyword, public_api) {
                    out.insert(sec.to_owned(), a);
                }
            }
        }
        Json::Object(out)
    }

    fn items_json(&self, section: &str, name: Option<&str>, mask: bool) -> Option<Json> {
        fn collect<T: Item>(items: &[T], name: Option<&str>, mask: bool) -> Json {
            Json::Array(
                items
                    .iter()
                    .filter(|i| name.is_none_or(|n| i.item_name() == n))
                    .map(|i| Json::Object(i.to_json(mask)))
                    .collect(),
            )
        }
        Some(match section {
            "servers" => collect(&self.servers, name, mask),
            "categories" => collect(&self.categories, name, mask),
            "rss" => collect(&self.rss, name, mask),
            "sorters" => collect(&self.sorters, name, mask),
            "indexers" => collect(&self.indexers, name, mask),
            _ => return None,
        })
    }

    /// `mode=set_config` for a plain option. Protected options and masked
    /// passwords are silently ignored.
    ///
    /// # Errors
    /// [`Error::UnknownItem`] for unknown section/keyword, [`Error::InvalidValue`]
    /// when a validator rejects the value.
    pub fn set_option(&mut self, section: &str, key: &str, value: &str) -> Result<SetOutcome> {
        let c = Self::flat_constraint(section, key).ok_or(Error::UnknownItem)?;
        if c.protect {
            return Ok(SetOutcome::Ignored);
        }
        match self.flat_set(section, key, &Value::Str(value.to_owned())) {
            None => Err(Error::UnknownItem),
            Some(SetOutcome::Invalid) => Err(Error::InvalidValue {
                section: section.to_owned(),
                key: key.to_owned(),
            }),
            Some(o) => Ok(o),
        }
    }

    /// `mode=set_config_default`: reset a `[misc]` option to its default.
    ///
    /// # Errors
    /// [`Error::UnknownItem`] for unknown keywords.
    pub fn reset_option(&mut self, key: &str) -> Result<()> {
        if self.flat_reset("misc", key) {
            Ok(())
        } else {
            Err(Error::UnknownItem)
        }
    }

    /// `mode=set_config` for an item section (servers, categories, rss, sorters,
    /// indexers): update the item `name` or create it. Category names are lowercased.
    ///
    /// # Errors
    /// [`Error::UnknownItem`] for non-item sections, [`Error::InvalidValue`] for
    /// an empty name, [`Error::Invalid`] if the result fails validation (the
    /// config is left unchanged in that case).
    pub fn set_item(
        &mut self,
        section: &str,
        name: &str,
        params: &BTreeMap<String, String>,
    ) -> Result<()> {
        let name = clean_section_name(name).ok_or_else(|| Error::InvalidValue {
            section: section.to_owned(),
            key: "name".to_owned(),
        })?;
        let mut trial = self.clone();
        match section {
            "servers" => upsert(&mut trial.servers, &name, params),
            "categories" => upsert(&mut trial.categories, &name.to_lowercase(), params),
            "rss" => upsert(&mut trial.rss, &name, params),
            "sorters" => upsert(&mut trial.sorters, &name, params),
            "indexers" => upsert(&mut trial.indexers, &name, params),
            _ => return Err(Error::UnknownItem),
        }
        trial.validate()?;
        *self = trial;
        Ok(())
    }

    /// Create an item under a name that is not yet used (`name@1`, ... on clashes).
    /// Returns the name in use.
    ///
    /// # Errors
    /// As [`Config::set_item`].
    pub fn create_item(
        &mut self,
        section: &str,
        name: &str,
        params: &BTreeMap<String, String>,
    ) -> Result<String> {
        let clean = clean_section_name(name).ok_or_else(|| Error::InvalidValue {
            section: section.to_owned(),
            key: "name".to_owned(),
        })?;
        let used: Vec<String> = match section {
            "servers" => self.servers.iter().map(|i| i.name.clone()).collect(),
            "categories" => self.categories.iter().map(|i| i.name.clone()).collect(),
            "rss" => self.rss.iter().map(|i| i.name.clone()).collect(),
            "sorters" => self.sorters.iter().map(|i| i.name.clone()).collect(),
            "indexers" => self.indexers.iter().map(|i| i.name.clone()).collect(),
            _ => return Err(Error::UnknownItem),
        };
        let unique = unique_name(&clean, used.iter().map(String::as_str));
        self.set_item(section, &unique, params)?;
        Ok(unique)
    }

    /// `mode=del_config`: delete an item; unknown names are fine.
    ///
    /// # Errors
    /// [`Error::NotImplemented`] for sections other than the item sections.
    pub fn delete_item(&mut self, section: &str, name: &str) -> Result<()> {
        match section {
            "servers" => self.servers.retain(|i| i.name != name),
            // category names are stored lowercased by the API
            "categories" => {
                let lower = name.to_lowercase();
                self.categories
                    .retain(|i| i.name != name && i.name != lower);
            }
            "rss" => self.rss.retain(|i| i.name != name),
            "sorters" => self.sorters.retain(|i| i.name != name),
            "indexers" => self.indexers.retain(|i| i.name != name),
            _ => return Err(Error::NotImplemented),
        }
        self.ensure_default_categories();
        Ok(())
    }

    /// Regenerate the API key (`config&name=set_apikey`). Returns the new key.
    pub fn regenerate_api_key(&mut self) -> String {
        let key = new_key();
        self.misc.api_key = key.clone().into();
        key
    }

    /// Regenerate the NZB key (`config&name=set_nzbkey`). Returns the new key.
    pub fn regenerate_nzb_key(&mut self) -> String {
        let key = new_key();
        self.misc.nzb_key = key.clone().into();
        key
    }
}

fn upsert<T: Item>(items: &mut Vec<T>, name: &str, params: &BTreeMap<String, String>) {
    if let Some(it) = find_mut(items, name) {
        it.apply_params(params);
        it.normalize();
    } else {
        let mut it = T::create(name, items.len());
        it.apply_params(params);
        it.normalize();
        items.push(it);
    }
}

fn find_par_threads(par_option: &str, flag: char) -> Option<i64> {
    // (?:^|\s)-t\s*(\d+)
    let needle = format!("-{flag}");
    let mut from = 0;
    while let Some(off) = par_option[from..].find(&needle) {
        let at = from + off;
        let boundary = at == 0
            || par_option[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
        if boundary {
            let rest = par_option[at + needle.len()..].trim_start();
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            if !digits.is_empty() {
                return digits.parse().ok();
            }
        }
        from = at + 1;
    }
    None
}

fn hostname() -> Option<String> {
    for var in ["HOSTNAME", "COMPUTERNAME"] {
        if let Ok(v) = std::env::var(var)
            && !v.trim().is_empty()
        {
            return Some(v.trim().to_owned());
        }
    }
    for path in ["/proc/sys/kernel/hostname", "/etc/hostname"] {
        if let Ok(v) = std::fs::read_to_string(path)
            && !v.trim().is_empty()
        {
            return Some(v.trim().to_owned());
        }
    }
    None
}

fn static_default_category() -> &'static Category {
    use std::sync::OnceLock;
    static STAR: OnceLock<Category> = OnceLock::new();
    STAR.get_or_init(Category::default_star)
}

/// Convenience used by consumers: PP level of a category after inheriting from `*`.
impl Config {
    /// Effective post-processing of `cat` (an empty setting inherits from `*`).
    #[must_use]
    pub fn effective_pp(&self, cat: &str) -> PostProc {
        let c = self.category(cat);
        if c.pp == PostProc::Inherit {
            self.category(Category::DEFAULT_NAME).pp.clone()
        } else {
            c.pp.clone()
        }
    }

    /// Effective priority of `cat` (default inherits from `*`, then normal).
    #[must_use]
    pub fn effective_priority(&self, cat: &str) -> Priority {
        let c = self.category(cat);
        if c.priority == Priority::Default {
            match self.category(Category::DEFAULT_NAME).priority {
                Priority::Default => Priority::Normal,
                p => p,
            }
        } else {
            c.priority
        }
    }
}
