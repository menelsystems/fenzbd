//! File cleanup: `cleanup_list`, unwanted extensions, samples.

use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::fsutil::{ext_of, fnmatch, name_of, remove_empty_parents};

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
        .map(|e| e.trim().trim_end_matches('.').to_lowercase())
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

/// Largest size of a media file that can still be a sample (sabnzbd uses a playing time of at
/// most two minutes; without a media parser the size stands in for it).
const SAMPLE_MAX_BYTES: u64 = 100 * 1024 * 1024;
const VIDEO_EXTS: [&str; 16] = [
    "mkv", "avi", "mp4", "m4v", "mov", "wmv", "mpg", "mpeg", "ts", "m2ts", "vob", "flv", "webm",
    "divx", "ogm", "iso",
];
const ARCHIVE_EXTS: [&str; 6] = ["zip", "rar", "7z", "nzb", "gz", "bz2"];

/// Whether `path` is a sample: its name says so and it is an archive/NZB, or a video file small
/// enough to be a short clip. A name match alone (`Proof.of.Life.mkv`) is not enough.
pub(crate) fn is_sample(path: &Path) -> bool {
    if !fenzbd_sorting::is_sample_name(&name_of(path)) {
        return false;
    }
    let ext = ext_of(path);
    if ARCHIVE_EXTS.contains(&ext.as_str()) {
        return true;
    }
    VIDEO_EXTS.contains(&ext.as_str())
        && fs::metadata(path).is_ok_and(|m| m.len() <= SAMPLE_MAX_BYTES)
}

/// Delete the sample files among this job's `files` (never anything else that happens to live
/// in the same folder), unless that would delete every file (`remove_samples`). Returns the
/// removed paths.
pub(crate) fn remove_samples(files: &[PathBuf], base: &Path) -> Vec<PathBuf> {
    let existing: Vec<&PathBuf> = files.iter().filter(|f| f.is_file()).collect();
    let samples: Vec<PathBuf> = existing
        .iter()
        .filter(|p| is_sample(p))
        .map(|p| (*p).clone())
        .collect();
    if samples.is_empty() {
        return samples;
    }
    if samples.len() >= existing.len() {
        tracing::info!("skipping sample removal, probably a false positive");
        return Vec::new();
    }
    let removed: Vec<PathBuf> = samples
        .into_iter()
        .filter(|s| fs::remove_file(s).is_ok())
        .collect();
    remove_empty_parents(base, &removed);
    removed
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
        let movie = touch(d.path(), "movie.mkv");
        let sample = touch(d.path(), "Sample/movie-sample.mkv");
        let other = touch(d.path(), "elsewhere/other-sample.mkv");
        // `other` is not one of this job's files and must survive.
        let removed = remove_samples(&[movie.clone(), sample.clone()], d.path());
        assert_eq!(removed, [sample]);
        assert!(other.exists() && movie.exists());
        assert!(!d.path().join("Sample").exists());
        let d2 = tempfile::tempdir().unwrap();
        let only = touch(d2.path(), "sample.mkv");
        assert!(remove_samples(std::slice::from_ref(&only), d2.path()).is_empty());
        assert!(only.exists());
    }

    #[test]
    fn name_match_alone_is_not_a_sample() {
        let d = tempfile::tempdir().unwrap();
        assert!(is_sample(&touch(d.path(), "movie-sample.mkv")));
        assert!(!is_sample(&touch(d.path(), "Proof.of.Life.nfo")));
        assert!(!is_sample(&touch(d.path(), "movie.mkv")));
        let big = d.path().join("Proof.of.Life.mkv");
        let f = fs::File::create(&big).unwrap();
        f.set_len(SAMPLE_MAX_BYTES + 1).unwrap();
        assert!(!is_sample(&big));
        assert!(is_sample(&touch(d.path(), "sample.rar")));
    }
}
