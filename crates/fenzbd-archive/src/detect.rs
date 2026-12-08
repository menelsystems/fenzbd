//! Archive-set detection.
//!
//! [`detect`] takes the files of a (finished) download and groups them into
//!
//! * [`ArchiveSet`]s — RAR (`name.part01.rar`, `name.rar` + `.r00`/`.s00`...), 7z (`.7z`,
//!   `.7z.001`...) and zip (`.zip`, optionally with `.z01` split segments), and
//! * [`SplitSet`]s — plain split files (`name.mkv.001`, `name.mkv.002`...) and `.ts` segment
//!   series (`name.0001.ts`...) that are joined, not extracted.
//!
//! Volumes are ordered, and gaps in the numbering are reported in `missing`. Names decide
//! first; files with an unrecognised name are identified by their magic bytes, so
//! obfuscated single archives are still found. The naming rules follow sabnzbd's
//! `RAR_RE`/`SEVENMULTI_RE`/`SPLITFILE_RE`/`TS_RE`.
//!
//! Limitations: split zip archives (`.z01`, `.z02`, ..., `.zip`) are detected and ordered
//! but cannot be extracted ([`ExtractError::Unsupported`](crate::ExtractError)); a missing *last* volume cannot be seen from names alone (the next
//! extraction attempt reports it), and obfuscated multi-volume RAR sets are returned in
//! [`Detection::others`] because their volumes cannot be put in order without proper
//! names; rename them first (see [`rar_volume_info`]).

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// Archive container format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ArchiveKind {
    /// RAR (versions 1.5 to 5), extracted with `unrar`.
    Rar,
    /// 7-Zip.
    SevenZip,
    /// Zip.
    Zip,
}

/// File signature found by [`sniff_bytes`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Magic {
    /// `Rar!\x1a\x07\x00`
    Rar4,
    /// `Rar!\x1a\x07\x01\x00`
    Rar5,
    /// `7z\xbc\xaf\x27\x1c`
    SevenZip,
    /// `PK\x03\x04` (or the empty-archive `PK\x05\x06`)
    Zip,
}

impl Magic {
    /// The container format this signature belongs to.
    pub fn kind(self) -> ArchiveKind {
        match self {
            Self::Rar4 | Self::Rar5 => ArchiveKind::Rar,
            Self::SevenZip => ArchiveKind::SevenZip,
            Self::Zip => ArchiveKind::Zip,
        }
    }
}

const RAR4_MAGIC: &[u8] = b"Rar!\x1a\x07\x00";
const RAR5_MAGIC: &[u8] = b"Rar!\x1a\x07\x01\x00";
const SEVENZ_MAGIC: &[u8] = b"7z\xbc\xaf\x27\x1c";

/// Identify an archive by its leading bytes (at least 8 bytes are needed to tell RAR5 from
/// RAR4; shorter input still matches the other formats).
pub fn sniff_bytes(head: &[u8]) -> Option<Magic> {
    if head.starts_with(RAR5_MAGIC) {
        Some(Magic::Rar5)
    } else if head.starts_with(RAR4_MAGIC) {
        Some(Magic::Rar4)
    } else if head.starts_with(SEVENZ_MAGIC) {
        Some(Magic::SevenZip)
    } else if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
        Some(Magic::Zip)
    } else {
        None
    }
}

fn read_head(path: &Path, n: usize) -> io::Result<Vec<u8>> {
    let mut buf = Vec::with_capacity(n);
    File::open(path)?.take(n as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Identify an archive file by its content, ignoring its name.
pub fn sniff(path: &Path) -> io::Result<Option<Magic>> {
    Ok(sniff_bytes(&read_head(path, 8)?))
}

/// Volume facts read from a RAR file's main header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RarVolumeInfo {
    /// `true` for the RAR5 format, `false` for RAR 1.5-4.x.
    pub rar5: bool,
    /// The archive is (part of) a multi-volume set.
    pub is_volume: bool,
    /// 0-based volume number when the header records it (RAR5 volumes after the first, and
    /// RAR4 first volumes); `None` when unknown.
    pub volume_number: Option<u32>,
}

fn read_vint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    // At most 10 bytes; the tenth may only carry the single remaining bit of a u64.
    for i in 0..10 {
        let b = *buf.get(*pos)?;
        *pos += 1;
        if i == 9 && b & 0x7e != 0 {
            return None;
        }
        v |= u64::from(b & 0x7f) << (7 * i);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Parse the main header of a RAR file. Returns `Ok(None)` when it is not a RAR file or
/// the header cannot be understood.
pub fn rar_volume_info(path: &Path) -> io::Result<Option<RarVolumeInfo>> {
    let head = read_head(path, 64)?;
    Ok(rar_volume_info_from_bytes(&head))
}

pub(crate) fn rar_volume_info_from_bytes(head: &[u8]) -> Option<RarVolumeInfo> {
    match sniff_bytes(head)? {
        Magic::Rar4 => {
            // sig(7) crc(2) type(1)=0x73 flags(2)
            let flags = u16::from_le_bytes([*head.get(10)?, *head.get(11)?]);
            if *head.get(9)? != 0x73 {
                return None;
            }
            let is_volume = flags & 0x0001 != 0;
            Some(RarVolumeInfo {
                rar5: false,
                is_volume,
                volume_number: (is_volume && flags & 0x0100 != 0).then_some(0),
            })
        }
        Magic::Rar5 => {
            // sig(8) crc(4) size(vint) type(vint)=1 hflags(vint) [extra][data] archflags(vint)
            let mut pos = 12;
            let _size = read_vint(head, &mut pos)?;
            let htype = read_vint(head, &mut pos)?;
            if htype != 1 {
                return None;
            }
            let hflags = read_vint(head, &mut pos)?;
            if hflags & 0x1 != 0 {
                read_vint(head, &mut pos)?;
            }
            if hflags & 0x2 != 0 {
                read_vint(head, &mut pos)?;
            }
            let arch = read_vint(head, &mut pos)?;
            let is_volume = arch & 0x1 != 0;
            let volume_number = if arch & 0x2 != 0 {
                u32::try_from(read_vint(head, &mut pos)?).ok()
            } else {
                is_volume.then_some(0)
            };
            Some(RarVolumeInfo {
                rar5: true,
                is_volume,
                volume_number,
            })
        }
        _ => None,
    }
}

/// A group of volumes that make up one archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveSet {
    /// Set name: the file name without the volume/extension part (`movie` for
    /// `movie.part01.rar`).
    pub name: String,
    /// Container format.
    pub kind: ArchiveKind,
    /// Volumes that are present, in extraction order (first volume first).
    pub volumes: Vec<PathBuf>,
    /// File names of volumes that are missing from the numbering, in order.
    pub missing: Vec<String>,
}

impl ArchiveSet {
    /// A set of one existing file of the given kind (e.g. a sniffed, obfuscated archive).
    pub fn single(kind: ArchiveKind, path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let name = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        Self {
            name,
            kind,
            volumes: vec![path],
            missing: Vec::new(),
        }
    }

    /// `true` when no volume is known to be missing.
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty()
    }

    /// The volume extraction starts from.
    pub fn first_volume(&self) -> Option<&Path> {
        self.volumes.first().map(PathBuf::as_path)
    }
}

/// Which kind of split series a [`SplitSet`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitKind {
    /// `name.ext.001`, `name.ext.002`, ... joined into `name.ext`.
    Numbered,
    /// `name.0001.ts`, `name.0002.ts`, ... joined into `name.ts`.
    Ts,
}

/// A series of split files that should be concatenated (not extracted).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitSet {
    /// Where the joined file should be written.
    pub output: PathBuf,
    /// Series type.
    pub kind: SplitKind,
    /// Parts present, in order.
    pub parts: Vec<PathBuf>,
    /// File names of parts missing from the sequence.
    pub missing: Vec<String>,
}

impl SplitSet {
    /// `true` when no part is known to be missing.
    pub fn is_complete(&self) -> bool {
        self.missing.is_empty()
    }
}

/// Result of [`detect`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Detection {
    /// Archive sets, ordered by directory then name.
    pub sets: Vec<ArchiveSet>,
    /// Split series to join.
    pub splits: Vec<SplitSet>,
    /// Everything else (including obfuscated multi-volume RAR members and duplicate volumes).
    pub others: Vec<PathBuf>,
    /// First volumes of multi-volume RAR sets found by magic bytes under an unrecognisable
    /// name. `unrar` needs the following volumes by name, so the caller has to rename the
    /// whole set (e.g. from par2 data) and detect again.
    pub orphan_rar_volumes: Vec<PathBuf>,
}

// ---------------------------------------------------------------------------------------
// Name classification
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Family {
    RarNew,
    RarOld,
    SevenSingle,
    SevenMulti,
    Zip,
    Numbered,
    Ts,
}

#[derive(Debug, PartialEq, Eq)]
struct Role<'a> {
    family: Family,
    /// Name without the volume/extension part, original case.
    stem: &'a str,
    /// Position in the series (family specific, see `format_member`).
    index: u32,
    /// Number of digits in the volume number as written.
    width: usize,
}

fn all_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn classify_name(name: &str) -> Option<Role<'_>> {
    let lower = name.to_ascii_lowercase();
    let role = |family, stem, index, width| {
        Some(Role {
            family,
            stem,
            index,
            width,
        })
    };

    if let Some(base) = lower.strip_suffix(".rar") {
        let blen = base.len();
        if let Some(pos) = base.rfind(".part") {
            let digits = &base[pos + 5..];
            if all_digits(digits) {
                let n = digits.parse().ok()?;
                return role(Family::RarNew, &name[..pos], n, digits.len());
            }
        }
        return role(Family::RarOld, &name[..blen], 0, 0);
    }
    if lower.ends_with(".7z") {
        return role(Family::SevenSingle, &name[..name.len() - 3], 0, 0);
    }
    if lower.ends_with(".zip") {
        return role(Family::Zip, &name[..name.len() - 4], 0, 0);
    }
    if let Some(base) = lower.strip_suffix(".ts") {
        if let Some(pos) = base.rfind('.') {
            let digits = &base[pos + 1..];
            if all_digits(digits) {
                return role(Family::Ts, &name[..pos], digits.parse().ok()?, digits.len());
            }
        }
        return None;
    }

    let dot = name.rfind('.')?;
    let ext = &lower[dot + 1..];
    let stem = &name[..dot];
    if all_digits(ext) && (3..=4).contains(&ext.len()) {
        let n = ext.parse().ok()?;
        if lower[..dot].ends_with(".7z") {
            return role(Family::SevenMulti, &name[..dot - 3], n, ext.len());
        }
        return role(Family::Numbered, stem, n, ext.len());
    }
    let eb = ext.as_bytes();
    if eb.len() == 3 && eb[1].is_ascii_digit() && eb[2].is_ascii_digit() {
        let nn = u32::from(eb[1] - b'0') * 10 + u32::from(eb[2] - b'0');
        if (b'r'..=b'v').contains(&eb[0]) {
            let idx = 1 + u32::from(eb[0] - b'r') * 100 + nn;
            return role(Family::RarOld, stem, idx, 0);
        }
        if eb[0] == b'z' && nn >= 1 {
            // Zip split segment; the final segment is the `.zip` file itself.
            return role(Family::Zip, stem, nn, 2);
        }
    }
    None
}

fn format_member(family: Family, stem: &str, index: u32, width: usize) -> String {
    match family {
        Family::RarNew => format!("{stem}.part{index:0width$}.rar"),
        Family::RarOld if index == 0 => format!("{stem}.rar"),
        Family::RarOld => {
            let k = index - 1;
            let letter = char::from(b'r' + u8::try_from(k / 100).unwrap_or(0));
            format!("{stem}.{letter}{:02}", k % 100)
        }
        Family::SevenSingle => format!("{stem}.7z"),
        Family::SevenMulti => format!("{stem}.7z.{index:0width$}"),
        Family::Zip if index == 0 => format!("{stem}.zip"),
        Family::Zip => format!("{stem}.z{index:02}"),
        Family::Numbered => format!("{stem}.{index:0width$}"),
        Family::Ts => format!("{stem}.{index:0width$}.ts"),
    }
}

#[derive(Debug)]
struct Member {
    index: u32,
    path: PathBuf,
}

#[derive(Debug)]
struct Group {
    stem: String,
    width: usize,
    members: Vec<Member>,
}

fn file_name_lossy(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Sort members, drop duplicate indices, and compute the missing names for the sequence
/// `first..=max`.
fn order_and_missing(g: &mut Group, family: Family, first: u32) -> Vec<String> {
    let max = g.members.last().map_or(0, |m| m.index);
    (first..=max)
        .filter(|i| !g.members.iter().any(|m| m.index == *i))
        .map(|i| format_member(family, &g.stem, i, g.width))
        .collect()
}

/// Group `files` into archive sets and split series.
///
/// Files with unrecognised names are inspected for archive signatures; unreadable files
/// simply end up in [`Detection::others`].
pub fn detect(files: &[PathBuf]) -> Detection {
    let mut groups: BTreeMap<(PathBuf, String, Family), Group> = BTreeMap::new();
    let mut det = Detection::default();

    for path in files {
        let name = file_name_lossy(path);
        let Some(role) = classify_name(&name) else {
            sniff_unknown(path, &name, &mut det);
            continue;
        };
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let g = groups
            .entry((dir, role.stem.to_ascii_lowercase(), role.family))
            .or_insert_with(|| Group {
                stem: role.stem.to_owned(),
                width: role.width,
                members: Vec::new(),
            });
        if g.members.is_empty() {
            g.width = role.width;
        }
        g.members.push(Member {
            index: role.index,
            path: path.clone(),
        });
    }

    for ((dir, _, family), mut g) in groups {
        // Order the volumes; a second file claiming the same position is not part of the
        // sequence, so it is set aside rather than silently dropped.
        g.members.sort_by_key(|m| m.index);
        let mut kept: Vec<Member> = Vec::with_capacity(g.members.len());
        for m in std::mem::take(&mut g.members) {
            if kept.last().is_some_and(|k| k.index == m.index) {
                tracing::warn!(path = %m.path.display(), "duplicate volume number, ignoring");
                det.others.push(m.path);
            } else {
                kept.push(m);
            }
        }
        g.members = kept;
        match family {
            Family::RarNew => {
                let missing = order_and_missing(&mut g, family, 1);
                det.sets.push(set_of(ArchiveKind::Rar, g, missing));
            }
            Family::RarOld => {
                // Index 0 is `.rar`, 1 is `.r00`. A lone `.s01` is not a RAR set.
                if !g.members.iter().any(|m| m.index <= 1) {
                    det.others.extend(g.members.into_iter().map(|m| m.path));
                    continue;
                }
                let missing = order_and_missing(&mut g, family, 0);
                det.sets.push(set_of(ArchiveKind::Rar, g, missing));
            }
            Family::SevenSingle => {
                det.sets.push(set_of(ArchiveKind::SevenZip, g, Vec::new()));
            }
            Family::SevenMulti => {
                let missing = order_and_missing(&mut g, family, 1);
                det.sets.push(set_of(ArchiveKind::SevenZip, g, missing));
            }
            Family::Zip => {
                // `.zip` has index 0 and sorts first; segments belong before it.
                let has_main = g.members.iter().any(|m| m.index == 0);
                let has_split = g.members.iter().any(|m| m.index > 0);
                let mut missing = Vec::new();
                if has_split {
                    let max = g.members.last().map_or(0, |m| m.index);
                    for i in 1..=max {
                        if !g.members.iter().any(|m| m.index == i) {
                            missing.push(format_member(family, &g.stem, i, 2));
                        }
                    }
                    if !has_main {
                        missing.push(format_member(family, &g.stem, 0, 0));
                    }
                    // Main file last.
                    g.members.rotate_left(usize::from(has_main));
                }
                det.sets.push(set_of(ArchiveKind::Zip, g, missing));
            }
            Family::Numbered => numbered_group(&dir, g, &mut det),
            Family::Ts => {
                if g.members.len() < 2 {
                    det.others.extend(g.members.into_iter().map(|m| m.path));
                    continue;
                }
                let first = if g.members.iter().any(|m| m.index == 0) {
                    0
                } else {
                    1
                };
                let missing = order_and_missing(&mut g, family, first);
                det.splits.push(SplitSet {
                    output: dir.join(format!("{}.ts", g.stem)),
                    kind: SplitKind::Ts,
                    parts: g.members.into_iter().map(|m| m.path).collect(),
                    missing,
                });
            }
        }
    }
    det
}

fn set_of(kind: ArchiveKind, g: Group, missing: Vec<String>) -> ArchiveSet {
    ArchiveSet {
        name: g.stem,
        kind,
        volumes: g.members.into_iter().map(|m| m.path).collect(),
        missing,
    }
}

fn numbered_group(dir: &Path, mut g: Group, det: &mut Detection) {
    let first = if g.members.iter().any(|m| m.index == 0) {
        0
    } else {
        1
    };
    let missing = order_and_missing(&mut g, Family::Numbered, first);
    // A 7z split without the `.7z` in its name.
    let is_7z = g
        .members
        .first()
        .is_some_and(|m| matches!(sniff(&m.path), Ok(Some(Magic::SevenZip))));
    if is_7z {
        det.sets.push(set_of(ArchiveKind::SevenZip, g, missing));
        return;
    }
    if g.members.len() < 2 {
        det.others.extend(g.members.into_iter().map(|m| m.path));
        return;
    }
    det.splits.push(SplitSet {
        output: dir.join(&g.stem),
        kind: SplitKind::Numbered,
        parts: g.members.into_iter().map(|m| m.path).collect(),
        missing,
    });
}

/// Identify a file whose name tells nothing by its content.
fn sniff_unknown(path: &Path, name: &str, det: &mut Detection) {
    let head = match read_head(path, 64) {
        Ok(h) => h,
        Err(e) => {
            tracing::debug!(path = %path.display(), error = %e, "cannot sniff file");
            det.others.push(path.to_path_buf());
            return;
        }
    };
    match sniff_bytes(&head) {
        Some(Magic::Rar4 | Magic::Rar5) => match rar_volume_info_from_bytes(&head) {
            Some(info) if !info.is_volume => {
                det.sets
                    .push(ArchiveSet::single(ArchiveKind::Rar, path.to_path_buf()));
            }
            Some(info) if info.volume_number == Some(0) => {
                det.orphan_rar_volumes.push(path.to_path_buf());
            }
            _ => det.others.push(path.to_path_buf()),
        },
        Some(Magic::SevenZip) => det.sets.push(ArchiveSet::single(
            ArchiveKind::SevenZip,
            path.to_path_buf(),
        )),
        // Plenty of non-archives (jar, docx, epub...) are zips; only trust the signature
        // when the name has no extension at all.
        Some(Magic::Zip) if !name.contains('.') => det
            .sets
            .push(ArchiveSet::single(ArchiveKind::Zip, path.to_path_buf())),
        _ => det.others.push(path.to_path_buf()),
    }
}

/// [`detect`] over the files directly inside `dir` (non-recursive, sorted by name).
pub fn detect_dir(dir: &Path) -> io::Result<Detection> {
    let mut files = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            files.push(entry.path());
        }
    }
    files.sort();
    Ok(detect(&files))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(|n| PathBuf::from("/d").join(n)).collect()
    }

    fn names(paths: &[PathBuf]) -> Vec<String> {
        paths.iter().map(|p| file_name_lossy(p)).collect()
    }

    #[test]
    fn classify_basics() {
        let r = classify_name("a.b.part003.rar").unwrap();
        assert_eq!(
            (r.family, r.stem, r.index, r.width),
            (Family::RarNew, "a.b", 3, 3)
        );
        let r = classify_name("movie.RAR").unwrap();
        assert_eq!((r.family, r.stem, r.index), (Family::RarOld, "movie", 0));
        assert_eq!(classify_name("movie.r00").unwrap().index, 1);
        assert_eq!(classify_name("movie.r99").unwrap().index, 100);
        assert_eq!(classify_name("movie.s00").unwrap().index, 101);
        assert_eq!(classify_name("movie.v99").unwrap().index, 1 + 400 + 99);
        assert_eq!(
            classify_name("x.7z.001").unwrap().family,
            Family::SevenMulti
        );
        assert_eq!(classify_name("x.mkv.001").unwrap().family, Family::Numbered);
        assert_eq!(classify_name("x.0001.ts").unwrap().family, Family::Ts);
        assert!(classify_name("x.ts").is_none());
        assert!(classify_name("x.nfo").is_none());
        assert!(
            classify_name("x.01").is_none(),
            "two digits is not a split file"
        );
        assert!(classify_name("noext").is_none());
        assert_eq!(classify_name("x.z01").unwrap().family, Family::Zip);
    }

    #[test]
    fn rar_new_style_ordered_and_gaps() {
        let det = detect(&p(&[
            "m.part03.rar",
            "m.part01.rar",
            "m.part05.rar",
            "m.nfo",
        ]));
        assert_eq!(det.sets.len(), 1);
        let s = &det.sets[0];
        assert_eq!(s.name, "m");
        assert_eq!(s.kind, ArchiveKind::Rar);
        assert_eq!(
            names(&s.volumes),
            ["m.part01.rar", "m.part03.rar", "m.part05.rar"]
        );
        assert_eq!(s.missing, ["m.part02.rar", "m.part04.rar"]);
        assert_eq!(names(&det.others), ["m.nfo"]);
    }

    #[test]
    fn rar_new_style_missing_first() {
        let det = detect(&p(&["m.part2.rar", "m.part3.rar"]));
        assert_eq!(det.sets[0].missing, ["m.part1.rar"]);
    }

    #[test]
    fn rar_new_style_complete() {
        let det = detect(&p(&["m.part1.rar", "m.part2.rar", "m.part10.rar"]));
        assert_eq!(det.sets[0].missing.len(), 7);
        let det = detect(&p(&["m.part01.rar", "m.part02.rar"]));
        assert!(det.sets[0].is_complete());
    }

    #[test]
    fn rar_old_style() {
        let det = detect(&p(&["m.r01", "m.rar", "m.r00", "m.r02", "m.nfo"]));
        let s = &det.sets[0];
        assert_eq!(names(&s.volumes), ["m.rar", "m.r00", "m.r01", "m.r02"]);
        assert!(s.is_complete());
    }

    #[test]
    fn rar_old_style_continues_with_s_series() {
        let mut files: Vec<String> = vec!["m.rar".into()];
        files.extend((0..100).map(|i| format!("m.r{i:02}")));
        files.extend((0..3).map(|i| format!("m.s{i:02}")));
        let refs: Vec<&str> = files.iter().map(String::as_str).collect();
        let det = detect(&p(&refs));
        let s = &det.sets[0];
        assert_eq!(s.volumes.len(), 104);
        assert_eq!(file_name_lossy(&s.volumes[101]), "m.s00");
        assert!(s.is_complete());
    }

    #[test]
    fn rar_old_style_gap() {
        let det = detect(&p(&["m.rar", "m.r00", "m.r02"]));
        assert_eq!(det.sets[0].missing, ["m.r01"]);
        let det = detect(&p(&["m.r00", "m.r01"]));
        assert_eq!(det.sets[0].missing, ["m.rar"]);
        let det = detect(&p(&["m.rar", "m.r00", "m.s00"]));
        assert_eq!(det.sets[0].missing.len(), 99);
        assert_eq!(det.sets[0].missing[0], "m.r01");
    }

    #[test]
    fn lone_s_file_is_not_a_set() {
        let det = detect(&p(&["Show.S01"]));
        assert!(det.sets.is_empty());
        assert_eq!(det.others.len(), 1);
    }

    #[test]
    fn sets_are_separated_by_name_and_case_insensitive() {
        let det = detect(&p(&[
            "a.part1.rar",
            "A.PART2.RAR",
            "b.part1.rar",
            "b.part2.rar",
        ]));
        assert_eq!(det.sets.len(), 2);
        assert_eq!(det.sets[0].volumes.len(), 2);
        assert_eq!(det.sets[1].volumes.len(), 2);
    }

    #[test]
    fn seven_zip() {
        let det = detect(&p(&[
            "a.7z", "b.7z.002", "b.7z.001", "c.7z.001", "c.7z.003",
        ]));
        assert_eq!(det.sets.len(), 3);
        assert_eq!(det.sets[0].name, "a");
        assert_eq!(names(&det.sets[1].volumes), ["b.7z.001", "b.7z.002"]);
        assert!(det.sets[1].is_complete());
        assert_eq!(det.sets[2].missing, ["c.7z.002"]);
        assert!(det.splits.is_empty());
    }

    #[test]
    fn zip_single_and_split() {
        let det = detect(&p(&["a.zip", "b.zip", "b.z02", "b.z01", "c.z01"]));
        assert_eq!(det.sets.len(), 3);
        assert_eq!(det.sets[0].volumes.len(), 1);
        assert_eq!(names(&det.sets[1].volumes), ["b.z01", "b.z02", "b.zip"]);
        assert!(det.sets[1].is_complete());
        assert_eq!(det.sets[2].missing, ["c.zip"]);
    }

    #[test]
    fn numbered_split_files() {
        let det = detect(&p(&["m.mkv.002", "m.mkv.001", "m.mkv.004"]));
        assert!(det.sets.is_empty());
        let s = &det.splits[0];
        assert_eq!(s.kind, SplitKind::Numbered);
        assert_eq!(s.output, PathBuf::from("/d/m.mkv"));
        assert_eq!(names(&s.parts), ["m.mkv.001", "m.mkv.002", "m.mkv.004"]);
        assert_eq!(s.missing, ["m.mkv.003"]);
    }

    #[test]
    fn single_numbered_file_is_not_a_split_set() {
        let det = detect(&p(&["m.mkv.001"]));
        assert!(det.splits.is_empty());
        assert_eq!(det.others.len(), 1);
    }

    #[test]
    fn ts_series() {
        let det = detect(&p(&["v.0002.ts", "v.0001.ts", "v.0003.ts", "other.ts"]));
        assert_eq!(det.splits.len(), 1);
        let s = &det.splits[0];
        assert_eq!(s.kind, SplitKind::Ts);
        assert_eq!(s.output, PathBuf::from("/d/v.ts"));
        assert_eq!(names(&s.parts), ["v.0001.ts", "v.0002.ts", "v.0003.ts"]);
        assert!(s.is_complete());
        assert_eq!(names(&det.others), ["other.ts"]);
    }

    #[test]
    fn sniff_bytes_recognises_formats() {
        assert_eq!(sniff_bytes(b"Rar!\x1a\x07\x00xxxx"), Some(Magic::Rar4));
        assert_eq!(sniff_bytes(b"Rar!\x1a\x07\x01\x00xx"), Some(Magic::Rar5));
        assert_eq!(
            sniff_bytes(b"7z\xbc\xaf\x27\x1c\x00\x04"),
            Some(Magic::SevenZip)
        );
        assert_eq!(sniff_bytes(b"PK\x03\x04rest"), Some(Magic::Zip));
        assert_eq!(sniff_bytes(b"PK\x05\x06"), Some(Magic::Zip));
        assert_eq!(sniff_bytes(b"Rar!"), None);
        assert_eq!(sniff_bytes(b"hello world"), None);
        assert_eq!(Magic::Rar5.kind(), ArchiveKind::Rar);
    }

    #[test]
    fn vint_is_capped_and_overflow_checked() {
        let mut p = 0;
        assert_eq!(read_vint(&[0xff; 12], &mut p), None);
        let mut p = 0;
        let mut max = vec![0xff; 9];
        max.push(0x01);
        assert_eq!(read_vint(&max, &mut p), Some(u64::MAX));
        let mut p = 0;
        let mut over = vec![0xff; 9];
        over.push(0x02);
        assert_eq!(read_vint(&over, &mut p), None);
    }

    #[test]
    fn rar_header_parsing() {
        // RAR4 main header: crc(2) type 0x73 flags
        let mut v = RAR4_MAGIC.to_vec();
        v.extend([0, 0, 0x73, 0x01, 0x01, 13, 0]);
        let i = rar_volume_info_from_bytes(&v).unwrap();
        assert!(!i.rar5 && i.is_volume && i.volume_number == Some(0));
        let mut v = RAR4_MAGIC.to_vec();
        v.extend([0, 0, 0x73, 0x00, 0x00, 13, 0]);
        assert!(!rar_volume_info_from_bytes(&v).unwrap().is_volume);
        // RAR5: crc(4) size type=1 hflags=0 archflags=3 volnum=4
        let mut v = RAR5_MAGIC.to_vec();
        v.extend([0, 0, 0, 0, 4, 1, 0, 3, 4]);
        let i = rar_volume_info_from_bytes(&v).unwrap();
        assert!(i.rar5 && i.is_volume && i.volume_number == Some(4));
        let mut v = RAR5_MAGIC.to_vec();
        v.extend([0, 0, 0, 0, 3, 1, 0, 0]);
        let i = rar_volume_info_from_bytes(&v).unwrap();
        assert!(!i.is_volume && i.volume_number.is_none());
    }
}
