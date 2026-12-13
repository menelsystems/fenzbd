//! Minimal RAR5 writer (method STORE only), following RARLAB's RAR 5.0 technote.
//!
//! Layout of the produced archive:
//!
//! ```text
//! signature  52 61 72 21 1A 07 01 00
//! main header   (type 1; flags: volume, volume number for volumes after the first)
//! file header + data   (type 2) x N      (split across volumes when needed)
//! end header    (type 5; "more volumes follow" flag on all but the last volume)
//! ```
//!
//! Every block is `crc32(header) | header size vint | header...` where the CRC covers the
//! size field and the header body. Integers are RAR "vints": 7 bits per byte, little
//! endian, high bit set on all but the last byte.
//!
//! A file continued in the next volume repeats its file header there, flagged "data
//! continues from previous volume" / "data continues in next volume". The CRC32 in a
//! header of a non-final part covers that part's data; the final part carries the CRC of
//! the whole file (which is how `unrar` verifies split files).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

const SIGNATURE: &[u8] = b"Rar!\x1a\x07\x01\x00";

const HEAD_MAIN: u64 = 1;
const HEAD_FILE: u64 = 2;
const HEAD_END: u64 = 5;

const HFLAG_DATA: u64 = 0x02;
const HFLAG_SPLIT_BEFORE: u64 = 0x08;
const HFLAG_SPLIT_AFTER: u64 = 0x10;

const ARC_VOLUME: u64 = 0x01;
const ARC_VOLUME_NUMBER: u64 = 0x02;

const FILE_CRC32: u64 = 0x04;

/// Options for [`write_stored`] / [`build_stored`].
#[derive(Debug, Clone, Copy, Default)]
pub struct StoredOptions {
    /// Maximum size of each volume file in bytes (headers included). `None` writes a
    /// single `name.rar`; `Some` writes `name.part01.rar`, `name.part02.rar`, ... when the
    /// data does not fit in one volume.
    pub volume_size: Option<u64>,
}

fn put_vint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// `crc32(size vint + body) | size vint | body`
fn block(body: &[u8]) -> Vec<u8> {
    let mut hdr = Vec::with_capacity(body.len() + 3);
    put_vint(&mut hdr, body.len() as u64);
    hdr.extend_from_slice(body);
    let mut out = Vec::with_capacity(hdr.len() + 4);
    out.extend_from_slice(&crc32fast::hash(&hdr).to_le_bytes());
    out.extend_from_slice(&hdr);
    out
}

fn main_header(volume: Option<u64>) -> Vec<u8> {
    let mut body = Vec::new();
    put_vint(&mut body, HEAD_MAIN);
    put_vint(&mut body, 0); // header flags
    match volume {
        None => put_vint(&mut body, 0),
        Some(0) => put_vint(&mut body, ARC_VOLUME),
        Some(n) => {
            put_vint(&mut body, ARC_VOLUME | ARC_VOLUME_NUMBER);
            put_vint(&mut body, n);
        }
    }
    block(&body)
}

fn end_header(more_volumes: bool) -> Vec<u8> {
    let mut body = Vec::new();
    put_vint(&mut body, HEAD_END);
    put_vint(&mut body, 0);
    put_vint(&mut body, u64::from(more_volumes));
    block(&body)
}

struct FilePart<'a> {
    name: &'a str,
    total_size: u64,
    data: &'a [u8],
    crc: u32,
    split_before: bool,
    split_after: bool,
}

fn file_header(p: &FilePart<'_>) -> Vec<u8> {
    let mut hflags = 0;
    if !p.data.is_empty() {
        hflags |= HFLAG_DATA;
    }
    if p.split_before {
        hflags |= HFLAG_SPLIT_BEFORE;
    }
    if p.split_after {
        hflags |= HFLAG_SPLIT_AFTER;
    }
    let mut body = Vec::new();
    put_vint(&mut body, HEAD_FILE);
    put_vint(&mut body, hflags);
    if !p.data.is_empty() {
        put_vint(&mut body, p.data.len() as u64);
    }
    put_vint(&mut body, FILE_CRC32); // file flags
    put_vint(&mut body, p.total_size);
    put_vint(&mut body, 0o100_644); // attributes (unix regular file)
    body.extend_from_slice(&p.crc.to_le_bytes());
    put_vint(&mut body, 0); // compression info: version 0, method 0 (store)
    put_vint(&mut body, 1); // host OS: unix
    put_vint(&mut body, p.name.len() as u64);
    body.extend_from_slice(p.name.as_bytes());
    block(&body)
}

struct Chunk {
    file: usize,
    start: usize,
    len: usize,
}

type Volume = Vec<Chunk>;

fn file_crc_for(files: &[(&str, &[u8])], c: &Chunk) -> u32 {
    let data = files[c.file].1;
    if c.start + c.len == data.len() {
        crc32fast::hash(data)
    } else {
        crc32fast::hash(&data[c.start..c.start + c.len])
    }
}

fn chunk_header(files: &[(&str, &[u8])], c: &Chunk) -> Vec<u8> {
    let (name, data) = files[c.file];
    file_header(&FilePart {
        name,
        total_size: data.len() as u64,
        data: &data[c.start..c.start + c.len],
        crc: file_crc_for(files, c),
        split_before: c.start > 0,
        split_after: c.start + c.len < data.len(),
    })
}

fn header_len(files: &[(&str, &[u8])], file: usize, start: usize, len: usize) -> u64 {
    chunk_header(files, &Chunk { file, start, len }).len() as u64
}

/// Distribute the files over volumes of at most `limit` bytes.
fn plan(files: &[(&str, &[u8])], limit: u64) -> io::Result<Vec<Volume>> {
    let fixed =
        |idx: u64| (SIGNATURE.len() + main_header(Some(idx)).len() + end_header(true).len()) as u64;
    let too_small = || io::Error::new(io::ErrorKind::InvalidInput, "volume_size too small");
    let mut volumes: Vec<Volume> = vec![Vec::new()];
    let mut used = fixed(0);
    for (fi, (_, data)) in files.iter().enumerate() {
        let mut start = 0usize;
        loop {
            let remaining = data.len() - start;
            let avail = limit.saturating_sub(used);
            // Largest chunk length whose header + data still fits (None: nothing fits).
            let len = if remaining == 0 {
                (used + header_len(files, fi, start, 0) <= limit).then_some(0)
            } else {
                let mut len = remaining.min(usize::try_from(avail).unwrap_or(usize::MAX));
                loop {
                    if len == 0 {
                        break None;
                    }
                    let total = header_len(files, fi, start, len) + len as u64;
                    if used + total <= limit {
                        break Some(len);
                    }
                    len = len.saturating_sub(usize::try_from(used + total - limit).unwrap_or(1));
                }
            };
            let vol = volumes.len() - 1;
            if let Some(len) = len {
                used += header_len(files, fi, start, len) + len as u64;
                volumes[vol].push(Chunk {
                    file: fi,
                    start,
                    len,
                });
                start += len;
                if start == data.len() {
                    break;
                }
            } else if volumes[vol].is_empty() {
                return Err(too_small());
            }
            // The volume is full: continue in a new one.
            volumes.push(Vec::new());
            used = fixed(vol as u64 + 1);
        }
    }
    Ok(volumes)
}

/// Build the RAR5 volumes in memory. Returns one byte vector per volume.
pub fn build_stored(files: &[(&str, &[u8])], opts: &StoredOptions) -> io::Result<Vec<Vec<u8>>> {
    let volumes = match opts.volume_size {
        None => vec![
            (0..files.len())
                .map(|i| Chunk {
                    file: i,
                    start: 0,
                    len: files[i].1.len(),
                })
                .collect(),
        ],
        Some(limit) => plan(files, limit)?,
    };
    let multi = volumes.len() > 1;
    let count = volumes.len();
    Ok(volumes
        .iter()
        .enumerate()
        .map(|(i, chunks)| {
            let mut out = SIGNATURE.to_vec();
            out.extend(main_header(multi.then_some(i as u64)));
            for c in chunks {
                out.extend(chunk_header(files, c));
                out.extend_from_slice(&files[c.file].1[c.start..c.start + c.len]);
            }
            out.extend(end_header(i + 1 < count));
            out
        })
        .collect())
}

/// File name of volume `index` (0-based) out of `count` for set `name`.
pub fn volume_name(name: &str, index: usize, count: usize) -> String {
    if count <= 1 {
        format!("{name}.rar")
    } else {
        let width = count.to_string().len().max(2);
        format!("{name}.part{:0width$}.rar", index + 1)
    }
}

/// Write a stored RAR5 archive set called `name` into `dir`; returns the volume paths in
/// order (`name.rar`, or `name.part01.rar`, `name.part02.rar`, ...).
pub fn write_stored(
    dir: &Path,
    name: &str,
    files: &[(&str, &[u8])],
    opts: &StoredOptions,
) -> io::Result<Vec<PathBuf>> {
    let volumes = build_stored(files, opts)?;
    let count = volumes.len();
    let mut paths = Vec::with_capacity(count);
    for (i, bytes) in volumes.iter().enumerate() {
        let p = dir.join(volume_name(name, i, count));
        fs::write(&p, bytes)?;
        paths.push(p);
    }
    Ok(paths)
}

// ---------------------------------------------------------------------------------------
// Encryption (RAR5 file encryption record, AES-256-CBC)
// ---------------------------------------------------------------------------------------

const HFLAG_EXTRA: u64 = 0x01;
const FHEXTRA_CRYPT: u64 = 0x01;
const CRYPT_PSWCHECK: u64 = 0x01;
/// log2 of the PBKDF2 iteration count. Real archives use 15; fixtures stay fast.
const KDF_LG2: u8 = 4;

/// The RAR5 KDF: one PBKDF2-HMAC-SHA256 chain whose running value after `2^lg2` rounds is
/// the AES key, after 16 more the MAC key, and after 16 more the password check value.
fn rar5_kdf(password: &str, salt: &[u8; 16], lg2: u8) -> ([u8; 32], [u8; 32]) {
    use hmac::{Hmac, Mac};
    type H = Hmac<sha2::Sha256>;
    let prf = |data: &[u8]| -> [u8; 32] {
        let Ok(mut m) = H::new_from_slice(password.as_bytes()) else {
            unreachable!("HMAC accepts any key length")
        };
        m.update(data);
        m.finalize().into_bytes().into()
    };
    let mut first = salt.to_vec();
    first.extend_from_slice(&[0, 0, 0, 1]);
    let mut u = prf(&first);
    let mut f = u;
    let mut values = [[0u8; 32]; 3];
    for (i, rounds) in [(1u32 << lg2) - 1, 16, 16].into_iter().enumerate() {
        for _ in 0..rounds {
            u = prf(&u);
            for (a, b) in f.iter_mut().zip(u) {
                *a ^= b;
            }
        }
        values[i] = f;
    }
    (values[0], values[2])
}

/// Write a single-volume RAR5 archive `name.rar` whose file data is encrypted with
/// `password` (AES-256, with password check value, plain CRC32 checksums). File names stay
/// readable.
pub fn write_encrypted(
    dir: &Path,
    name: &str,
    files: &[(&str, &[u8])],
    password: &str,
) -> io::Result<PathBuf> {
    use aes::cipher::{BlockEncryptMut, KeyIvInit, block_padding::NoPadding};
    use sha2::Digest;
    type Enc = cbc::Encryptor<aes::Aes256>;

    let mut out = SIGNATURE.to_vec();
    out.extend(main_header(None));
    for (i, (fname, data)) in files.iter().enumerate() {
        let salt: [u8; 16] = std::array::from_fn(|k| (k as u8).wrapping_mul(7) ^ i as u8);
        let iv: [u8; 16] = std::array::from_fn(|k| (k as u8).wrapping_mul(13) ^ 0x5a);
        let (key, check_value) = rar5_kdf(password, &salt, KDF_LG2);
        let mut check = [0u8; 8];
        for (k, b) in check_value.iter().enumerate() {
            check[k % 8] ^= b;
        }
        let mut packed = data.to_vec();
        packed.resize(data.len().div_ceil(16) * 16, 0);
        let len = packed.len();
        Enc::new(&key.into(), &iv.into())
            .encrypt_padded_mut::<NoPadding>(&mut packed, len)
            .map_err(|_| io::Error::other("AES padding"))?;

        let mut rec = Vec::new();
        put_vint(&mut rec, FHEXTRA_CRYPT);
        put_vint(&mut rec, 0); // encryption version: AES-256
        put_vint(&mut rec, CRYPT_PSWCHECK);
        rec.push(KDF_LG2);
        rec.extend_from_slice(&salt);
        rec.extend_from_slice(&iv);
        rec.extend_from_slice(&check);
        rec.extend_from_slice(&sha2::Sha256::digest(check)[..4]);
        let mut extra = Vec::new();
        put_vint(&mut extra, rec.len() as u64);
        extra.extend(rec);

        let mut body = Vec::new();
        put_vint(&mut body, HEAD_FILE);
        put_vint(&mut body, HFLAG_EXTRA | HFLAG_DATA);
        put_vint(&mut body, extra.len() as u64);
        put_vint(&mut body, packed.len() as u64);
        put_vint(&mut body, FILE_CRC32);
        put_vint(&mut body, data.len() as u64);
        put_vint(&mut body, 0o100_644);
        body.extend_from_slice(&crc32fast::hash(data).to_le_bytes());
        put_vint(&mut body, 0); // store
        put_vint(&mut body, 1); // unix
        put_vint(&mut body, fname.len() as u64);
        body.extend_from_slice(fname.as_bytes());
        body.extend(extra);
        out.extend(block(&body));
        out.extend(packed);
    }
    out.extend(end_header(false));
    let p = dir.join(format!("{name}.rar"));
    fs::write(&p, out)?;
    Ok(p)
}

const FHEXTRA_REDIR: u64 = 0x05;
const REDIR_FILECOPY: u64 = 5;

/// Write a single-volume stored RAR5 archive `name.rar` containing `files`, followed by
/// file-copy entries (`rar -oi`): each `(name, source)` stores no data and refers to the
/// earlier entry `source`.
pub fn write_with_copies(
    dir: &Path,
    name: &str,
    files: &[(&str, &[u8])],
    copies: &[(&str, &str)],
) -> io::Result<PathBuf> {
    let mut out = build_stored(files, &StoredOptions::default())?
        .pop()
        .ok_or_else(|| io::Error::other("no volume"))?;
    let end = end_header(false);
    out.truncate(out.len() - end.len());
    for (copy, source) in copies {
        let size = files
            .iter()
            .find(|(n, _)| n == source)
            .map_or(0, |(_, d)| d.len() as u64);
        let mut rec = Vec::new();
        put_vint(&mut rec, FHEXTRA_REDIR);
        put_vint(&mut rec, REDIR_FILECOPY);
        put_vint(&mut rec, 0); // flags
        put_vint(&mut rec, source.len() as u64);
        rec.extend_from_slice(source.as_bytes());
        let mut extra = Vec::new();
        put_vint(&mut extra, rec.len() as u64);
        extra.extend(rec);

        let mut body = Vec::new();
        put_vint(&mut body, HEAD_FILE);
        put_vint(&mut body, HFLAG_EXTRA);
        put_vint(&mut body, extra.len() as u64);
        put_vint(&mut body, 0); // file flags: no CRC (no data of its own)
        put_vint(&mut body, size);
        put_vint(&mut body, 0o100_644);
        put_vint(&mut body, 0); // store
        put_vint(&mut body, 1); // unix
        put_vint(&mut body, copy.len() as u64);
        body.extend_from_slice(copy.as_bytes());
        body.extend(extra);
        out.extend(block(&body));
    }
    out.extend(end);
    let p = dir.join(format!("{name}.rar"));
    fs::write(&p, out)?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::detect::{self, Magic};

    fn sample() -> Vec<(&'static str, Vec<u8>)> {
        vec![
            ("a.txt", b"hello rar".to_vec()),
            ("dir/b.bin", (0..5000u32).map(|i| (i % 251) as u8).collect()),
            ("empty", Vec::new()),
        ]
    }

    #[test]
    fn vint_encoding() {
        let enc = |v| {
            let mut o = Vec::new();
            put_vint(&mut o, v);
            o
        };
        assert_eq!(enc(0), [0]);
        assert_eq!(enc(127), [0x7f]);
        assert_eq!(enc(128), [0x80, 0x01]);
        assert_eq!(enc(300), [0xac, 0x02]);
    }

    #[test]
    fn block_crc_covers_size_and_body() {
        let b = block(&[1, 2, 3]);
        assert_eq!(b[4], 3);
        assert_eq!(&b[..4], &crc32fast::hash(&b[4..]).to_le_bytes());
    }

    #[test]
    fn single_volume_structure() {
        let s = sample();
        let files: Vec<(&str, &[u8])> = s.iter().map(|(n, d)| (*n, d.as_slice())).collect();
        let vols = build_stored(&files, &StoredOptions::default()).unwrap();
        assert_eq!(vols.len(), 1);
        assert_eq!(detect::sniff_bytes(&vols[0]), Some(Magic::Rar5));
        let info = detect::rar_volume_info_from_bytes(&vols[0]).unwrap();
        assert!(!info.is_volume);
        // file data is stored verbatim
        let hay = &vols[0];
        let needle = b"hello rar";
        assert!(hay.windows(needle.len()).any(|w| w == needle));
    }

    #[test]
    fn multi_volume_respects_limit_and_flags() {
        let s = sample();
        let files: Vec<(&str, &[u8])> = s.iter().map(|(n, d)| (*n, d.as_slice())).collect();
        let vols = build_stored(
            &files,
            &StoredOptions {
                volume_size: Some(700),
            },
        )
        .unwrap();
        assert!(vols.len() >= 7, "{}", vols.len());
        for (i, v) in vols.iter().enumerate() {
            assert!(v.len() <= 700, "volume {i} is {} bytes", v.len());
            let info = detect::rar_volume_info_from_bytes(v).unwrap();
            assert!(info.is_volume);
            assert_eq!(info.volume_number, Some(i as u32));
        }
        // All data survives the split.
        let total: usize = vols.iter().map(Vec::len).sum();
        assert!(total > 5000 + 9);
    }

    #[test]
    fn tiny_volume_size_is_an_error() {
        let files: [(&str, &[u8]); 1] = [("a", b"data")];
        assert!(
            build_stored(
                &files,
                &StoredOptions {
                    volume_size: Some(20)
                }
            )
            .is_err()
        );
    }

    /// Minimal reader: walk the blocks of every volume and reassemble the files, checking
    /// header CRCs and the CRC of each part / whole file.
    fn read_back(vols: &[Vec<u8>]) -> Vec<(String, Vec<u8>)> {
        fn vint(b: &[u8], p: &mut usize) -> u64 {
            let mut v = 0;
            let mut shift = 0;
            loop {
                let x = b[*p];
                *p += 1;
                v |= u64::from(x & 0x7f) << shift;
                if x & 0x80 == 0 {
                    return v;
                }
                shift += 7;
            }
        }
        let mut files: Vec<(String, Vec<u8>)> = Vec::new();
        for (vi, v) in vols.iter().enumerate() {
            assert_eq!(&v[..8], SIGNATURE);
            let mut p = 8;
            let mut saw_end = false;
            while p < v.len() {
                let crc = u32::from_le_bytes(v[p..p + 4].try_into().unwrap());
                let hstart = p + 4;
                let mut q = hstart;
                let size = vint(v, &mut q) as usize;
                let body_end = q + size;
                assert_eq!(crc, crc32fast::hash(&v[hstart..body_end]), "header crc");
                let htype = vint(v, &mut q);
                let hflags = vint(v, &mut q);
                let data_size = if hflags & HFLAG_DATA != 0 {
                    vint(v, &mut q) as usize
                } else {
                    0
                };
                match htype {
                    HEAD_MAIN => {
                        let af = vint(v, &mut q);
                        if af & ARC_VOLUME_NUMBER != 0 {
                            assert_eq!(vint(v, &mut q), vi as u64);
                        }
                    }
                    HEAD_FILE => {
                        let _ff = vint(v, &mut q);
                        let total = vint(v, &mut q) as usize;
                        let _attr = vint(v, &mut q);
                        let crc = u32::from_le_bytes(v[q..q + 4].try_into().unwrap());
                        q += 4;
                        let _ci = vint(v, &mut q);
                        let _os = vint(v, &mut q);
                        let nl = vint(v, &mut q) as usize;
                        let name = String::from_utf8(v[q..q + nl].to_vec()).unwrap();
                        let data = &v[body_end..body_end + data_size];
                        if hflags & HFLAG_SPLIT_BEFORE != 0 {
                            let last = files.last_mut().unwrap();
                            assert_eq!(last.0, name);
                            last.1.extend_from_slice(data);
                        } else {
                            files.push((name, data.to_vec()));
                        }
                        let cur = &files.last().unwrap().1;
                        if hflags & HFLAG_SPLIT_AFTER == 0 {
                            assert_eq!(cur.len(), total);
                            assert_eq!(crc, crc32fast::hash(cur), "whole-file crc");
                        } else {
                            assert_eq!(crc, crc32fast::hash(data), "part crc");
                        }
                    }
                    HEAD_END => {
                        saw_end = true;
                        let ef = vint(v, &mut q);
                        assert_eq!(ef & 1 != 0, vi + 1 < vols.len());
                    }
                    t => panic!("unexpected header type {t}"),
                }
                p = body_end + data_size;
            }
            assert!(saw_end);
        }
        files
    }

    #[test]
    fn volumes_reassemble_to_the_input() {
        let s = sample();
        let files: Vec<(&str, &[u8])> = s.iter().map(|(n, d)| (*n, d.as_slice())).collect();
        for limit in [None, Some(300), Some(700), Some(10_000)] {
            let vols = build_stored(&files, &StoredOptions { volume_size: limit }).unwrap();
            let back = read_back(&vols);
            assert_eq!(back.len(), 3, "{limit:?}");
            for ((n, d), (bn, bd)) in s.iter().zip(&back) {
                assert_eq!(n, bn);
                assert_eq!(d, bd, "{limit:?}");
            }
        }
    }

    #[test]
    fn names() {
        assert_eq!(volume_name("x", 0, 1), "x.rar");
        assert_eq!(volume_name("x", 0, 3), "x.part01.rar");
        assert_eq!(volume_name("x", 99, 120), "x.part100.rar");
    }
}
