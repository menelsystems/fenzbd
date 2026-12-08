//! PAR 2.0 packet layouts: header, the core packet types, and their encoding.
//!
//! ```text
//! header (64 bytes)
//!   0  8  magic "PAR2\0PKT"
//!   8  8  u64le length of the whole packet (multiple of 4, >= 64)
//!  16 16  MD5 of bytes [32, length)
//!  32 16  recovery set id (MD5 of the main packet body)
//!  48 16  packet type
//! body (length - 64 bytes, multiple of 4)
//! ```

use md5::{Digest, Md5};
use std::fmt;

/// Packet magic.
pub(crate) const MAGIC: &[u8; 8] = b"PAR2\0PKT";
/// Size of the packet header.
pub(crate) const HEADER_LEN: u64 = 64;

pub(crate) const TYPE_MAIN: &[u8; 16] = b"PAR 2.0\0Main\0\0\0\0";
pub(crate) const TYPE_FILE_DESC: &[u8; 16] = b"PAR 2.0\0FileDesc";
pub(crate) const TYPE_IFSC: &[u8; 16] = b"PAR 2.0\0IFSC\0\0\0\0";
pub(crate) const TYPE_RECOVERY: &[u8; 16] = b"PAR 2.0\0RecvSlic";
pub(crate) const TYPE_CREATOR: &[u8; 16] = b"PAR 2.0\0Creator\0";
pub(crate) const TYPE_UNICODE_NAME: &[u8; 16] = b"PAR 2.0\0UniFileN";

/// Largest slice size accepted (as par2cmdline: 2^32 bytes).
pub const MAX_SLICE_SIZE: u64 = 1 << 32;

/// Number of bytes the first-16k hash covers.
pub const HASH16K_LEN: usize = 16 * 1024;

macro_rules! id_type {
    ($(#[$doc:meta])* $name:ident) => {
        $(#[$doc])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
        pub struct $name(pub [u8; 16]);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                for b in &self.0 {
                    write!(f, "{b:02x}")?;
                }
                Ok(())
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({self})", stringify!($name))
            }
        }
    };
}

id_type!(
    /// Recovery set id: the MD5 of the main packet body.
    SetId
);
id_type!(
    /// File id: MD5 of (16k hash, length, name) of a file description.
    FileId
);

/// An MD5 digest.
pub type Md5Hash = [u8; 16];

/// MD5 and CRC32 of one input slice (the final slice of a file zero-padded).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SliceChecksum {
    /// MD5 of the (padded) slice.
    pub md5: Md5Hash,
    /// CRC32 of the (padded) slice.
    pub crc32: u32,
}

/// A decoded packet body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Body {
    Main {
        slice_size: u64,
        recoverable: Vec<FileId>,
        non_recoverable: Vec<FileId>,
    },
    FileDesc {
        id: FileId,
        md5: Md5Hash,
        md5_16k: Md5Hash,
        length: u64,
        name: Vec<u8>,
    },
    UnicodeName {
        id: FileId,
        name: String,
    },
    Ifsc {
        id: FileId,
        checksums: Vec<SliceChecksum>,
    },
    /// Recovery slice; the data itself is located by the scanner, not copied.
    Recovery {
        exponent: u32,
    },
    Creator(Vec<u8>),
}

fn u64le(b: &[u8]) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[..8]);
    u64::from_le_bytes(a)
}

fn u32le(b: &[u8]) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&b[..4]);
    u32::from_le_bytes(a)
}

fn id16(b: &[u8]) -> [u8; 16] {
    let mut a = [0u8; 16];
    a.copy_from_slice(&b[..16]);
    a
}

fn strip_trailing_nuls(b: &[u8]) -> &[u8] {
    let end = b.iter().rposition(|&c| c != 0).map_or(0, |p| p + 1);
    &b[..end]
}

/// Decode a packet body by type. `None` for unknown types or malformed bodies.
/// For recovery packets only the first 4 bytes (the exponent) are needed.
pub(crate) fn parse_body(kind: &[u8; 16], body: &[u8]) -> Option<Body> {
    match kind {
        TYPE_MAIN => {
            if body.len() < 12 {
                return None;
            }
            let slice_size = u64le(&body[0..8]);
            let count = u32le(&body[8..12]) as usize;
            let ids = &body[12..];
            let (chunks, rest) = ids.as_chunks::<16>();
            if slice_size == 0
                || slice_size > MAX_SLICE_SIZE
                || !slice_size.is_multiple_of(4)
                || !rest.is_empty()
            {
                return None;
            }
            let all: Vec<FileId> = chunks.iter().map(|c| FileId(*c)).collect();
            if count > all.len() {
                return None;
            }
            let (rec, non) = all.split_at(count);
            Some(Body::Main {
                slice_size,
                recoverable: rec.to_vec(),
                non_recoverable: non.to_vec(),
            })
        }
        TYPE_FILE_DESC => {
            if body.len() < 56 {
                return None;
            }
            Some(Body::FileDesc {
                id: FileId(id16(&body[0..16])),
                md5: id16(&body[16..32]),
                md5_16k: id16(&body[32..48]),
                length: u64le(&body[48..56]),
                name: strip_trailing_nuls(&body[56..]).to_vec(),
            })
        }
        TYPE_UNICODE_NAME => {
            if body.len() < 16 {
                return None;
            }
            let units: Vec<u16> = body[16..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            let end = units.iter().rposition(|&u| u != 0).map_or(0, |p| p + 1);
            let name = String::from_utf16(&units[..end]).ok()?;
            Some(Body::UnicodeName {
                id: FileId(id16(&body[0..16])),
                name,
            })
        }
        TYPE_IFSC => {
            if body.len() < 16 {
                return None;
            }
            let (entries, rest) = body[16..].as_chunks::<20>();
            if !rest.is_empty() {
                return None;
            }
            let checksums = entries
                .iter()
                .map(|c| SliceChecksum {
                    md5: id16(&c[0..16]),
                    crc32: u32le(&c[16..20]),
                })
                .collect();
            Some(Body::Ifsc {
                id: FileId(id16(&body[0..16])),
                checksums,
            })
        }
        TYPE_RECOVERY => {
            if body.len() < 4 {
                return None;
            }
            Some(Body::Recovery {
                exponent: u32le(&body[0..4]),
            })
        }
        TYPE_CREATOR => Some(Body::Creator(strip_trailing_nuls(body).to_vec())),
        _ => None,
    }
}

/// Encode a complete packet (header + body padded to a multiple of 4).
pub(crate) fn encode(set_id: &SetId, kind: &[u8; 16], body: &[u8]) -> Vec<u8> {
    let padded = body.len().div_ceil(4) * 4;
    let length = HEADER_LEN as usize + padded;
    let mut out = Vec::with_capacity(length);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&(length as u64).to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);
    out.extend_from_slice(&set_id.0);
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out.resize(length, 0);
    let digest = Md5::digest(&out[32..]);
    out[16..32].copy_from_slice(&digest);
    out
}

/// Body of a main packet.
pub(crate) fn main_body(slice_size: u64, recoverable: &[FileId], non: &[FileId]) -> Vec<u8> {
    let mut b = Vec::with_capacity(12 + 16 * (recoverable.len() + non.len()));
    b.extend_from_slice(&slice_size.to_le_bytes());
    b.extend_from_slice(&(recoverable.len() as u32).to_le_bytes());
    for id in recoverable.iter().chain(non) {
        b.extend_from_slice(&id.0);
    }
    b
}

/// Body of a file description packet.
pub(crate) fn file_desc_body(
    id: &FileId,
    md5: &Md5Hash,
    md5_16k: &Md5Hash,
    length: u64,
    name: &[u8],
) -> Vec<u8> {
    let mut b = Vec::with_capacity(56 + name.len() + 3);
    b.extend_from_slice(&id.0);
    b.extend_from_slice(md5);
    b.extend_from_slice(md5_16k);
    b.extend_from_slice(&length.to_le_bytes());
    b.extend_from_slice(name);
    b
}

/// Body of an input file slice checksum packet.
pub(crate) fn ifsc_body(id: &FileId, checksums: &[SliceChecksum]) -> Vec<u8> {
    let mut b = Vec::with_capacity(16 + 20 * checksums.len());
    b.extend_from_slice(&id.0);
    for c in checksums {
        b.extend_from_slice(&c.md5);
        b.extend_from_slice(&c.crc32.to_le_bytes());
    }
    b
}

/// Body of a unicode filename packet.
pub(crate) fn unicode_name_body(id: &FileId, name: &str) -> Vec<u8> {
    let mut b = id.0.to_vec();
    for u in name.encode_utf16() {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

/// File id as defined by the spec: MD5 of 16k hash, length (u64le) and the
/// unpadded name bytes.
pub(crate) fn file_id(md5_16k: &Md5Hash, length: u64, name: &[u8]) -> FileId {
    let mut h = Md5::new();
    h.update(md5_16k);
    h.update(length.to_le_bytes());
    h.update(name);
    FileId(h.finalize().into())
}

/// Ordering par2cmdline uses for file ids in the main packet: the 16 bytes
/// compared as a little-endian 128-bit number (last byte most significant).
pub(crate) fn par2cmdline_id_order(a: &FileId, b: &FileId) -> std::cmp::Ordering {
    a.0.iter().rev().cmp(b.0.iter().rev())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_then_parse_roundtrip() {
        let set = SetId([7; 16]);
        let id = FileId([3; 16]);
        let body = file_desc_body(&id, &[1; 16], &[2; 16], 12345, b"name.bin");
        let pkt = encode(&set, TYPE_FILE_DESC, &body);
        assert_eq!(pkt.len() % 4, 0);
        assert_eq!(&pkt[0..8], MAGIC);
        assert_eq!(u64le(&pkt[8..16]) as usize, pkt.len());
        assert_eq!(&Md5::digest(&pkt[32..])[..], &pkt[16..32]);
        let parsed = parse_body(TYPE_FILE_DESC, &pkt[64..]).unwrap();
        assert_eq!(
            parsed,
            Body::FileDesc {
                id,
                md5: [1; 16],
                md5_16k: [2; 16],
                length: 12345,
                name: b"name.bin".to_vec()
            }
        );
    }

    #[test]
    fn malformed_bodies_are_rejected() {
        assert!(parse_body(TYPE_MAIN, &[0; 8]).is_none());
        // slice size not a multiple of 4
        let mut b = main_body(6, &[], &[]);
        assert!(parse_body(TYPE_MAIN, &b).is_none());
        // more recoverable files than ids
        b = main_body(4, &[], &[]);
        b[8] = 1;
        assert!(parse_body(TYPE_MAIN, &b).is_none());
        assert!(parse_body(TYPE_IFSC, &[0; 20]).is_none());
        assert!(parse_body(b"PAR 2.0\0Unknown!", &[0; 20]).is_none());
        // lone surrogate is not UTF-16
        let mut u = vec![0u8; 16];
        u.extend_from_slice(&[0x00, 0xD8]);
        assert!(parse_body(TYPE_UNICODE_NAME, &u).is_none());
    }

    #[test]
    fn id_order_is_little_endian() {
        let mut a = [0u8; 16];
        let mut b = [0u8; 16];
        a[0] = 0xFF;
        b[15] = 0x01;
        assert_eq!(
            par2cmdline_id_order(&FileId(a), &FileId(b)),
            std::cmp::Ordering::Less
        );
    }
}
