//! Merging scanned packets into a [`RecoverySet`] (for verify/repair) or a
//! lightweight [`Par2Index`] (metadata only, for the downloader).

use crate::crc::{crc32_combine, crc32_zero_unpad};
use crate::error::{Error, Result};
use crate::packet::{Body, FileId, Md5Hash, SetId, SliceChecksum};
use crate::scan::{ScannedPacket, scan_file};
use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// One file described by a recovery set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    /// File id.
    pub id: FileId,
    /// File name (relative path with `/` separators), decoded and NFC-normalised.
    /// The unicode filename packet takes precedence over the ASCII field.
    pub name: String,
    /// Raw name bytes from the file description packet.
    pub raw_name: Vec<u8>,
    /// File length in bytes.
    pub size: u64,
    /// MD5 of the whole file.
    pub md5: Md5Hash,
    /// MD5 of the first 16 KiB (or the whole file if shorter).
    pub md5_16k: Md5Hash,
    /// Per-slice checksums (empty for non-recoverable files without IFSC data).
    pub slices: Vec<SliceChecksum>,
    /// Whether the file is in the recoverable part of the main packet.
    pub recoverable: bool,
}

impl FileEntry {
    /// The name as a safe relative path: `..`, root and prefix components are
    /// dropped, both `/` and `\` separate directories.
    pub fn relative_path(&self) -> PathBuf {
        sanitize_relative(&self.name)
    }

    /// CRC32 of the whole file synthesised from the slice CRCs (`None` when the
    /// slice table does not cover the file exactly).
    pub fn crc32(&self, slice_size: u64) -> Option<u32> {
        whole_file_crc(self.size, slice_size, &self.slices)
    }

    /// Length of the data in slice `index` (the final slice may be short).
    pub(crate) fn slice_len(&self, index: usize, slice_size: u64) -> u64 {
        let start = index as u64 * slice_size;
        self.size.saturating_sub(start).min(slice_size)
    }
}

pub(crate) fn sanitize_relative(name: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for part in name.split(['/', '\\']) {
        // Drop drive prefixes such as "C:" and anything that is not a plain name.
        let mut comps = Path::new(part).components();
        if let (Some(Component::Normal(c)), None) = (comps.next(), comps.next()) {
            let s = c.to_string_lossy();
            if s.len() == 2 && s.ends_with(':') {
                continue;
            }
            if cfg!(windows) {
                out.push(windows_safe(&s));
            } else {
                out.push(c);
            }
        }
    }
    if out.as_os_str().is_empty() {
        out.push("unknown");
    }
    out
}

/// Make a path component valid on Windows: illegal characters become `_`,
/// trailing dots/spaces are dropped and reserved device names get a `_` prefix.
pub(crate) fn windows_safe(component: &str) -> String {
    let mut s: String = component
        .chars()
        .map(|c| {
            if c < ' ' || "<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    while s.ends_with('.') || s.ends_with(' ') {
        s.pop();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit());
    if reserved {
        s.insert(0, '_');
    }
    if s.is_empty() {
        s.push_str("unknown");
    }
    s
}

/// Whole-file CRC32 from per-slice (zero-padded) CRCs.
pub(crate) fn whole_file_crc(size: u64, slice_size: u64, slices: &[SliceChecksum]) -> Option<u32> {
    if slice_size == 0 || slices.len() as u64 != size.div_ceil(slice_size) {
        return None;
    }
    let full = (size / slice_size) as usize;
    let mut crc = 0u32;
    for s in &slices[..full] {
        crc = crc32_combine(crc, s.crc32, slice_size);
    }
    let tail = size % slice_size;
    if tail != 0 {
        let last = crc32_zero_unpad(slices[full].crc32, slice_size - tail);
        crc = crc32_combine(crc, last, tail);
    }
    Some(crc)
}

/// Decode a par2 ASCII name field: UTF-8 if valid, else ISO-8859-1; NFC.
pub(crate) fn decode_name(raw: &[u8]) -> String {
    let s = match std::str::from_utf8(raw) {
        Ok(s) => s.to_owned(),
        Err(_) => raw.iter().map(|&b| char::from(b)).collect(),
    };
    s.nfc().collect()
}

/// Where a recovery slice's data lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecoverySlice {
    /// Recovery exponent.
    pub exponent: u32,
    /// The par2 file holding it.
    pub path: PathBuf,
    /// Byte offset of the slice data in that file.
    pub offset: u64,
}

/// A merged PAR 2.0 recovery set.
#[derive(Clone, Debug)]
pub struct RecoverySet {
    /// Recovery set id.
    pub set_id: SetId,
    /// Slice size in bytes (multiple of 4).
    pub slice_size: u64,
    /// Files in main-packet order: recoverable files first, then the rest.
    pub files: Vec<FileEntry>,
    /// Available recovery slices by exponent.
    pub recovery: BTreeMap<u32, RecoverySlice>,
    /// Creator string, if a creator packet was seen.
    pub creator: Option<String>,
    /// par2 files that contributed packets.
    pub par2_files: Vec<PathBuf>,
}

#[derive(Default)]
struct Pool {
    main: Option<(u64, Vec<FileId>, Vec<FileId>)>,
    descs: HashMap<FileId, (Md5Hash, Md5Hash, u64, Vec<u8>)>,
    unicode: HashMap<FileId, String>,
    ifsc: HashMap<FileId, Vec<SliceChecksum>>,
    recovery: BTreeMap<u32, (PathBuf, u64, u64)>,
    creator: Option<String>,
    files: Vec<PathBuf>,
}

impl Pool {
    fn add(&mut self, path: &Path, packets: Vec<ScannedPacket>) {
        let mut contributed = false;
        for p in packets {
            contributed = true;
            match p.body {
                Body::Main {
                    slice_size,
                    recoverable,
                    non_recoverable,
                } => {
                    self.main
                        .get_or_insert((slice_size, recoverable, non_recoverable));
                }
                Body::FileDesc {
                    id,
                    md5,
                    md5_16k,
                    length,
                    name,
                } => {
                    self.descs.entry(id).or_insert((md5, md5_16k, length, name));
                }
                Body::UnicodeName { id, name } => {
                    self.unicode
                        .entry(id)
                        .or_insert_with(|| name.nfc().collect());
                }
                Body::Ifsc { id, checksums } => {
                    self.ifsc.entry(id).or_insert(checksums);
                }
                Body::Recovery { exponent } => {
                    self.recovery.entry(exponent).or_insert((
                        path.to_path_buf(),
                        p.data_offset,
                        p.data_len,
                    ));
                }
                Body::Creator(text) => {
                    if self.creator.is_none() {
                        self.creator = Some(String::from_utf8_lossy(&text).into_owned());
                    }
                }
            }
        }
        if contributed && !self.files.iter().any(|f| f == path) {
            self.files.push(path.to_path_buf());
        }
    }

    fn name_of(&self, id: &FileId, raw: &[u8]) -> String {
        self.unicode
            .get(id)
            .cloned()
            .unwrap_or_else(|| decode_name(raw))
    }
}

/// The set id of the first non-recovery packet (falling back to the first packet).
/// The set with the most valid critical (non-recovery) packets, falling back
/// to recovery packets; ties go to the set seen first.
fn majority_set_id(scans: &[(PathBuf, Vec<ScannedPacket>)]) -> Option<SetId> {
    let all = || scans.iter().flat_map(|(_, p)| p.iter());
    let mut order: Vec<SetId> = Vec::new();
    let mut counts: HashMap<SetId, (usize, usize)> = HashMap::new();
    for p in all() {
        if !order.contains(&p.set_id) {
            order.push(p.set_id);
        }
        let c = counts.entry(p.set_id).or_default();
        if matches!(p.body, Body::Recovery { .. }) {
            c.1 += 1;
        } else {
            c.0 += 1;
        }
    }
    let mut best: Option<(SetId, (usize, usize))> = None;
    for id in order {
        let c = counts[&id];
        if best.is_none_or(|(_, b)| c > b) {
            best = Some((id, c));
        }
    }
    best.map(|(id, _)| id)
}

/// Options for [`RecoverySet::load_with`].
#[derive(Clone, Copy, Debug)]
pub struct LoadOptions {
    /// MD5-check every recovery packet while loading. This reads all recovery
    /// data once (the par2 volumes in full); without it only packet headers are
    /// read and a corrupt recovery slice is only noticed when a repair that
    /// used it fails its final MD5 check.
    pub verify_recovery: bool,
}

impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            verify_recovery: true,
        }
    }
}

fn scan_all(
    paths: &[PathBuf],
    verify_recovery: bool,
) -> Result<Vec<(PathBuf, Vec<ScannedPacket>)>> {
    use rayon::prelude::*;
    paths
        .par_iter()
        .map(|p| scan_file(p, verify_recovery).map(|packets| (p.clone(), packets)))
        .collect()
}

impl RecoverySet {
    /// Load the recovery set from par2 files. Like par2cmdline (and sabnzbd),
    /// the set of the first valid packet in `paths` order is used; packets of
    /// other sets are ignored. Recovery packets are MD5-verified.
    ///
    /// Cost: every par2 file is read in full once, because recovery packets
    /// are MD5-verified; see [`RecoverySet::load_with`] to skip that.
    pub fn load(paths: &[PathBuf]) -> Result<Self> {
        Self::load_with(paths, &LoadOptions::default())
    }

    /// [`RecoverySet::load`] with options.
    pub fn load_with(paths: &[PathBuf], options: &LoadOptions) -> Result<Self> {
        let scans = scan_all(paths, options.verify_recovery)?;
        let set_id = majority_set_id(&scans).ok_or(Error::NoPackets)?;
        Self::build(set_id, scans)
    }

    /// Load every recovery set present in `paths` (sets without a main packet
    /// are skipped), in order of first appearance.
    pub fn load_all(paths: &[PathBuf]) -> Result<Vec<Self>> {
        let scans = scan_all(paths, true)?;
        let mut order: Vec<SetId> = Vec::new();
        for p in scans.iter().flat_map(|(_, p)| p.iter()) {
            if !order.contains(&p.set_id) {
                order.push(p.set_id);
            }
        }
        let mut out = Vec::new();
        for id in order {
            match Self::build(id, scans.clone()) {
                Ok(set) => out.push(set),
                Err(e) => tracing::debug!(set = %id, error = %e, "skipping incomplete par2 set"),
            }
        }
        Ok(out)
    }

    fn build(set_id: SetId, scans: Vec<(PathBuf, Vec<ScannedPacket>)>) -> Result<Self> {
        let mut pool = Pool::default();
        for (path, packets) in scans {
            let mine: Vec<_> = packets.into_iter().filter(|p| p.set_id == set_id).collect();
            pool.add(&path, mine);
        }
        let Some((slice_size, rec, non)) = pool.main.clone() else {
            return Err(Error::NoMainPacket(set_id.to_string()));
        };
        let mut files = Vec::with_capacity(rec.len() + non.len());
        for (id, recoverable) in rec
            .iter()
            .map(|id| (id, true))
            .chain(non.iter().map(|id| (id, false)))
        {
            let Some((md5, md5_16k, size, raw)) = pool.descs.get(id) else {
                return Err(Error::IncompleteSet(format!(
                    "no file description for file {id}"
                )));
            };
            let slices = pool.ifsc.get(id).cloned().unwrap_or_default();
            let expected = size.div_ceil(slice_size);
            if recoverable && slices.len() as u64 != expected {
                return Err(Error::IncompleteSet(format!(
                    "slice checksums for {} cover {} of {expected} slices",
                    pool.name_of(id, raw),
                    slices.len()
                )));
            }
            files.push(FileEntry {
                id: *id,
                name: pool.name_of(id, raw),
                raw_name: raw.clone(),
                size: *size,
                md5: *md5,
                md5_16k: *md5_16k,
                slices,
                recoverable,
            });
        }
        let total: u64 = files
            .iter()
            .filter(|f| f.recoverable)
            .map(|f| f.slices.len() as u64)
            .sum();
        if total > crate::gf::MAX_INPUT_SLICES as u64 {
            return Err(Error::TooManySlices(total));
        }
        let mut set = Self {
            set_id,
            slice_size,
            files,
            recovery: BTreeMap::new(),
            creator: pool.creator.clone(),
            par2_files: pool.files.clone(),
        };
        set.merge_recovery(&pool);
        Ok(set)
    }

    fn merge_recovery(&mut self, pool: &Pool) {
        for (&exponent, (path, offset, len)) in &pool.recovery {
            if *len != self.slice_size || exponent >= crate::gf::ORDER {
                tracing::debug!(exponent, "ignoring recovery slice of the wrong size");
                continue;
            }
            self.recovery
                .entry(exponent)
                .or_insert_with(|| RecoverySlice {
                    exponent,
                    path: path.clone(),
                    offset: *offset,
                });
        }
    }

    /// Load more par2 files (e.g. freshly downloaded volumes) into this set,
    /// keeping only packets of this set. Returns the recovery slice count.
    pub fn add_files(&mut self, paths: &[PathBuf]) -> Result<usize> {
        let fresh: Vec<PathBuf> = paths
            .iter()
            .filter(|p| !self.par2_files.contains(p))
            .cloned()
            .collect();
        let scans = scan_all(&fresh, true)?;
        let mut pool = Pool::default();
        for (path, packets) in scans {
            let mine: Vec<_> = packets
                .into_iter()
                .filter(|p| p.set_id == self.set_id)
                .collect();
            pool.add(&path, mine);
        }
        self.merge_recovery(&pool);
        if self.creator.is_none() {
            self.creator = pool.creator.clone();
        }
        for f in pool.files {
            if !self.par2_files.contains(&f) {
                self.par2_files.push(f);
            }
        }
        Ok(self.recovery.len())
    }

    /// Number of input slices in the recoverable part of the set.
    pub fn source_block_count(&self) -> usize {
        self.files
            .iter()
            .filter(|f| f.recoverable)
            .map(|f| f.slices.len())
            .sum()
    }

    /// Number of available recovery slices.
    pub fn recovery_block_count(&self) -> usize {
        self.recovery.len()
    }

    /// Look a file up by name.
    pub fn file(&self, name: &str) -> Option<&FileEntry> {
        self.files.iter().find(|f| f.name == name)
    }
}

/// Metadata of one file from a cheap [`Par2Index`] scan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexedFile {
    /// File id.
    pub id: FileId,
    /// Decoded name (unicode packet preferred).
    pub name: String,
    /// File length.
    pub size: u64,
    /// MD5 of the whole file.
    pub md5: Md5Hash,
    /// MD5 of the first 16 KiB.
    pub hash16k: Md5Hash,
    /// Whole-file CRC32 synthesised from the slice CRCs (needs exact IFSC coverage).
    pub crc32: Option<u32>,
    /// Number of slices, when the IFSC table covers the file exactly.
    pub slice_count: Option<u32>,
    /// Per-slice CRC32s (zero-padded final slice), when present.
    pub slice_crcs: Vec<u32>,
    /// Whether the file is in the recoverable part of the set.
    pub recoverable: bool,
}

/// Metadata of a single par2 file, read without touching recovery data.
#[derive(Clone, Debug)]
pub struct Par2Index {
    /// Recovery set id (the set with the most valid packets).
    pub set_id: SetId,
    /// Slice size, if a main packet was found.
    pub slice_size: Option<u64>,
    /// Creator string.
    pub creator: Option<String>,
    /// Files with a description and (if a main packet exists) slice checksums,
    /// sorted by name.
    pub files: Vec<IndexedFile>,
    /// Number of recovery slice packets of this set in the file.
    pub recovery_blocks: u32,
    /// Exponents of those recovery slices.
    pub recovery_exponents: Vec<u32>,
}

impl Par2Index {
    /// Parse the metadata packets of one par2 file. Recovery packets are
    /// counted from their headers without being read or hashed.
    pub fn from_file(path: &Path) -> Result<Self> {
        Self::from_files(std::slice::from_ref(&path.to_path_buf()))
    }

    /// Merge the metadata of several par2 files (the set with the most packets
    /// wins); recovery blocks are counted once per exponent.
    pub fn from_files(paths: &[PathBuf]) -> Result<Self> {
        let scans = scan_all(paths, false)?;
        let set_id = majority_set_id(&scans).ok_or(Error::NoPackets)?;
        let mut pool = Pool::default();
        let mut exponents = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (p, packets) in scans {
            let mine: Vec<_> = packets.into_iter().filter(|x| x.set_id == set_id).collect();
            for x in &mine {
                if let Body::Recovery { exponent } = x.body
                    && seen.insert(exponent)
                {
                    exponents.push(exponent);
                }
            }
            pool.add(&p, mine);
        }
        let slice_size = pool.main.as_ref().map(|m| m.0);
        let recoverable: Vec<FileId> = pool.main.as_ref().map(|m| m.1.clone()).unwrap_or_default();
        let mut files: Vec<IndexedFile> = pool
            .descs
            .iter()
            .map(|(id, (md5, md5_16k, size, raw))| {
                let slices = pool.ifsc.get(id).map(Vec::as_slice).unwrap_or_default();
                let exact = slice_size.filter(|&s| slices.len() as u64 == size.div_ceil(s));
                IndexedFile {
                    id: *id,
                    name: pool.name_of(id, raw),
                    size: *size,
                    md5: *md5,
                    hash16k: *md5_16k,
                    crc32: exact.and_then(|s| whole_file_crc(*size, s, slices)),
                    slice_count: exact.map(|_| slices.len() as u32),
                    slice_crcs: slices.iter().map(|c| c.crc32).collect(),
                    recoverable: recoverable.contains(id),
                }
            })
            .collect();
        files.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self {
            set_id,
            slice_size,
            creator: pool.creator,
            files,
            recovery_blocks: u32::try_from(exponents.len()).unwrap_or(u32::MAX),
            recovery_exponents: exponents,
        })
    }

    /// First-16k hash → file name, leaving out hashes shared by several files
    /// (renaming by such a hash would be ambiguous).
    pub fn unique_hash16k(&self) -> HashMap<Md5Hash, &str> {
        let mut map: HashMap<Md5Hash, Option<&str>> = HashMap::new();
        for f in &self.files {
            map.entry(f.hash16k)
                .and_modify(|v| {
                    if *v != Some(f.name.as_str()) {
                        *v = None;
                    }
                })
                .or_insert(Some(f.name.as_str()));
        }
        map.into_iter()
            .filter_map(|(k, v)| v.map(|v| (k, v)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize() {
        assert_eq!(
            sanitize_relative("a/b.bin"),
            PathBuf::from("a").join("b.bin")
        );
        assert_eq!(
            sanitize_relative("../../etc/passwd"),
            PathBuf::from("etc").join("passwd")
        );
        assert_eq!(sanitize_relative("/abs/x"), PathBuf::from("abs").join("x"));
        assert_eq!(
            sanitize_relative("C:\\dir\\f.txt"),
            PathBuf::from("dir").join("f.txt")
        );
        assert_eq!(sanitize_relative(".."), PathBuf::from("unknown"));
        assert_eq!(sanitize_relative("./x/./y"), PathBuf::from("x").join("y"));
    }

    #[test]
    fn windows_names() {
        assert_eq!(windows_safe("CON"), "_CON");
        assert_eq!(windows_safe("nul.txt"), "_nul.txt");
        assert_eq!(windows_safe("com1.rar"), "_com1.rar");
        assert_eq!(windows_safe("a<b>:c?.bin"), "a_b__c_.bin");
        assert_eq!(windows_safe("trailing. "), "trailing");
        assert_eq!(windows_safe("console.txt"), "console.txt");
        assert_eq!(windows_safe("..."), "unknown");
    }

    #[test]
    fn names_decode_utf8_then_latin1() {
        assert_eq!(decode_name("frènch".as_bytes()), "frènch");
        assert_eq!(decode_name(b"caf\xe9.bin"), "café.bin");
        // NFD input is normalised to NFC
        assert_eq!(decode_name("e\u{301}".as_bytes()), "é");
    }

    #[test]
    fn whole_file_crc_from_slices() {
        let data: Vec<u8> = (0..1000u32).map(|i| (i * 7 % 251) as u8).collect();
        for slice in [4u64, 64, 100, 1000, 1024] {
            let slices: Vec<SliceChecksum> = data
                .chunks(slice as usize)
                .map(|c| {
                    let mut p = c.to_vec();
                    p.resize(slice as usize, 0);
                    SliceChecksum {
                        md5: [0; 16],
                        crc32: crate::crc::crc32(&p),
                    }
                })
                .collect();
            assert_eq!(
                whole_file_crc(data.len() as u64, slice, &slices),
                Some(crate::crc::crc32(&data))
            );
            assert_eq!(
                whole_file_crc(data.len() as u64 + slice, slice, &slices),
                None
            );
        }
        assert_eq!(whole_file_crc(0, 4, &[]), Some(0));
    }
}
