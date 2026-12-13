//! [`ConfigStore`]: the single owner of the config file.
//!
//! The store keeps the lossless [`Document`] next to the typed [`Config`].
//! [`ConfigStore::update`] clones the config, lets the caller edit it, then
//! normalises, validates, writes the file (only the lines that changed) and
//! finally publishes the new `Arc<Config>`. Readers only ever see complete,
//! validated configs.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

use serde_json::Value as Json;

use crate::config::Config;
use crate::error::{Error, Result};
use crate::ini::Document;
use crate::settings::layers::{self, SettingPath};
use crate::settings::{Settings, from_legacy, to_legacy};

/// Owner of the settings: `fenzbd.toml`, the `FENZBD_*` environment, and the
/// SABnzbd-shaped [`Config`] view the rest of fenzbd reads.
pub struct ConfigStore {
    path: PathBuf,
    layers: Mutex<Layers>,
    current: RwLock<Arc<Config>>,
    settings: RwLock<Arc<Settings>>,
    observers: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
}

/// The file's and the environment's layers.
struct Layers {
    file: Json,
    env: Json,
    /// The variable that sets each environment path.
    env_vars: BTreeMap<SettingPath, String>,
}

impl std::fmt::Debug for ConfigStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConfigStore")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

fn io_err(op: &'static str, path: &Path, source: std::io::Error) -> Error {
    Error::Io {
        op,
        path: path.to_path_buf(),
        source,
    }
}

fn bak_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".bak");
    PathBuf::from(s)
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Follow a chain of symlinks (also dangling ones) to the final path.
fn resolve_symlinks(path: &Path) -> PathBuf {
    let mut cur = path.to_path_buf();
    for _ in 0..32 {
        match fs::read_link(&cur) {
            Ok(target) => {
                cur = if target.is_absolute() {
                    target
                } else {
                    cur.parent().map_or(target.clone(), |p| p.join(&target))
                };
            }
            Err(_) => break,
        }
    }
    cur
}

/// Write `contents` to `path` atomically: copy the current file to `.bak`,
/// write a temp file in the same directory, fsync it, rename it over `path`
/// and fsync the directory. New files are created with mode 0600. A symlink at
/// `path` is followed: the target is replaced and the link is kept.
///
/// # Errors
/// [`Error::Io`] when any step fails; the original file is left intact.
pub fn write_atomic(path: &Path, contents: &[u8]) -> Result<()> {
    // Write through symlinks: replace the file the link points at, not the link.
    let resolved = resolve_symlinks(path);
    let path = resolved.as_path();
    let existing = fs::metadata(path).ok().filter(fs::Metadata::is_file);
    #[cfg(unix)]
    if let Some(meta) = &existing {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o200 == 0 {
            return Err(io_err(
                "write",
                path,
                std::io::Error::from(std::io::ErrorKind::PermissionDenied),
            ));
        }
    }
    if existing.is_some() {
        // Single-generation backup before every save (copies permissions too).
        fs::copy(path, bak_path(path)).map_err(|e| io_err("backup", path, e))?;
    }
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path.file_name().map_or_else(
        || "sabnzbd.ini".into(),
        |n| n.to_string_lossy().into_owned(),
    );
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    let result = (|| -> std::io::Result<()> {
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts.open(&tmp)?;
        if let Some(meta) = &existing {
            f.set_permissions(meta.permissions())?;
        }
        f.write_all(contents)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)?;
        #[cfg(unix)]
        if let Ok(d) = fs::File::open(dir) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(io_err("write", path, e));
    }
    Ok(())
}

impl ConfigStore {
    /// Opens the settings next to `path`: `path` itself when it is a `.toml` file, else
    /// `fenzbd.toml` in its folder. When that doesn't exist but a `sabnzbd.ini` does (`path`,
    /// or one in the folder), the ini is imported into a new `fenzbd.toml` and left alone.
    /// Missing API and NZB keys are generated and saved.
    ///
    /// Reads `FENZBD_*` from the process environment.
    ///
    /// # Errors
    /// I/O errors, an unreadable file, or a variable or value that isn't a valid setting.
    pub fn open(path: impl Into<PathBuf>) -> Result<ConfigStore> {
        Self::open_with_env(path, std::env::vars())
    }

    /// [`ConfigStore::open`] with `vars` instead of the process environment.
    ///
    /// # Errors
    /// As [`ConfigStore::open`].
    pub fn open_with_env(
        path: impl Into<PathBuf>,
        vars: impl IntoIterator<Item = (String, String)>,
    ) -> Result<ConfigStore> {
        let given = path.into();
        let is_toml = given.extension().is_some_and(|e| e == "toml");
        let dir = given
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
        let path = if is_toml {
            given.clone()
        } else {
            dir.join(SETTINGS_FILE)
        };
        let ini = if is_toml {
            dir.join(crate::DEF_INI_FILE)
        } else {
            given
        };

        let mut file = match read_settings(&path)? {
            Some(tree) => tree,
            None if ini.is_file() => import_ini(&ini, &path)?,
            None => Json::Object(serde_json::Map::new()),
        };
        let (env, env_vars) = layers::env_layer(vars)
            .map_err(|e| Error::Settings(format!("{}: {}", e.var, e.reason)))?;
        let mut settings = effective(&file, &env)?;

        // API and NZB keys are generated once and kept.
        let mut generated = false;
        for (key, value) in [
            ("api_key", &mut settings.web.api_key),
            ("nzb_key", &mut settings.web.nzb_key),
        ] {
            let at = vec!["web".to_owned(), key.to_owned()];
            if value.is_empty()
                && let Some(var) = env_vars.get(&at)
            {
                return Err(Error::Settings(format!("{var} is empty")));
            }
            if value.is_empty() {
                let k = uuid::Uuid::new_v4().simple().to_string();
                layers::set(
                    &mut file,
                    &["web".to_owned(), key.to_owned()],
                    Some(Json::String(k.clone())),
                );
                *value = k;
                generated = true;
            }
        }
        // With settings only in the environment the folder may be read-only: carry on.
        if (generated || !path.exists())
            && let Err(e) = write_settings(&path, &file)
        {
            tracing::warn!(
                "Cannot write {}: {e}. Changes made in the web interface won't be saved{}",
                path.display(),
                if generated {
                    "; set FENZBD_WEB__API_KEY and FENZBD_WEB__NZB_KEY to keep keys across restarts"
                } else {
                    ""
                }
            );
        }

        let legacy = to_legacy(&settings, &Config::default());
        Ok(ConfigStore {
            path,
            layers: Mutex::new(Layers {
                file,
                env,
                env_vars,
            }),
            current: RwLock::new(Arc::new(legacy)),
            settings: RwLock::new(Arc::new(settings)),
            observers: Mutex::default(),
        })
    }

    /// Opens the settings at the platform default location.
    ///
    /// # Errors
    /// As [`ConfigStore::open`]; also fails without a home directory.
    pub fn open_default() -> Result<ConfigStore> {
        let path = crate::paths::default_config_path().ok_or_else(|| {
            io_err(
                "locate",
                Path::new(SETTINGS_FILE),
                std::io::Error::new(std::io::ErrorKind::NotFound, "no home directory"),
            )
        })?;
        Self::open(path)
    }

    /// The settings file (`fenzbd.toml`).
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The SABnzbd-shaped view of the settings (cheap `Arc` clone).
    #[must_use]
    pub fn get(&self) -> Arc<Config> {
        Arc::clone(&self.current.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The effective settings (cheap `Arc` clone).
    #[must_use]
    pub fn settings(&self) -> Arc<Settings> {
        Arc::clone(&self.settings.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// The settings environment variables set, with the variable for each. Those can't be
    /// changed here.
    #[must_use]
    pub fn env_vars(&self) -> BTreeMap<SettingPath, String> {
        lock(&self.layers).env_vars.clone()
    }

    fn publish(&self, settings: Settings, legacy: Config) {
        *self
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Arc::new(settings);
        *self.current.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(legacy);
        for f in lock(&self.observers).iter() {
            f();
        }
    }

    /// Calls `f` after every published change. `f` runs on the writer's thread, so it must be
    /// quick and must not touch this store.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        lock(&self.observers).push(Box::new(f));
    }

    /// Changes settings: `f` edits a copy; what changed is written to the file and
    /// published. Nothing changes when `f` fails, or when it touches a setting an
    /// environment variable sets.
    ///
    /// # Errors
    /// [`Error::SetByEnvironment`], an invalid result, write errors, or `f`'s error.
    pub fn update_settings<R>(&self, f: impl FnOnce(&mut Settings) -> Result<R>) -> Result<R> {
        let mut layers_guard = lock(&self.layers);
        if self.get().is_locked() {
            return Err(Error::Locked);
        }
        let old = self.settings();
        let mut new = (*old).clone();
        let r = f(&mut new)?;
        validate_settings(&new, &self.get())?;
        self.apply(&mut layers_guard, &old, &new, None)?;
        Ok(r)
    }

    /// Edits the SABnzbd-shaped view (for the SABnzbd API). Options settings don't cover
    /// are kept in memory only.
    ///
    /// # Errors
    /// [`Error::Locked`] when `misc.config_lock` is set, [`Error::SetByEnvironment`],
    /// [`Error::Invalid`] when validation fails, write errors, or `f`'s error.
    pub fn update<R>(&self, f: impl FnOnce(&mut Config) -> Result<R>) -> Result<R> {
        self.update_inner(f, true)
    }

    /// Like [`ConfigStore::update`] but ignores `misc.config_lock`.
    ///
    /// # Errors
    /// As [`ConfigStore::update`] except for the lock.
    pub fn update_unlocked<R>(&self, f: impl FnOnce(&mut Config) -> Result<R>) -> Result<R> {
        self.update_inner(f, false)
    }

    fn update_inner<R>(
        &self,
        f: impl FnOnce(&mut Config) -> Result<R>,
        respect_lock: bool,
    ) -> Result<R> {
        let mut layers_guard = lock(&self.layers);
        let old = self.get();
        if respect_lock && old.is_locked() {
            return Err(Error::Locked);
        }
        let mut edited = (*old).clone();
        let r = f(&mut edited)?;
        edited.normalize();
        edited.validate()?;
        if edited != *old {
            // Apply only what the edit changed: the SABnzbd view doesn't hold everything
            // settings can (item names, some values), so the rest must stay as it is.
            let to_tree =
                |s: &Settings| serde_json::to_value(s).map_err(|e| Error::Settings(e.to_string()));
            let before = from_legacy(&old);
            let after = from_legacy(&edited);
            let current = self.settings();
            let mut tree = to_tree(&current)?;
            for (p, v) in layers::diff(&to_tree(&before)?, &to_tree(&after)?) {
                if p.first().is_none_or(|s| s != "schedules") {
                    layers::set(&mut tree, &p, v);
                }
            }
            let mut new: Settings =
                serde_json::from_value(tree).map_err(|e| Error::Settings(e.to_string()))?;
            if before.schedules != after.schedules {
                new.schedules = keep_schedule_names(&current.schedules, after.schedules);
            }
            self.apply(&mut layers_guard, &current, &new, Some(edited))?;
        }
        Ok(r)
    }

    /// Writes the difference between `old` and `new` into the file layer and publishes.
    fn apply(
        &self,
        layers: &mut Layers,
        old: &Settings,
        new: &Settings,
        legacy: Option<Config>,
    ) -> Result<()> {
        let to_tree =
            |s: &Settings| serde_json::to_value(s).map_err(|e| Error::Settings(e.to_string()));
        let changes = layers::diff(&to_tree(old)?, &to_tree(new)?);
        if changes.is_empty() {
            if let Some(l) = legacy {
                // Only options outside settings changed: keep them for this run.
                self.publish(new.clone(), l);
            }
            return Ok(());
        }
        if let Some(var) = changes.iter().find_map(|(p, _)| {
            layers
                .env_vars
                .iter()
                .find(|(e, _)| layers::overlaps(e, p))
                .map(|(_, v)| v.clone())
        }) {
            return Err(Error::SetByEnvironment(var));
        }
        let mut file = layers.file.clone();
        for (p, v) in changes {
            layers::set(&mut file, &p, v);
        }
        let effective_settings = effective(&file, &layers.env)?;
        write_settings(&self.path, &file)?;
        layers.file = file;
        let base = legacy.unwrap_or_else(|| (*self.get()).clone());
        let legacy = to_legacy(&effective_settings, &base);
        self.publish(effective_settings, legacy);
        Ok(())
    }

    /// Re-reads the file and the environment, replacing the live settings.
    ///
    /// # Errors
    /// Read or parse errors; the live settings are unchanged then.
    pub fn reload(&self) -> Result<()> {
        let mut layers_guard = lock(&self.layers);
        let file =
            read_settings(&self.path)?.unwrap_or_else(|| Json::Object(serde_json::Map::new()));
        let (env, env_vars) = layers::env_layer(std::env::vars())
            .map_err(|e| Error::Settings(format!("{}: {}", e.var, e.reason)))?;
        let settings = effective(&file, &env)?;
        *layers_guard = Layers {
            file,
            env,
            env_vars,
        };
        let legacy = to_legacy(&settings, &self.get());
        self.publish(settings, legacy);
        Ok(())
    }

    /// `mode=get_config`: the object under `"config"`.
    #[must_use]
    pub fn get_config(&self, section: Option<&str>, keyword: Option<&str>) -> Json {
        self.get().get_config_json(section, keyword, true)
    }

    /// `mode=set_config`: set a plain option (`keyword` + `params["value"]`) or
    /// create/update an item (`keyword` or `params["name"]`). Returns the same
    /// shape as [`ConfigStore::get_config`] for the touched item.
    ///
    /// # Errors
    /// [`Error::Locked`], [`Error::UnknownItem`], [`Error::InvalidValue`],
    /// [`Error::Invalid`] or write errors.
    pub fn set_config(
        &self,
        section: &str,
        keyword: Option<&str>,
        params: &BTreeMap<String, String>,
    ) -> Result<Json> {
        let is_item = crate::config::ITEM_SECTIONS.contains(&section);
        let name = keyword.or_else(|| params.get("name").map(String::as_str));
        let shown = self.update(|cfg| {
            if is_item {
                let n = name.ok_or(Error::UnknownItem)?;
                cfg.set_item(section, n, params)?;
                Ok(Some(if section == "categories" {
                    n.to_lowercase()
                } else {
                    n.to_owned()
                }))
            } else {
                let k = keyword.ok_or(Error::UnknownItem)?;
                let v = params.get("value").ok_or(Error::UnknownItem)?;
                cfg.set_option(section, k, v)?;
                Ok(None)
            }
        })?;
        Ok(self
            .get()
            .get_config_json(Some(section), shown.as_deref().or(keyword), true))
    }

    /// `mode=set_config_default`: reset `[misc]` options to their defaults.
    ///
    /// # Errors
    /// [`Error::Locked`], [`Error::UnknownItem`] or write errors.
    pub fn set_config_default<'a>(
        &self,
        keywords: impl IntoIterator<Item = &'a str>,
    ) -> Result<()> {
        let keywords: Vec<&str> = keywords.into_iter().collect();
        self.update(|cfg| keywords.iter().try_for_each(|k| cfg.reset_option(k)))
    }

    /// `mode=del_config`.
    ///
    /// # Errors
    /// [`Error::Locked`], [`Error::NotImplemented`] or write errors.
    pub fn del_config(&self, section: &str, keyword: &str) -> Result<()> {
        self.update(|cfg| cfg.delete_item(section, keyword))
    }
}

/// The settings file's name.
pub const SETTINGS_FILE: &str = "fenzbd.toml";

const HEADER: &str = "# fenzbd settings. Reference: docs/configuration.md\n\
# Only values that differ from the defaults are listed. Settings made with FENZBD_*\n\
# environment variables take precedence and aren't written here.\n\n";

/// Defaults, overlaid by `file`, overlaid by `env`.
fn effective(file: &Json, env: &Json) -> Result<Settings> {
    let build = |layers: &[&Json]| -> std::result::Result<Settings, serde_json::Error> {
        let mut tree = serde_json::to_value(Settings::default())?;
        for l in layers {
            layers::merge(&mut tree, l);
        }
        layers::complete_items(&mut tree);
        serde_json::from_value(tree)
    };
    build(&[file, env]).map_err(|e| {
        // Say which layer holds the bad value.
        let at = if build(&[file]).is_ok() {
            "a FENZBD_ variable"
        } else {
            "the settings file"
        };
        Error::Settings(format!("{at}: {e}"))
    })
}

/// The checks SABnzbd edits get: item names, the default category, and each item's own
/// rules (a feed needs a URL…).
fn validate_settings(s: &Settings, base: &Config) -> Result<()> {
    let mut problems = Vec::new();
    if !s.categories.contains_key(crate::settings::DEFAULT_CATEGORY) {
        problems.push("the default category can't be removed".to_owned());
    }
    let names = s
        .servers
        .keys()
        .chain(s.categories.keys())
        .chain(s.feeds.keys())
        .chain(s.schedules.keys())
        .chain(s.sorters.keys())
        .chain(s.indexers.keys());
    for name in names {
        if name.trim().is_empty() || name == "*" || name.contains(['[', ']']) || name != name.trim()
        {
            problems.push(format!("{name:?} isn't a valid name"));
        }
    }
    if !problems.is_empty() {
        return Err(Error::Invalid(problems));
    }
    let mut legacy = to_legacy(s, base);
    legacy.normalize();
    legacy.validate()
}

/// `after` (schedules from a SABnzbd edit, named by position) with the names of `current`
/// kept for the schedules at the same positions.
fn keep_schedule_names(
    current: &BTreeMap<String, crate::settings::Schedule>,
    after: BTreeMap<String, crate::settings::Schedule>,
) -> BTreeMap<String, crate::settings::Schedule> {
    let mut names = current.keys().cloned();
    let mut out = BTreeMap::new();
    for (i, (_, schedule)) in after.into_iter().enumerate() {
        let name = names.next().unwrap_or_else(|| {
            (i..)
                .map(crate::settings::legacy::schedule_name)
                .find(|n| !current.contains_key(n))
                .unwrap_or_default()
        });
        out.insert(name, schedule);
    }
    out
}

/// The file's tree; `None` when there is no file.
fn read_settings(path: &Path) -> Result<Option<Json>> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(io_err("read", path, e)),
    };
    let table: toml::Table = toml::from_str(&text).map_err(|e| Error::InvalidFile {
        path: path.to_path_buf(),
        reason: e.to_string(),
    })?;
    serde_json::to_value(table)
        .map(Some)
        .map_err(|e| Error::Settings(e.to_string()))
}

/// Writes `file` (pruned to non-default values) as TOML.
fn write_settings(path: &Path, file: &Json) -> Result<()> {
    let mut tree = file.clone();
    let defaults =
        serde_json::to_value(Settings::default()).map_err(|e| Error::Settings(e.to_string()))?;
    layers::prune(&mut tree, &defaults);
    strip_nulls(&mut tree);
    let table: toml::Table =
        serde_json::from_value(tree).map_err(|e| Error::Settings(e.to_string()))?;
    let body = toml::to_string_pretty(&table).map_err(|e| Error::Settings(e.to_string()))?;
    if let Some(dir) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(|e| io_err("create", dir, e))?;
    }
    write_atomic(path, format!("{HEADER}{body}").as_bytes())
}

/// TOML has no null: an unset optional value is simply absent.
fn strip_nulls(v: &mut Json) {
    if let Json::Object(m) = v {
        m.retain(|_, v| !v.is_null());
        m.values_mut().for_each(strip_nulls);
    }
}

/// Imports `ini` into `path`; returns the file layer.
fn import_ini(ini: &Path, path: &Path) -> Result<Json> {
    let bytes = fs::read(ini).map_err(|e| io_err("read", ini, e))?;
    let mut doc = Document::parse_bytes(&bytes).map_err(|e| Error::InvalidFile {
        path: ini.to_path_buf(),
        reason: e.to_string(),
    })?;
    let (cfg, _) = Config::load(&mut doc)?;
    let file =
        serde_json::to_value(from_legacy(&cfg)).map_err(|e| Error::Settings(e.to_string()))?;
    match write_settings(path, &file) {
        Ok(()) => {
            tracing::info!(from = %ini.display(), to = %path.display(), "imported SABnzbd settings");
        }
        // A read-only folder: use the import for this run.
        Err(e) => tracing::warn!(
            "Imported {} but cannot write {}: {e}",
            ini.display(),
            path.display()
        ),
    }
    Ok(file)
}
