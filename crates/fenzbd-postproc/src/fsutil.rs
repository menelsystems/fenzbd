//! Small filesystem helpers shared by the pipeline stages.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fenzbd_nzb::JOB_ADMIN;

/// Folders ignored when listing a job (`IGNORED_FILES_AND_FOLDERS`).
const IGNORED_DIRS: [&str; 3] = ["@eaDir", ".appleDouble", ".DS_Store"];

/// Whether `name` is the job's admin folder.
pub(crate) fn is_admin(name: &str) -> bool {
    name.eq_ignore_ascii_case(JOB_ADMIN)
}

fn is_ignored_dir(name: &str) -> bool {
    IGNORED_DIRS.iter().any(|d| name.eq_ignore_ascii_case(d))
}

/// File name of `path` as a lossy string.
pub(crate) fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Lower-case extension of `path` without the dot (`""` when there is none).
pub(crate) fn ext_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Every regular file below `dir` (recursively, sorted), skipping the admin folder, ignored
/// system folders and `._*` resource forks. Symlinks are not followed.
pub(crate) fn list_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    walk(dir, &mut out);
    out.sort();
    out
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if !is_admin(&name) && !is_ignored_dir(&name) {
                walk(&entry.path(), out);
            }
        } else if ft.is_file() && !name.starts_with("._") {
            out.push(entry.path());
        }
    }
}

/// `path`, or `path.1`, `path.2`, ... for the first name that does not exist.
pub(crate) fn unique_dir(path: &Path) -> PathBuf {
    if path.symlink_metadata().is_err() {
        return path.to_path_buf();
    }
    let name = name_of(path);
    (1..)
        .map(|n| path.with_file_name(format!("{name}.{n}")))
        .find(|p| p.symlink_metadata().is_err())
        .unwrap_or_else(|| path.to_path_buf())
}

/// Move `src` (file or directory) to `dst`. Parent directories of `dst` are created.
///
/// A plain rename is tried first; only when that fails because source and destination are on
/// different devices is the data copied (see [`copy_move`]). Any other error is returned as is.
pub(crate) fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => copy_move(src, dst),
        Err(e) => Err(e),
    }
}

fn tmp_sibling(dst: &Path) -> PathBuf {
    let name = name_of(dst);
    dst.with_file_name(format!(".{name}.{}.fenzbd-move", std::process::id()))
}

/// Copy `src` to a temporary name next to `dst`, flush it to disk, rename it into place and only
/// then delete the source. A failure removes the temporary copy and leaves both the source and
/// any pre-existing destination untouched.
pub(crate) fn copy_move(src: &Path, dst: &Path) -> io::Result<()> {
    let tmp = tmp_sibling(dst);
    let is_dir = src.is_dir();
    let built = if is_dir {
        copy_tree(src, &tmp)
    } else {
        copy_file_synced(src, &tmp)
    };
    let placed = built.and_then(|()| fs::rename(&tmp, dst));
    if let Err(e) = placed {
        let _ = if is_dir {
            fs::remove_dir_all(&tmp)
        } else {
            fs::remove_file(&tmp)
        };
        return Err(e);
    }
    if is_dir {
        fs::remove_dir_all(src)
    } else {
        fs::remove_file(src)
    }
}

fn copy_file_synced(src: &Path, dst: &Path) -> io::Result<()> {
    let mut input = fs::File::open(src)?;
    let mut out = fs::File::create(dst)?;
    io::copy(&mut input, &mut out)?;
    out.sync_all()?;
    fs::set_permissions(dst, input.metadata()?.permissions())
}

fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            copy_file_synced(&entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Remove now-empty parent directories of `removed` files, up to (not including) `base`.
pub(crate) fn remove_empty_parents(base: &Path, removed: &[PathBuf]) {
    for file in removed {
        let mut cur = file.parent();
        while let Some(dir) = cur {
            if dir == base || !dir.starts_with(base) || fs::remove_dir(dir).is_err() {
                break;
            }
            cur = dir.parent();
        }
    }
}

/// Remove every empty directory below `dir` (and `dir` itself when it ends up empty).
pub(crate) fn remove_empty_tree(dir: &Path) {
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty_tree(&e.path());
            }
        }
    }
    let _ = fs::remove_dir(dir);
}

/// Follow directories that hold exactly one entry (`one_file_or_folder`).
pub(crate) fn one_file_or_folder(path: &Path) -> PathBuf {
    let mut cur = path.to_path_buf();
    while cur.is_dir() {
        let Ok(rd) = fs::read_dir(&cur) else { break };
        let entries: Vec<_> = rd.flatten().collect();
        match entries.as_slice() {
            [only] => cur = only.path(),
            _ => break,
        }
    }
    cur
}

/// Apply `permissions` (octal mode) to every directory and file below `dir`, and always strip
/// the executable and set-id bits from files (`set_permissions`). No-op on non-Unix systems.
#[cfg(unix)]
pub(crate) fn set_permissions(dir: &Path, mode: Option<u32>) {
    use std::os::unix::fs::PermissionsExt;
    const XBITS: u32 = 0o6111;
    fn go(path: &Path, mode: Option<u32>) {
        let Ok(rd) = fs::read_dir(path) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if let Some(m) = mode {
                    let _ = fs::set_permissions(&p, fs::Permissions::from_mode(m));
                }
                go(&p, mode);
            } else if ft.is_file() {
                let Ok(meta) = e.metadata() else { continue };
                let current = meta.permissions().mode() & 0o7777;
                let want = mode.unwrap_or(current) & !XBITS;
                if mode.is_some() || want != current {
                    let _ = fs::set_permissions(&p, fs::Permissions::from_mode(want));
                }
            }
        }
    }
    if let Some(m) = mode {
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(m));
    }
    go(dir, mode);
}

/// Like [`set_permissions`] but only for the listed files (nothing else in their folders is
/// touched): used when files share a folder with other jobs.
#[cfg(unix)]
pub(crate) fn set_file_permissions(files: &[PathBuf], mode: Option<u32>) {
    use std::os::unix::fs::PermissionsExt;
    for f in files {
        let Ok(meta) = fs::metadata(f) else { continue };
        if !meta.is_file() {
            continue;
        }
        let current = meta.permissions().mode() & 0o7777;
        let want = mode.unwrap_or(current) & !0o6111;
        if mode.is_some() || want != current {
            let _ = fs::set_permissions(f, fs::Permissions::from_mode(want));
        }
    }
}

/// No-op on non-Unix systems.
#[cfg(not(unix))]
pub(crate) fn set_file_permissions(_files: &[PathBuf], _mode: Option<u32>) {}

/// No-op on non-Unix systems.
#[cfg(not(unix))]
pub(crate) fn set_permissions(_dir: &Path, _mode: Option<u32>) {}

/// Shell-style glob match (`fnmatch`): `*`, `?`, `[set]` and `[!set]`; case-sensitive.
pub(crate) fn fnmatch(pattern: &str, name: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    glob(&p, &n)
}

fn glob(p: &[char], n: &[char]) -> bool {
    match p.first() {
        None => n.is_empty(),
        Some('*') => (0..=n.len()).any(|i| glob(&p[1..], &n[i..])),
        Some('?') => !n.is_empty() && glob(&p[1..], &n[1..]),
        Some('[') => {
            let Some(end) = p.iter().skip(2).position(|c| *c == ']').map(|i| i + 2) else {
                return n.first() == Some(&'[') && glob(&p[1..], &n[1..]);
            };
            let Some(&c) = n.first() else { return false };
            let mut set = &p[1..end];
            let negate = matches!(set.first(), Some('!' | '^'));
            if negate {
                set = &set[1..];
            }
            let mut hit = false;
            let mut i = 0;
            while i < set.len() {
                if i + 2 < set.len() && set[i + 1] == '-' {
                    hit |= (set[i]..=set[i + 2]).contains(&c);
                    i += 3;
                } else {
                    hit |= set[i] == c;
                    i += 1;
                }
            }
            hit != negate && glob(&p[end + 1..], &n[1..])
        }
        Some(&c) => n.first() == Some(&c) && glob(&p[1..], &n[1..]),
    }
}

/// sabnzbd's `format_time_string`: `1 min 5 seconds`, `1 sec`, `0 seconds`.
pub(crate) fn format_duration(d: Duration) -> String {
    fn unit(single: &str, n: u64) -> String {
        let single = if single == "minute" || (single == "second" && n == 1) {
            &single[..3]
        } else {
            single
        };
        if n == 1 {
            single.to_owned()
        } else {
            format!("{single}s")
        }
    }
    let mut secs = d.as_secs();
    let mut parts = Vec::new();
    for (size, name) in [(86_400, "day"), (3600, "hour"), (60, "minute")] {
        let n = secs / size;
        if n >= 1 {
            parts.push(format!("{n} {}", unit(name, n)));
            secs -= n * size;
        }
    }
    if secs > 0 {
        parts.push(format!("{secs} {}", unit("second", secs)));
    }
    if parts.is_empty() {
        parts.push(format!("0 {}", unit("second", 0)));
    }
    parts.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        let f = |s| format_duration(Duration::from_secs(s));
        assert_eq!(f(0), "0 seconds");
        assert_eq!(f(1), "1 sec");
        assert_eq!(f(5), "5 seconds");
        assert_eq!(f(60), "1 min");
        assert_eq!(f(125), "2 mins 5 seconds");
        assert_eq!(f(3661), "1 hour 1 min 1 sec");
        assert_eq!(f(90_000), "1 day 1 hour");
    }

    #[test]
    fn globs() {
        assert!(fnmatch("*.nfo", "a.nfo"));
        assert!(!fnmatch("*.nfo", "a.nfo.bak"));
        assert!(fnmatch("sample*", "sample.mkv"));
        assert!(fnmatch("a?c", "abc"));
        assert!(fnmatch("[a-c]x", "bx"));
        assert!(!fnmatch("[!a-c]x", "bx"));
        assert!(fnmatch("sub/*.txt", "sub/a.txt"));
        assert!(fnmatch("[", "["));
    }

    #[test]
    fn copy_move_files_and_dirs() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("src.bin");
        fs::write(&src, b"data").unwrap();
        let dst = d.path().join("out/dst.bin");
        fs::create_dir_all(dst.parent().unwrap()).unwrap();
        copy_move(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"data");

        let dir = d.path().join("tree");
        fs::create_dir_all(dir.join("a/b")).unwrap();
        fs::write(dir.join("a/b/f.txt"), b"x").unwrap();
        let dst = d.path().join("out/tree2");
        copy_move(&dir, &dst).unwrap();
        assert!(!dir.exists());
        assert_eq!(fs::read(dst.join("a/b/f.txt")).unwrap(), b"x");
        let leftovers: Vec<_> = ls_names(&d.path().join("out"));
        assert_eq!(leftovers, ["dst.bin", "tree2"], "no temp files");
    }

    #[test]
    fn failed_copy_move_keeps_existing_destination() {
        let d = tempfile::tempdir().unwrap();
        let dst = d.path().join("dst.bin");
        fs::write(&dst, b"precious").unwrap();
        assert!(copy_move(&d.path().join("missing"), &dst).is_err());
        assert_eq!(fs::read(&dst).unwrap(), b"precious");
        assert_eq!(ls_names(d.path()), ["dst.bin"]);
    }

    fn ls_names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn unique() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("job");
        assert_eq!(unique_dir(&p), p);
        fs::create_dir(&p).unwrap();
        assert_eq!(unique_dir(&p), d.path().join("job.1"));
    }
}
