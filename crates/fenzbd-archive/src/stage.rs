//! Safe path handling and the staging directory every extraction goes through.
//!
//! Each extraction attempt writes into a fresh hidden directory inside the destination.
//! Only after an attempt succeeds are its files moved into place (honouring the overwrite
//! policy and `keep_paths`). That keeps the destination clean when an attempt fails halfway
//! (wrong password, CRC error, cancel) and makes retrying with another password trivial.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::error::ExtractError;
use crate::options::OverwritePolicy;

/// Resolve an archive entry name against `base`, refusing anything that could leave it.
///
/// Backslashes count as separators (zip files made on Windows). `..` components, NUL
/// bytes and drive prefixes (a bare `C:` component anywhere, any `X:...` component on
/// Windows) are rejected. Empty and `.` components are dropped, so an absolute name such
/// as `/etc/passwd` is *rebased* under `base` (`base/etc/passwd`) instead of rejected.
/// Returns `None` for names that resolve to nothing or are unsafe.
pub(crate) fn safe_join(base: &Path, entry: &str) -> Option<PathBuf> {
    if entry.contains('\0') {
        return None;
    }
    let normalized = entry.replace('\\', "/");
    let mut out = base.to_path_buf();
    let mut any = false;
    for comp in normalized.split('/') {
        match comp {
            "" | "." => {}
            ".." => return None,
            c => {
                // A drive prefix ("C:") would make `join` replace the base on Windows.
                let drive_like = c.len() >= 2
                    && c.as_bytes()[1] == b':'
                    && c.as_bytes()[0].is_ascii_alphabetic();
                if drive_like && (c.len() == 2 || cfg!(windows)) {
                    return None;
                }
                if cfg!(windows) {
                    out.push(windows_component(c));
                } else {
                    out.push(c);
                }
                any = true;
            }
        }
    }
    // Reject anything `Path` itself considers non-normal (belt and braces).
    let rel = out.strip_prefix(base).ok()?;
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    any.then_some(out)
}

/// Make one path component valid on Windows, as unrar and other extractors do there:
/// characters Windows forbids become `_`, trailing dots and spaces (which Win32 silently
/// strips, so two names could collide) are replaced, and reserved device names (`CON`,
/// `nul.txt`, `COM1`, ...) get a `_` prefix so they cannot open a device.
pub(crate) fn windows_component(c: &str) -> String {
    let mut s: String = c
        .chars()
        .map(|ch| {
            if ch < ' ' || matches!(ch, '<' | '>' | ':' | '"' | '|' | '?' | '*') {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let trimmed = s.trim_end_matches(['.', ' ']).len();
    if trimmed < s.len() {
        let tail = s.len() - trimmed;
        s.truncate(trimmed);
        s.extend(std::iter::repeat_n('_', tail));
    }
    let stem = s
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end()
        .to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || (stem.len() == 4
        && (stem.starts_with("COM") || stem.starts_with("LPT"))
        && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        s.insert(0, '_');
    }
    s
}

/// Fail if `path` exists and is a symlink.
fn refuse_symlink(path: &Path) -> Result<(), ExtractError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.file_type().is_symlink() => Err(ExtractError::PathTraversal {
            entry: path.display().to_string(),
        }),
        Ok(_) | Err(_) => Ok(()),
    }
}

/// Create a staging directory inside `dest` (which must exist).
pub(crate) fn new_stage(dest: &Path) -> io::Result<tempfile::TempDir> {
    tempfile::Builder::new()
        .prefix(".fenzbd-unpack-")
        .tempdir_in(dest)
}

fn unique_name(target: &Path) -> PathBuf {
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = target
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let dir = target.parent().unwrap_or_else(|| Path::new(""));
    (1u32..)
        .map(|n| dir.join(format!("{stem}({n}){ext}")))
        .find(|c| fs::symlink_metadata(c).is_err())
        .unwrap_or_else(|| target.to_path_buf())
}

/// Move everything in `stage` into `dest`. Returns the final paths of the files moved
/// (sorted by their position in the archive tree).
pub(crate) fn commit(
    stage: &Path,
    dest: &Path,
    keep_paths: bool,
    overwrite: OverwritePolicy,
) -> Result<Vec<PathBuf>, ExtractError> {
    preflight(stage, dest, keep_paths, overwrite)?;
    let mut files = Vec::new();
    commit_dir(stage, dest, keep_paths, overwrite, &mut files)?;
    Ok(files)
}

fn conflict(path: &Path, what: &str) -> ExtractError {
    ExtractError::Io(io::Error::new(
        io::ErrorKind::AlreadyExists,
        format!("{what}: {}", path.display()),
    ))
}

/// Check the whole move before doing any of it, so a clash cannot leave `dest`
/// half-committed: a file may not land on an existing directory, a directory may not land
/// on an existing non-directory, and symlinked directories are refused. Existing *files*
/// are handled by the overwrite policy.
fn preflight(
    from: &Path,
    to: &Path,
    keep_paths: bool,
    overwrite: OverwritePolicy,
) -> Result<(), ExtractError> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let target = to.join(entry.file_name());
        let existing = fs::symlink_metadata(&target).ok();
        if ty.is_dir() {
            if keep_paths {
                refuse_symlink(&target)?;
                if existing.as_ref().is_some_and(|m| !m.is_dir()) {
                    return Err(conflict(&target, "a file is in the way of a directory"));
                }
                preflight(&entry.path(), &target, keep_paths, overwrite)?;
            } else {
                preflight(&entry.path(), to, keep_paths, overwrite)?;
            }
        } else if ty.is_file() && existing.as_ref().is_some_and(|m| m.is_dir()) {
            // Skip leaves the directory alone, Rename picks another name.
            if overwrite == OverwritePolicy::Overwrite {
                return Err(conflict(&target, "a directory is in the way of a file"));
            }
        }
    }
    Ok(())
}

fn commit_dir(
    from: &Path,
    to: &Path,
    keep_paths: bool,
    overwrite: OverwritePolicy,
    out: &mut Vec<PathBuf>,
) -> Result<(), ExtractError> {
    let mut entries: Vec<_> = fs::read_dir(from)?.collect::<Result<_, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let ty = entry.file_type()?;
        let name = entry.file_name();
        if ty.is_symlink() {
            tracing::warn!(entry = %name.to_string_lossy(), "skipping symlink in archive");
        } else if ty.is_dir() {
            let sub = if keep_paths {
                refuse_symlink(&to.join(&name))?;
                let d = to.join(&name);
                fs::create_dir_all(&d)?;
                d
            } else {
                to.to_path_buf()
            };
            commit_dir(&entry.path(), &sub, keep_paths, overwrite, out)?;
        } else if ty.is_file() {
            let mut target = to.join(&name);
            if fs::symlink_metadata(&target).is_ok() {
                match overwrite {
                    OverwritePolicy::Overwrite => {
                        // Never removes directories (preflight rejects that case). Removes
                        // a symlink itself, never what it points to.
                        fs::remove_file(&target)?;
                    }
                    OverwritePolicy::Skip => {
                        tracing::debug!(path = %target.display(), "exists, skipping");
                        continue;
                    }
                    OverwritePolicy::Rename => target = unique_name(&target),
                }
            }
            fs::rename(entry.path(), &target)?;
            out.push(target);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_component_rules() {
        assert_eq!(windows_component("plain.mkv"), "plain.mkv");
        assert_eq!(
            windows_component("What? Why: <it>|\"*"),
            "What_ Why_ _it____"
        );
        assert_eq!(windows_component("trailing. "), "trailing__");
        assert_eq!(windows_component("CON"), "_CON");
        assert_eq!(windows_component("nul.txt"), "_nul.txt");
        assert_eq!(windows_component("com1.log"), "_com1.log");
        assert_eq!(windows_component("COM10"), "COM10");
        assert_eq!(windows_component("console"), "console");
        assert_eq!(windows_component("a\u{1}b"), "a_b");
    }

    #[test]
    fn safe_join_accepts_normal_paths() {
        let base = Path::new("/dest");
        assert_eq!(
            safe_join(base, "a/b/c.txt"),
            Some(PathBuf::from("/dest/a/b/c.txt"))
        );
        assert_eq!(
            safe_join(base, "./a//b\\c.txt"),
            Some(PathBuf::from("/dest/a/b/c.txt"))
        );
        assert_eq!(safe_join(base, "dir/"), Some(PathBuf::from("/dest/dir")));
        assert_eq!(
            safe_join(base, "..hidden"),
            Some(PathBuf::from("/dest/..hidden"))
        );
    }

    #[test]
    fn safe_join_rejects_escapes() {
        let base = Path::new("/dest");
        for bad in [
            "../evil",
            "a/../../evil",
            "a/..",
            "..\\evil",
            "a\\..\\..\\evil",
            "C:\\evil",
            "a\0b",
            "",
            "/",
            ".",
        ] {
            assert_eq!(safe_join(base, bad), None, "{bad:?}");
        }
        #[cfg(windows)]
        assert_eq!(safe_join(base, "C:evil"), None);
        #[cfg(not(windows))]
        assert!(safe_join(base, "C:evil").is_some());
        // Absolute paths lose their root rather than escaping.
        assert_eq!(
            safe_join(base, "/etc/passwd"),
            Some(PathBuf::from("/dest/etc/passwd"))
        );
    }

    #[test]
    fn commit_policies() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        fs::create_dir_all(dest.join("sub")).unwrap();
        fs::write(dest.join("a.txt"), "old").unwrap();
        fs::write(dest.join("sub/b.txt"), "old").unwrap();
        let stage = new_stage(&dest).unwrap();
        fs::create_dir_all(stage.path().join("sub")).unwrap();
        fs::write(stage.path().join("a.txt"), "new").unwrap();
        fs::write(stage.path().join("sub/b.txt"), "new").unwrap();

        let files = commit(stage.path(), &dest, true, OverwritePolicy::Skip).unwrap();
        assert!(files.is_empty());
        assert_eq!(fs::read_to_string(dest.join("a.txt")).unwrap(), "old");

        let files = commit(stage.path(), &dest, true, OverwritePolicy::Rename).unwrap();
        assert_eq!(files, [dest.join("a(1).txt"), dest.join("sub/b(1).txt")]);
        assert_eq!(fs::read_to_string(dest.join("a(1).txt")).unwrap(), "new");
    }

    #[test]
    fn commit_overwrite_and_flatten() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path();
        fs::write(dest.join("b.txt"), "old").unwrap();
        let stage = new_stage(dest).unwrap();
        fs::create_dir_all(stage.path().join("sub")).unwrap();
        fs::write(stage.path().join("sub/b.txt"), "new").unwrap();
        let files = commit(stage.path(), dest, false, OverwritePolicy::Overwrite).unwrap();
        assert_eq!(files, [dest.join("b.txt")]);
        assert_eq!(fs::read_to_string(dest.join("b.txt")).unwrap(), "new");
        assert!(!dest.join("sub").exists());
    }

    #[test]
    fn commit_never_removes_directories_and_is_all_or_nothing() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path();
        fs::create_dir_all(dest.join("clash/inner")).unwrap();
        fs::write(dest.join("clash/inner/keep"), "x").unwrap();
        let stage = new_stage(dest).unwrap();
        fs::write(stage.path().join("a.txt"), "new").unwrap();
        fs::write(stage.path().join("clash"), "file").unwrap();
        let err = commit(stage.path(), dest, true, OverwritePolicy::Overwrite).unwrap_err();
        assert!(matches!(err, ExtractError::Io(_)));
        assert!(dest.join("clash/inner/keep").exists());
        assert!(!dest.join("a.txt").exists(), "nothing half-committed");
        // Rename and Skip cope with a directory in the way.
        let files = commit(stage.path(), dest, true, OverwritePolicy::Rename).unwrap();
        assert_eq!(files, [dest.join("a.txt"), dest.join("clash(1)")]);
        // A file in the way of a directory is an error for every policy.
        fs::remove_file(dest.join("clash(1)")).unwrap();
        let stage2 = new_stage(dest).unwrap();
        fs::create_dir_all(stage2.path().join("a.txt")).unwrap();
        fs::write(stage2.path().join("a.txt/f"), "x").unwrap();
        let err = commit(stage2.path(), dest, true, OverwritePolicy::Skip).unwrap_err();
        assert!(matches!(err, ExtractError::Io(_)));
    }

    #[cfg(unix)]
    #[test]
    fn commit_refuses_symlinked_directory_in_destination() {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("dest");
        let outside = t.path().join("outside");
        fs::create_dir_all(&dest).unwrap();
        fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, dest.join("sub")).unwrap();
        let stage = new_stage(&dest).unwrap();
        fs::create_dir_all(stage.path().join("sub")).unwrap();
        fs::write(stage.path().join("sub/evil.txt"), "x").unwrap();
        let err = commit(stage.path(), &dest, true, OverwritePolicy::Overwrite).unwrap_err();
        assert!(matches!(err, ExtractError::PathTraversal { .. }));
        assert!(!outside.join("evil.txt").exists());
    }
}
