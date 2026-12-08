//! Robust packet scanner over a single .par2 file.
//!
//! The scanner searches for the packet magic, validates the header (length a
//! multiple of 4, at least 64, within the file) and the packet MD5, and resumes
//! the search 8 bytes after the magic of any packet that fails, so a damaged
//! packet never hides the packets its (bogus) length would cover. Unknown
//! packet types are ignored. Recovery slice data is never copied: only its
//! location is recorded, and its MD5 is checked (streaming) when requested.

use crate::error::{IoContext, Result};
use crate::io::{read_exact_at, sat_usize};
use crate::packet::{self, Body, HEADER_LEN, MAGIC, Md5Hash, SetId};
use md5::{Digest, Md5};
use std::fs::File;
use std::path::Path;

/// Largest non-recovery packet body we are willing to read into memory.
/// (An IFSC packet for 32768 slices is ~640 KiB, a main packet ~512 KiB.)
const MAX_CRITICAL_BODY: u64 = 4 * 1024 * 1024;
const SEARCH_CHUNK: usize = 64 * 1024;
const HASH_CHUNK: usize = 1024 * 1024;

/// One valid packet found in a file.
#[derive(Debug, Clone)]
pub(crate) struct ScannedPacket {
    pub(crate) set_id: SetId,
    pub(crate) body: Body,
    /// For recovery packets: offset of the slice data and its length.
    pub(crate) data_offset: u64,
    pub(crate) data_len: u64,
}

/// Scan `path` for packets. With `verify_recovery == false` recovery packets
/// are accepted on their header alone (cheap metadata scans).
pub(crate) fn scan_file(path: &Path, verify_recovery: bool) -> Result<Vec<ScannedPacket>> {
    let file = File::open(path).at(path)?;
    let size = file.metadata().at(path)?.len();
    let mut out = Vec::new();
    let mut pos = 0u64;
    while let Some(found) = find_magic(&file, pos, size).at(path)? {
        pos = found;
        if size - pos < HEADER_LEN {
            break;
        }
        let mut header = [0u8; HEADER_LEN as usize];
        read_exact_at(&file, &mut header, pos).at(path)?;
        let mut len_bytes = [0u8; 8];
        len_bytes.copy_from_slice(&header[8..16]);
        let length = u64::from_le_bytes(len_bytes);
        if length % 4 != 0 || length < HEADER_LEN || length > size - pos {
            pos += MAGIC.len() as u64;
            continue;
        }
        let mut hash = [0u8; 16];
        hash.copy_from_slice(&header[16..32]);
        let mut set_id = [0u8; 16];
        set_id.copy_from_slice(&header[32..48]);
        let mut kind = [0u8; 16];
        kind.copy_from_slice(&header[48..64]);
        let body_len = length - HEADER_LEN;

        if &kind == packet::TYPE_RECOVERY {
            if body_len < 4 {
                pos += MAGIC.len() as u64;
                continue;
            }
            let mut exp = [0u8; 4];
            read_exact_at(&file, &mut exp, pos + HEADER_LEN).at(path)?;
            if verify_recovery
                && !packet_hash_matches(&file, &header, pos, length, &hash).at(path)?
            {
                tracing::debug!(path = %path.display(), offset = pos, "damaged recovery packet skipped");
                pos += MAGIC.len() as u64;
                continue;
            }
            out.push(ScannedPacket {
                set_id: SetId(set_id),
                body: Body::Recovery {
                    exponent: u32::from_le_bytes(exp),
                },
                data_offset: pos + HEADER_LEN + 4,
                data_len: body_len - 4,
            });
            pos += length;
            continue;
        }

        let known = [
            packet::TYPE_MAIN,
            packet::TYPE_FILE_DESC,
            packet::TYPE_IFSC,
            packet::TYPE_CREATOR,
            packet::TYPE_UNICODE_NAME,
        ]
        .contains(&&kind);
        if !known || body_len > MAX_CRITICAL_BODY {
            // Unknown (or absurd) packet: let the magic search find the next one.
            pos += MAGIC.len() as u64;
            continue;
        }
        let mut body = vec![0u8; sat_usize(body_len)];
        read_exact_at(&file, &mut body, pos + HEADER_LEN).at(path)?;
        let mut h = Md5::new();
        h.update(&header[32..]);
        h.update(&body);
        if h.finalize()[..] != hash {
            tracing::debug!(path = %path.display(), offset = pos, "packet with bad MD5 skipped");
            pos += MAGIC.len() as u64;
            continue;
        }
        match packet::parse_body(&kind, &body).filter(|b| ids_check_out(b, &set_id, &body)) {
            Some(parsed) => {
                out.push(ScannedPacket {
                    set_id: SetId(set_id),
                    body: parsed,
                    data_offset: 0,
                    data_len: 0,
                });
                pos += length;
            }
            None => pos += MAGIC.len() as u64,
        }
    }
    Ok(out)
}

/// A main packet's MD5 must be the set id, a file description's file id must
/// be derived from its contents.
fn ids_check_out(body: &Body, set_id: &[u8; 16], raw: &[u8]) -> bool {
    match body {
        Body::Main { .. } => Md5::digest(raw)[..] == set_id[..],
        Body::FileDesc {
            id,
            md5_16k,
            length,
            name,
            ..
        } => packet::file_id(md5_16k, *length, name) == *id,
        _ => true,
    }
}

fn packet_hash_matches(
    file: &File,
    header: &[u8],
    pos: u64,
    length: u64,
    expected: &Md5Hash,
) -> std::io::Result<bool> {
    let mut h = Md5::new();
    h.update(&header[32..]);
    let mut offset = pos + HEADER_LEN;
    let end = pos + length;
    let mut buf = vec![0u8; HASH_CHUNK.min(sat_usize(length - HEADER_LEN))];
    while offset < end {
        let n = sat_usize(end - offset).min(buf.len());
        read_exact_at(file, &mut buf[..n], offset)?;
        h.update(&buf[..n]);
        offset += n as u64;
    }
    Ok(h.finalize()[..] == expected[..])
}

/// Offset of the next packet magic at or after `from`.
fn find_magic(file: &File, mut from: u64, size: u64) -> std::io::Result<Option<u64>> {
    let mut buf = vec![0u8; SEARCH_CHUNK];
    loop {
        if size.saturating_sub(from) < MAGIC.len() as u64 {
            return Ok(None);
        }
        let n = sat_usize(size - from).min(SEARCH_CHUNK);
        read_exact_at(file, &mut buf[..n], from)?;
        if let Some(i) = find(&buf[..n], MAGIC) {
            return Ok(Some(from + i as u64));
        }
        if from + n as u64 >= size {
            return Ok(None);
        }
        // A magic split across chunks starts in the last 7 bytes.
        from += (n - (MAGIC.len() - 1)) as u64;
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if hay.len() < needle.len() {
        return None;
    }
    let first = needle[0];
    let last_start = hay.len() - needle.len();
    let mut i = 0;
    while i <= last_start {
        i += hay[i..=last_start].iter().position(|&b| b == first)?;
        if &hay[i..i + needle.len()] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    use proptest::prelude::*;

    /// A packet-ish chunk: magic, a length that is either honest-ish or
    /// arbitrary, a known type and random body bytes.
    fn chunk() -> impl Strategy<Value = Vec<u8>> {
        (
            any::<bool>(),
            0usize..6,
            any::<u64>(),
            proptest::collection::vec(any::<u8>(), 0..160),
        )
            .prop_map(|(honest, kind, len, body)| {
                let kinds: [&[u8; 16]; 6] = [
                    packet::TYPE_MAIN,
                    packet::TYPE_FILE_DESC,
                    packet::TYPE_IFSC,
                    packet::TYPE_RECOVERY,
                    packet::TYPE_CREATOR,
                    packet::TYPE_UNICODE_NAME,
                ];
                if honest {
                    let mut body = body;
                    body.resize(body.len().div_ceil(4) * 4, 0);
                    packet::encode(&SetId([1; 16]), kinds[kind], &body)
                } else {
                    let mut out = MAGIC.to_vec();
                    out.extend_from_slice(&len.to_le_bytes());
                    out.extend_from_slice(&[0u8; 32]);
                    out.extend_from_slice(kinds[kind]);
                    out.extend_from_slice(&body);
                    out
                }
            })
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(200))]

        #[test]
        fn scan_never_panics(chunks in proptest::collection::vec(chunk(), 0..8), cut in any::<usize>()) {
            let mut data: Vec<u8> = chunks.concat();
            if !data.is_empty() {
                data.truncate(cut % (data.len() + 1));
            }
            let dir = tempfile::tempdir().unwrap();
            let p = dir.path().join("f.par2");
            std::fs::write(&p, &data).unwrap();
            prop_assert!(scan_file(&p, true).is_ok());
            prop_assert!(scan_file(&p, false).is_ok());
            // And the loaders never panic either.
            let _ = crate::RecoverySet::load(std::slice::from_ref(&p));
            let _ = crate::Par2Index::from_file(&p);
        }

        #[test]
        fn parse_body_never_panics(kind in 0usize..7, body in proptest::collection::vec(any::<u8>(), 0..300)) {
            let kinds: [&[u8; 16]; 7] = [
                packet::TYPE_MAIN,
                packet::TYPE_FILE_DESC,
                packet::TYPE_IFSC,
                packet::TYPE_RECOVERY,
                packet::TYPE_CREATOR,
                packet::TYPE_UNICODE_NAME,
                b"PAR 2.0\0Unknown!",
            ];
            let _ = packet::parse_body(kinds[kind], &body);
        }
    }

    #[test]
    fn find_needle() {
        assert_eq!(find(b"xxPAR2\0PKTyy", MAGIC), Some(2));
        assert_eq!(find(b"PAR2\0PK", MAGIC), None);
        assert_eq!(find(b"PPPAR2\0PKT", MAGIC), Some(2));
    }
}
