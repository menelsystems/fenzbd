//! Archive handling for fenzbd: set detection, extraction and file joining.
//!
//! * [`detect`] groups the files of a download into [`ArchiveSet`]s (RAR, 7z, zip) and
//!   [`SplitSet`]s (`.001` series, `.ts` series), orders their volumes and reports missing
//!   ones. Obfuscated names are resolved by magic bytes.
//! * [`extract`] unpacks one set. Zip and 7z are extracted in-process (including
//!   passwords and multi-volume 7z); RAR runs the external `unrar` ([`find_unrar`]) and
//!   parses its output into typed [`ExtractError`]s. Every extraction attempt writes to a
//!   hidden staging directory inside the destination and only a successful attempt is
//!   moved into place, so failures (wrong password, CRC error, cancel) leave the
//!   destination clean. Entries that would escape the destination are rejected.
//! * [`join_split_files`] concatenates split files.
//!
//! The API is synchronous and blocking; call it from `spawn_blocking`. Long extractions
//! can be cancelled through [`ExtractOptions::cancel`] and report [`Progress`].
//!
//! ```no_run
//! use std::path::Path;
//! use fenzbd_archive::{detect_dir, extract, ExtractOptions};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let detection = detect_dir(Path::new("/downloads/incomplete/job"))?;
//! let opts = ExtractOptions {
//!     passwords: vec!["secret".into()],
//!     ..ExtractOptions::default()
//! };
//! for set in &detection.sets {
//!     let report = extract(set, Path::new("/downloads/complete/job"), &opts)?;
//!     println!("{} -> {} files", set.name, report.files.len());
//! }
//! # Ok(()) }
//! ```
//!
//! With the `fixtures` feature the `fixtures` module can write RAR5 (stored), zip and 7z
//! archives for tests.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod detect;
mod error;
mod join;
mod native;
mod options;
mod rar;
mod stage;

#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;

use std::fs;
use std::path::{Path, PathBuf};

pub use detect::{
    ArchiveKind, ArchiveSet, Detection, Magic, RarVolumeInfo, SplitKind, SplitSet, detect,
    detect_dir, rar_volume_info, sniff, sniff_bytes,
};
pub use error::ExtractError;
pub use join::join_split_files;
pub use options::{ExtractOptions, ExtractReport, OverwritePolicy, Progress, ProgressCallback};
pub use rar::{UNRAR_ENV, find_unrar};

/// Extract `set` into `dest` (created if missing).
///
/// The archive is first tried without a password, then with each of
/// [`ExtractOptions::passwords`] in order (empty and duplicate entries are skipped);
/// [`ExtractReport::password_used`] says which one worked. A set with known missing
/// volumes fails immediately with [`ExtractError::MissingVolume`].
pub fn extract(
    set: &ArchiveSet,
    dest: &Path,
    opts: &ExtractOptions,
) -> Result<ExtractReport, ExtractError> {
    if let Some(name) = set.missing.first() {
        return Err(ExtractError::MissingVolume { name: name.clone() });
    }
    if set.volumes.is_empty() {
        return Err(ExtractError::Corrupt("archive set has no volumes".into()));
    }
    let unrar = match set.kind {
        ArchiveKind::Rar => Some(match &opts.unrar {
            Some(p) => p.clone(),
            None => find_unrar().ok_or(ExtractError::NotInstalled)?,
        }),
        _ => None,
    };
    fs::create_dir_all(dest)?;

    let mut attempts: Vec<Option<&str>> = vec![None];
    for p in &opts.passwords {
        if !p.is_empty() && !attempts.contains(&Some(p.as_str())) {
            attempts.push(Some(p.as_str()));
        }
    }

    let mut saw_wrong_password = false;
    // Set by the extractors when the archive is (or looks) encrypted.
    let mut encrypted = false;
    let mut last_err: Option<ExtractError> = None;
    for (i, password) in attempts.iter().enumerate() {
        opts.check_cancel()?;
        let stage = stage::new_stage(dest)?;
        let attempt = match (&unrar, set.kind) {
            (Some(unrar), _) => {
                rar::extract_rar(set, stage.path(), *password, unrar, opts, &mut encrypted)
                    .map(|run| run.volumes)
            }
            (None, ArchiveKind::Zip) => {
                native::extract_zip(set, stage.path(), *password, opts, &mut encrypted)
                    .map(|_| set.volumes.clone())
            }
            (None, _) => native::extract_sevenz(set, stage.path(), *password, opts, &mut encrypted)
                .map(|_| set.volumes.clone()),
        };
        match attempt {
            Ok(volumes_used) => {
                let files: Vec<PathBuf> =
                    stage::commit(stage.path(), dest, opts.keep_paths, opts.overwrite)?;
                return Ok(ExtractReport {
                    files,
                    volumes_used,
                    password_used: password.map(str::to_owned),
                });
            }
            Err(ExtractError::WrongPassword) => {
                tracing::debug!(set = %set.name, attempt = i, "password rejected");
                saw_wrong_password = true;
            }
            // Old unrar versions, ZipCrypto and 7z report a wrong password as a CRC error,
            // so keep trying while candidates remain, but only for archives that are (or
            // look) encrypted. Plain damage fails fast.
            Err(e @ ExtractError::CrcError { .. }) if encrypted && i + 1 < attempts.len() => {
                last_err = Some(e);
            }
            Err(e) => return Err(e),
        }
    }
    Err(if saw_wrong_password {
        ExtractError::WrongPassword
    } else {
        last_err.unwrap_or(ExtractError::WrongPassword)
    })
}
