//! Safe file and directory moves, including the cross-device (`EXDEV`) copy fallback.
//!
//! This is the single move implementation shared by the sorter ([`crate::apply`]) and the
//! post-processing pipeline. A plain `rename` is tried first (it replaces an existing
//! destination file atomically). Only when it fails because source and destination are on
//! different filesystems is the data copied, and then in a way that never leaves a half-written
//! destination: copy to a temporary sibling, `fsync`, rename into place, delete the source last.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// `EXDEV`: the rename crossed a filesystem boundary.
pub(crate) fn is_cross_device(err: &io::Error) -> bool {
    err.kind() == io::ErrorKind::CrossesDevices
        || (cfg!(unix) && err.raw_os_error() == Some(18))
        || (cfg!(windows) && err.raw_os_error() == Some(17))
}

/// Move `src` (file or directory) to `dst`. Parent directories of `dst` are created.
///
/// A plain rename is tried first; only when that fails because source and destination are on
/// different devices is the data copied (see [`copy_move`]). Any other error is returned as is.
///
/// # Errors
/// Any I/O error from creating the parent directory, renaming, or copying. A failed copy leaves
/// the source and any pre-existing destination untouched.
pub fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if is_cross_device(&e) => {
            tracing::debug!(from = %src.display(), "cross-device move, copying instead");
            copy_move(src, dst)
        }
        Err(e) => Err(e),
    }
}

fn tmp_sibling(dst: &Path) -> PathBuf {
    let name = dst
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    dst.with_file_name(format!(".{name}.{}.fenzbd-move", std::process::id()))
}

/// Copy `src` to a temporary name next to `dst`, flush it to disk, rename it into place and only
/// then delete the source. A failure removes the temporary copy and leaves both the source and
/// any pre-existing destination untouched. For a single file whose source cannot be removed
/// after the copy, a destination that did not exist before is rolled back so no duplicate is
/// left behind.
///
/// # Errors
/// Any I/O error from copying, placing the copy, or removing the source.
pub fn copy_move(src: &Path, dst: &Path) -> io::Result<()> {
    let tmp = tmp_sibling(dst);
    let is_dir = src.is_dir();
    let dst_existed = dst.symlink_metadata().is_ok();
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
        fs::remove_file(src).inspect_err(|_| {
            if !dst_existed {
                let _ = fs::remove_file(dst);
            }
        })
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]
    use super::*;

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
    fn move_path_renames_and_creates_parents() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("a.bin");
        fs::write(&src, b"x").unwrap();
        let dst = d.path().join("deep/er/a.bin");
        move_path(&src, &dst).unwrap();
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"x");
    }

    #[test]
    fn move_path_replaces_existing_file() {
        let d = tempfile::tempdir().unwrap();
        let src = d.path().join("a");
        let dst = d.path().join("b");
        fs::write(&src, b"new").unwrap();
        fs::write(&dst, b"old").unwrap();
        move_path(&src, &dst).unwrap();
        assert_eq!(fs::read(&dst).unwrap(), b"new");
    }

    #[test]
    fn other_rename_errors_do_not_fall_back_to_copy() {
        let d = tempfile::tempdir().unwrap();
        let err = move_path(&d.path().join("missing"), &d.path().join("dst")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        assert_eq!(ls_names(d.path()), Vec::<String>::new(), "no temp files");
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
        assert_eq!(ls_names(&d.path().join("out")), ["dst.bin", "tree2"]);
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

    #[cfg(unix)]
    #[test]
    fn failed_source_removal_rolls_the_copy_back() {
        use std::os::unix::fs::PermissionsExt;
        let d = tempfile::tempdir().unwrap();
        let locked = d.path().join("locked");
        fs::create_dir(&locked).unwrap();
        let src = locked.join("f");
        fs::write(&src, b"x").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        let dst = d.path().join("dst");
        let r = copy_move(&src, &dst);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if r.is_ok() {
            // Running as a user who ignores directory permissions (root): nothing to test.
            return;
        }
        assert!(src.exists(), "source kept");
        assert!(!dst.exists(), "copy rolled back");
        assert_eq!(ls_names(d.path()), ["locked"]);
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
