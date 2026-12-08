//! File cleanup: `cleanup_list`, unwanted extensions, samples.

use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::fsutil::{ext_of, fnmatch, name_of, remove_empty_parents, remove_empty_tree};

/// Delete the files in `files` that match an entry of `entries` (`cleanup_list`), returning the
/// removed paths. Paths are matched relative to `base`.
///
/// Entry kinds: a bare extension (`nfo`, `.nfo`), a glob on the file name (`*.sample.*`) or a glob
/// on the relative path (`extras/*`). Entries containing `..` are ignored, and with `skip_nzb`
/// so are entries ending in `nzb`.
pub(crate) fn cleanup_list(
    files: &[PathBuf],
    base: &Path,
    entries: &[String],
    skip_nzb: bool,
) -> Vec<PathBuf> {
    let entries: Vec<String> = entries
        .iter()
        .map(|e| e.trim().to_lowercase())
        .filter(|e| !e.is_empty() && !e.contains("..") && !(skip_nzb && e.ends_with("nzb")))
        .collect();
    let mut removed = Vec::new();
    if entries.is_empty() {
        return removed;
    }
    for file in files {
        if !file.is_file() {
            continue;
        }
        let name = name_of(file).to_lowercase();
        let rel = file
            .strip_prefix(base)
            .unwrap_or(file)
            .to_string_lossy()
            .replace('\\', "/")
            .to_lowercase();
        let hit = entries.iter().any(|e| {
            if !e.contains(['.', '/', '\\']) {
                let ext = ext_of(file);
                ext == *e || name == format!(".{e}")
            } else if e.contains(['/', '\\']) {
                fnmatch(&e.replace('\\', "/"), &rel)
            } else if let Some(pure) = e.strip_prefix('.').filter(|p| !p.contains('.')) {
                ext_of(file) == pure || fnmatch(e, &name)
            } else {
                fnmatch(e, &name)
            }
        });
        if hit {
            match fs::remove_file(file) {
                Ok(()) => removed.push(file.clone()),
                Err(e) => tracing::warn!(file = %file.display(), error = %e, "cleanup failed"),
            }
        }
    }
    remove_empty_parents(base, &removed);
    removed
}

/// Whether `path` has an extension the user does not want (`has_unwanted_extension`).
///
/// `mode` 0 is a blacklist, 1 a whitelist; entries may be globs or `re:` regular expressions
/// matching the whole extension.
pub(crate) fn has_unwanted_extension(path: &Path, list: &[String], mode: u8) -> bool {
    let ext = ext_of(path);
    if ext.is_empty() {
        return false;
    }
    if list.is_empty() {
        return mode != 0;
    }
    let listed = list.iter().any(|entry| {
        if let Some(re) = entry.strip_prefix("re:") {
            Regex::new(&format!("^(?:{re})$")).is_ok_and(|r| r.is_match(&ext))
        } else {
            fnmatch(entry, &ext)
        }
    });
    if mode == 0 { listed } else { !listed }
}

/// Delete tracked files with unwanted extensions; returns what was removed.
pub(crate) fn remove_unwanted(
    files: &[PathBuf],
    list: &[String],
    mode: u8,
    base: &Path,
) -> Vec<PathBuf> {
    let mut removed = Vec::new();
    for f in files {
        if f.is_file() && has_unwanted_extension(f, list, mode) {
            match fs::remove_file(f) {
                Ok(()) => removed.push(f.clone()),
                Err(e) => tracing::warn!(file = %f.display(), error = %e, "removing failed"),
            }
        }
    }
    remove_empty_parents(base, &removed);
    removed
}

/// Delete sample files below `dir`, unless that would delete everything (`remove_samples`).
/// Returns the number of removed files.
pub(crate) fn remove_samples(dir: &Path) -> usize {
    let all = crate::fsutil::list_files(dir);
    let samples: Vec<&PathBuf> = all
        .iter()
        .filter(|p| fenzbd_sorting::is_sample_name(&name_of(p)))
        .collect();
    if samples.is_empty() {
        return 0;
    }
    if samples.len() >= all.len() {
        tracing::info!("skipping sample removal, probably a false positive");
        return 0;
    }
    let mut n = 0;
    for s in samples {
        if fs::remove_file(s).is_ok() {
            n += 1;
        }
    }
    remove_empty_tree_below(dir);
    n
}

fn remove_empty_tree_below(dir: &Path) {
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                remove_empty_tree(&e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(dir: &Path, rel: &str) -> PathBuf {
        let p = dir.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, b"x").unwrap();
        p
    }

    #[test]
    fn cleanup_entries() {
        let d = tempfile::tempdir().unwrap();
        let files = vec![
            touch(d.path(), "a.nfo"),
            touch(d.path(), "b.txt"),
            touch(d.path(), "sub/c.jpg"),
            touch(d.path(), "extras/d.bin"),
            touch(d.path(), "e.nzb"),
        ];
        let entries: Vec<String> = ["NFO", ".jpg", "extras/*", "nzb"]
            .iter()
            .map(|s| (*s).to_owned())
            .collect();
        let removed = cleanup_list(&files, d.path(), &entries, true);
        let names: Vec<_> = removed.iter().map(|p| name_of(p)).collect();
        assert_eq!(names, ["a.nfo", "c.jpg", "d.bin"]);
        assert!(d.path().join("b.txt").exists());
        assert!(d.path().join("e.nzb").exists(), "nzb skipped");
        assert!(!d.path().join("sub").exists(), "empty parent removed");
        let removed = cleanup_list(&files, d.path(), &entries, false);
        assert_eq!(removed.len(), 1);
    }

    #[test]
    fn cleanup_ignores_traversal() {
        let d = tempfile::tempdir().unwrap();
        let f = touch(d.path(), "a.txt");
        let removed = cleanup_list(&[f], d.path(), &["../*".to_owned()], false);
        assert!(removed.is_empty());
    }

    #[test]
    fn unwanted() {
        let list = vec!["exe".to_owned(), "re:r\\d\\d".to_owned(), "m*".to_owned()];
        assert!(has_unwanted_extension(Path::new("a.exe"), &list, 0));
        assert!(has_unwanted_extension(Path::new("a.r01"), &list, 0));
        assert!(has_unwanted_extension(Path::new("a.mkv"), &list, 0));
        assert!(!has_unwanted_extension(Path::new("a.txt"), &list, 0));
        assert!(!has_unwanted_extension(Path::new("noext"), &list, 1));
        assert!(has_unwanted_extension(Path::new("a.txt"), &list, 1));
        assert!(!has_unwanted_extension(Path::new("a.exe"), &list, 1));
        assert!(has_unwanted_extension(Path::new("a.txt"), &[], 1));
        assert!(!has_unwanted_extension(Path::new("a.txt"), &[], 0));
    }

    #[test]
    fn samples_removed_unless_everything() {
        let d = tempfile::tempdir().unwrap();
        touch(d.path(), "movie.mkv");
        touch(d.path(), "Sample/movie-sample.mkv");
        assert_eq!(remove_samples(d.path()), 1);
        assert!(!d.path().join("Sample").exists());
        let d2 = tempfile::tempdir().unwrap();
        touch(d2.path(), "sample.mkv");
        assert_eq!(remove_samples(d2.path()), 0);
        assert!(d2.path().join("sample.mkv").exists());
    }
}
