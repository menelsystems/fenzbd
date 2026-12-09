//! Helpers around par2 file names and block accounting used by the downloader.

use crate::packet::{MAGIC, TYPE_RECOVERY};
use std::io::Read;
use std::path::Path;

/// What a par2 file name says about its set and recovery blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VolumeName {
    /// Set name (the part before `.volNN+MM.par2` / `.par2`).
    pub set_name: String,
    /// First exponent (`volNN+MM`), the single number of `.vol-NN.par2`, or 0.
    pub vol: u32,
    /// Recovery block count from the name (`MM`), else 0.
    pub blocks: u32,
    /// Whether the block count came from the name.
    pub blocks_from_name: bool,
}

/// Parse a par2 file name like sabnzbd's `analyse_par2` (without file access):
/// `Set.vol07+08.par2` → (`Set`, 7, 8); `Set.vol-01.par2` → (`Set`, 1, 0);
/// `Set.par2` → (`Set`, 0, 0). The match is case-insensitive.
pub fn parse_volume_name(name: &str) -> VolumeName {
    let name = name.trim();
    let lower = name.to_ascii_lowercase();
    if let Some(stem_len) = lower.strip_suffix(".par2").map(str::len)
        && let Some(vol_pos) = lower[..stem_len].rfind(".vol")
    {
        let spec = &lower[vol_pos + 4..stem_len];
        if let Some(sep) = spec.find(['+', '-']) {
            let (a, b) = (&spec[..sep], &spec[sep + 1..]);
            let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
            if digits(a) && digits(b) {
                let num = |s: &str| s.parse::<u32>().unwrap_or(0);
                let set_name = name[..vol_pos].to_owned();
                return if a.is_empty() {
                    VolumeName {
                        set_name,
                        vol: num(b),
                        blocks: 0,
                        blocks_from_name: false,
                    }
                } else {
                    VolumeName {
                        set_name,
                        vol: num(a),
                        blocks: num(b),
                        blocks_from_name: true,
                    }
                };
            }
        }
    }
    let set_name = Path::new(name)
        .file_stem()
        .map(|s| s.to_string_lossy().trim().to_owned())
        .unwrap_or_default();
    VolumeName {
        set_name,
        vol: 0,
        blocks: 0,
        blocks_from_name: false,
    }
}

/// Whether `name` contains `.par2` (case-insensitive).
pub fn has_par2_in_filename(name: &str) -> bool {
    name.to_ascii_lowercase().contains(".par2")
}

/// Whether the file starts with the PAR 2.0 packet magic.
pub fn is_par2_file(path: &Path) -> bool {
    let mut buf = [0u8; 8];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut buf))
        .is_ok()
        && &buf == MAGIC
}

/// Count recovery packet markers in a file (cheap, no packet validation).
pub fn count_recovery_markers(path: &Path) -> std::io::Result<u32> {
    let mut f = std::fs::File::open(path)?;
    let marker: &[u8] = TYPE_RECOVERY;
    let mut count = 0u32;
    let mut carry: Vec<u8> = Vec::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        carry.extend_from_slice(&buf[..n]);
        count += carry.windows(marker.len()).filter(|w| *w == marker).count() as u32;
        let keep = (marker.len() - 1).min(carry.len());
        carry.drain(..carry.len() - keep);
    }
    Ok(count)
}

/// How many blocks of a file none of the byte `ranges` covers in full. The
/// final block only needs the bytes the file has.
pub fn uncovered_blocks(
    ranges: &[(u64, u64)],
    block_size: u64,
    block_count: u64,
    file_size: u64,
) -> u64 {
    let mut sorted = ranges.to_vec();
    sorted.sort_unstable();
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (s, e) in sorted {
        match merged.last_mut() {
            Some(last) if s <= last.1 => last.1 = last.1.max(e),
            _ => merged.push((s, e)),
        }
    }
    let mut uncovered = 0;
    let mut idx = 0;
    for block in 0..block_count {
        let start = block * block_size;
        let end = (start + block_size).min(file_size);
        if start >= file_size {
            uncovered += 1;
            continue;
        }
        while idx < merged.len() && merged[idx].1 <= start {
            idx += 1;
        }
        if !(idx < merged.len() && merged[idx].0 <= start && merged[idx].1 >= end) {
            uncovered += 1;
        }
    }
    uncovered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_names() {
        let cases = [
            ("Pack.vol03+05.par2", "Pack", 3, 5),
            ("Pack.vol-07.par2", "Pack", 7, 0),
            ("Pack.vol-0042.par2", "Pack", 42, 0),
            ("Pack.par2", "Pack", 0, 0),
            ("Pack.VOL031+32.PAR2", "Pack", 31, 32),
            ("x.y.z.vol0+1.par2", "x.y.z", 0, 1),
        ];
        for (name, set, vol, blocks) in cases {
            let v = parse_volume_name(name);
            assert_eq!(
                (v.set_name.as_str(), v.vol, v.blocks),
                (set, vol, blocks),
                "{name}"
            );
        }
        assert!(has_par2_in_filename("y.Par2.part"));
        assert!(!has_par2_in_filename("y.par"));
    }

    #[test]
    fn uncovered() {
        // 8 blocks of 500 bytes over a 3 800 byte file (last block short).
        let u = |r: &[(u64, u64)]| uncovered_blocks(r, 500, 8, 3_800);
        assert_eq!(u(&[(0, 3_800)]), 0);
        assert_eq!(u(&[]), 8);
        assert_eq!(u(&[(0, 3_799)]), 1);
        assert_eq!(u(&[(0, 1_200), (1_300, 3_800)]), 1);
        assert_eq!(u(&[(0, 1_100), (1_600, 3_800)]), 2);
        assert_eq!(u(&[(0, 2_000), (2_000, 3_800)]), 0);
        let arrived = [(0, 900), (2_500, 3_800)];
        assert_eq!(uncovered_blocks(&arrived, 500, 8, 3_800), 4);
        assert_eq!(uncovered_blocks(&arrived, 2_000, 2, 3_800), 2);
    }
}
