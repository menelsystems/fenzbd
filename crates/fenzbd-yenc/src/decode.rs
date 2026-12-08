//! yEnc decoding.

use crate::parse::{Lines, parse_uu_begin, parse_ybegin, parse_yend, parse_ypart, tag_rest};
use crate::types::{Damage, Decoded, Dots, Encoding, Error, Info, Verification};
use crate::uu;

/// Decode an article body, returning the data in a fresh `Vec`.
///
/// Auto-detects yEnc or UU. See the crate docs for the input contract.
pub fn decode(body: &[u8], dots: Dots) -> Result<Decoded, Error> {
    let mut data = Vec::new();
    let info = decode_into(body, dots, &mut data)?;
    Ok(Decoded { info, data })
}

/// Decode an article body, **appending** the data to `out` (clear it first to
/// reuse a buffer). [`Info::crc32`] covers only the appended bytes. On error `out`
/// is left unchanged.
pub fn decode_into(body: &[u8], dots: Dots, out: &mut Vec<u8>) -> Result<Info, Error> {
    let mut lines = Lines::new(body, dots);
    while let Some(line) = lines.next() {
        if let Some(rest) = tag_rest(line, b"=ybegin") {
            return decode_yenc(rest, lines, out);
        }
        if let Some(name) = parse_uu_begin(line) {
            return uu::decode_lines(Some(name), lines, out);
        }
    }
    Err(Error::NoHeader)
}

fn decode_yenc(begin_rest: &[u8], mut lines: Lines<'_>, out: &mut Vec<u8>) -> Result<Info, Error> {
    let start = out.len();
    let header = parse_ybegin(begin_rest);
    let mut damage = Vec::new();

    let mut part = None;
    let mut part_line_seen = false;
    let mut first_data: Option<&[u8]> = None;
    if let Some(line) = lines.next() {
        if let Some(rest) = tag_rest(line, b"=ypart") {
            part_line_seen = true;
            part = parse_ypart(rest);
        } else {
            first_data = Some(line);
        }
    }
    if header.part.is_some() && !part_line_seen {
        damage.push(Damage::MissingPartLine);
    }

    out.reserve(lines.remaining());
    let mut trailer = None;
    // True when the previous line ended in an `=` whose escaped byte starts this line.
    let mut pending = false;
    for line in first_data.into_iter().chain(&mut lines) {
        if !pending && line.starts_with(b"=y") {
            if let Some(rest) = tag_rest(line, b"=yend") {
                trailer = Some(parse_yend(rest));
                break;
            }
            if tag_rest(line, b"=ybegin").is_some() || tag_rest(line, b"=ypart").is_some() {
                continue; // stray control line
            }
            // Any other `=y...` line is ordinary data.
        }
        decode_line(line, out, &mut pending);
    }

    let data = &out[start..];
    let decoded_len = data.len();
    if decoded_len == 0 {
        return Err(Error::NoData(Encoding::Yenc));
    }
    let actual = decoded_len as u64;
    let crc32 = crc32fast::hash(data);

    if trailer.is_none() {
        damage.push(Damage::TruncatedBeforeYend);
    }
    let mut size_checks: Vec<u64> = Vec::new();
    if part_line_seen {
        match part {
            Some(r) if !r.is_empty() => size_checks.push(r.len()),
            _ => damage.push(Damage::BadPartRange),
        }
    } else if header.part.is_none() {
        size_checks.extend(header.size);
    }
    if let Some(s) = trailer.and_then(|t| t.size) {
        size_checks.push(s);
    }
    for expected in size_checks {
        let d = Damage::SizeMismatch { expected, actual };
        if expected != actual && !damage.contains(&d) {
            damage.push(d);
        }
    }

    let mut info = Info {
        encoding: Encoding::Yenc,
        header,
        part,
        trailer,
        crc32,
        decoded_len,
        damage,
    };
    if let Verification::Mismatch { expected, actual } = info.verification() {
        info.damage.push(Damage::CrcMismatch { expected, actual });
    }
    Ok(info)
}

/// Decode one yEnc data line (no `\n`). Stray `\r` bytes are dropped. An `=` at the
/// end of the line sets `pending`, so the first byte of the next line is taken as
/// the escaped byte (sabyenc behaviour).
fn decode_line(line: &[u8], out: &mut Vec<u8>, pending: &mut bool) {
    let mut rest = line;
    if *pending {
        let skip = rest.iter().take_while(|&&c| c == b'\r').count();
        rest = &rest[skip..];
        let Some((&c, tail)) = rest.split_first() else {
            return;
        };
        out.push(c.wrapping_sub(106));
        *pending = false;
        rest = tail;
    }
    loop {
        let Some(i) = memchr::memchr2(b'=', b'\r', rest) else {
            out.extend(rest.iter().map(|&b| b.wrapping_sub(42)));
            return;
        };
        out.extend(rest[..i].iter().map(|&b| b.wrapping_sub(42)));
        if rest[i] == b'\r' {
            rest = &rest[i + 1..];
            continue;
        }
        let tail = &rest[i + 1..];
        let skip = tail.iter().take_while(|&&c| c == b'\r').count();
        match tail.get(skip) {
            Some(&c) => {
                out.push(c.wrapping_sub(106)); // 64 (escape) + 42 (offset)
                rest = &tail[skip + 1..];
            }
            None => {
                *pending = true;
                return;
            }
        }
    }
}
