//! Line iteration and header/trailer parsing.

use crate::types::{Dots, Header, PartRange, Trailer};

/// Iterates over lines (split on `\n`, trailing `\r` kept), applying unstuffing.
#[derive(Clone)]
pub(crate) struct Lines<'a> {
    body: &'a [u8],
    pos: usize,
    dots: Dots,
}

impl<'a> Lines<'a> {
    pub(crate) fn new(body: &'a [u8], dots: Dots) -> Self {
        Self { body, pos: 0, dots }
    }

    pub(crate) fn remaining(&self) -> usize {
        self.body.len().saturating_sub(self.pos)
    }
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        if self.pos >= self.body.len() {
            return None;
        }
        let rest = &self.body[self.pos..];
        let (line, adv) = match memchr::memchr(b'\n', rest) {
            Some(i) => (&rest[..i], i + 1),
            None => (rest, rest.len()),
        };
        self.pos += adv;
        if self.dots == Dots::Stuffed && line.starts_with(b"..") {
            Some(&line[1..])
        } else {
            Some(line)
        }
    }
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let [first, rest @ ..] = s {
        if first.is_ascii_whitespace() || *first == 0 {
            s = rest;
        } else {
            break;
        }
    }
    while let [rest @ .., last] = s {
        if last.is_ascii_whitespace() || *last == 0 {
            s = rest;
        } else {
            break;
        }
    }
    s
}

/// Decode a file name: UTF-8 if valid, else Latin-1.
pub(crate) fn name_from_bytes(b: &[u8]) -> String {
    match std::str::from_utf8(b) {
        Ok(s) => s.to_owned(),
        Err(_) => b.iter().map(|&c| char::from(c)).collect(),
    }
}

/// If `line` is the `tag` line (`tag` followed by end or whitespace), return the rest.
pub(crate) fn tag_rest<'a>(line: &'a [u8], tag: &[u8]) -> Option<&'a [u8]> {
    let rest = line.strip_prefix(tag)?;
    match rest.first() {
        None => Some(rest),
        Some(c) if c.is_ascii_whitespace() => Some(rest),
        _ => None,
    }
}

fn num(v: &[u8]) -> Option<u64> {
    std::str::from_utf8(trim(v)).ok()?.parse().ok()
}

fn num32(v: &[u8]) -> Option<u32> {
    num(v).and_then(|n| u32::try_from(n).ok())
}

fn hex(v: &[u8]) -> Option<u32> {
    let s = std::str::from_utf8(trim(v)).ok()?;
    u32::try_from(u64::from_str_radix(s, 16).ok()?).ok()
}

fn params(rest: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    rest.split(|c| c.is_ascii_whitespace())
        .filter(|t| !t.is_empty())
        .filter_map(|t| {
            let i = t.iter().position(|&c| c == b'=')?;
            Some((&t[..i], &t[i + 1..]))
        })
}

fn is(key: &[u8], k: &str) -> bool {
    key.eq_ignore_ascii_case(k.as_bytes())
}

/// Parse the part after `=ybegin`. `name=` consumes the rest of the line.
pub(crate) fn parse_ybegin(rest: &[u8]) -> Header {
    // Find "name=" at the start of a token; everything after it is the name.
    let name_at = (0..rest.len()).find(|&i| {
        (i == 0 || rest[i - 1].is_ascii_whitespace())
            && rest.len() >= i + 5
            && rest[i..i + 5].eq_ignore_ascii_case(b"name=")
    });
    let (before, name) = match name_at {
        Some(i) => (&rest[..i], name_from_bytes(trim(&rest[i + 5..]))),
        None => (rest, String::new()),
    };
    let mut h = Header {
        name,
        ..Header::default()
    };
    for (k, v) in params(before) {
        if is(k, "size") {
            h.size = num(v);
        } else if is(k, "line") {
            h.line = num32(v);
        } else if is(k, "part") {
            h.part = num32(v);
        } else if is(k, "total") {
            h.total = num32(v);
        }
    }
    h
}

/// Parse the part after `=ypart`.
pub(crate) fn parse_ypart(rest: &[u8]) -> Option<PartRange> {
    let (mut begin, mut end) = (None, None);
    for (k, v) in params(rest) {
        if is(k, "begin") {
            begin = num(v);
        } else if is(k, "end") {
            end = num(v);
        }
    }
    Some(PartRange {
        begin: begin?,
        end: end?,
    })
}

/// Parse the part after `=yend`.
pub(crate) fn parse_yend(rest: &[u8]) -> Trailer {
    let mut t = Trailer::default();
    for (k, v) in params(rest) {
        if is(k, "size") {
            t.size = num(v);
        } else if is(k, "part") {
            t.part = num32(v);
        } else if is(k, "pcrc32") {
            t.pcrc32 = hex(v);
        } else if is(k, "crc32") {
            t.crc32 = hex(v);
        }
    }
    t
}

/// Parse a UU `begin <octal mode> <name>` line; returns the name.
pub(crate) fn parse_uu_begin(line: &[u8]) -> Option<String> {
    if line.len() < 6 || !line[..5].eq_ignore_ascii_case(b"begin") || line[5] != b' ' {
        return None;
    }
    let rest = trim(&line[6..]);
    let i = rest.iter().position(|c| c.is_ascii_whitespace())?;
    let (mode, name) = (&rest[..i], trim(&rest[i..]));
    if mode.is_empty() || !mode.iter().all(|c| (b'0'..=b'7').contains(c)) || name.is_empty() {
        return None;
    }
    Some(name_from_bytes(name))
}
