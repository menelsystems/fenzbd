//! Minimal par2 metadata reader used while downloading.
//!
//! The engine only needs a par2 file's *description* data: the recovery set id, slice size,
//! each protected file's name, size and first-16 KiB MD5 (to rename obfuscated files), and the
//! number of recovery slices a file carries. [`Par2Inspector`] is the seam; the default
//! [`PacketReader`] parses just those packets.
//!
//! TODO(fenzbd-par2): swap [`PacketReader`] for the `fenzbd-par2` crate's parser once it lands;
//! the trait stays.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use md5::{Digest, Md5};

const MAGIC: &[u8; 8] = b"PAR2\0PKT";
const TYPE_MAIN: &[u8; 16] = b"PAR 2.0\0Main\0\0\0\0";
const TYPE_FILE_DESC: &[u8; 16] = b"PAR 2.0\0FileDesc";
const TYPE_UNI_NAME: &[u8; 16] = b"PAR 2.0\0UniFileN";
const TYPE_RECOVERY: &[u8; 16] = b"PAR 2.0\0RecvSlic";
/// Description packets larger than this are skipped (they are tiny in practice).
const MAX_DESC_PACKET: u64 = 1 << 20;

/// One file described by a par2 set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Par2FileDesc {
    /// File name (Unicode name packet preferred).
    pub name: String,
    /// File size in bytes.
    pub size: u64,
    /// MD5 of the first 16 KiB.
    pub hash16k: [u8; 16],
}

/// What a par2 file tells the engine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Par2Info {
    /// Recovery set id.
    pub set_id: [u8; 16],
    /// Slice (block) size, if a main packet was found.
    pub slice_size: Option<u64>,
    /// Protected files, sorted by name.
    pub files: Vec<Par2FileDesc>,
    /// Number of recovery slices in this file.
    pub recovery_blocks: u32,
}

/// Errors from reading par2 metadata.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Par2Error {
    /// I/O failure.
    #[error("par2 read failed: {0}")]
    Io(#[from] std::io::Error),
    /// No valid packet found.
    #[error("not a par2 file")]
    NotPar2,
}

/// Reads par2 metadata from a file on disk. Called on a blocking thread.
pub trait Par2Inspector: Send + Sync + 'static {
    /// Parses `path`.
    fn inspect(&self, path: &Path) -> Result<Par2Info, Par2Error>;
}

/// Whether `head` starts with the par2 packet signature.
pub(crate) fn has_par2_signature(head: &[u8]) -> bool {
    head.starts_with(MAGIC)
}

/// The built-in minimal packet reader (see the module docs).
#[derive(Debug, Clone, Copy, Default)]
pub struct PacketReader;

impl Par2Inspector for PacketReader {
    fn inspect(&self, path: &Path) -> Result<Par2Info, Par2Error> {
        let mut f = File::open(path)?;
        let len = f.metadata()?.len();
        parse(&mut f, len)
    }
}

fn find_magic<R: Read + Seek>(r: &mut R, from: u64, len: u64) -> std::io::Result<Option<u64>> {
    const CHUNK: usize = 64 * 1024;
    let mut buf = vec![0u8; CHUNK + MAGIC.len()];
    let mut pos = from;
    while pos < len {
        r.seek(SeekFrom::Start(pos))?;
        let want = usize::try_from((len - pos).min(buf.len() as u64)).unwrap_or(buf.len());
        r.read_exact(&mut buf[..want])?;
        if let Some(i) = buf[..want].windows(MAGIC.len()).position(|w| w == MAGIC) {
            return Ok(Some(pos + i as u64));
        }
        if want < buf.len() {
            break;
        }
        pos += CHUNK as u64;
    }
    Ok(None)
}

fn parse<R: Read + Seek>(r: &mut R, len: u64) -> Result<Par2Info, Par2Error> {
    let mut info = Par2Info::default();
    let mut set: Option<[u8; 16]> = None;
    // file id -> (name from FileDesc, unicode name, size, hash16k)
    let mut descs: Vec<([u8; 16], String, Option<String>, u64, [u8; 16])> = Vec::new();
    let mut unicode: Vec<([u8; 16], String)> = Vec::new();
    let mut seen_packets: std::collections::HashSet<[u8; 16]> = Default::default();
    let mut any = false;
    let mut pos = 0u64;
    while pos + 64 <= len {
        let Some(p) = find_magic(r, pos, len)? else {
            break;
        };
        if p + 64 > len {
            break;
        }
        let mut header = [0u8; 64];
        r.seek(SeekFrom::Start(p))?;
        r.read_exact(&mut header)?;
        let plen = u64::from_le_bytes(header[8..16].try_into().unwrap_or_default());
        if plen % 4 != 0 || plen < 64 || p.checked_add(plen).is_none_or(|end| end > len) {
            pos = p + 1;
            continue;
        }
        let set_id: [u8; 16] = header[32..48].try_into().unwrap_or_default();
        let ptype: [u8; 16] = header[48..64].try_into().unwrap_or_default();
        if &ptype == TYPE_RECOVERY {
            if *set.get_or_insert(set_id) == set_id {
                info.recovery_blocks += 1;
                any = true;
            }
            pos = p + plen;
            continue;
        }
        let wanted = [TYPE_MAIN, TYPE_FILE_DESC, TYPE_UNI_NAME].contains(&&ptype);
        if !wanted || plen - 64 > MAX_DESC_PACKET {
            pos = p + plen;
            continue;
        }
        let mut body = vec![0u8; usize::try_from(plen - 64).unwrap_or(0)];
        r.read_exact(&mut body)?;
        let mut h = Md5::new();
        h.update(&header[32..64]);
        h.update(&body);
        let digest: [u8; 16] = h.finalize().into();
        if digest[..] != header[16..32] {
            pos = p + 1;
            continue;
        }
        pos = p + plen;
        if *set.get_or_insert(set_id) != set_id || !seen_packets.insert(digest) {
            continue;
        }
        any = true;
        if &ptype == TYPE_MAIN && body.len() >= 12 {
            info.slice_size = Some(u64::from_le_bytes(body[0..8].try_into().unwrap_or_default()));
        } else if &ptype == TYPE_FILE_DESC && body.len() >= 56 {
            let id: [u8; 16] = body[0..16].try_into().unwrap_or_default();
            let hash16k: [u8; 16] = body[32..48].try_into().unwrap_or_default();
            let size = u64::from_le_bytes(body[48..56].try_into().unwrap_or_default());
            let raw = &body[56..];
            let end = raw.iter().position(|b| *b == 0).unwrap_or(raw.len());
            let name = decode_name(&raw[..end]);
            descs.push((id, name, None, size, hash16k));
        } else if &ptype == TYPE_UNI_NAME && body.len() >= 16 {
            let id: [u8; 16] = body[0..16].try_into().unwrap_or_default();
            let units: Vec<u16> = body[16..]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .take_while(|u| *u != 0)
                .collect();
            unicode.push((id, String::from_utf16_lossy(&units)));
        }
    }
    if !any {
        return Err(Par2Error::NotPar2);
    }
    info.set_id = set.unwrap_or_default();
    for (id, name) in unicode {
        if let Some(d) = descs.iter_mut().find(|d| d.0 == id) {
            d.2 = Some(name);
        }
    }
    info.files = descs
        .into_iter()
        .map(|(_, name, uni, size, hash16k)| Par2FileDesc {
            name: uni.filter(|u| !u.is_empty()).unwrap_or(name),
            size,
            hash16k,
        })
        .collect();
    info.files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(info)
}

fn decode_name(raw: &[u8]) -> String {
    match std::str::from_utf8(raw) {
        Ok(s) => s.to_owned(),
        Err(_) => raw.iter().map(|b| char::from(*b)).collect(),
    }
}

/// Builds par2 packets for tests (index file with Main + FileDesc, optional recovery slices).
#[cfg(any(test, feature = "test-util"))]
pub mod build {
    use super::*;

    fn packet(set_id: [u8; 16], ptype: &[u8; 16], body: &[u8]) -> Vec<u8> {
        let mut body = body.to_vec();
        while body.len() % 4 != 0 {
            body.push(0);
        }
        let len = 64 + body.len() as u64;
        let mut h = Md5::new();
        h.update(set_id);
        h.update(ptype);
        h.update(&body);
        let digest: [u8; 16] = h.finalize().into();
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&digest);
        out.extend_from_slice(&set_id);
        out.extend_from_slice(ptype);
        out.extend_from_slice(&body);
        out
    }

    /// A par2 file describing `files` (`(name, size, hash16k)`) with `recovery` slices.
    pub fn par2_file(
        set_id: [u8; 16],
        slice: u64,
        files: &[(&str, u64, [u8; 16])],
        recovery: u32,
    ) -> Vec<u8> {
        let mut out = Vec::new();
        let mut main = slice.to_le_bytes().to_vec();
        main.extend_from_slice(&(files.len() as u32).to_le_bytes());
        out.extend(packet(set_id, TYPE_MAIN, &main));
        for (i, (name, size, hash)) in files.iter().enumerate() {
            let mut body = vec![i as u8; 16];
            body.extend_from_slice(&[0u8; 16]);
            body.extend_from_slice(hash);
            body.extend_from_slice(&size.to_le_bytes());
            body.extend_from_slice(name.as_bytes());
            out.extend(packet(set_id, TYPE_FILE_DESC, &body));
        }
        for i in 0..recovery {
            let mut body = i.to_le_bytes().to_vec();
            body.extend_from_slice(&vec![0u8; usize::try_from(slice).unwrap_or(0)]);
            out.extend(packet(set_id, TYPE_RECOVERY, &body));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn parses_index_and_recovery() {
        let set = [7u8; 16];
        let mut data = b"garbage before".to_vec();
        data.extend(build::par2_file(
            set,
            64,
            &[("b.rar", 1000, [2u8; 16]), ("a.rar", 2000, [1u8; 16])],
            3,
        ));
        // A corrupted copy of a packet header must be skipped (resync).
        data.extend_from_slice(b"PAR2\0PKT\xff\xff\xff\xff\xff\xff\xff\xff");
        let len = data.len() as u64;
        let info = parse(&mut Cursor::new(data), len).unwrap();
        assert_eq!(info.set_id, set);
        assert_eq!(info.slice_size, Some(64));
        assert_eq!(info.recovery_blocks, 3);
        assert_eq!(info.files.len(), 2);
        assert_eq!(info.files[0].name, "a.rar");
        assert_eq!(info.files[0].size, 2000);
        assert_eq!(info.files[1].hash16k, [2u8; 16]);
    }

    #[test]
    fn rejects_non_par2() {
        let data = b"hello world, definitely not par2 data".to_vec();
        let len = data.len() as u64;
        assert!(matches!(parse(&mut Cursor::new(data), len), Err(Par2Error::NotPar2)));
    }

    #[test]
    fn bad_checksum_skipped() {
        let mut data = build::par2_file([1; 16], 64, &[("x", 1, [0; 16])], 0);
        let last = data.len() - 1;
        data[last] ^= 0xff; // corrupt the FileDesc body
        let len = data.len() as u64;
        let info = parse(&mut Cursor::new(data), len).unwrap();
        assert!(info.files.is_empty());
        assert_eq!(info.slice_size, Some(64));
    }
}
