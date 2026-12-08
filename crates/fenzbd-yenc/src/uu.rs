//! Minimal UUencode decoding.

use crate::parse::{Lines, parse_uu_begin};
use crate::types::{Damage, Decoded, Dots, Encoding, Error, Header, Info};

/// Decode a UU body that may lack a `begin` line (continuation parts). Returns the
/// data in a fresh `Vec`.
pub fn decode_uu(body: &[u8], dots: Dots) -> Result<Decoded, Error> {
    let mut data = Vec::new();
    let info = decode_uu_into(body, dots, &mut data)?;
    Ok(Decoded { info, data })
}

/// Like [`decode_uu`] but appends to `out`. Use this for the second and later parts
/// of a UU post, which carry no `begin` line and so are not auto-detected by
/// [`crate::decode_into`]. An optional `begin` line is honoured (and sets the name);
/// decoding stops at an `end` line.
pub fn decode_uu_into(body: &[u8], dots: Dots, out: &mut Vec<u8>) -> Result<Info, Error> {
    let mut lines = Lines::new(body, dots);
    let mut name = None;
    // Peek past blank lines for an optional begin line.
    let mut peek = lines.clone();
    while let Some(l) = peek.next() {
        if l.trim_ascii().is_empty() {
            lines = peek.clone();
            continue;
        }
        if let Some(n) = parse_uu_begin(l) {
            name = Some(n);
            lines = peek;
        }
        break;
    }
    decode_lines(name, lines, out)
}

pub(crate) fn decode_lines(
    name: Option<String>,
    lines: Lines<'_>,
    out: &mut Vec<u8>,
) -> Result<Info, Error> {
    let start = out.len();
    let mut damage = Vec::new();
    for line in lines {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        if line.is_empty() {
            continue;
        }
        if line == b"end" {
            break;
        }
        if !decode_line(line, out) && !damage.contains(&Damage::BadUuLine) {
            damage.push(Damage::BadUuLine);
        }
    }
    let data = &out[start..];
    if data.is_empty() {
        return Err(Error::NoData(Encoding::Uu));
    }
    Ok(Info {
        encoding: Encoding::Uu,
        header: Header {
            name: name.unwrap_or_default(),
            ..Header::default()
        },
        part: None,
        trailer: None,
        crc32: crc32fast::hash(data),
        decoded_len: data.len(),
        damage,
    })
}

/// Decode one UU line; false (and nothing appended) if it is malformed.
fn decode_line(line: &[u8], out: &mut Vec<u8>) -> bool {
    let val = |c: u8| -> Option<u8> { (32..=96).contains(&c).then(|| (c - 32) & 63) };
    let Some(n) = val(line[0]).map(usize::from) else {
        return false;
    };
    let body = &line[1..];
    if body.iter().any(|&c| val(c).is_none()) {
        return false;
    }
    let mut produced = 0;
    for chunk in body.chunks(4) {
        if produced >= n {
            break;
        }
        // Missing trailing chars (stripped spaces) count as zero.
        let c = |i: usize| chunk.get(i).map_or(0, |&b| (b - 32) & 63);
        let bytes = [
            (c(0) << 2) | (c(1) >> 4),
            (c(1) << 4) | (c(2) >> 2),
            (c(2) << 6) | c(3),
        ];
        let take = (n - produced).min(3);
        out.extend_from_slice(&bytes[..take]);
        produced += take;
    }
    // A line claiming n bytes but carrying far fewer is damaged.
    produced == n
}
