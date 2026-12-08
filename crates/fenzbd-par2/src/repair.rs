//! Repair: rebuild missing input slices from recovery slices.
//!
//! With `K` the missing input slices and `E` a set of `|K|` recovery exponents
//! whose submatrix `A[j][k] = c_K[k]^E[j]` is invertible:
//!
//! ```text
//! D_K = A⁻¹ · (R_E − Σ_present c_i^E · D_i)
//! ```
//!
//! so every missing slice is one linear combination of all present input
//! slices and the chosen recovery slices; the coefficients are computed once
//! and the data is streamed through the windowed [`engine`](crate::engine).
//! Recovery slices are picked greedily in exponent order, skipping any that are
//! linearly dependent on those already chosen (e.g. exponents that are equal
//! modulo the order of the missing slices' constants).
//!
//! Damaged and missing files are written to a temporary file next to the
//! target, every rebuilt slice is checked against its MD5 while being written,
//! the whole file is re-hashed, and only then are misnamed files renamed and
//! the temporary files moved into place.

use crate::engine::{self, Input};
use crate::error::{Error, IoContext, Result};
use crate::gf;
use crate::io::{Source, sat_usize, write_all_at};
use crate::matrix::{Matrix, select_independent_rows};
use crate::packet::Md5Hash;
use crate::progress::{Progress, ProgressEvent, Stage, check_cancel};
use crate::set::RecoverySet;
use crate::verify::{FileStatus, VerifyReport};
use md5::{Digest, Md5};
use rayon::prelude::*;
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};

/// Options for [`repair`].
#[derive(Clone, Debug)]
pub struct RepairOptions {
    /// Upper bound for the slice windows and multiplication tables held while
    /// computing (never below a floor of about `missing * 1.1 KiB`). The
    /// coefficient matrix (`missing * (present + missing) * 2` bytes) and the
    /// per-file bookkeeping come on top.
    pub memory_limit: usize,
}

impl Default for RepairOptions {
    fn default() -> Self {
        Self {
            memory_limit: 256 * 1024 * 1024,
        }
    }
}

/// What [`repair`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RepairOutcome {
    /// Files rewritten (repaired or rebuilt) at their target paths.
    pub repaired: Vec<PathBuf>,
    /// Misnamed files moved into place: `(old path, new path)`.
    pub renamed: Vec<(PathBuf, PathBuf)>,
    /// Empty files (re)created.
    pub created_empty: Vec<PathBuf>,
    /// Recovery slices used.
    pub blocks_used: u32,
    /// Files outside the recoverable set that are missing or damaged and so
    /// could not be repaired (everything else was).
    pub unrecoverable: Vec<String>,
}

/// Deletes temporary files unless disarmed.
struct TempGuard(Vec<PathBuf>);

impl Drop for TempGuard {
    fn drop(&mut self) {
        for p in &self.0 {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// A hidden sibling of `target` with the given suffix. Long names are
/// replaced by their MD5 so the result stays within NAME_MAX.
fn sibling(target: &Path, suffix: &str) -> PathBuf {
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let stem = if name.len() > 200 {
        Md5::digest(name.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    } else {
        name
    };
    target.with_file_name(format!(".{stem}.fenzbd-par2.{suffix}"))
}

fn temp_path(target: &Path) -> PathBuf {
    sibling(target, "tmp")
}

/// Flush directory entries (renames) to disk; a no-op where unsupported.
fn sync_dir(dir: &Path) {
    #[cfg(unix)]
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Move `from` over `to`. An existing `to` is moved aside first and put back
/// if the rename fails.
fn replace_with_backup(from: &Path, to: &Path) -> Result<()> {
    ensure_parent(to)?;
    if std::fs::symlink_metadata(to).is_err() {
        return std::fs::rename(from, to).at(from);
    }
    let backup = sibling(to, "bak");
    std::fs::rename(to, &backup).at(to)?;
    match std::fs::rename(from, to) {
        Ok(()) => {
            let _ = std::fs::remove_file(&backup);
            Ok(())
        }
        Err(e) => {
            let _ = std::fs::rename(&backup, to);
            Err(Error::io(from, e))
        }
    }
}

const COPY_CHUNK: usize = 1024 * 1024;

fn ensure_parent(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).at(parent)?;
    }
    Ok(())
}

/// Repair the set according to `report` (from [`verify`](crate::verify())).
pub fn repair(
    set: &RecoverySet,
    report: &VerifyReport,
    options: &RepairOptions,
    progress: &dyn Progress,
) -> Result<RepairOutcome> {
    if report.set_id != set.set_id || report.files.len() != set.files.len() {
        return Err(Error::InvalidOptions(
            "verification report belongs to another recovery set".into(),
        ));
    }
    let mut outcome = RepairOutcome::default();
    if report.is_complete() {
        return Ok(outcome);
    }
    // Files outside the recoverable set are reported, not fatal.
    outcome.unrecoverable = report.unrecoverable();
    let s = set.slice_size;

    // Global input slice numbering over the recoverable files.
    let mut base = Vec::with_capacity(set.files.len());
    let mut total = 0usize;
    for f in &set.files {
        base.push(total);
        if f.recoverable {
            total += f.slices.len();
        }
    }
    let logs = gf::input_logs(total).ok_or(Error::TooManySlices(total as u64))?;

    let rebuild: Vec<usize> = report
        .files
        .iter()
        .filter(|r| {
            r.recoverable
                && set.files[r.index].size > 0
                && matches!(r.status, FileStatus::Damaged { .. } | FileStatus::Missing)
        })
        .map(|r| r.index)
        .collect();
    let mut is_rebuilt = vec![false; set.files.len()];
    for &fi in &rebuild {
        is_rebuilt[fi] = true;
    }

    // Missing slices (in rebuilt files) and present slices (everywhere).
    let mut missing: Vec<(usize, usize)> = Vec::new();
    let mut present: Vec<(usize, usize)> = Vec::new();
    for (fi, f) in set.files.iter().enumerate() {
        if !f.recoverable {
            continue;
        }
        for si in 0..f.slices.len() {
            match report.locations[fi][si] {
                Some(_) => present.push((fi, si)),
                None if is_rebuilt[fi] => missing.push((fi, si)),
                None => {
                    return Err(Error::InvalidOptions(format!(
                        "slice {si} of complete file {} has no location",
                        f.name
                    )));
                }
            }
        }
    }
    let m = missing.len();
    let available = set.recovery.len();
    if m > available {
        return Err(Error::InsufficientRecovery {
            needed: m as u32,
            available: available as u32,
        });
    }

    // Choose recovery slices and solve.
    let exponents: Vec<u32> = set.recovery.keys().copied().collect();
    let missing_logs: Vec<u32> = missing.iter().map(|&(f, s)| logs[base[f] + s]).collect();
    let chosen: Vec<u32> = if m == 0 {
        Vec::new()
    } else {
        let rows = exponents.iter().map(|&e| {
            missing_logs
                .iter()
                .map(|&l| gf::coefficient(l, e))
                .collect()
        });
        let picked = select_independent_rows(rows, m);
        if picked.len() < m {
            return Err(Error::Unsolvable {
                needed: m as u32,
                usable: picked.len() as u32,
            });
        }
        picked.into_iter().map(|i| exponents[i]).collect()
    };
    outcome.blocks_used = m as u32;
    let coeffs: Vec<Vec<u16>> = if m == 0 {
        Vec::new()
    } else {
        let a: Vec<Vec<u16>> = chosen
            .iter()
            .map(|&e| {
                missing_logs
                    .iter()
                    .map(|&l| gf::coefficient(l, e))
                    .collect()
            })
            .collect();
        let inv = Matrix::from_rows(&a).invert().ok_or(Error::Unsolvable {
            needed: m as u32,
            usable: 0,
        })?;
        build_coefficients(&inv, &chosen, &present, &logs, &base)
    };

    // Open sources.
    let sources: Vec<Source> = report
        .sources
        .iter()
        .zip(&report.source_lens)
        .map(|(info, lens)| Source::open(&info.paths, Some(lens)))
        .collect::<Result<_>>()?;
    let mut par2_sources: HashMap<PathBuf, Source> = HashMap::new();
    for e in &chosen {
        let r = &set.recovery[e];
        if !par2_sources.contains_key(&r.path) {
            let src = Source::open(std::slice::from_ref(&r.path), None)?;
            par2_sources.insert(r.path.clone(), src);
        }
    }

    // Temporary output files with the slices we already have.
    let mut guard = TempGuard(Vec::new());
    let mut temps: HashMap<usize, (PathBuf, File)> = HashMap::new();
    for &fi in &rebuild {
        let target = &report.files[fi].target;
        ensure_parent(target)?;
        let tmp = temp_path(target);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&tmp)
            .at(&tmp)?;
        guard.0.push(tmp.clone());
        // The size is bounded by the validated slice table (≤ 32768 slices of
        // ≤ 4 GiB). The file is sparse until written; running out of space
        // surfaces as a write error and the guard removes every temp file.
        file.set_len(set.files[fi].size).at(&tmp)?;
        temps.insert(fi, (tmp, file));
    }
    let copies: Vec<(usize, usize)> = present
        .iter()
        .copied()
        .filter(|(fi, _)| temps.contains_key(fi))
        .collect();
    copies.par_iter().try_for_each(|&(fi, si)| -> Result<()> {
        check_cancel(progress)?;
        let Some(loc) = report.locations[fi][si] else {
            return Ok(());
        };
        let len = set.files[fi].slice_len(si, s);
        let mut buf = vec![0u8; sat_usize(len).min(COPY_CHUNK)];
        let (path, file) = &temps[&fi];
        let mut done = 0u64;
        while done < len {
            let n = sat_usize(len - done).min(buf.len());
            sources[loc.source].read_exact_at(&mut buf[..n], loc.offset + done)?;
            write_all_at(file, &buf[..n], si as u64 * s + done).at(path)?;
            done += n as u64;
        }
        Ok(())
    })?;

    // Compute the missing slices.
    if m > 0 {
        let mut inputs: Vec<Input<'_>> = present
            .iter()
            .filter_map(|&(fi, si)| {
                report.locations[fi][si].map(|loc| Input {
                    source: &sources[loc.source],
                    offset: loc.offset,
                    len: set.files[fi].slice_len(si, s),
                })
            })
            .collect();
        for e in &chosen {
            let r = &set.recovery[e];
            inputs.push(Input {
                source: &par2_sources[&r.path],
                offset: r.offset,
                len: s,
            });
        }
        let mut hashers: Vec<Md5> = vec![Md5::new(); m];
        engine::combine(
            &inputs,
            &coeffs,
            s,
            options.memory_limit,
            progress,
            Stage::Repairing,
            |w, outs| {
                outs.par_iter()
                    .zip(hashers.par_iter_mut())
                    .zip(missing.par_iter())
                    .try_for_each(|((out, h), &(fi, si))| -> Result<()> {
                        h.update(out);
                        let len = set.files[fi].slice_len(si, s);
                        if w < len {
                            let n = sat_usize(len - w).min(out.len());
                            let (path, file) = &temps[&fi];
                            write_all_at(file, &out[..n], si as u64 * s + w).at(path)?;
                        }
                        Ok(())
                    })
            },
        )?;
        for (h, &(fi, si)) in hashers.into_iter().zip(&missing) {
            let digest: Md5Hash = h.finalize().into();
            if digest != set.files[fi].slices[si].md5 {
                return Err(Error::RepairVerificationFailed(set.files[fi].name.clone()));
            }
        }
    }

    // Re-verify the rebuilt files completely.
    let total_files = rebuild.len();
    rebuild
        .par_iter()
        .enumerate()
        .try_for_each(|(index, &fi)| -> Result<()> {
            let (path, file) = &temps[&fi];
            progress.event(&ProgressEvent::FileStarted {
                stage: Stage::VerifyingRepair,
                path: &report.files[fi].target,
                index,
                total: total_files,
            });
            file.sync_all().at(path)?;
            if md5_of(path)? != set.files[fi].md5 {
                return Err(Error::RepairVerificationFailed(set.files[fi].name.clone()));
            }
            Ok(())
        })?;
    drop(temps);

    // Renames (damaged targets moved aside and restored on failure), then
    // move rebuilt files into place.
    let mut touched_dirs: Vec<PathBuf> = Vec::new();
    let mut touch = |p: &Path| {
        if let Some(d) = p.parent()
            && !touched_dirs.iter().any(|t| t == d)
        {
            touched_dirs.push(d.to_path_buf());
        }
    };
    for (from, to) in report.renames() {
        replace_with_backup(&from, &to)?;
        touch(&from);
        touch(&to);
        outcome.renamed.push((from, to));
    }
    for &fi in &rebuild {
        let target = &report.files[fi].target;
        let tmp = temp_path(target);
        std::fs::rename(&tmp, target).at(target)?;
        guard.0.retain(|p| *p != tmp);
        touch(target);
        outcome.repaired.push(target.clone());
    }
    for r in &report.files {
        if set.files[r.index].size == 0 && r.needs_repair() {
            ensure_parent(&r.target)?;
            File::create(&r.target).at(&r.target)?;
            touch(&r.target);
            outcome.created_empty.push(r.target.clone());
        }
    }
    for d in &touched_dirs {
        sync_dir(d);
    }
    tracing::info!(
        repaired = outcome.repaired.len(),
        renamed = outcome.renamed.len(),
        blocks = outcome.blocks_used,
        "par2 repair finished"
    );
    Ok(outcome)
}

/// Coefficients of each missing slice over [present slices..., chosen recovery slices...].
fn build_coefficients(
    inv: &Matrix,
    chosen: &[u32],
    present: &[(usize, usize)],
    logs: &[u32],
    base: &[usize],
) -> Vec<Vec<u16>> {
    let m = inv.rows();
    // One column per present slice: Σ_j inv[k][j] · c_p^{e_j}.
    let columns: Vec<Vec<u16>> = present
        .par_iter()
        .map(|&(fi, si)| {
            let l = logs[base[fi] + si];
            let v: Vec<u16> = chosen.iter().map(|&e| gf::coefficient(l, e)).collect();
            (0..m)
                .map(|k| {
                    inv.row(k)
                        .iter()
                        .zip(&v)
                        .fold(0u16, |acc, (&a, &b)| acc ^ gf::mul(a, b))
                })
                .collect()
        })
        .collect();
    (0..m)
        .map(|k| {
            let mut row: Vec<u16> = columns.iter().map(|c| c[k]).collect();
            row.extend_from_slice(inv.row(k));
            row
        })
        .collect()
}

fn md5_of(path: &Path) -> Result<Md5Hash> {
    use std::io::Read;
    let mut f = File::open(path).at(path)?;
    let mut h = Md5::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).at(path)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}
