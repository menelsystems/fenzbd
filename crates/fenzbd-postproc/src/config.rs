//! Post-processing settings, mapped from [`fenzbd_config::Config`].

use std::path::{Path, PathBuf};

use fenzbd_config::{Config, PathRoots};
use fenzbd_nzb::FsRules;
use fenzbd_sorting::{SortType, Sorter, from_units};

/// Where a category's finished jobs go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryDir {
    /// Category name (`*` is the default category).
    pub name: String,
    /// Folder relative to the complete dir, without a trailing `*`. Empty when unset.
    pub dir: PathBuf,
    /// The configured folder ended in `*`: files go directly into it, without a job folder.
    pub no_job_folder: bool,
}

/// What the user script learns about the program (`SAB_PROGRAM_DIR`, `SAB_API_KEY`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScriptEnv {
    /// `SAB_PROGRAM_DIR`.
    pub program_dir: String,
    /// `SAB_API_KEY`.
    pub api_key: String,
    /// `SAB_API_URL` (`<browser url>/api`).
    pub api_url: String,
    /// `SAB_VERSION`.
    pub version: String,
}

/// Everything the post-processor reads from the configuration. Build it with
/// [`PostConfig::from_config`]; every field is public so tests and embedders can tweak it.
#[derive(Debug, Clone)]
pub struct PostConfig {
    /// Root of finished downloads.
    pub complete_dir: PathBuf,
    /// Folder holding user scripts.
    pub script_dir: Option<PathBuf>,
    /// File with one candidate archive password per line.
    pub password_file: Option<PathBuf>,
    /// Per-category destination folders.
    pub categories: Vec<CategoryDir>,
    /// Configured sorters.
    pub sorters: Vec<Sorter>,
    /// `enable_season_sorting`.
    pub enable_season_sorting: bool,

    /// `enable_unrar`.
    pub enable_unrar: bool,
    /// `enable_7zip` (also gates zip).
    pub enable_7zip: bool,
    /// `enable_filejoin`.
    pub enable_filejoin: bool,
    /// `enable_tsjoin`.
    pub enable_tsjoin: bool,
    /// `enable_recursive`: unpack archives found inside unpacked archives.
    pub enable_recursive: bool,
    /// `flat_unpack`: extract without folder structure.
    pub flat_unpack: bool,
    /// `overwrite_files`: replace existing files instead of renaming.
    pub overwrite_files: bool,

    /// `safe_postproc`: do not unpack/move when verification or unpacking failed.
    pub safe_postproc: bool,
    /// `folder_rename`: work in `_UNPACK_<name>` and rename at the end.
    pub folder_rename: bool,
    /// `ignore_samples`: delete sample files.
    pub ignore_samples: bool,
    /// `deobfuscate_final_filenames`.
    pub deobfuscate_final_filenames: bool,
    /// `process_unpacked_par2`: use par2 files in the output to restore file names.
    pub process_unpacked_par2: bool,
    /// `enable_par_cleanup`: delete par2 files after a successful verify/repair.
    pub enable_par_cleanup: bool,
    /// `sfv_check`.
    pub sfv_check: bool,
    /// `script_can_fail`: a failing user script fails the job.
    pub script_can_fail: bool,

    /// `quick_check_ext_ignore` (lower case, no dot).
    pub quick_check_ext_ignore: Vec<String>,
    /// `cleanup_list` entries.
    pub cleanup_list: Vec<String>,
    /// `unwanted_extensions`.
    pub unwanted_extensions: Vec<String>,
    /// `unwanted_extensions_mode`: `0` blacklist, `1` whitelist.
    pub unwanted_extensions_mode: u8,
    /// `action_on_unwanted_extensions`: `0` off, `1` pause, `2` abort. Post-processing only
    /// distinguishes "off" from "on", and `2` from the rest (it fails the job).
    pub action_on_unwanted_extensions: u8,
    /// `ext_rename_ignore`: extensions deobfuscation treats as known.
    pub ext_rename_ignore: Vec<String>,
    /// `permissions` as a mode, `None` when unset.
    pub permissions: Option<u32>,
    /// `nomedia_marker`: name of a marker file created in the job folder while it is unpacked.
    pub marker_file: String,
    /// `req_completion_rate`.
    pub req_completion_rate: f64,
    /// Name sanitising rules (`sanitize_safe`, `max_foldername_length`).
    pub fs_rules: FsRules,
    /// Memory budget for par2 repair, in bytes.
    pub par2_memory_limit: usize,
    /// Explicit `unrar` binary (`None`: `FENZBD_UNRAR`, then `PATH`).
    pub unrar: Option<PathBuf>,
    /// `nice` parameters for user scripts.
    pub nice: String,
    /// `ionice` parameters for user scripts.
    pub ionice: String,
    /// Values exposed to user scripts.
    pub script_env: ScriptEnv,
}

impl PostConfig {
    /// Map the typed configuration. `roots` resolves relative directory options.
    #[must_use]
    pub fn from_config(cfg: &Config, roots: &PathRoots) -> Self {
        let m = &cfg.misc;
        let paths = cfg.resolved_paths(roots);
        let lower = |v: &[String]| -> Vec<String> {
            v.iter()
                .map(|s| s.trim().to_lowercase())
                .filter(|s| !s.is_empty())
                .collect()
        };
        let categories = cfg
            .categories
            .iter()
            .map(|c| CategoryDir {
                name: c.name.clone(),
                dir: c.dir_without_star(),
                no_job_folder: c.no_job_folder(),
            })
            .collect();
        let sorters = cfg
            .sorters
            .iter()
            .map(|s| Sorter {
                name: s.name.clone(),
                order: u32::try_from(s.order).unwrap_or(0),
                min_size: from_units(&s.min_size),
                multipart_label: s.multipart_label.clone(),
                sort_string: s.sort_string.clone(),
                sort_cats: s.sort_cats.clone(),
                sort_type: s
                    .sort_type
                    .iter()
                    .filter_map(|t| SortType::from_code(t.as_i64()))
                    .collect(),
                is_active: s.is_active,
            })
            .collect();
        let host = if m.host == "0.0.0.0" || m.host == "::" {
            "localhost"
        } else {
            m.host.as_str()
        };
        let (scheme, port) = if m.enable_https && !m.https_port.is_empty() {
            ("https", m.https_port.clone())
        } else {
            ("http", m.port.to_string())
        };
        let url_base = m.url_base.trim_end_matches('/');
        PostConfig {
            complete_dir: paths.complete_dir,
            script_dir: paths.script_dir,
            password_file: paths.password_file,
            categories,
            sorters,
            enable_season_sorting: m.enable_season_sorting,
            enable_unrar: m.enable_unrar,
            enable_7zip: m.enable_7zip,
            enable_filejoin: m.enable_filejoin,
            enable_tsjoin: m.enable_tsjoin,
            enable_recursive: m.enable_recursive,
            flat_unpack: m.flat_unpack,
            overwrite_files: m.overwrite_files,
            safe_postproc: m.safe_postproc,
            folder_rename: m.folder_rename,
            ignore_samples: m.ignore_samples,
            deobfuscate_final_filenames: m.deobfuscate_final_filenames,
            process_unpacked_par2: m.process_unpacked_par2,
            enable_par_cleanup: m.enable_par_cleanup,
            sfv_check: m.sfv_check,
            script_can_fail: m.script_can_fail,
            quick_check_ext_ignore: lower(&m.quick_check_ext_ignore),
            cleanup_list: lower(&m.cleanup_list),
            unwanted_extensions: lower(&m.unwanted_extensions),
            unwanted_extensions_mode: u8::from(m.unwanted_extensions_mode != 0),
            action_on_unwanted_extensions: u8::try_from(m.action_on_unwanted_extensions)
                .unwrap_or(0),
            ext_rename_ignore: lower(&m.ext_rename_ignore),
            permissions: parse_permissions(&m.permissions),
            marker_file: m.nomedia_marker.clone(),
            req_completion_rate: m.req_completion_rate,
            fs_rules: FsRules {
                windows_safe: cfg!(windows) || m.sanitize_safe,
                max_folder_len: usize::try_from(m.max_foldername_length).unwrap_or(246),
                ..FsRules::default()
            },
            par2_memory_limit: 256 * 1024 * 1024,
            unrar: None,
            nice: m.nice.clone(),
            ionice: m.ionice.clone(),
            script_env: ScriptEnv {
                program_dir: std::env::current_exe()
                    .ok()
                    .and_then(|p| p.parent().map(|p| p.display().to_string()))
                    .unwrap_or_default(),
                api_key: m.api_key.expose().to_owned(),
                api_url: format!("{scheme}://{host}:{port}{url_base}/api"),
                version: env!("CARGO_PKG_VERSION").to_owned(),
            },
        }
    }

    /// Settings with every option at its sabnzbd default and `complete_dir` as the destination.
    /// Intended for tests and embedding.
    #[must_use]
    pub fn new(complete_dir: impl Into<PathBuf>) -> Self {
        let complete_dir = complete_dir.into();
        let roots = PathRoots::for_ini(&complete_dir.join("sabnzbd.ini"));
        let mut cfg = Self::from_config(&Config::default(), &roots);
        cfg.complete_dir = complete_dir;
        cfg
    }

    /// Category settings for `name`, falling back to the default `*` category.
    #[must_use]
    pub fn category(&self, name: &str) -> Option<&CategoryDir> {
        self.categories
            .iter()
            .find(|c| c.name == name)
            .or_else(|| self.categories.iter().find(|c| c.name == "*"))
    }

    /// Folder (inside the complete dir) and job-folder flag for a category. An unset folder
    /// falls back to the default category's.
    pub(crate) fn category_target(&self, name: &str) -> (PathBuf, bool) {
        let default = self.categories.iter().find(|c| c.name == "*");
        let cat = self.category(name);
        // Category folders may be absolute (a deliberate way to send a category to another
        // disk) but never climb out of their parent with `..`.
        let safe = |d: &PathBuf| {
            let ok = !d
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir));
            if !ok {
                tracing::warn!(dir = %d.display(), "category folder contains `..`, ignoring it");
            }
            ok
        };
        let dir = cat
            .map(|c| c.dir.clone())
            .filter(|d| !d.as_os_str().is_empty() && safe(d))
            .or_else(|| default.map(|c| c.dir.clone()))
            .unwrap_or_default();
        let flat = cat.is_some_and(|c| c.no_job_folder && !c.dir.as_os_str().is_empty())
            || (cat.is_some_and(|c| c.dir.as_os_str().is_empty())
                && default.is_some_and(|c| c.no_job_folder));
        (dir, flat)
    }

    /// Whether `ext` (lower case, no dot) is in the user's ignore list for quick check.
    pub(crate) fn quick_check_ignored(&self, path: &Path) -> bool {
        let ext = crate::fsutil::ext_of(path);
        !ext.is_empty() && self.quick_check_ext_ignore.contains(&ext)
    }
}

/// Parse an octal `permissions` option; empty, invalid or zero values mean "unset".
fn parse_permissions(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    u32::from_str_radix(s, 8)
        .ok()
        .filter(|m| *m != 0 && *m <= 0o7777)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_sabnzbd() {
        let c = PostConfig::new("/tmp/complete");
        assert!(c.safe_postproc && c.folder_rename && c.enable_recursive);
        assert!(!c.ignore_samples && !c.flat_unpack);
        assert_eq!(c.quick_check_ext_ignore, ["nfo", "sfv", "srr"]);
        assert!(c.cleanup_list.is_empty());
        assert_eq!(c.permissions, None);
        assert_eq!(c.complete_dir, Path::new("/tmp/complete"));
    }

    #[test]
    fn category_dir_escapes() {
        let mut c = PostConfig::new("/tmp/complete");
        c.categories = vec![
            CategoryDir {
                name: "*".into(),
                dir: PathBuf::new(),
                no_job_folder: false,
            },
            CategoryDir {
                name: "up".into(),
                dir: PathBuf::from("../evil"),
                no_job_folder: false,
            },
            CategoryDir {
                name: "abs".into(),
                dir: PathBuf::from("/mnt/other"),
                no_job_folder: false,
            },
        ];
        assert_eq!(c.category_target("up").0, PathBuf::new());
        assert_eq!(c.category_target("abs").0, PathBuf::from("/mnt/other"));
    }

    #[test]
    fn permissions_parse() {
        assert_eq!(parse_permissions("755"), Some(0o755));
        assert_eq!(parse_permissions(""), None);
        assert_eq!(parse_permissions("0"), None);
        assert_eq!(parse_permissions("999"), None);
    }

    #[test]
    fn category_dirs() {
        let mut cfg = Config::default();
        cfg.categories.retain(|c| c.name == "*");
        cfg.categories.push(fenzbd_config::Category {
            name: "tv".into(),
            dir: PathBuf::from("TV"),
            ..fenzbd_config::Category::default()
        });
        cfg.categories.push(fenzbd_config::Category {
            name: "flat".into(),
            dir: PathBuf::from("Flat*"),
            ..fenzbd_config::Category::default()
        });
        let roots = PathRoots::for_ini(Path::new("/x/sabnzbd.ini"));
        let c = PostConfig::from_config(&cfg, &roots);
        assert_eq!(c.category_target("tv"), (PathBuf::from("TV"), false));
        assert_eq!(c.category_target("flat"), (PathBuf::from("Flat"), true));
        assert_eq!(c.category_target("unknown"), (PathBuf::new(), false));
    }
}
