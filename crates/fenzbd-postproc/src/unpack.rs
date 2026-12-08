//! Archive extraction and file joining.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use fenzbd_archive::{
    ArchiveKind, ArchiveSet, ExtractError, ExtractOptions, OverwritePolicy, Progress,
    ProgressCallback, SplitKind, SplitSet, detect, extract, join_split_files,
};
use fenzbd_core::JobStatus;
use fenzbd_core::post::stage;

use crate::fsutil::{format_duration, list_files, name_of};
use crate::pipeline::Pipeline;
use crate::state::{Aborted, Flow};

/// Why unpacking failed, in terms of sabnzbd's `unpack_error` codes (`1`, `2`, `3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnpackFail {
    /// Anything else.
    Generic,
    /// Wrong or missing password.
    Password,
    /// Damaged archive.
    Corrupt,
}

/// What an unpack run produced.
#[derive(Debug, Default)]
pub(crate) struct Unpacked {
    pub(crate) error: Option<UnpackFail>,
    pub(crate) files: Vec<PathBuf>,
}

/// Where extracted files go.
#[derive(Debug, Clone)]
pub(crate) struct Dest {
    /// Job folder holding the downloaded files.
    pub(crate) work: PathBuf,
    /// Extraction root for archives found in `work`.
    pub(crate) root: PathBuf,
    /// Extract without sub-folders.
    pub(crate) flat: bool,
}

impl Dest {
    /// Directory an archive at `first_volume` extracts into: the root for archives in the job
    /// folder, the archive's own folder for nested ones.
    fn dir_for(&self, first_volume: &Path) -> PathBuf {
        if first_volume.starts_with(&self.work) {
            self.root.clone()
        } else {
            first_volume
                .parent()
                .map_or_else(|| self.root.clone(), Path::to_path_buf)
        }
    }

    fn join_target(&self, output: &Path) -> PathBuf {
        match output.strip_prefix(&self.work) {
            Ok(rel) => self.root.join(rel),
            Err(_) => output.to_path_buf(),
        }
    }
}

impl Pipeline<'_> {
    /// Join split files and extract archives from the job folder, recursing into what comes out.
    pub(crate) fn unpacker(&mut self, dest: &Dest) -> Flow<Unpacked> {
        let files = list_files(&dest.work);
        let mut out = Unpacked::default();
        self.unpack_pass(&files, dest, 1, &mut out)?;
        Ok(out)
    }

    fn unpack_pass(
        &mut self,
        files: &[PathBuf],
        dest: &Dest,
        depth: u32,
        out: &mut Unpacked,
    ) -> Flow {
        self.rep.check()?;
        let det = detect(files);
        if depth > 2 {
            if !det.sets.is_empty() || !det.splits.is_empty() {
                let name = det
                    .sets
                    .first()
                    .map(|s| s.name.clone())
                    .or_else(|| det.splits.first().map(|s| name_of(&s.output)))
                    .unwrap_or_default();
                self.stages
                    .add(stage::UNPACK, format!("Unpack nesting too deep [{name}]"));
            }
            return Ok(());
        }
        let mut new_files: Vec<PathBuf> = Vec::new();

        for split in &det.splits {
            let enabled = match split.kind {
                SplitKind::Numbered => self.cfg.enable_filejoin,
                SplitKind::Ts => self.cfg.enable_tsjoin,
            };
            if enabled {
                self.join_set(split, dest, &mut new_files, out)?;
            }
        }

        for set in &det.sets {
            let enabled = match set.kind {
                ArchiveKind::Rar => self.cfg.enable_unrar,
                _ => self.cfg.enable_7zip,
            };
            let direct = self
                .job
                .direct_unpacked
                .iter()
                .any(|d| d.eq_ignore_ascii_case(&set.name));
            if !enabled || direct {
                continue;
            }
            self.extract_set(set, dest, depth, &mut new_files, out)?;
        }

        out.files.extend(new_files.iter().cloned());
        let recurse = out.error.is_none()
            && !new_files.is_empty()
            && (self.cfg.enable_recursive || det.splits.iter().any(|s| s.kind == SplitKind::Ts));
        if recurse {
            self.unpack_pass(&new_files, dest, depth + 1, out)?;
        }
        Ok(())
    }

    fn join_set(
        &mut self,
        split: &SplitSet,
        dest: &Dest,
        new_files: &mut Vec<PathBuf>,
        out: &mut Unpacked,
    ) -> Flow {
        let set_name = name_of(&split.output);
        let target = dest.join_target(&split.output);
        let delete = self.job.pp.delete();
        if target.exists() || split.output.exists() {
            // Already joined (par2 rebuilt it): only the pieces are left.
            if delete {
                for p in &split.parts {
                    let _ = fs::remove_file(p);
                }
            }
            return Ok(());
        }
        if split.parts.len() < 2 {
            return Ok(());
        }
        self.rep
            .emit(JobStatus::Extracting, format!("Joining {set_name}"), None);
        let cancel = self.rep.cancel_flag();
        let flag: &AtomicBool = &cancel;
        match join_split_files(&split.parts, &target, Some(flag)) {
            Ok(_) => {
                self.stages.add_set(
                    stage::FILEJOIN,
                    &set_name,
                    &format!("Joined {} files", split.parts.len()),
                );
                if delete {
                    for p in &split.parts {
                        let _ = fs::remove_file(p);
                    }
                }
                new_files.push(target);
            }
            Err(ExtractError::Cancelled) => return Err(Aborted),
            Err(e) => {
                let incomplete = matches!(e, ExtractError::MissingVolume { .. });
                self.fail_msg = format!("File join of {set_name} failed");
                let detail = if incomplete {
                    "Incomplete sequence of joinable files".to_owned()
                } else {
                    e.to_string()
                };
                self.stages.add_set(
                    stage::FILEJOIN,
                    &set_name,
                    &format!("Error \"{detail}\" while joining files"),
                );
                out.error = Some(UnpackFail::Generic);
            }
        }
        Ok(())
    }

    fn extract_set(
        &mut self,
        set: &ArchiveSet,
        dest: &Dest,
        depth: u32,
        new_files: &mut Vec<PathBuf>,
        out: &mut Unpacked,
    ) -> Flow {
        let Some(first) = set.first_volume() else {
            return Ok(());
        };
        let target = dest.dir_for(first);
        let started = Instant::now();
        let total_volumes = set.volumes.len();
        let reporter = self.rep.clone();
        let set_name = set.name.clone();
        let progress = ProgressCallback::new(move |p| {
            if let Progress::Volume { index, .. } = p {
                reporter.emit(
                    JobStatus::Extracting,
                    format!("Unpacking {index:02}/{total_volumes:02} {set_name}"),
                    Some(*index as f32 / total_volumes.max(1) as f32),
                );
            }
        });
        self.rep.emit(
            JobStatus::Extracting,
            format!("Unpacking 00/{total_volumes:02} {}", set.name),
            None,
        );
        let opts = ExtractOptions {
            passwords: self.passwords.clone(),
            overwrite: if self.cfg.overwrite_files {
                OverwritePolicy::Overwrite
            } else {
                OverwritePolicy::Rename
            },
            keep_paths: !dest.flat,
            cancel: Some(self.rep.cancel_flag()),
            progress: Some(progress),
            unrar: self.cfg.unrar.clone(),
        };
        match extract(set, &target, &opts) {
            Ok(report) => {
                if let Some(pw) = report.password_used {
                    self.password_used = Some(pw);
                }
                self.stages.add_set(
                    stage::UNPACK,
                    &set.name,
                    &format!(
                        "Unpacked {} files/folders in {}",
                        report.files.len(),
                        format_duration(started.elapsed())
                    ),
                );
                new_files.extend(report.files);
                if self.job.pp.delete() {
                    for v in &set.volumes {
                        if let Err(e) = fs::remove_file(v) {
                            tracing::warn!(file = %v.display(), error = %e, "deleting failed");
                        }
                    }
                }
            }
            Err(ExtractError::Cancelled) => return Err(Aborted),
            Err(e) => {
                let (fail, msg) = describe(&e, set.kind);
                tracing::warn!(set = %set.name, error = %e, "unpack failed");
                if depth > 1 || set.name.ends_with(".1") || set.name.ends_with(".2") {
                    // Nested or duplicate archives that fail are left alone.
                    return Ok(());
                }
                self.fail_msg.clone_from(&msg);
                if set.kind == ArchiveKind::Rar {
                    self.stages.add_set(stage::UNPACK, &set.name, &msg);
                }
                out.error = out.error.or(Some(fail));
            }
        }
        Ok(())
    }
}

/// sabnzbd's wording for an extraction failure, with its error class.
fn describe(e: &ExtractError, kind: ArchiveKind) -> (UnpackFail, String) {
    match e {
        ExtractError::WrongPassword => (
            UnpackFail::Password,
            "Unpacking failed, archive requires a password".into(),
        ),
        ExtractError::CrcError { .. } => {
            (UnpackFail::Corrupt, "Unpacking failed, CRC error".into())
        }
        ExtractError::MissingVolume { name } => (
            UnpackFail::Generic,
            format!("Unpacking failed, unable to find {name}"),
        ),
        ExtractError::DiskFull => (UnpackFail::Generic, "Unpacking failed, disk full".into()),
        ExtractError::Corrupt(_) if kind == ArchiveKind::Rar => {
            (UnpackFail::Corrupt, "Corrupt RAR file".into())
        }
        ExtractError::Corrupt(m) => (UnpackFail::Corrupt, format!("Unpacking failed, {m}")),
        other => (UnpackFail::Generic, format!("Unpacking failed, {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages() {
        let (f, m) = describe(&ExtractError::WrongPassword, ArchiveKind::Zip);
        assert_eq!(f, UnpackFail::Password);
        assert_eq!(m, "Unpacking failed, archive requires a password");
        let (_, m) = describe(
            &ExtractError::MissingVolume {
                name: "a.r01".into(),
            },
            ArchiveKind::Rar,
        );
        assert_eq!(m, "Unpacking failed, unable to find a.r01");
        let (f, m) = describe(&ExtractError::Corrupt("x".into()), ArchiveKind::Rar);
        assert_eq!((f, m.as_str()), (UnpackFail::Corrupt, "Corrupt RAR file"));
    }

    #[test]
    fn dest_mapping() {
        let d = Dest {
            work: PathBuf::from("/inc/job"),
            root: PathBuf::from("/out/_UNPACK_job"),
            flat: false,
        };
        assert_eq!(
            d.dir_for(Path::new("/inc/job/a.rar")),
            Path::new("/out/_UNPACK_job")
        );
        assert_eq!(
            d.dir_for(Path::new("/out/_UNPACK_job/sub/b.zip")),
            Path::new("/out/_UNPACK_job/sub")
        );
        assert_eq!(
            d.join_target(Path::new("/inc/job/x/movie.mkv")),
            Path::new("/out/_UNPACK_job/x/movie.mkv")
        );
    }
}
