//! Performing a [`SortPlan`] on the filesystem.
//!
//! Moves happen in plan order. Existing files are never clobbered unless asked to
//! ([`ApplyOptions::overwrite`]): a colliding destination gets a number inserted before the
//! extension (`Name.mkv` becomes `Name.1.mkv`), like sabnzbd's `get_unique_filename`. Afterwards
//! the job folder and any sub-folders left empty are removed.

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::error::{Error, Result};
use crate::plan::SortPlan;
use crate::sanitize::split_ext;

/// How to apply a plan.
#[derive(Debug, Clone, Copy, Default)]
pub struct ApplyOptions {
    /// Replace existing files instead of choosing a unique name (`overwrite_files`).
    pub overwrite: bool,
}

/// What [`apply`] did.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Applied {
    /// `(from, final location)` of every file that moved, with collision-resolved names.
    pub moved: Vec<(PathBuf, PathBuf)>,
}

/// Remove `.` and `..` components lexically.
fn lexical_clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn lexists(p: &Path) -> bool {
    p.symlink_metadata().is_ok()
}

/// `path` itself when nothing exists there, else `dir/stem.N.ext` for the first free `N`.
#[must_use]
pub fn unique_path(path: &Path) -> PathBuf {
    if !lexists(path) {
        return path.to_path_buf();
    }
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let (stem, ext) = split_ext(&name);
    (1..)
        .map(|n| dir.join(format!("{stem}.{n}{ext}")))
        .find(|p| !lexists(p))
        .unwrap_or_else(|| path.to_path_buf())
}

/// The filesystem operations a move needs; a seam so the cross-device fallback can be tested.
trait MoveFs {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    fn copy(&self, from: &Path, to: &Path) -> io::Result<u64>;
    fn remove_file(&self, path: &Path) -> io::Result<()>;
}

struct RealFs;

impl MoveFs for RealFs {
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }
    fn copy(&self, from: &Path, to: &Path) -> io::Result<u64> {
        fs::copy(from, to)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }
}

/// `EXDEV`: the rename crossed a filesystem boundary.
fn is_cross_device(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::CrossesDevices
        || (cfg!(unix) && err.raw_os_error() == Some(18))
        || (cfg!(windows) && err.raw_os_error() == Some(17))
}

/// Move one file. `rename` replaces an existing destination atomically. Only when the rename
/// fails because source and destination are on different filesystems is the file copied and the
/// source removed; a failed copy removes the partial destination, and a source that cannot be
/// removed after a successful copy rolls the copy back so no duplicate is left behind.
fn move_file_with(fs: &impl MoveFs, from: &Path, to: &Path) -> io::Result<()> {
    match fs.rename(from, to) {
        Ok(()) => Ok(()),
        Err(err) if is_cross_device(&err) => {
            tracing::debug!(from = %from.display(), "cross-device move, copying instead");
            if let Err(copy_err) = fs.copy(from, to) {
                let _ = fs.remove_file(to);
                return Err(copy_err);
            }
            if let Err(remove_err) = fs.remove_file(from) {
                let _ = fs.remove_file(to);
                return Err(remove_err);
            }
            Ok(())
        }
        Err(err) => Err(err),
    }
}

fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent)?;
    }
    move_file_with(&RealFs, from, to)
}

/// Resolve symlinks in the deepest existing ancestor of `path` and append the rest lexically.
fn resolve(path: &Path) -> PathBuf {
    let clean = lexical_clean(path);
    let mut rest = Vec::new();
    let mut base = clean.as_path();
    loop {
        if let Ok(real) = base.canonicalize() {
            let mut out = real;
            out.extend(rest.iter().rev());
            return out;
        }
        match (base.parent(), base.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                base = parent;
            }
            _ => return clean,
        }
    }
}

/// Remove directories below `base` that became empty after `files` left them. `base` itself and
/// unrelated empty directories survive.
fn remove_empty_parents(base: &Path, files: &[&Path]) {
    for file in files {
        let mut dir = file.parent().map(Path::to_path_buf);
        while let Some(d) = dir {
            if d == base || !d.starts_with(base) {
                break;
            }
            // `remove_dir` only succeeds on empty directories.
            if fs::remove_dir(&d).is_err() {
                break;
            }
            dir = d.parent().map(Path::to_path_buf);
        }
    }
}

/// Carry out `plan`.
///
/// The primary defence against path escapes is the sanitising done when the plan is made (sort
/// string elements and file names never contain separators or `..`). As a second line of defence
/// `target_dir` must be absolute and every destination must resolve (lexically, and through
/// symlinks of its existing parent directories) to a place inside it; otherwise nothing is moved
/// and [`Error::RelativeTarget`] / [`Error::OutsideRoot`] is returned. Any other failure stops at
/// that file (earlier moves stay done).
///
/// # Errors
/// [`Error::RelativeTarget`], [`Error::OutsideRoot`] or [`Error::Move`].
pub fn apply(plan: &SortPlan, opts: &ApplyOptions) -> Result<Applied> {
    if !plan.target_dir.is_absolute() {
        return Err(Error::RelativeTarget(plan.target_dir.clone()));
    }
    let root = resolve(&plan.target_dir);
    for (from, to) in &plan.renames {
        if !resolve(to).starts_with(&root) {
            return Err(Error::OutsideRoot {
                from: from.clone(),
                to: to.clone(),
                root,
            });
        }
    }

    let mut applied = Applied::default();
    for (from, to) in &plan.renames {
        let mut dest = lexical_clean(to);
        if from == &dest {
            continue;
        }
        // Overwriting needs no pre-check: rename replaces the destination atomically.
        if !opts.overwrite {
            dest = unique_path(&dest);
        }
        tracing::debug!(from = %from.display(), to = %dest.display(), "moving");
        move_file(from, &dest).map_err(|source| Error::Move {
            from: from.clone(),
            to: dest.clone(),
            source,
        })?;
        applied.moved.push((from.clone(), dest));
    }

    if let Some(cleanup) = &plan.cleanup_dir {
        let sources: Vec<&Path> = plan.renames.iter().map(|(f, _)| f.as_path()).collect();
        remove_empty_parents(cleanup, &sources);
        // The job folder itself goes when nothing is left in it.
        let _ = fs::remove_dir(cleanup);
    }
    Ok(applied)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{FileEntry, PlanOptions, plan_sort};
    use crate::sorter::{JobMeta, SortOptions, Sorter, select_forced};
    use tempfile::TempDir;

    fn touch(path: &Path, size: usize) {
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, vec![b'x'; size]).expect("write");
    }

    fn layout(sort_string: &str, job: &str) -> crate::sorter::SortLayout {
        let s = Sorter {
            name: "t".into(),
            order: 0,
            min_size: 0,
            multipart_label: String::new(),
            sort_string: sort_string.into(),
            sort_cats: vec!["*".into()],
            sort_type: vec![],
            is_active: true,
        };
        select_forced(&s, job, &SortOptions::default())
            .expect("sel")
            .layout(&JobMeta::default())
    }

    fn run(
        tmp: &TempDir,
        sort_string: &str,
        job_name: &str,
        files: &[(&str, usize)],
    ) -> (Applied, PathBuf) {
        let l = layout(sort_string, job_name);
        let complete = tmp.path().join("complete");
        let final_dir = l.final_dir(&complete);
        let workdir = final_dir.join(job_name);
        let mut entries = Vec::new();
        for (name, size) in files {
            let p = workdir.join(name);
            touch(&p, *size);
            entries.push(FileEntry::new(p, *size as u64));
        }
        let plan = plan_sort(&l, &workdir, &entries, &PlanOptions::default());
        (
            apply(&plan, &ApplyOptions::default()).expect("apply"),
            final_dir,
        )
    }

    #[test]
    fn single_episode_with_subtitle_is_sorted_and_job_dir_removed() {
        let tmp = TempDir::new().expect("tmp");
        let (applied, final_dir) = run(
            &tmp,
            "%sn/Season %s/%sn.S%0sE%0e.%ext",
            "Single-Ep.Sort.S06E66.4k.UHD-SABnzbd",
            &[("rand.avi", 2000), ("rand.srt", 10)],
        );
        assert_eq!(applied.moved.len(), 2);
        assert!(final_dir.ends_with("Single-Ep Sort/Season 6"));
        assert!(final_dir.join("Single-Ep Sort.S06E66.avi").is_file());
        assert!(final_dir.join("Single-Ep Sort.S06E66.srt").is_file());
        assert!(
            !final_dir
                .join("Single-Ep.Sort.S06E66.4k.UHD-SABnzbd")
                .exists()
        );
    }

    #[test]
    fn repeated_job_gets_unique_names() {
        let tmp = TempDir::new().expect("tmp");
        let job = "SINGLE_sort_s23e06_480i-SABnzbd";
        let sort = "%s.n.S%0sE%0e.%ext";
        let (_, final_dir) = run(&tmp, sort, job, &[("movie.mov", 2000)]);
        assert!(final_dir.join("Single.Sort.S23E06.mov").is_file());
        let (applied, _) = run(&tmp, sort, job, &[("movie.mov", 2000)]);
        assert_eq!(
            applied.moved[0].1,
            final_dir.join("Single.Sort.S23E06.1.mov")
        );
        let (applied, _) = run(&tmp, sort, job, &[("movie.mov", 2000)]);
        assert_eq!(
            applied.moved[0].1,
            final_dir.join("Single.Sort.S23E06.2.mov")
        );
        assert!(final_dir.join("Single.Sort.S23E06.mov").is_file());
        assert!(final_dir.join("Single.Sort.S23E06.1.mov").is_file());
    }

    #[test]
    fn overwrite_replaces_existing_file() {
        let tmp = TempDir::new().expect("tmp");
        let existing = tmp.path().join("complete").join("Movie.mkv");
        touch(&existing, 3);
        let work = tmp.path().join("complete").join("job");
        let src = work.join("a.mkv");
        touch(&src, 100);
        let plan = SortPlan {
            target_dir: tmp.path().join("complete"),
            renames: vec![(src, existing.clone())],
            cleanup_dir: Some(work.clone()),
        };
        let applied = apply(&plan, &ApplyOptions { overwrite: true }).expect("apply");
        assert_eq!(applied.moved[0].1, existing);
        assert_eq!(fs::metadata(&existing).expect("meta").len(), 100);
        assert!(!work.exists());
    }

    #[test]
    fn empty_subfolders_are_cleaned_but_unrelated_dirs_stay() {
        let tmp = TempDir::new().expect("tmp");
        let complete = tmp.path().join("complete");
        let work = complete.join("job");
        touch(&work.join("deep/er/file.mkv"), 10);
        fs::create_dir_all(work.join("unrelated")).expect("mkdir");
        let plan = SortPlan {
            target_dir: complete.clone(),
            renames: vec![(
                work.join("deep/er/file.mkv"),
                complete.join("deep/er/file.mkv"),
            )],
            cleanup_dir: Some(work.clone()),
        };
        apply(&plan, &ApplyOptions::default()).expect("apply");
        assert!(complete.join("deep/er/file.mkv").is_file());
        assert!(!work.join("deep").exists());
        assert!(work.join("unrelated").is_dir());
        assert!(work.is_dir(), "job folder is not empty (unrelated dir)");
    }

    #[test]
    fn dvd_job_is_untouched_except_renames() {
        let tmp = TempDir::new().expect("tmp");
        let (applied, final_dir) = run(
            &tmp,
            "%sn.%ext",
            "Some.Movie.2020.1080p",
            &[("VIDEO_TS/VTS_01_1.VOB", 5000), ("movie.mkv", 6000)],
        );
        let job = final_dir.join("Some.Movie.2020.1080p");
        assert!(job.join("VIDEO_TS/VTS_01_1.VOB").is_file());
        assert!(job.join("Some Movie.mkv").is_file());
        assert_eq!(applied.moved.len(), 1);
    }

    #[test]
    fn destinations_outside_the_target_are_refused_before_anything_moves() {
        let tmp = TempDir::new().expect("tmp");
        let complete = tmp.path().join("complete");
        let a = complete.join("job/a.mkv");
        let b = complete.join("job/b.mkv");
        touch(&a, 1);
        touch(&b, 1);
        let plan = SortPlan {
            target_dir: complete.clone(),
            renames: vec![
                (a.clone(), complete.join("ok.mkv")),
                (b.clone(), complete.join("../escape.mkv")),
            ],
            cleanup_dir: None,
        };
        let err = apply(&plan, &ApplyOptions::default()).expect_err("must refuse");
        assert!(matches!(err, Error::OutsideRoot { .. }));
        assert!(a.exists() && b.exists(), "nothing moved");
    }

    #[test]
    fn missing_source_is_an_error() {
        let tmp = TempDir::new().expect("tmp");
        let plan = SortPlan {
            target_dir: tmp.path().to_path_buf(),
            renames: vec![(tmp.path().join("job/nope.mkv"), tmp.path().join("x.mkv"))],
            cleanup_dir: None,
        };
        assert!(matches!(
            apply(&plan, &ApplyOptions::default()),
            Err(Error::Move { .. })
        ));
    }

    #[test]
    fn unique_path_numbers_before_the_extension() {
        let tmp = TempDir::new().expect("tmp");
        let p = tmp.path().join("a.tar.gz");
        assert_eq!(unique_path(&p), p);
        touch(&p, 1);
        assert_eq!(unique_path(&p), tmp.path().join("a.tar.1.gz"));
        touch(&tmp.path().join("a.tar.1.gz"), 1);
        assert_eq!(unique_path(&p), tmp.path().join("a.tar.2.gz"));
        let noext = tmp.path().join("README");
        touch(&noext, 1);
        assert_eq!(unique_path(&noext), tmp.path().join("README.1"));
    }

    #[test]
    fn move_up_without_rename() {
        let tmp = TempDir::new().expect("tmp");
        let (applied, final_dir) = run(
            &tmp,
            "%sn/Season %s",
            "Show.S01E02.720p",
            &[("a.mkv", 100), ("sub/b.srt", 10)],
        );
        assert_eq!(applied.moved.len(), 2);
        assert!(final_dir.join("a.mkv").is_file());
        assert!(final_dir.join("sub/b.srt").is_file());
        assert!(!final_dir.join("Show.S01E02.720p").exists());
    }

    #[test]
    fn relative_target_dir_is_rejected() {
        let plan = SortPlan {
            target_dir: PathBuf::from("relative/dir"),
            renames: vec![],
            cleanup_dir: None,
        };
        assert!(matches!(
            apply(&plan, &ApplyOptions::default()),
            Err(Error::RelativeTarget(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_parent_cannot_escape_the_target() {
        let tmp = TempDir::new().expect("tmp");
        let target = tmp.path().join("complete");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(&target).expect("mkdir");
        fs::create_dir_all(&outside).expect("mkdir");
        std::os::unix::fs::symlink(&outside, target.join("link")).expect("symlink");
        let src = target.join("job/a.mkv");
        touch(&src, 1);
        let plan = SortPlan {
            target_dir: target.clone(),
            renames: vec![(src.clone(), target.join("link/a.mkv"))],
            cleanup_dir: None,
        };
        assert!(matches!(
            apply(&plan, &ApplyOptions::default()),
            Err(Error::OutsideRoot { .. })
        ));
        assert!(src.exists());
        assert!(!outside.join("a.mkv").exists());
    }

    #[test]
    fn overwrite_replaces_atomically_without_precheck() {
        let tmp = TempDir::new().expect("tmp");
        let target = tmp.path().to_path_buf();
        let dest = target.join("x.mkv");
        touch(&dest, 1);
        let src = target.join("job/a.mkv");
        touch(&src, 7);
        let plan = SortPlan {
            target_dir: target,
            renames: vec![(src, dest.clone())],
            cleanup_dir: None,
        };
        apply(&plan, &ApplyOptions { overwrite: true }).expect("apply");
        assert_eq!(fs::metadata(&dest).expect("meta").len(), 7);
    }

    // ---- cross-device fallback, with an injected filesystem ----------------------------------

    use std::cell::RefCell;

    #[derive(Default)]
    struct FakeFs {
        rename_err: Option<io::ErrorKind>,
        rename_exdev: bool,
        copy_fails: bool,
        remove_src_fails: bool,
        calls: RefCell<Vec<String>>,
    }

    impl MoveFs for FakeFs {
        fn rename(&self, _: &Path, _: &Path) -> io::Result<()> {
            self.calls.borrow_mut().push("rename".into());
            if self.rename_exdev {
                return Err(io::Error::from(io::ErrorKind::CrossesDevices));
            }
            match self.rename_err {
                Some(k) => Err(io::Error::from(k)),
                None => Ok(()),
            }
        }
        fn copy(&self, _: &Path, _: &Path) -> io::Result<u64> {
            self.calls.borrow_mut().push("copy".into());
            if self.copy_fails {
                Err(io::Error::other("disk full"))
            } else {
                Ok(1)
            }
        }
        fn remove_file(&self, p: &Path) -> io::Result<()> {
            let which = if p == Path::new("/src") {
                "remove_src"
            } else {
                "remove_dst"
            };
            self.calls.borrow_mut().push(which.into());
            if which == "remove_src" && self.remove_src_fails {
                Err(io::Error::other("busy"))
            } else {
                Ok(())
            }
        }
    }

    fn run_fake(fs: &FakeFs) -> (io::Result<()>, Vec<String>) {
        let r = move_file_with(fs, Path::new("/src"), Path::new("/dst"));
        (r, fs.calls.borrow().clone())
    }

    #[test]
    fn plain_rename_does_not_copy() {
        let (r, calls) = run_fake(&FakeFs::default());
        assert!(r.is_ok());
        assert_eq!(calls, ["rename"]);
    }

    #[test]
    fn other_rename_errors_do_not_fall_back_to_copy() {
        let fs = FakeFs {
            rename_err: Some(io::ErrorKind::PermissionDenied),
            ..FakeFs::default()
        };
        let (r, calls) = run_fake(&fs);
        assert_eq!(r.expect_err("err").kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(calls, ["rename"]);
    }

    #[test]
    fn cross_device_falls_back_to_copy_and_delete() {
        let fs = FakeFs {
            rename_exdev: true,
            ..FakeFs::default()
        };
        let (r, calls) = run_fake(&fs);
        assert!(r.is_ok());
        assert_eq!(calls, ["rename", "copy", "remove_src"]);
    }

    #[test]
    fn failed_copy_removes_the_partial_destination() {
        let fs = FakeFs {
            rename_exdev: true,
            copy_fails: true,
            ..FakeFs::default()
        };
        let (r, calls) = run_fake(&fs);
        assert!(r.is_err());
        assert_eq!(calls, ["rename", "copy", "remove_dst"]);
    }

    #[test]
    fn failed_source_removal_rolls_the_copy_back() {
        let fs = FakeFs {
            rename_exdev: true,
            remove_src_fails: true,
            ..FakeFs::default()
        };
        let (r, calls) = run_fake(&fs);
        assert!(r.is_err());
        assert_eq!(calls, ["rename", "copy", "remove_src", "remove_dst"]);
    }

    #[test]
    fn exdev_detection() {
        assert!(is_cross_device(&io::Error::from(
            io::ErrorKind::CrossesDevices
        )));
        #[cfg(unix)]
        assert!(is_cross_device(&io::Error::from_raw_os_error(18)));
        assert!(!is_cross_device(&io::Error::from(io::ErrorKind::NotFound)));
    }
}
