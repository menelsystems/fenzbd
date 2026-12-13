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

use crate::config::{Config, LoadReport};
use crate::error::{Error, Result};
use crate::ini::Document;

/// Owner of the config file and the live typed config.
pub struct ConfigStore {
    path: PathBuf,
    doc: Mutex<Document>,
    current: RwLock<Arc<Config>>,
    observers: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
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

/// Read and parse a file; `Ok(None)` when it does not exist.
fn read_doc(path: &Path) -> Result<Option<std::result::Result<Document, Error>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(Document::parse_bytes(&bytes))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_err("read", path, e)),
    }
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
    /// Load the config at `path`, creating a default file (with fresh
    /// `api_key`/`nzb_key`) if there is none.
    ///
    /// Recovery follows sabnzbd: a missing file is restored from `<path>.bak`
    /// when that exists; a file that fails to parse is replaced by the backup if
    /// the backup parses. Migrations and generated keys are saved immediately.
    ///
    /// # Errors
    /// I/O errors, [`Error::UnsupportedVersion`], or [`Error::InvalidFile`] when
    /// neither the file nor its backup is usable.
    pub fn open(path: impl Into<PathBuf>) -> Result<ConfigStore> {
        let path = path.into();
        let bak = bak_path(&path);
        let mut doc = match read_doc(&path)? {
            Some(Ok(doc)) => doc,
            Some(Err(first)) => match read_doc(&bak)? {
                Some(Ok(doc)) => {
                    tracing::warn!(path = %path.display(), "config unreadable ({first}); restoring backup");
                    fs::copy(&bak, &path).map_err(|e| io_err("restore", &path, e))?;
                    doc
                }
                _ => {
                    return Err(Error::InvalidFile {
                        path,
                        reason: first.to_string(),
                    });
                }
            },
            None => match read_doc(&bak)? {
                Some(Ok(doc)) => {
                    tracing::warn!(path = %path.display(), "config missing; restoring backup");
                    fs::copy(&bak, &path).map_err(|e| io_err("restore", &path, e))?;
                    doc
                }
                _ => Document::new(),
            },
        };
        let is_new = !path.exists();
        let (cfg, report) = Config::load(&mut doc)?;
        let store = ConfigStore {
            path,
            doc: Mutex::new(doc),
            current: RwLock::new(Arc::new(cfg)),
            observers: Mutex::default(),
        };
        if is_new {
            if let Some(dir) = store.path.parent().filter(|p| !p.as_os_str().is_empty()) {
                fs::create_dir_all(dir).map_err(|e| io_err("create", dir, e))?;
            }
            store.save_all()?;
        } else if report.needs_save() {
            store.save_partial()?;
        }
        Ok(store)
    }

    /// Open the config at the platform default location.
    ///
    /// # Errors
    /// As [`ConfigStore::open`]; also fails without a home directory.
    pub fn open_default() -> Result<ConfigStore> {
        let path = crate::paths::default_config_path().ok_or_else(|| {
            io_err(
                "locate",
                Path::new("sabnzbd.ini"),
                std::io::Error::new(std::io::ErrorKind::NotFound, "no home directory"),
            )
        })?;
        Self::open(path)
    }

    /// The config file path.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The current config (cheap `Arc` clone; never blocks on writers for long).
    #[must_use]
    pub fn get(&self) -> Arc<Config> {
        Arc::clone(&self.current.read().unwrap_or_else(PoisonError::into_inner))
    }

    fn publish(&self, cfg: Config) {
        *self.current.write().unwrap_or_else(PoisonError::into_inner) = Arc::new(cfg);
        for f in lock(&self.observers).iter() {
            f();
        }
    }

    /// Calls `f` after every published change. `f` runs on the writer's thread, so it must be
    /// quick and must not touch this store.
    pub fn on_change(&self, f: impl Fn() + Send + Sync + 'static) {
        lock(&self.observers).push(Box::new(f));
    }

    fn save_all(&self) -> Result<()> {
        let cfg = self.get();
        let mut doc = lock(&self.doc);
        cfg.write_to(&mut doc, true)?;
        write_atomic(&self.path, doc.render().as_bytes())
    }

    fn save_partial(&self) -> Result<()> {
        let cfg = self.get();
        let mut doc = lock(&self.doc);
        cfg.write_to(&mut doc, false)?;
        write_atomic(&self.path, doc.render().as_bytes())
    }

    /// Edit the config: `f` mutates a copy which is normalised and validated,
    /// written to disk and then published. If `f` returns `Err`, or anything later
    /// fails, nothing is written or published.
    ///
    /// # Errors
    /// [`Error::Locked`] when `misc.config_lock` is set (see [`ConfigStore::update_unlocked`]),
    /// [`Error::Invalid`] when validation fails, or write errors.
    pub fn update<R>(&self, f: impl FnOnce(&mut Config) -> Result<R>) -> Result<R> {
        self.update_inner(f, true)
    }

    /// Like [`ConfigStore::update`] but ignores `misc.config_lock` (for internal
    /// changes such as clearing the lock itself).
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
        let mut doc_guard = lock(&self.doc);
        let old = self.get();
        if respect_lock && old.is_locked() {
            return Err(Error::Locked);
        }
        let mut new = (*old).clone();
        // All-or-nothing: an error from the closure discards the edited copy.
        let r = f(&mut new)?;
        new.normalize();
        new.validate()?;
        if new != *old {
            let mut doc = doc_guard.clone();
            new.write_to(&mut doc, false)?;
            let text = doc.render();
            if text != doc_guard.render() {
                write_atomic(&self.path, text.as_bytes())?;
            }
            *doc_guard = doc;
            self.publish(new);
        }
        Ok(r)
    }

    /// Re-read the file from disk, replacing the live config. Returns what the
    /// load step did (migrations, generated keys).
    ///
    /// # Errors
    /// Read or parse errors; the live config is unchanged then.
    pub fn reload(&self) -> Result<LoadReport> {
        let mut doc = match read_doc(&self.path)? {
            Some(Ok(d)) => d,
            Some(Err(e)) => {
                return Err(Error::InvalidFile {
                    path: self.path.clone(),
                    reason: e.to_string(),
                });
            }
            None => Document::new(),
        };
        let (cfg, report) = Config::load(&mut doc)?;
        *lock(&self.doc) = doc;
        self.publish(cfg);
        if report.needs_save() {
            self.save_partial()?;
        }
        Ok(report)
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
