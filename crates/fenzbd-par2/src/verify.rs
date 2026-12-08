//! Verification: locate every input slice of a recovery set on disk.
//!
//! Each candidate file ("source": a target file, an extra file, or a joined
//! group of split files `name.001`, `name.002`, ...) is scanned in two phases:
//!
//! 1. **Aligned** (parallel): every slice-aligned window is checked — first
//!    against the slice expected at that position (for target files), then
//!    against any slice of the set by CRC32 lookup + MD5 confirmation. This
//!    finds intact files, misnamed files and slice-aligned data fast.
//! 2. **Rolling** (sequential, only over unmatched gaps): a rolling CRC32 slides
//!    byte by byte; hits in a bitset filter and CRC table are confirmed by MD5,
//!    and after each match the scan jumps a whole slice. This finds displaced
//!    data (insertions/deletions) like par2cmdline does.
//!
//! Short final slices are matched by their unpadded CRC at the positions they
//! can sensibly be: the aligned position in a target, right after the preceding
//! slice of the same file, and at the start and end of each source.

use crate::crc::{RollingCrc, crc32_zero_unpad};
use crate::error::{IoContext, Result};
use crate::io::{Source, sat_usize};
use crate::packet::{HASH16K_LEN, Md5Hash};
use crate::progress::{Progress, ProgressEvent, Stage, check_cancel};
use crate::set::RecoverySet;
use md5::{Digest, Md5};
use rayon::prelude::*;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// How far to search for displaced data.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum RollingScan {
    /// Only slice-aligned positions are checked.
    Off,
    /// Rolling search in target files only; extra files are checked aligned.
    TargetsOnly,
    /// Rolling search everywhere (par2cmdline behaviour).
    #[default]
    All,
}

/// Options for [`verify`].
#[derive(Clone, Debug)]
pub struct VerifyOptions {
    /// Rolling-search depth.
    pub rolling_scan: RollingScan,
    /// Slices already known good (`Some(true)`, not re-read) or bad
    /// (`Some(false)`, not checked in place) per file name, e.g. vouched for by
    /// yEnc article CRCs. Indexed by slice; shorter vectors leave the rest unknown.
    pub known_blocks: HashMap<String, Vec<Option<bool>>>,
    /// Scan extra files named `<target>.001`, `<target>.002`, ... as one joined
    /// stream (so a split file can be rebuilt from its pieces).
    pub join_split_files: bool,
    /// Skip scanning extra files when all target files are already complete.
    pub skip_extras_when_complete: bool,
}

impl Default for VerifyOptions {
    fn default() -> Self {
        Self {
            rolling_scan: RollingScan::All,
            known_blocks: HashMap::new(),
            join_split_files: true,
            skip_extras_when_complete: true,
        }
    }
}

/// Outcome for one file of the set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileStatus {
    /// The target file is present and correct.
    Complete,
    /// The target is missing or damaged, but a complete copy exists under
    /// another name; repair renames it into place.
    FoundAs(PathBuf),
    /// The target exists but is not correct. `good_slices` of its slices were
    /// found (anywhere), `bad_slices` are missing and need recovery data.
    Damaged {
        /// Slices found.
        good_slices: u32,
        /// Slices missing.
        bad_slices: u32,
    },
    /// The target does not exist (some slices may still have been found
    /// elsewhere; see [`FileReport::slices_found`]).
    Missing,
}

/// Verification result for one file.
#[derive(Clone, Debug)]
pub struct FileReport {
    /// Index into [`RecoverySet::files`].
    pub index: usize,
    /// File name from the set.
    pub name: String,
    /// Where the file belongs.
    pub target: PathBuf,
    /// Status.
    pub status: FileStatus,
    /// Slices of this file located anywhere.
    pub slices_found: u32,
    /// Slices in this file.
    pub slices_total: u32,
    /// File size in bytes.
    pub size: u64,
    /// Whether the file is covered by recovery data.
    pub recoverable: bool,
}

impl FileReport {
    /// Whether repair has to do something for this file.
    pub fn needs_repair(&self) -> bool {
        !matches!(self.status, FileStatus::Complete)
    }
}

/// A scanned file (or joined group) and how many slices it contributed.
#[derive(Clone, Debug)]
pub struct SourceReport {
    /// The file, or the pieces of a joined group in order.
    pub paths: Vec<PathBuf>,
    /// Distinct slices of the set found in it.
    pub slices_found: u32,
    /// The file of the set this is the target of, if any.
    pub target_of: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Location {
    pub(crate) source: usize,
    pub(crate) offset: u64,
}

/// Result of [`verify`].
#[derive(Clone, Debug)]
pub struct VerifyReport {
    /// One entry per file of the set, in set order.
    pub files: Vec<FileReport>,
    /// Missing input slices in the recoverable files.
    pub blocks_needed: u32,
    /// Recovery slices available.
    pub blocks_available: u32,
    /// Every scanned source.
    pub sources: Vec<SourceReport>,
    pub(crate) source_lens: Vec<Vec<u64>>,
    pub(crate) locations: Vec<Vec<Option<Location>>>,
    pub(crate) set_id: crate::packet::SetId,
}

impl VerifyReport {
    /// All files complete; nothing to do.
    pub fn is_complete(&self) -> bool {
        self.files.iter().all(|f| !f.needs_repair())
    }

    /// The recoverable files can all be repaired (subject to the recovery
    /// matrix being solvable). Files outside the recoverable set are reported
    /// by [`VerifyReport::unrecoverable`] and do not affect this.
    pub fn repair_possible(&self) -> bool {
        self.blocks_needed <= self.blocks_available
    }

    /// Repair would leave every file of the set complete.
    pub fn fully_repairable(&self) -> bool {
        self.repair_possible() && self.unrecoverable().is_empty()
    }

    /// Names of non-recoverable files that are missing or damaged (empty files
    /// excepted, those are recreated).
    pub fn unrecoverable(&self) -> Vec<String> {
        self.files
            .iter()
            .filter(|f| {
                !f.recoverable
                    && matches!(f.status, FileStatus::Missing | FileStatus::Damaged { .. })
                    && f.size > 0
            })
            .map(|f| f.name.clone())
            .collect()
    }

    /// Misnamed files that repair will rename: `(current path, target path)`.
    pub fn renames(&self) -> Vec<(PathBuf, PathBuf)> {
        self.files
            .iter()
            .filter_map(|f| match &f.status {
                FileStatus::FoundAs(p) => Some((p.clone(), f.target.clone())),
                _ => None,
            })
            .collect()
    }

    /// Number of damaged files.
    pub fn damaged_count(&self) -> usize {
        self.files
            .iter()
            .filter(|f| matches!(f.status, FileStatus::Damaged { .. }))
            .count()
    }

    /// Number of missing files.
    pub fn missing_count(&self) -> usize {
        self.files
            .iter()
            .filter(|f| matches!(f.status, FileStatus::Missing))
            .count()
    }

    /// Extra (non-target) files slices were taken from, with the count.
    pub fn extra_files_used(&self) -> Vec<(&[PathBuf], u32)> {
        self.sources
            .iter()
            .filter(|s| s.target_of.is_none() && s.slices_found > 0)
            .map(|s| (s.paths.as_slice(), s.slices_found))
            .collect()
    }
}

/// List regular files in `dir` that may hold misnamed members of the set: not
/// `.par2` files and not target paths of the set.
pub fn candidate_extra_files(set: &RecoverySet, dir: &Path) -> Result<Vec<PathBuf>> {
    let targets: HashSet<PathBuf> = target_paths(set, dir).into_iter().collect();
    let mut out = Vec::new();
    for entry in std::fs::read_dir(dir).at(dir)? {
        let entry = entry.at(dir)?;
        let path = entry.path();
        let is_file = entry.file_type().at(&path)?.is_file();
        let is_par2 = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("par2"));
        if is_file && !is_par2 && !targets.contains(&path) {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

/// Target path of every file of the set under `dir`. Names that sanitise to
/// the same path (or differ only in case) get `name.N.ext` so no two files
/// share a target.
pub(crate) fn target_paths(set: &RecoverySet, dir: &Path) -> Vec<PathBuf> {
    let mut used: HashSet<String> = HashSet::new();
    let key = |p: &Path| p.to_string_lossy().to_lowercase();
    set.files
        .iter()
        .map(|f| {
            let base = dir.join(f.relative_path());
            let mut candidate = base.clone();
            let mut n = 1;
            while !used.insert(key(&candidate)) {
                let stem = base
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let name = match base.extension() {
                    Some(e) => format!("{stem}.{n}.{}", e.to_string_lossy()),
                    None => format!("{stem}.{n}"),
                };
                candidate = base.with_file_name(name);
                n += 1;
            }
            candidate
        })
        .collect()
}

/// A slice key: (file index, slice index).
type Key = (u32, u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Found {
    file: u32,
    slice: u32,
    offset: u64,
}

const FILTER_BITS: u32 = 22;
const BATCH_BYTES: u64 = 8 * 1024 * 1024;
const ROLL_CHUNK: u64 = 4 * 1024 * 1024;
/// Slices up to this size are checked from an in-memory batch.
const IN_MEMORY_SLICE: u64 = 1024 * 1024;
/// Windows hashed in parallel per batch when slices are large.
const DISK_BATCH_WINDOWS: u64 = 16;
const HASH_CHUNK: usize = 1024 * 1024;
const CURSOR_CHUNK: usize = 1024 * 1024;

pub(crate) struct Ctx<'a> {
    set: &'a RecoverySet,
    slice: u64,
    full: HashMap<u32, Vec<Key>>,
    filter: Vec<u64>,
    tails: HashMap<(u64, u32), Vec<Key>>,
    tail_lens: Vec<u64>,
    /// CRC of the unpadded data of each slice.
    data_crc: Vec<Vec<u32>>,
    /// Slices with identical content (same length, CRC and MD5) as another.
    twins: HashMap<Key, Vec<Key>>,
    rolling: RollingCrc,
}

impl<'a> Ctx<'a> {
    pub(crate) fn new(set: &'a RecoverySet) -> Self {
        let s = set.slice_size;
        let mut full: HashMap<u32, Vec<Key>> = HashMap::new();
        let mut tails: HashMap<(u64, u32), Vec<Key>> = HashMap::new();
        let mut filter = vec![0u64; 1 << (FILTER_BITS - 6)];
        let mut data_crc = Vec::with_capacity(set.files.len());
        for (fi, f) in set.files.iter().enumerate() {
            let mut crcs = Vec::with_capacity(f.slices.len());
            if !f.recoverable {
                data_crc.push(crcs);
                continue;
            }
            for (si, c) in f.slices.iter().enumerate() {
                let len = f.slice_len(si, s);
                let key = (fi as u32, si as u32);
                if len == s {
                    full.entry(c.crc32).or_default().push(key);
                    let bit = c.crc32 & ((1 << FILTER_BITS) - 1);
                    filter[(bit >> 6) as usize] |= 1 << (bit & 63);
                    crcs.push(c.crc32);
                } else {
                    let crc = crc32_zero_unpad(c.crc32, s - len);
                    tails.entry((len, crc)).or_default().push(key);
                    crcs.push(crc);
                }
            }
            data_crc.push(crcs);
        }
        let mut groups: HashMap<(u64, u32, Md5Hash), Vec<Key>> = HashMap::new();
        for (fi, f) in set.files.iter().enumerate().filter(|(_, f)| f.recoverable) {
            for (si, c) in f.slices.iter().enumerate() {
                groups
                    .entry((f.slice_len(si, s), c.crc32, c.md5))
                    .or_default()
                    .push((fi as u32, si as u32));
            }
        }
        let mut twins: HashMap<Key, Vec<Key>> = HashMap::new();
        for keys in groups.into_values().filter(|k| k.len() > 1) {
            for &k in &keys {
                twins.insert(k, keys.iter().copied().filter(|o| *o != k).collect());
            }
        }
        let mut tail_lens: Vec<u64> = tails.keys().map(|k| k.0).collect();
        tail_lens.sort_unstable();
        tail_lens.dedup();
        Self {
            set,
            slice: s,
            full,
            filter,
            tails,
            tail_lens,
            data_crc,
            twins,
            rolling: RollingCrc::new(s),
        }
    }

    fn slice_len(&self, key: Key) -> u64 {
        self.set.files[key.0 as usize].slice_len(key.1 as usize, self.slice)
    }

    fn md5_of(&self, key: Key) -> &Md5Hash {
        &self.set.files[key.0 as usize].slices[key.1 as usize].md5
    }

    /// Check whether `data` (exactly the slice's data length) is slice `key`.
    fn is_slice(&self, key: Key, data: &Span<'_>) -> Result<bool> {
        Ok(data.len() == self.slice_len(key)
            && data.crc()? == self.data_crc[key.0 as usize][key.1 as usize]
            && data.padded_md5(self.slice)? == *self.md5_of(key))
    }

    #[inline]
    fn filter_hit(&self, crc: u32) -> bool {
        let bit = crc & ((1 << FILTER_BITS) - 1);
        self.filter[(bit >> 6) as usize] & (1 << (bit & 63)) != 0
    }

    /// Any full slice matching a full window with known `crc`.
    fn match_full(&self, crc: u32, data: &Span<'_>, prefer: Option<Key>) -> Result<Option<Key>> {
        let Some(cands) = self.full.get(&crc) else {
            return Ok(None);
        };
        let mut order: Vec<Key> = Vec::with_capacity(cands.len());
        if let Some(p) = prefer
            && cands.contains(&p)
        {
            order.push(p);
        }
        order.extend(cands.iter().copied().filter(|k| Some(*k) != prefer));
        let md5 = data.padded_md5(self.slice)?;
        Ok(order.into_iter().find(|k| *self.md5_of(*k) == md5))
    }

    /// Any short final slice equal to `data` exactly.
    fn match_tail(&self, data: &Span<'_>) -> Result<Option<Key>> {
        let Some(cands) = self.tails.get(&(data.len(), data.crc()?)) else {
            return Ok(None);
        };
        let md5 = data.padded_md5(self.slice)?;
        Ok(cands.iter().copied().find(|k| *self.md5_of(*k) == md5))
    }

    /// The tail slice that follows `key` in its file, if the next slice is short.
    fn next_tail(&self, key: Key) -> Option<Key> {
        let f = &self.set.files[key.0 as usize];
        let next = key.1 as usize + 1;
        (next < f.slices.len() && f.slice_len(next, self.slice) < self.slice)
            .then_some((key.0, next as u32))
    }

    /// Phase 1 check of the aligned window `k` holding `data` (≤ slice size).
    fn check_aligned(
        &self,
        k: u64,
        data: &Span<'_>,
        target: Option<usize>,
        known: Option<&[Option<bool>]>,
    ) -> Result<Option<Key>> {
        let expected = target.and_then(|t| {
            let f = &self.set.files[t];
            (f.recoverable && k < f.slices.len() as u64).then_some((t as u32, k as u32))
        });
        if let Some(e) = expected {
            let flag = known.and_then(|kb| {
                usize::try_from(k)
                    .ok()
                    .and_then(|k| kb.get(k))
                    .copied()
                    .flatten()
            });
            match flag {
                Some(true) => return Ok(Some(e)),
                Some(false) => return Ok(None),
                None => {}
            }
            let len = self.slice_len(e);
            if data.len() >= len && self.is_slice(e, &data.prefix(len))? {
                return Ok(Some(e));
            }
        }
        if data.len() == self.slice {
            let crc = data.crc()?;
            if self.filter_hit(crc) {
                return self.match_full(crc, data, expected);
            }
            Ok(None)
        } else {
            self.match_tail(data)
        }
    }

    /// Scan one source. `target` is the set file this source is the target of.
    fn scan_source(
        &self,
        src: &Source,
        target: Option<usize>,
        known: Option<&[Option<bool>]>,
        rolling: bool,
        progress: &dyn Progress,
    ) -> Result<Vec<Found>> {
        let s = self.slice;
        let len = src.len();
        let windows = len.div_ceil(s);
        let mut matched = vec![false; sat_usize(windows)];
        let mut found = Vec::new();

        // Phase 1: aligned windows, in parallel batches. Small slices are read
        // a batch at a time; large ones are hashed straight from disk in
        // bounded chunks, so no slice-sized buffer is ever allocated.
        let in_memory = s <= IN_MEMORY_SLICE;
        let per_batch = if in_memory {
            (BATCH_BYTES / s).max(1)
        } else {
            DISK_BATCH_WINDOWS
        };
        let known_good = |k: u64| {
            known.is_some_and(|kb| {
                usize::try_from(k).ok().and_then(|k| kb.get(k)) == Some(&Some(true))
            })
        };
        let mut buf = Vec::new();
        let mut k0 = 0u64;
        while k0 < windows {
            check_cancel(progress)?;
            let k1 = (k0 + per_batch).min(windows);
            let all_known_good = target.is_some_and(|t| {
                k1 <= self.set.files[t].slices.len() as u64 && (k0..k1).all(known_good)
            });
            let results: Vec<Option<Key>> = if all_known_good {
                let t = target.unwrap_or_default() as u32;
                (k0..k1).map(|k| Some((t, k as u32))).collect()
            } else if in_memory {
                let start = k0 * s;
                let end = (k1 * s).min(len);
                buf.resize(sat_usize(end - start), 0);
                src.read_exact_at(&mut buf, start)?;
                let b = &buf;
                (k0..k1)
                    .into_par_iter()
                    .map(|k| {
                        let off = sat_usize((k - k0) * s);
                        let stop = off.saturating_add(sat_usize(s)).min(b.len());
                        self.check_aligned(k, &Span::Mem(&b[off..stop]), target, known)
                    })
                    .collect::<Result<_>>()?
            } else {
                (k0..k1)
                    .into_par_iter()
                    .map(|k| {
                        let off = k * s;
                        let span = Span::Disk {
                            src,
                            off,
                            len: s.min(len - off),
                        };
                        self.check_aligned(k, &span, target, known)
                    })
                    .collect::<Result<_>>()?
            };
            for (k, r) in (k0..k1).zip(results) {
                if let Some(key) = r {
                    matched[sat_usize(k)] = true;
                    found.push(Found {
                        file: key.0,
                        slice: key.1,
                        offset: k * s,
                    });
                }
            }
            k0 = k1;
        }

        // Phase 2: rolling search over the gaps.
        if rolling && len >= s {
            let mut k = 0usize;
            while k < matched.len() {
                if matched[k] {
                    k += 1;
                    continue;
                }
                let gap_start = k;
                while k < matched.len() && !matched[k] {
                    k += 1;
                }
                let a = gap_start as u64 * s;
                let b = k as u64 * s;
                self.roll_region(src, a, b, &mut found, progress)?;
            }
        }

        // Phase 3: short final slices at the start and the end of the source.
        for &t in &self.tail_lens {
            if t <= len {
                for off in [0, len - t] {
                    let span = Span::Disk { src, off, len: t };
                    if let Some(key) = self.match_tail(&span)? {
                        found.push(Found {
                            file: key.0,
                            slice: key.1,
                            offset: off,
                        });
                    }
                }
            }
        }
        let twins: Vec<Found> = found
            .iter()
            .flat_map(|f| {
                self.twins
                    .get(&(f.file, f.slice))
                    .into_iter()
                    .flatten()
                    .map(move |t| Found {
                        file: t.0,
                        slice: t.1,
                        offset: f.offset,
                    })
            })
            .collect();
        found.extend(twins);
        found.sort_by_key(|f| (f.offset, f.file, f.slice));
        found.dedup();
        Ok(found)
    }

    /// Rolling search for full slices starting in `[a, b)`.
    fn roll_region(
        &self,
        src: &Source,
        a: u64,
        b: u64,
        found: &mut Vec<Found>,
        progress: &dyn Progress,
    ) -> Result<()> {
        let s = self.slice;
        let len = src.len();
        if len < s {
            return Ok(());
        }
        let end = b.min(len - s + 1);
        // Two forward-only cursors: the byte leaving and the byte entering.
        let mut leaving = Cursor::new(src);
        let mut entering = Cursor::new(src);
        let mut p = a;
        let mut since_check = 0u64;
        while p < end {
            let mut crc = Span::Disk {
                src,
                off: p,
                len: s,
            }
            .crc()?;
            let mut q = p;
            let hit = loop {
                if self.filter_hit(crc)
                    && let Some(key) = self.match_full(
                        crc,
                        &Span::Disk {
                            src,
                            off: q,
                            len: s,
                        },
                        None,
                    )?
                {
                    break Some((q, key));
                }
                if q + 1 >= end {
                    break None;
                }
                let out = leaving.byte(q)?;
                let inc = entering.byte(q + s)?;
                crc = self.rolling.roll(crc, out, inc);
                q += 1;
                since_check += 1;
                if since_check >= ROLL_CHUNK {
                    since_check = 0;
                    check_cancel(progress)?;
                }
            };
            let Some((q, key)) = hit else { break };
            found.push(Found {
                file: key.0,
                slice: key.1,
                offset: q,
            });
            p = q + s;
            // A short final slice right after its predecessor.
            if let Some(tail) = self.next_tail(key) {
                let t = self.slice_len(tail);
                if p + t <= len
                    && self.is_slice(
                        tail,
                        &Span::Disk {
                            src,
                            off: p,
                            len: t,
                        },
                    )?
                {
                    found.push(Found {
                        file: tail.0,
                        slice: tail.1,
                        offset: p,
                    });
                }
            }
        }
        Ok(())
    }
}

/// Bytes to match against a slice: in memory, or a range of a source that is
/// hashed in bounded chunks.
enum Span<'a> {
    Mem(&'a [u8]),
    Disk { src: &'a Source, off: u64, len: u64 },
}

impl Span<'_> {
    fn len(&self) -> u64 {
        match self {
            Span::Mem(d) => d.len() as u64,
            Span::Disk { len, .. } => *len,
        }
    }

    fn prefix(&self, n: u64) -> Span<'_> {
        match self {
            Span::Mem(d) => Span::Mem(&d[..sat_usize(n).min(d.len())]),
            Span::Disk { src, off, len } => Span::Disk {
                src,
                off: *off,
                len: n.min(*len),
            },
        }
    }

    /// Feed the bytes to `f` in chunks of at most `HASH_CHUNK`.
    fn each_chunk(&self, mut f: impl FnMut(&[u8])) -> Result<()> {
        match self {
            Span::Mem(d) => f(d),
            Span::Disk { src, off, len } => {
                let mut buf = vec![0u8; sat_usize(*len).min(HASH_CHUNK)];
                let mut pos = 0u64;
                while pos < *len {
                    let n = sat_usize(len - pos).min(buf.len());
                    src.read_exact_at(&mut buf[..n], off + pos)?;
                    f(&buf[..n]);
                    pos += n as u64;
                }
            }
        }
        Ok(())
    }

    fn crc(&self) -> Result<u32> {
        let mut h = crc32fast::Hasher::new();
        self.each_chunk(|c| h.update(c))?;
        Ok(h.finalize())
    }

    /// MD5 of the bytes zero-padded to `slice`; the padding is hashed
    /// incrementally from a small static buffer.
    fn padded_md5(&self, slice: u64) -> Result<Md5Hash> {
        let mut h = Md5::new();
        self.each_chunk(|c| h.update(c))?;
        md5_zeros(&mut h, slice.saturating_sub(self.len()));
        Ok(h.finalize().into())
    }
}

/// Feed `n` zero bytes to an MD5 hasher without allocating them.
pub(crate) fn md5_zeros(h: &mut Md5, mut n: u64) {
    const ZEROS: [u8; 8192] = [0; 8192];
    while n > 0 {
        let k = sat_usize(n).min(ZEROS.len());
        h.update(&ZEROS[..k]);
        n -= k as u64;
    }
}

/// A forward-only buffered byte reader over a source.
struct Cursor<'a> {
    src: &'a Source,
    buf: Vec<u8>,
    start: u64,
}

impl<'a> Cursor<'a> {
    fn new(src: &'a Source) -> Self {
        Self {
            src,
            buf: Vec::new(),
            start: 0,
        }
    }

    #[inline]
    fn byte(&mut self, pos: u64) -> Result<u8> {
        let rel = pos.wrapping_sub(self.start);
        if rel < self.buf.len() as u64 {
            return Ok(self.buf[rel as usize]);
        }
        let n = sat_usize(self.src.len().saturating_sub(pos)).min(CURSOR_CHUNK);
        if n == 0 {
            return Err(crate::Error::io(
                self.src.first_path(),
                std::io::ErrorKind::UnexpectedEof.into(),
            ));
        }
        self.buf.resize(n, 0);
        self.src.read_exact_at(&mut self.buf, pos)?;
        self.start = pos;
        Ok(self.buf[0])
    }
}

/// A source to scan, before opening.
struct Candidate {
    paths: Vec<PathBuf>,
    target_of: Option<usize>,
}

fn file_len(path: &Path) -> Option<u64> {
    std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.len())
}

/// Split `extras` into joined groups `<target>.NNN` (contiguous numbering
/// from 000 or 001, 3-4 digits) and plain files.
fn group_split_files(
    extras: Vec<PathBuf>,
    targets: &[PathBuf],
) -> (Vec<Vec<PathBuf>>, Vec<PathBuf>) {
    let mut groups: BTreeMap<PathBuf, Vec<(u32, PathBuf)>> = BTreeMap::new();
    let mut plain = Vec::new();
    for p in extras {
        let base_and_num = p.extension().and_then(|e| e.to_str()).and_then(|e| {
            ((3..=4).contains(&e.len()) && e.bytes().all(|b| b.is_ascii_digit()))
                .then(|| (p.with_extension(""), e.parse::<u32>().ok()))
        });
        match base_and_num {
            Some((base, Some(n))) if targets.contains(&base) => {
                groups.entry(base).or_default().push((n, p));
            }
            _ => plain.push(p),
        }
    }
    let mut joined = Vec::new();
    for (_, mut pieces) in groups {
        pieces.sort();
        let first = pieces[0].0;
        let contiguous = first <= 1
            && pieces
                .iter()
                .enumerate()
                .all(|(i, (n, _))| *n == first + i as u32);
        if contiguous && pieces.len() > 1 {
            joined.push(pieces.into_iter().map(|(_, p)| p).collect());
        } else {
            plain.extend(pieces.into_iter().map(|(_, p)| p));
        }
    }
    (joined, plain)
}

fn md5_file(path: &Path, limit: Option<u64>) -> Result<Md5Hash> {
    use std::io::Read;
    let f = std::fs::File::open(path).at(path)?;
    let mut r = f.take(limit.unwrap_or(u64::MAX));
    let mut h = Md5::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = r.read(&mut buf).at(path)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().into())
}

/// Verify `set` against the files in `dir`, also scanning `extra_files` for
/// misnamed files, displaced data and split pieces.
pub fn verify(
    set: &RecoverySet,
    dir: &Path,
    extra_files: &[PathBuf],
    options: &VerifyOptions,
    progress: &dyn Progress,
) -> Result<VerifyReport> {
    let ctx = Ctx::new(set);
    let s = set.slice_size;
    let targets = target_paths(set, dir);

    // Target sources (recoverable files with data); non-recoverable files are
    // checked by whole-file MD5 below.
    let mut candidates: Vec<Candidate> = Vec::new();
    for (i, f) in set.files.iter().enumerate() {
        if f.recoverable && f.size > 0 && file_len(&targets[i]).is_some() {
            candidates.push(Candidate {
                paths: vec![targets[i].clone()],
                target_of: Some(i),
            });
        }
    }
    let rolling_targets = options.rolling_scan != RollingScan::Off;
    let rolling_extras = options.rolling_scan == RollingScan::All;

    let mut sources: Vec<Source> = Vec::new();
    let mut infos: Vec<SourceReport> = Vec::new();
    let mut founds: Vec<Vec<Found>> = Vec::new();

    let scan_batch = |cands: Vec<Candidate>,
                      rolling: bool,
                      sources: &mut Vec<Source>,
                      infos: &mut Vec<SourceReport>,
                      founds: &mut Vec<Vec<Found>>|
     -> Result<()> {
        let total = cands.len();
        let results: Vec<Result<(Source, Vec<Found>)>> = cands
            .par_iter()
            .enumerate()
            .map(|(index, c)| {
                let src = Source::open(&c.paths, None)?;
                progress.event(&ProgressEvent::FileStarted {
                    stage: Stage::Verifying,
                    path: &c.paths[0],
                    index,
                    total,
                });
                let known = c
                    .target_of
                    .and_then(|t| options.known_blocks.get(&set.files[t].name))
                    .map(Vec::as_slice);
                let f = ctx.scan_source(&src, c.target_of, known, rolling, progress)?;
                let distinct: HashSet<(u32, u32)> = f.iter().map(|x| (x.file, x.slice)).collect();
                progress.event(&ProgressEvent::FileScanned {
                    path: &c.paths[0],
                    slices_found: distinct.len() as u32,
                });
                Ok((src, f))
            })
            .collect();
        for (c, r) in cands.into_iter().zip(results) {
            let (src, f) = r?;
            let distinct: HashSet<(u32, u32)> = f.iter().map(|x| (x.file, x.slice)).collect();
            infos.push(SourceReport {
                paths: c.paths,
                slices_found: distinct.len() as u32,
                target_of: c.target_of,
            });
            sources.push(src);
            founds.push(f);
        }
        Ok(())
    };

    scan_batch(
        candidates,
        rolling_targets,
        &mut sources,
        &mut infos,
        &mut founds,
    )?;

    // Are all targets already complete?
    let complete_in_place = |sources: &[Source], infos: &[SourceReport], founds: &[Vec<Found>]| {
        let mut done = vec![false; set.files.len()];
        for ((src, info), f) in sources.iter().zip(infos).zip(founds) {
            if let Some(t) = info.target_of {
                let file = &set.files[t];
                let aligned: HashSet<u32> = f
                    .iter()
                    .filter(|x| x.file as usize == t && x.offset == u64::from(x.slice) * s)
                    .map(|x| x.slice)
                    .collect();
                done[t] = src.len() == file.size && aligned.len() == file.slices.len();
            }
        }
        done
    };
    let mut done = complete_in_place(&sources, &infos, &founds);
    for (i, f) in set.files.iter().enumerate() {
        if !f.recoverable || f.size == 0 {
            done[i] = match file_len(&targets[i]) {
                Some(l) if l == f.size => f.size == 0 || md5_file(&targets[i], None)? == f.md5,
                _ => false,
            };
        }
    }

    // Extra files.
    let all_done = done.iter().all(|d| *d);
    let mut seen: HashSet<PathBuf> = targets.iter().cloned().collect();
    let mut extras: Vec<PathBuf> = Vec::new();
    if !(all_done && options.skip_extras_when_complete) {
        for p in extra_files {
            if file_len(p).is_some() && seen.insert(p.clone()) {
                extras.push(p.clone());
            }
        }
    }
    let (joined, plain) = if options.join_split_files {
        group_split_files(extras, &targets)
    } else {
        (Vec::new(), extras)
    };
    let extra_start = sources.len();
    let extra_cands: Vec<Candidate> = joined
        .into_iter()
        .map(|paths| Candidate {
            paths,
            target_of: None,
        })
        .chain(plain.into_iter().map(|p| Candidate {
            paths: vec![p],
            target_of: None,
        }))
        .collect();
    scan_batch(
        extra_cands,
        rolling_extras,
        &mut sources,
        &mut infos,
        &mut founds,
    )?;

    // Assign one location per slice, preferring in-place, then targets, then extras.
    let mut locations: Vec<Vec<Option<Location>>> = set
        .files
        .iter()
        .map(|f| vec![None; f.slices.len()])
        .collect();
    let mut rank: Vec<Vec<u8>> = set
        .files
        .iter()
        .map(|f| vec![u8::MAX; f.slices.len()])
        .collect();
    for (si, f) in founds.iter().enumerate() {
        for x in f {
            let (fi, sl) = (x.file as usize, x.slice as usize);
            let r = if infos[si].target_of == Some(fi) && x.offset == sl as u64 * s {
                0
            } else if infos[si].target_of.is_some() {
                1
            } else {
                2
            };
            if r < rank[fi][sl] {
                rank[fi][sl] = r;
                locations[fi][sl] = Some(Location {
                    source: si,
                    offset: x.offset,
                });
            }
        }
    }

    // Complete copies under another name.
    let mut used_as_copy: HashSet<usize> = HashSet::new();
    let mut found_as: Vec<Option<PathBuf>> = vec![None; set.files.len()];
    for (fi, f) in set.files.iter().enumerate() {
        if done[fi] || f.size == 0 {
            continue;
        }
        for si in extra_start..sources.len() {
            if infos[si].paths.len() != 1
                || used_as_copy.contains(&si)
                || sources[si].len() != f.size
            {
                continue;
            }
            let ok = if f.recoverable {
                let aligned: HashSet<u32> = founds[si]
                    .iter()
                    .filter(|x| x.file as usize == fi && x.offset == u64::from(x.slice) * s)
                    .map(|x| x.slice)
                    .collect();
                aligned.len() == f.slices.len()
            } else {
                let p = &infos[si].paths[0];
                md5_file(p, Some(HASH16K_LEN as u64))? == f.md5_16k && md5_file(p, None)? == f.md5
            };
            if ok {
                used_as_copy.insert(si);
                found_as[fi] = Some(infos[si].paths[0].clone());
                break;
            }
        }
    }

    let mut files = Vec::with_capacity(set.files.len());
    let mut needed = 0u32;
    for (fi, f) in set.files.iter().enumerate() {
        let total = f.slices.len() as u32;
        let found = locations[fi].iter().filter(|l| l.is_some()).count() as u32;
        let exists = file_len(&targets[fi]).is_some();
        let status = if done[fi] {
            FileStatus::Complete
        } else if let Some(p) = found_as[fi].take() {
            FileStatus::FoundAs(p)
        } else if exists {
            FileStatus::Damaged {
                good_slices: found,
                bad_slices: total - found,
            }
        } else {
            FileStatus::Missing
        };
        if f.recoverable && matches!(status, FileStatus::Damaged { .. } | FileStatus::Missing) {
            needed += total - found;
        }
        files.push(FileReport {
            index: fi,
            name: f.name.clone(),
            target: targets[fi].clone(),
            status,
            slices_found: found,
            slices_total: total,
            size: f.size,
            recoverable: f.recoverable,
        });
    }
    let source_lens = infos
        .iter()
        .map(|i| i.paths.iter().map(|p| file_len(p).unwrap_or(0)).collect())
        .collect();
    let report = VerifyReport {
        files,
        blocks_needed: needed,
        blocks_available: set.recovery.len() as u32,
        sources: infos,
        source_lens,
        locations,
        set_id: set.set_id,
    };
    tracing::debug!(
        damaged = report.damaged_count(),
        missing = report.missing_count(),
        needed = report.blocks_needed,
        available = report.blocks_available,
        "par2 verification finished"
    );
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colliding_names_get_distinct_targets() {
        let entry = |name: &str| crate::set::FileEntry {
            id: crate::packet::FileId([0; 16]),
            name: name.to_owned(),
            raw_name: name.as_bytes().to_vec(),
            size: 0,
            md5: [0; 16],
            md5_16k: [0; 16],
            slices: Vec::new(),
            recoverable: false,
        };
        let set = RecoverySet {
            set_id: crate::packet::SetId([0; 16]),
            slice_size: 4,
            files: vec![
                entry("a.bin"),
                entry("../a.bin"),
                entry("A.BIN"),
                entry("x/../a.bin"),
                entry("noext"),
            ],
            recovery: Default::default(),
            creator: None,
            par2_files: Vec::new(),
        };
        let d = PathBuf::from("/d");
        assert_eq!(
            target_paths(&set, &d),
            vec![
                d.join("a.bin"),
                d.join("a.1.bin"),
                d.join("A.2.BIN"),
                d.join("x").join("a.bin"),
                d.join("noext"),
            ]
        );
    }

    #[test]
    fn split_groups_need_a_target_and_contiguous_numbers() {
        let d = PathBuf::from("/d");
        let targets = vec![d.join("a.bin")];
        let extras = vec![
            d.join("a.bin.001"),
            d.join("a.bin.002"),
            d.join("b.bin.001"),
            d.join("b.bin.002"),
            d.join("other.txt"),
        ];
        let (joined, plain) = group_split_files(extras, &targets);
        assert_eq!(joined, vec![vec![d.join("a.bin.001"), d.join("a.bin.002")]]);
        assert_eq!(plain.len(), 3);
        let (joined, plain) =
            group_split_files(vec![d.join("a.bin.001"), d.join("a.bin.003")], &targets);
        assert!(joined.is_empty());
        assert_eq!(plain.len(), 2);
    }
}
