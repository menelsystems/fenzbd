//! RAR extraction through the vendored UnRAR library ([`fenzbd_unrar`]), compiled into the
//! binary: no `unrar` executable is needed.
//!
//! unrar decompresses and verifies; every byte is written here, through [`safe_join`], so
//! entry names can never leave the staging directory and links are never created.

use std::cell::RefCell;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use fenzbd_unrar::{Archive, Error as RarError, LinkKind, OpenOptions};

use crate::detect::ArchiveSet;
use crate::error::ExtractError;
use crate::options::{ExtractOptions, Progress};
use crate::stage::safe_join;

/// Result of one extraction attempt.
#[derive(Debug)]
pub(crate) struct RarRun {
    /// Volumes unrar read, in order, matched back to the set's paths when possible.
    pub volumes: Vec<PathBuf>,
}

/// File name of a path (either separator).
fn base_name(s: &str) -> &str {
    s.rsplit(['/', '\\']).next().unwrap_or(s)
}

fn emit_file(opts: &ExtractOptions, stage: &Path, target: &Path) {
    opts.emit(&Progress::File {
        path: target
            .strip_prefix(stage)
            .map(Path::to_path_buf)
            .unwrap_or_default(),
    });
}

/// Map an unrar error for `entry` (empty when no entry was being processed).
fn map_err(e: RarError, entry: &str) -> ExtractError {
    match e {
        RarError::BadData => ExtractError::CrcError {
            file: entry.to_owned(),
        },
        RarError::BadPassword | RarError::MissingPassword => ExtractError::WrongPassword,
        RarError::MissingVolume(p) => ExtractError::MissingVolume {
            name: base_name(&p.to_string_lossy()).to_owned(),
        },
        RarError::BadArchive => ExtractError::Corrupt("damaged RAR archive".into()),
        RarError::UnknownFormat => ExtractError::Corrupt("not a RAR archive".into()),
        RarError::LargeDictionary => {
            ExtractError::Unsupported("RAR dictionary larger than allowed".into())
        }
        RarError::Open => ExtractError::Io(std::io::Error::other("cannot open or read volume")),
        RarError::Write(io) => io.into(),
        RarError::Cancelled => ExtractError::Cancelled,
        other => ExtractError::Tool {
            exit_code: None,
            stderr: other.to_string(),
        },
    }
}

/// Extract `set` into `stage` with one password (or none).
pub(crate) fn extract_rar(
    set: &ArchiveSet,
    stage: &Path,
    password: Option<&str>,
    opts: &ExtractOptions,
    encrypted: &mut bool,
) -> Result<RarRun, ExtractError> {
    let Some(first) = set.first_volume() else {
        return Err(ExtractError::Corrupt("empty RAR set".into()));
    };
    let total = set.volumes.len().max(1);
    let seen: RefCell<Vec<PathBuf>> = RefCell::new(Vec::new());
    let note_volume = |path: &Path| {
        let mut seen = seen.borrow_mut();
        // unrar reports the path it opened; prefer the set's own spelling of it.
        let path = set
            .volumes
            .iter()
            .find(|v| v.file_name() == path.file_name())
            .cloned()
            .unwrap_or_else(|| path.to_path_buf());
        if !seen.contains(&path) {
            seen.push(path.clone());
            opts.emit(&Progress::Volume {
                index: seen.len(),
                total,
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            });
        }
    };
    note_volume(first);
    let mut on_volume = |p: &Path| note_volume(p);

    let result = (|| {
        let mut arc = Archive::open(
            first,
            OpenOptions {
                password,
                on_volume: Some(&mut on_volume),
                cancel: opts.cancel.as_deref(),
            },
        )
        .map_err(|e| map_err(e, ""))?;
        if arc.flags().encrypted_headers {
            *encrypted = true;
        }
        while let Some(entry) = arc.next_entry().map_err(|e| map_err(e, ""))? {
            opts.check_cancel()?;
            if entry.is_encrypted {
                *encrypted = true;
            }
            let Some(target) = safe_join(stage, &entry.name) else {
                return Err(ExtractError::PathTraversal { entry: entry.name });
            };
            if entry.is_dir {
                fs::create_dir_all(&target)?;
                arc.skip().map_err(|e| map_err(e, &entry.name))?;
                continue;
            }
            if let Some(link) = &entry.link {
                match link.kind {
                    // A real file stored once (`-oi`) or a hard link: materialise it as a copy
                    // of the earlier entry, which is already in the stage.
                    LinkKind::FileCopy | LinkKind::HardLink => {
                        let Some(source) = safe_join(stage, &link.target) else {
                            return Err(ExtractError::PathTraversal {
                                entry: link.target.clone(),
                            });
                        };
                        if !source.is_file() {
                            return Err(ExtractError::Corrupt(format!(
                                "{} refers to {}, which was not extracted",
                                entry.name, link.target
                            )));
                        }
                        if let Some(parent) = target.parent() {
                            fs::create_dir_all(parent)?;
                        }
                        fs::copy(&source, &target)?;
                        arc.skip().map_err(|e| map_err(e, &entry.name))?;
                        emit_file(opts, stage, &target);
                    }
                    // Links could point anywhere; never create them.
                    _ => {
                        tracing::warn!(entry = %entry.name, "skipping link in RAR archive");
                        arc.skip().map_err(|e| map_err(e, &entry.name))?;
                    }
                }
                continue;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = BufWriter::new(File::create(&target)?);
            arc.read_to(&mut out).map_err(|e| map_err(e, &entry.name))?;
            let file = out
                .into_inner()
                .map_err(|e| ExtractError::from(e.into_error()))?;
            if let Some(t) = entry.modified {
                // Best effort, as unrar itself does.
                let _ = file.set_modified(t);
            }
            drop(file);
            emit_file(opts, stage, &target);
        }
        Ok(())
    })();
    result?;
    let volumes = seen.into_inner();
    Ok(RarRun {
        volumes: if volumes.is_empty() {
            set.volumes.clone()
        } else {
            volumes
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_mapping() {
        assert!(matches!(
            map_err(RarError::BadData, "a.bin"),
            ExtractError::CrcError { file } if file == "a.bin"
        ));
        assert!(matches!(
            map_err(RarError::BadPassword, ""),
            ExtractError::WrongPassword
        ));
        assert!(matches!(
            map_err(RarError::MissingPassword, ""),
            ExtractError::WrongPassword
        ));
        assert!(matches!(
            map_err(RarError::MissingVolume("/x/set.part03.rar".into()), ""),
            ExtractError::MissingVolume { name } if name == "set.part03.rar"
        ));
        assert!(matches!(
            map_err(
                RarError::Write(std::io::Error::from(std::io::ErrorKind::StorageFull)),
                ""
            ),
            ExtractError::DiskFull
        ));
        assert!(matches!(
            map_err(RarError::Cancelled, ""),
            ExtractError::Cancelled
        ));
    }
}
