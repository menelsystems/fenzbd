//! Verification and repair: quick check, par2 verify/repair, SFV.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use fenzbd_core::JobStatus;
use fenzbd_core::post::{FileInfo, RetryRequest, stage};
use fenzbd_par2::{
    Error as Par2Error, Par2Index, Progress, ProgressEvent, RecoverySet, RepairOptions, SetId,
    Stage as P2Stage, VerifyOptions, candidate_extra_files, is_par2_file, parse_volume_name,
    repair, verify,
};

use crate::fsutil::{ext_of, format_duration, list_files, name_of};
use crate::pipeline::Pipeline;
use crate::state::{Flow, Reporter};

/// Result of the verification stage.
#[derive(Debug)]
pub(crate) enum ParOutcome {
    /// Finished; check `par_error` for the verdict.
    Done,
    /// Not enough blocks: the job must go back to the queue.
    Retry(RetryRequest),
}

/// One recovery set on disk: its par2 files and a cheap index of its contents.
struct SetGroup {
    id: SetId,
    name: String,
    paths: Vec<PathBuf>,
    index: Par2Index,
}

/// Forwards par2 progress to the job's progress channel.
struct Par2Report<'a>(&'a Reporter);

impl Progress for Par2Report<'_> {
    fn event(&self, event: &ProgressEvent<'_>) {
        match event {
            ProgressEvent::FileStarted {
                stage: P2Stage::Verifying,
                index,
                total,
                ..
            } => self.0.emit(
                JobStatus::Verifying,
                format!("Verifying {:02}/{:02}", index + 1, total),
                None,
            ),
            ProgressEvent::FileStarted {
                stage: P2Stage::VerifyingRepair,
                index,
                total,
                ..
            } => self.0.emit(
                JobStatus::Repairing,
                format!("Verifying repair {:02}/{:02}", index + 1, total),
                None,
            ),
            ProgressEvent::Advanced {
                stage: P2Stage::Repairing,
                done,
                total,
            } if *total > 0 => {
                let frac = *done as f64 / *total as f64;
                self.0.emit(
                    JobStatus::Repairing,
                    format!("Repairing {:2.0}%", frac * 100.0),
                    Some(frac as f32),
                );
            }
            _ => {}
        }
    }

    fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }
}

impl Pipeline<'_> {
    /// par2 files present in the job folder.
    fn par2_files(&self) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = list_files(&self.job.work_dir)
            .into_iter()
            .filter(|p| name_of(p).to_lowercase().ends_with(".par2") && is_par2_file(p))
            .collect();
        for fi in self.job.files.iter().filter(|f| f.is_par2) {
            let p = self.job.work_dir.join(&fi.path);
            if !found.contains(&p) && is_par2_file(&p) {
                found.push(p);
            }
        }
        found.sort();
        found
    }

    /// Blocks in par2 volumes that were postponed during the download: listed in the job's
    /// files but not (or only as an empty file) on disk.
    fn postponed_blocks(&self, set_name: &str) -> u32 {
        let single_set = self.par2_sets_hint <= 1;
        self.job
            .files
            .iter()
            .filter(|f| f.is_par2)
            .filter(|f| {
                let p = self.job.work_dir.join(&f.path);
                fs::metadata(&p).map_or(true, |m| m.len() == 0)
            })
            .map(|f| parse_volume_name(&name_of(&f.path)))
            .filter(|v| v.blocks > 0 && (single_set || v.set_name.eq_ignore_ascii_case(set_name)))
            .map(|v| v.blocks)
            .sum()
    }

    /// Verify (and repair) every par2 set of the job; fall back to SFV when there is none.
    pub(crate) fn parring(&mut self) -> Flow<ParOutcome> {
        let work = self.job.work_dir.clone();
        let mut groups: Vec<SetGroup> = Vec::new();
        let files = self.par2_files();
        let mut broken = 0usize;
        for path in files {
            match Par2Index::from_file(&path) {
                Ok(index) => {
                    let name = parse_volume_name(&name_of(&path)).set_name;
                    if let Some(g) = groups.iter_mut().find(|g| g.id == index.set_id) {
                        if index.files.len() > g.index.files.len() {
                            g.index = index;
                        }
                        g.paths.push(path);
                    } else {
                        groups.push(SetGroup {
                            id: index.set_id,
                            name,
                            paths: vec![path],
                            index,
                        });
                    }
                }
                Err(e) => {
                    tracing::warn!(file = %path.display(), error = %e, "unreadable par2 file");
                    broken += 1;
                }
            }
        }
        self.par2_sets_hint = groups.len();
        self.rep.check()?;

        if groups.is_empty() {
            if broken > 0 {
                self.fail_repair(
                    "Invalid par2 files or invalid PAR2 parameters, cannot verify or repair",
                );
                return Ok(ParOutcome::Done);
            }
            self.no_par2_sets();
            return Ok(ParOutcome::Done);
        }
        self.had_par2 = true;

        for group in &groups {
            self.rep.check()?;
            let started = Instant::now();
            self.rep
                .emit(JobStatus::QuickCheck, "Repair Quick Checking", None);
            let (ok, renames) = self.quick_check(&group.index);
            for (from, to) in &renames {
                if let Some(parent) = to.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if let Err(e) = fs::rename(from, to) {
                    tracing::warn!(from = %from.display(), to = %to.display(), error = %e, "par2 rename failed");
                }
            }
            if ok {
                self.stages
                    .add_set(stage::REPAIR, &group.name, "Quick Check OK");
                self.par_cleanup(group);
                continue;
            }
            match self.verify_and_repair(group, &work, started)? {
                SetResult::Ok => self.par_cleanup(group),
                SetResult::Failed => self.par_error = true,
                SetResult::Retry(r) => return Ok(ParOutcome::Retry(r)),
            }
        }
        Ok(ParOutcome::Done)
    }

    fn fail_repair(&mut self, msg: &str) {
        self.stages.add(stage::REPAIR, msg);
        self.fail_msg = msg.to_owned();
        self.par_error = true;
    }

    /// No par2 data: try SFV (when enabled), otherwise assume everything is fine.
    fn no_par2_sets(&mut self) {
        self.stages
            .add_set(stage::REPAIR, &self.job.name.clone(), "No par2 sets");
        if self.cfg.sfv_check
            && let Some(ok) = self.sfv_check()
        {
            self.par_error = !ok;
        }
    }

    /// Delete a verified set's par2 files (`enable_par_cleanup`).
    fn par_cleanup(&self, group: &SetGroup) {
        if !self.cfg.enable_par_cleanup {
            return;
        }
        for p in &group.paths {
            let _ = fs::remove_file(p);
        }
    }

    /// Compare engine-supplied whole-file CRCs with the par2 file hashes. Returns whether every
    /// file matched and the renames that move misnamed files to their par2 names.
    fn quick_check(&self, index: &Par2Index) -> (bool, Vec<(PathBuf, PathBuf)>) {
        let work = &self.job.work_dir;
        let known: Vec<(PathBuf, &FileInfo)> = self
            .job
            .files
            .iter()
            .filter(|f| !f.is_par2)
            .map(|f| (work.join(&f.path), f))
            .collect();
        let target_of = |name: &str| -> Option<PathBuf> {
            let rel = Path::new(name);
            rel.components()
                .all(|c| matches!(c, Component::Normal(_)))
                .then(|| work.join(rel))
        };
        let targets: Vec<Option<PathBuf>> =
            index.files.iter().map(|f| target_of(&f.name)).collect();
        let claimed: HashSet<&PathBuf> = targets.iter().flatten().collect();
        let mut taken: HashSet<PathBuf> = HashSet::new();
        let mut renames = Vec::new();
        let mut ok = true;
        for (f, target) in index.files.iter().zip(&targets) {
            let Some(target) = target else {
                ok = false;
                continue;
            };
            let ignorable = self.cfg.quick_check_ignored(target);
            if f.size == 0 {
                ok &= target.exists() || ignorable;
                continue;
            }
            let on_disk = fs::metadata(target).ok().map(|m| m.len());
            if let Some((_, fi)) = known.iter().find(|(p, _)| p == target) {
                let matches = f.crc32.is_some()
                    && fi.crc32 == f.crc32
                    && fi.size == f.size
                    && on_disk == Some(f.size);
                ok &= matches || ignorable;
                taken.insert(target.clone());
                continue;
            }
            if on_disk.is_some() {
                // Present but without a CRC from the download: cannot vouch for it.
                ok &= ignorable;
                continue;
            }
            let donor = known.iter().find(|(p, fi)| {
                !claimed.contains(p)
                    && !taken.contains(p)
                    && f.crc32.is_some()
                    && fi.crc32 == f.crc32
                    && fi.size == f.size
                    && p.is_file()
            });
            match donor {
                Some((p, _)) => {
                    taken.insert(p.clone());
                    renames.push((p.clone(), target.clone()));
                }
                None => ok &= ignorable,
            }
        }
        (ok, renames)
    }

    fn verify_and_repair(
        &mut self,
        group: &SetGroup,
        work: &Path,
        started: Instant,
    ) -> Flow<SetResult> {
        let name = group.name.clone();
        let progress = Par2Report(&self.rep);
        self.rep.emit(JobStatus::Verifying, "Verifying 00/00", None);
        let set = match RecoverySet::load(&group.paths) {
            Ok(s) => s,
            Err(e) => {
                tracing::warn!(set = %name, error = %e, "cannot load par2 set");
                self.fail_repair(
                    "Invalid par2 files or invalid PAR2 parameters, cannot verify or repair",
                );
                return Ok(SetResult::Failed);
            }
        };
        let extras = candidate_extra_files(&set, work).unwrap_or_default();
        let report = match verify(&set, work, &extras, &VerifyOptions::default(), &progress) {
            Ok(r) => r,
            Err(Par2Error::Cancelled) => return Err(crate::state::Aborted),
            Err(e) => return Ok(self.repair_failed(&e)),
        };
        let elapsed = format_duration(started.elapsed());
        if report.is_complete() {
            self.stages.add_set(
                stage::REPAIR,
                &name,
                &format!("Verified in {elapsed}, all files correct"),
            );
            return Ok(SetResult::Ok);
        }
        self.stages.add_set(
            stage::REPAIR,
            &name,
            &format!("Verified in {elapsed}, repair is required"),
        );
        if report.blocks_needed > report.blocks_available {
            let short = report.blocks_needed - report.blocks_available;
            return Ok(self.short_of_blocks(&name, short));
        }

        let started = Instant::now();
        self.rep
            .emit(JobStatus::Repairing, "Repairing  0%", Some(0.0));
        let opts = RepairOptions {
            memory_limit: self.cfg.par2_memory_limit,
        };
        match repair(&set, &report, &opts, &progress) {
            Ok(_) => {
                self.stages.add_set(
                    stage::REPAIR,
                    &name,
                    &format!(
                        "Repaired in {} ({} blocks)",
                        format_duration(started.elapsed()),
                        report.blocks_needed
                    ),
                );
                Ok(SetResult::Ok)
            }
            Err(Par2Error::Cancelled) => Err(crate::state::Aborted),
            Err(Par2Error::Unsolvable { needed, usable }) => {
                Ok(self.short_of_blocks(&name, needed.saturating_sub(usable).max(1)))
            }
            Err(Par2Error::InsufficientRecovery { needed, available }) => {
                Ok(self.short_of_blocks(&name, needed.saturating_sub(available)))
            }
            Err(e) => Ok(self.repair_failed(&e)),
        }
    }

    /// Ask for more blocks when postponed volumes can supply them, otherwise fail the set.
    fn short_of_blocks(&mut self, set: &str, short: u32) -> SetResult {
        if self.postponed_blocks(set) >= short {
            self.rep.emit(
                JobStatus::Fetching,
                format!("Fetching {short} blocks..."),
                None,
            );
            return SetResult::Retry(RetryRequest::FetchMoreBlocks {
                set: set.to_owned(),
                blocks: short,
            });
        }
        self.fail_repair(&format!(
            "Repair failed, not enough repair blocks ({short} short)"
        ));
        SetResult::Failed
    }

    fn repair_failed(&mut self, e: &Par2Error) -> SetResult {
        let reason = match e {
            Par2Error::Io { source, .. }
                if matches!(
                    source.kind(),
                    std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
                ) =>
            {
                "Disk full".to_owned()
            }
            other => other.to_string(),
        };
        self.fail_repair(&format!("Repairing failed, {reason}"));
        SetResult::Failed
    }

    /// SFV verification. `None` when the job has no SFV file.
    pub(crate) fn sfv_check(&mut self) -> Option<bool> {
        let work = self.job.work_dir.clone();
        let files = list_files(&work);
        let sfvs: Vec<PathBuf> = files
            .iter()
            .filter(|p| ext_of(p) == "sfv")
            .cloned()
            .collect();
        if sfvs.is_empty() {
            return None;
        }
        self.rep
            .emit(JobStatus::Verifying, "Trying SFV verification ...", None);
        self.stages.add(stage::REPAIR, "Trying SFV verification");
        let mut entries: Vec<(String, u32)> = Vec::new();
        for sfv in &sfvs {
            if let Ok(bytes) = fs::read(sfv) {
                entries.extend(parse_sfv(&String::from_utf8_lossy(&bytes)));
            }
        }
        let total = entries.len();
        let mut failed = false;
        let mut claimed: HashSet<PathBuf> = HashSet::new();
        let mut pending = Vec::new();
        for (i, (name, crc)) in entries.iter().enumerate() {
            self.rep.emit(
                JobStatus::Verifying,
                format!("Verifying {:02}/{:02}", i + 1, total),
                None,
            );
            let path = work.join(name);
            let ignorable = self.cfg.quick_check_ignored(Path::new(name));
            if path.is_file() {
                claimed.insert(path.clone());
                if self.file_crc(&path) != Some(*crc) && !ignorable {
                    failed = true;
                }
            } else {
                pending.push((path, *crc, ignorable));
            }
        }
        for (path, crc, ignorable) in pending {
            let donor = files
                .iter()
                .find(|p| !claimed.contains(*p) && self.file_crc(p) == Some(crc));
            if let Some(donor) = donor.cloned() {
                if let Some(parent) = path.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                if fs::rename(&donor, &path).is_ok() {
                    claimed.insert(path);
                    continue;
                }
            }
            if !ignorable {
                failed = true;
            }
        }
        if failed {
            let names = sfvs
                .iter()
                .map(|p| name_of(p))
                .collect::<Vec<_>>()
                .join("; ");
            let msg = format!("Some files failed to verify against \"{names}\"");
            self.stages.add(stage::REPAIR, msg.clone());
            self.fail_msg = msg;
            Some(false)
        } else {
            self.stages
                .add(stage::REPAIR, "Verified successfully using SFV files");
            Some(true)
        }
    }

    /// CRC32 of a file: the engine's value when it matches the size on disk, else computed.
    fn file_crc(&self, path: &Path) -> Option<u32> {
        let size = fs::metadata(path).ok()?.len();
        let known = self
            .job
            .files
            .iter()
            .find(|f| self.job.work_dir.join(&f.path) == path && f.size == size)
            .and_then(|f| f.crc32);
        known.or_else(|| crc32_of(path))
    }
}

enum SetResult {
    Ok,
    Failed,
    Retry(RetryRequest),
}

fn crc32_of(path: &Path) -> Option<u32> {
    let mut f = fs::File::open(path).ok()?;
    let mut h = crc32fast::Hasher::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            return Some(h.finalize());
        }
        h.update(&buf[..n]);
    }
}

/// Parse SFV lines (`name CRC32`), skipping comments and malformed lines.
pub(crate) fn parse_sfv(text: &str) -> Vec<(String, u32)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with(';'))
        .filter_map(|l| {
            let (name, crc) = l.rsplit_once(char::is_whitespace)?;
            let crc = u32::from_str_radix(crc, 16)
                .ok()
                .filter(|_| crc.len() == 8)?;
            Some((name.trim().to_owned(), crc))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sfv_lines() {
        let t = "; comment\nfile one.bin  DEADBEEF\n\nbad line\nb.txt 0000000g\nc.txt 00000001\n";
        assert_eq!(
            parse_sfv(t),
            vec![
                ("file one.bin".to_owned(), 0xDEAD_BEEF),
                ("c.txt".to_owned(), 1)
            ]
        );
    }
}
