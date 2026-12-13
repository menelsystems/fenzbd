//! Config file location and directory option resolution.
//!
//! sabnzbd resolves relative directory options against one of two roots: the
//! *home* directory (download/complete/script/backup/... dirs) and the
//! *lcldata* directory (the folder holding the ini: admin and log dirs).

use std::path::{Component, Path, PathBuf};

use crate::config::Config;
use crate::consts::DEF_INI_FILE;
use crate::schema::MiscConfig;

/// Operating system families with distinct default profile layouts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    /// Linux and other Unix.
    Unix,
    /// macOS.
    MacOs,
    /// Windows.
    Windows,
}

impl Os {
    /// The OS this binary was compiled for.
    #[must_use]
    pub fn current() -> Os {
        if cfg!(windows) {
            Os::Windows
        } else if cfg!(target_os = "macos") {
            Os::MacOs
        } else {
            Os::Unix
        }
    }
}

/// Where the ini lives and the two resolution roots.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PathRoots {
    /// Full path to `sabnzbd.ini`.
    pub ini: PathBuf,
    /// Root for relative user-facing directories.
    pub home: PathBuf,
    /// Root for relative internal directories (admin, logs).
    pub lcldata: PathBuf,
}

/// Default profile layout for an OS (`get_user_profile_paths`).
///
/// `home` is the user's home directory; `local_app_data` is `%LOCALAPPDATA%`
/// on Windows (falls back to `<home>\AppData\Local`).
#[must_use]
pub fn profile_roots(os: Os, home: &Path, local_app_data: Option<&Path>) -> PathRoots {
    let lcldata = match os {
        Os::Unix => home.join(".sabnzbd"),
        Os::MacOs => home
            .join("Library")
            .join("Application Support")
            .join("SABnzbd"),
        Os::Windows => local_app_data
            .map_or_else(|| home.join("AppData").join("Local"), Path::to_path_buf)
            .join("sabnzbd"),
    };
    PathRoots {
        ini: lcldata.join(DEF_INI_FILE),
        home: home.to_path_buf(),
        lcldata,
    }
}

fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

/// The default config location of this platform, or `None` without a home directory.
#[must_use]
pub fn default_config_path() -> Option<PathBuf> {
    default_roots().map(|r| r.ini)
}

/// Default roots: from `FENZBD_CONFIG` (a settings file or its folder) when set, else this
/// platform's default; `None` without either a home directory or the variable.
#[must_use]
pub fn default_roots() -> Option<PathRoots> {
    if let Some(p) = std::env::var_os("FENZBD_CONFIG").filter(|p| !p.is_empty()) {
        return Some(PathRoots::for_ini(&evaluate_ini_path(Path::new(&p))));
    }
    let home = home_dir()?;
    let lad = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    Some(profile_roots(Os::current(), &home, lad.as_deref()))
}

/// Interpret a `-f/--config-file` argument (`evaluate_inipath`).
///
/// A directory means `<dir>/sabnzbd.ini`; an existing file (or one with a
/// `.bak`) is used as given; otherwise a name with an extension is a file and
/// anything else is a directory.
#[must_use]
pub fn evaluate_ini_path(arg: &Path) -> PathBuf {
    let path = std::path::absolute(arg).unwrap_or_else(|_| arg.to_path_buf());
    let path = normalize(&path);
    if path.is_dir() {
        return path.join(DEF_INI_FILE);
    }
    let mut bak = path.clone().into_os_string();
    bak.push(".bak");
    if path.is_file() || Path::new(&bak).is_file() {
        return path;
    }
    let has_ext = path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.find('.').is_some_and(|i| i >= 1));
    if has_ext {
        path
    } else {
        path.join(DEF_INI_FILE)
    }
}

impl PathRoots {
    /// Roots for an explicitly chosen ini: home and lcldata are both the ini's folder
    /// (sabnzbd: `DIR_HOME = dirname(ini)` for non-default locations).
    #[must_use]
    pub fn for_ini(ini: &Path) -> PathRoots {
        let dir = ini.parent().map_or_else(PathBuf::new, Path::to_path_buf);
        PathRoots {
            ini: ini.to_path_buf(),
            home: dir.clone(),
            lcldata: dir,
        }
    }
}

/// Lexically normalise a path (`.`/`..`, duplicate separators) like `os.path.normpath`.
#[must_use]
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                let popped =
                    matches!(out.components().next_back(), Some(Component::Normal(_))) && out.pop();
                if !popped
                    && !matches!(
                        out.components().next_back(),
                        Some(Component::RootDir | Component::Prefix(_))
                    )
                {
                    out.push("..");
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Resolve a directory option against `loc` (`real_path`): whitespace trimmed,
/// `~/` expanded to `$HOME` (not on Windows), relative joined to `loc`, result normalised.
#[must_use]
pub fn real_path(loc: &Path, path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    let text = text.trim();
    if text.is_empty() {
        return normalize(loc);
    }
    if !cfg!(windows)
        && let Some(rest) = text.strip_prefix("~/")
        && let Some(h) = home_dir()
    {
        return normalize(&h.join(rest));
    }
    let p = Path::new(text);
    if p.is_absolute() {
        normalize(p)
    } else {
        normalize(&loc.join(p))
    }
}

/// Absolute directories derived from the directory options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedPaths {
    /// Incomplete downloads.
    pub download_dir: PathBuf,
    /// Finished jobs.
    pub complete_dir: PathBuf,
    /// Post-processing scripts (`None` when unset).
    pub script_dir: Option<PathBuf>,
    /// Email templates (`None` when unset).
    pub email_dir: Option<PathBuf>,
    /// Config backups (`None` when unset: falls back to the complete dir).
    pub backup_dir: Option<PathBuf>,
    /// Watched folder (`None` when unset).
    pub dirscan_dir: Option<PathBuf>,
    /// Password file (`None` when unset).
    pub password_file: Option<PathBuf>,
    /// NZB backup folder (`None` when unset).
    pub nzb_backup_dir: Option<PathBuf>,
    /// Admin (state) folder.
    pub admin_dir: PathBuf,
    /// Log folder.
    pub log_dir: PathBuf,
    /// HTTPS certificate (relative to the admin dir).
    pub https_cert: PathBuf,
    /// HTTPS key (relative to the admin dir).
    pub https_key: PathBuf,
    /// HTTPS chain (`None` when unset).
    pub https_chain: Option<PathBuf>,
}

impl Config {
    /// Resolve every directory option against the roots (`set_root_folders`).
    #[must_use]
    pub fn resolved_paths(&self, roots: &PathRoots) -> ResolvedPaths {
        let m: &MiscConfig = &self.misc;
        let opt = |root: &Path, p: &Path| (!p.as_os_str().is_empty()).then(|| real_path(root, p));
        let admin_dir = real_path(&roots.lcldata, &m.admin_dir);
        ResolvedPaths {
            download_dir: real_path(&roots.home, &m.download_dir),
            complete_dir: real_path(&roots.home, &m.complete_dir),
            script_dir: opt(&roots.home, &m.script_dir),
            email_dir: opt(&roots.home, &m.email_dir),
            backup_dir: opt(&roots.home, &m.backup_dir),
            dirscan_dir: opt(&roots.home, &m.dirscan_dir),
            password_file: opt(&roots.home, &m.password_file),
            nzb_backup_dir: opt(&roots.lcldata, &m.nzb_backup_dir),
            log_dir: real_path(&roots.lcldata, &m.log_dir),
            https_cert: real_path(&admin_dir, &m.https_cert),
            https_key: real_path(&admin_dir, &m.https_key),
            https_chain: opt(&admin_dir, &m.https_chain),
            admin_dir,
        }
    }

    /// Destination folder of a category: its `dir` (without trailing `*`) under
    /// the complete dir; the complete dir itself when `dir` is empty.
    #[must_use]
    pub fn category_path(&self, roots: &PathRoots, category: &str) -> PathBuf {
        let complete = real_path(&roots.home, &self.misc.complete_dir);
        let cat = self.category(category);
        real_path(&complete, &cat.dir_without_star())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_layouts() {
        let home = Path::new("/home/u");
        assert_eq!(
            profile_roots(Os::Unix, home, None).ini,
            Path::new("/home/u/.sabnzbd/sabnzbd.ini")
        );
        assert_eq!(
            profile_roots(Os::MacOs, home, None).ini,
            Path::new("/home/u/Library/Application Support/SABnzbd/sabnzbd.ini")
        );
        let w = profile_roots(
            Os::Windows,
            Path::new("C:/Users/u"),
            Some(Path::new("C:/L")),
        );
        assert_eq!(w.lcldata, Path::new("C:/L/sabnzbd"));
        assert_eq!(w.home, Path::new("C:/Users/u"));
    }

    #[test]
    fn normalize_cases() {
        assert_eq!(normalize(Path::new("/a/./b/../c//d")), Path::new("/a/c/d"));
        assert_eq!(normalize(Path::new("a/../..")), Path::new(".."));
        assert_eq!(normalize(Path::new("/..")), Path::new("/"));
        assert_eq!(normalize(Path::new("")), Path::new("."));
    }

    #[test]
    fn real_path_rules() {
        let loc = Path::new("/data");
        assert_eq!(
            real_path(loc, Path::new(" Downloads/complete ")),
            Path::new("/data/Downloads/complete")
        );
        assert_eq!(real_path(loc, Path::new("/abs/../x")), Path::new("/x"));
        assert_eq!(real_path(loc, Path::new("")), Path::new("/data"));
        assert_eq!(real_path(loc, Path::new("../up")), Path::new("/up"));
    }

    #[test]
    fn ini_path_evaluation() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        assert_eq!(evaluate_ini_path(d), normalize(d).join("sabnzbd.ini"));
        let f = d.join("my.ini");
        assert_eq!(evaluate_ini_path(&f), normalize(&f));
        let noext = d.join("cfgdir");
        assert_eq!(
            evaluate_ini_path(&noext),
            normalize(&noext).join("sabnzbd.ini")
        );
        std::fs::write(d.join("plain"), "x").unwrap();
        assert_eq!(
            evaluate_ini_path(&d.join("plain")),
            normalize(&d.join("plain"))
        );
    }

    #[test]
    fn resolved_defaults() {
        let cfg = Config::default();
        let roots = PathRoots {
            ini: "/h/.sabnzbd/sabnzbd.ini".into(),
            home: "/h".into(),
            lcldata: "/h/.sabnzbd".into(),
        };
        let r = cfg.resolved_paths(&roots);
        assert_eq!(r.download_dir, Path::new("/h/Downloads/incomplete"));
        assert_eq!(r.complete_dir, Path::new("/h/Downloads/complete"));
        assert_eq!(r.admin_dir, Path::new("/h/.sabnzbd/admin"));
        assert_eq!(r.log_dir, Path::new("/h/.sabnzbd/logs"));
        assert_eq!(r.https_cert, Path::new("/h/.sabnzbd/admin/server.cert"));
        assert_eq!(r.script_dir, None);
        assert_eq!(r.https_chain, None);
        assert_eq!(
            cfg.category_path(&roots, "nonexistent"),
            Path::new("/h/Downloads/complete")
        );
    }
}
