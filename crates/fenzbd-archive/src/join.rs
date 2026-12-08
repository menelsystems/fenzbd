//! Joining split files (`name.001`, `name.002`, ...) and `.ts` segment series.

use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::detect::{SplitKind, SplitSet};
use crate::error::ExtractError;

/// Sequence number of a part: the trailing digits of `name.001`, or the digits in
/// `name.0001.ts`.
fn seq_number(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let stem = name.strip_suffix(".ts").unwrap_or(&name);
    let digits = stem.rsplit('.').next()?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Concatenate `parts` (in the given order) into the new file `dest`; returns bytes written.
///
/// * The sequence numbers in the part names must be consecutive (starting at 0 or 1);
///   otherwise [`ExtractError::MissingVolume`] is returned before anything is written.
/// * `dest` is written to a temporary file next to it and renamed into place at the end, so
///   a failure or cancellation leaves nothing behind. An existing `dest` is replaced, but
///   a symlink at `dest` is refused.
/// * The parts are left in place; deleting them is the caller's decision.
pub fn join_split_files(
    parts: &[PathBuf],
    dest: &Path,
    cancel: Option<&AtomicBool>,
) -> Result<u64, ExtractError> {
    if parts.is_empty() {
        return Err(ExtractError::Unsupported("no parts to join".into()));
    }
    check_sequence(parts)?;
    if fs::symlink_metadata(dest).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(ExtractError::PathTraversal {
            entry: dest.display().to_string(),
        });
    }
    let dir = dest.parent().filter(|p| !p.as_os_str().is_empty());
    let dir = dir.unwrap_or_else(|| Path::new("."));
    let tmp = tempfile::Builder::new()
        .prefix(".fenzbd-join-")
        .tempfile_in(dir)?;
    // tempfile creates 0600 files; the joined file should look like its parts.
    fs::set_permissions(tmp.path(), fs::metadata(&parts[0])?.permissions())?;
    let mut out = BufWriter::with_capacity(1 << 20, tmp.as_file());
    let mut buf = vec![0u8; 1 << 20];
    let mut total = 0u64;
    for part in parts {
        let mut f = File::open(part)?;
        loop {
            if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
                return Err(ExtractError::Cancelled);
            }
            let n = match f.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            };
            out.write_all(&buf[..n])?;
            total += n as u64;
        }
    }
    out.flush()?;
    drop(out);
    tmp.persist(dest).map_err(|e| ExtractError::from(e.error))?;
    Ok(total)
}

fn check_sequence(parts: &[PathBuf]) -> Result<(), ExtractError> {
    let nums: Vec<Option<u64>> = parts.iter().map(|p| seq_number(p)).collect();
    let Some(first) = nums.first().copied().flatten() else {
        return Err(ExtractError::Unsupported(
            "part names carry no sequence number".into(),
        ));
    };
    if first > 1 {
        return Err(ExtractError::MissingVolume {
            name: format!("part {}", first - 1),
        });
    }
    for (i, n) in nums.iter().enumerate() {
        let expected = first + i as u64;
        match n {
            Some(v) if *v == expected => {}
            _ => {
                return Err(ExtractError::MissingVolume {
                    name: format!("part {expected}"),
                });
            }
        }
    }
    Ok(())
}

impl SplitSet {
    /// Join this set into [`SplitSet::output`]; see [`join_split_files`].
    pub fn join(&self, cancel: Option<&AtomicBool>) -> Result<u64, ExtractError> {
        if let Some(name) = self.missing.first() {
            return Err(ExtractError::MissingVolume { name: name.clone() });
        }
        debug_assert!(matches!(self.kind, SplitKind::Numbered | SplitKind::Ts));
        join_split_files(&self.parts, &self.output, cancel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::detect_dir;

    fn write_parts(dir: &Path, names: &[&str]) -> Vec<PathBuf> {
        names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                let p = dir.join(n);
                fs::write(&p, format!("<{i}>")).unwrap();
                p
            })
            .collect()
    }

    #[test]
    fn joins_in_order() {
        let t = tempfile::tempdir().unwrap();
        let parts = write_parts(t.path(), &["m.mkv.001", "m.mkv.002", "m.mkv.003"]);
        let dest = t.path().join("m.mkv");
        assert_eq!(join_split_files(&parts, &dest, None).unwrap(), 9);
        assert_eq!(fs::read_to_string(&dest).unwrap(), "<0><1><2>");
        assert!(parts.iter().all(|p| p.exists()), "originals are kept");
        // no temp file left behind
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 4);
    }

    #[cfg(unix)]
    #[test]
    fn joined_file_takes_the_mode_of_the_first_part() {
        use std::os::unix::fs::PermissionsExt;
        let t = tempfile::tempdir().unwrap();
        let parts = write_parts(t.path(), &["m.001", "m.002"]);
        fs::set_permissions(&parts[0], fs::Permissions::from_mode(0o640)).unwrap();
        let dest = t.path().join("m");
        join_split_files(&parts, &dest, None).unwrap();
        let mode = fs::metadata(&dest).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
    }

    #[test]
    fn detect_then_join_ts() {
        let t = tempfile::tempdir().unwrap();
        write_parts(t.path(), &["v.0001.ts", "v.0002.ts", "v.0010.ts"]);
        let det = detect_dir(t.path()).unwrap();
        let set = &det.splits[0];
        assert_eq!(set.missing.len(), 7);
        assert!(matches!(
            set.join(None),
            Err(ExtractError::MissingVolume { .. })
        ));
        let parts = &set.parts[..2];
        let n = join_split_files(parts, &set.output, None).unwrap();
        assert_eq!(n, 6);
        assert_eq!(set.output, t.path().join("v.ts"));
    }

    #[test]
    fn gap_and_late_start_are_missing_volumes() {
        let t = tempfile::tempdir().unwrap();
        let parts = write_parts(t.path(), &["a.001", "a.003"]);
        let err = join_split_files(&parts, &t.path().join("a"), None).unwrap_err();
        assert!(matches!(err, ExtractError::MissingVolume { .. }));
        assert!(!t.path().join("a").exists());
        let parts = write_parts(t.path(), &["b.002", "b.003"]);
        assert!(join_split_files(&parts, &t.path().join("b"), None).is_err());
    }

    #[test]
    fn cancel_leaves_nothing() {
        let t = tempfile::tempdir().unwrap();
        let parts = write_parts(t.path(), &["a.001", "a.002"]);
        let flag = AtomicBool::new(true);
        let err = join_split_files(&parts, &t.path().join("a"), Some(&flag)).unwrap_err();
        assert!(matches!(err, ExtractError::Cancelled));
        assert_eq!(fs::read_dir(t.path()).unwrap().count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_destination() {
        let t = tempfile::tempdir().unwrap();
        let parts = write_parts(t.path(), &["a.001", "a.002"]);
        let target = t.path().join("victim");
        fs::write(&target, "keep").unwrap();
        let dest = t.path().join("a");
        std::os::unix::fs::symlink(&target, &dest).unwrap();
        assert!(join_split_files(&parts, &dest, None).is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "keep");
    }
}
