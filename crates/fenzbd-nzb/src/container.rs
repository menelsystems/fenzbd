//! Container detection (gzip, bzip2, zip, plain) and extraction.

use std::io::{Cursor, Read};

use crate::error::Error;

/// Upper bound on decompressed data (a guard against decompression bombs).
pub const MAX_DECODED_SIZE: u64 = 256 * 1024 * 1024;

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn strip_suffix_ci<'a>(name: &'a str, suffixes: &[&str]) -> &'a str {
    let lower = name.to_ascii_lowercase();
    for s in suffixes {
        if lower.ends_with(s) && name.len() > s.len() {
            return &name[..name.len() - s.len()];
        }
    }
    name
}

fn read_limited(mut r: impl Read, kind: &'static str, budget: u64) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    r.by_ref()
        .take(budget + 1)
        .read_to_end(&mut out)
        .map_err(|e| Error::Decompress {
            kind,
            message: e.to_string(),
        })?;
    if out.len() as u64 > budget {
        return Err(Error::TooLarge {
            limit: MAX_DECODED_SIZE,
        });
    }
    Ok(out)
}

/// Unwrap a possibly compressed NZB payload, detected by magic bytes (the file name only
/// names the result, it never decides the format; a gzip stream called `x.nzb` still works).
///
/// * gzip (`1f 8b`) and bzip2 (`BZh`): one entry named after `filename_hint` without the
///   compression suffix.
/// * zip (`PK\x03\x04`): one entry per `*.nzb` member (directory part dropped); other
///   members are ignored. [`Error::NoNzbInArchive`] when there is none.
/// * anything else: returned as is under `filename_hint`.
///
/// RAR and 7z archives are not handled here; they belong to the archive crate.
pub fn decode_container(
    bytes: &[u8],
    filename_hint: Option<&str>,
) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let hint = basename(filename_hint.unwrap_or(""));
    if bytes.starts_with(&[0x1f, 0x8b]) {
        let data = read_limited(
            flate2::read::MultiGzDecoder::new(bytes),
            "gzip",
            MAX_DECODED_SIZE,
        )?;
        let name = strip_suffix_ci(hint, &[".gz"]);
        Ok(vec![(name.to_owned(), data)])
    } else if bytes.starts_with(b"BZh") {
        let data = read_limited(
            bzip2::read::MultiBzDecoder::new(bytes),
            "bzip2",
            MAX_DECODED_SIZE,
        )?;
        let name = strip_suffix_ci(hint, &[".bz2"]);
        Ok(vec![(name.to_owned(), data)])
    } else if bytes.starts_with(b"PK\x03\x04") {
        let zip_err = |e: zip::result::ZipError| Error::Decompress {
            kind: "zip",
            message: e.to_string(),
        };
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(zip_err)?;
        let mut out = Vec::new();
        let mut budget = MAX_DECODED_SIZE;
        let mut first_err = None;
        for i in 0..archive.len() {
            // A broken member is skipped like an unparsable NZB; only the size cap is fatal.
            let entry = match archive.by_index(i) {
                Ok(e) => e,
                Err(e) => {
                    tracing::warn!(index = i, error = %e, "skipping unreadable zip member");
                    first_err.get_or_insert(zip_err(e));
                    continue;
                }
            };
            if entry.is_dir() || !entry.name().to_ascii_lowercase().ends_with(".nzb") {
                continue;
            }
            let name = basename(entry.name()).to_owned();
            match read_limited(entry, "zip", budget) {
                Ok(data) => {
                    budget -= data.len() as u64;
                    out.push((name, data));
                }
                Err(e @ Error::TooLarge { .. }) => return Err(e),
                Err(e) => {
                    tracing::warn!(%name, error = %e, "skipping unreadable zip member");
                    first_err.get_or_insert(e);
                }
            }
        }
        if out.is_empty() {
            return Err(first_err.unwrap_or(Error::NoNzbInArchive));
        }
        Ok(out)
    } else {
        if bytes.len() as u64 > MAX_DECODED_SIZE {
            return Err(Error::TooLarge {
                limit: MAX_DECODED_SIZE,
            });
        }
        Ok(vec![(hint.to_owned(), bytes.to_vec())])
    }
}
