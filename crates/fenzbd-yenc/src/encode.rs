//! yEnc and UU encoding, plus NNTP dot-stuffing (for fixtures and the mock server).

use std::fmt::Write as _;

/// Position of an article within a multipart file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PartSpec {
    /// 1-based part number.
    pub part_no: u32,
    /// Total number of parts.
    pub total: u32,
    /// Zero-based offset of this part's data in the file.
    pub begin_offset: u64,
    /// Total file size.
    pub file_size: u64,
}

/// Options for [`encode_part`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodeOptions {
    /// File name for `=ybegin`.
    pub name: String,
    /// Encoded line length (default 128).
    pub line_length: usize,
    /// `None` for a single-part article.
    pub part: Option<PartSpec>,
    /// Whole-file CRC to emit as `crc32=` on multipart articles (single-part
    /// articles always emit it).
    pub file_crc32: Option<u32>,
}

impl EncodeOptions {
    /// Single-part defaults: line length 128.
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            line_length: 128,
            part: None,
            file_crc32: None,
        }
    }

    /// Mark as part `part_no` of `total`, at `begin_offset` of a `file_size` file.
    #[must_use]
    pub fn part(mut self, part_no: u32, total: u32, begin_offset: u64, file_size: u64) -> Self {
        self.part = Some(PartSpec {
            part_no,
            total,
            begin_offset,
            file_size,
        });
        self
    }

    /// Set the line length.
    #[must_use]
    pub fn line_length(mut self, n: usize) -> Self {
        self.line_length = n;
        self
    }
}

/// Encode `data` as a complete yEnc article body (CRLF line endings, `=ybegin`,
/// optional `=ypart`, `=yend` with `pcrc32`/`crc32`). Not dot-stuffed; see
/// [`dot_stuff`].
///
/// Empty `data` is encoded with no data lines and, for multipart, an `=ypart` range
/// of `end = begin - 1` (a zero-length range). The decoder reports such an article
/// as [`crate::Error::NoData`]; do not post empty parts.
pub fn encode_part(data: &[u8], opts: &EncodeOptions) -> Vec<u8> {
    let line = opts.line_length.max(2);
    let crc = crc32fast::hash(data);
    let mut head = String::from("=ybegin ");
    let size = opts.part.map_or(data.len() as u64, |p| p.file_size);
    if let Some(p) = opts.part {
        let _ = write!(head, "part={} total={} ", p.part_no, p.total);
    }
    let _ = write!(head, "line={line} size={size} name={}\r\n", opts.name);
    if let Some(p) = opts.part {
        let _ = write!(
            head,
            "=ypart begin={} end={}\r\n",
            p.begin_offset + 1,
            p.begin_offset + data.len() as u64
        );
    }
    let mut out = Vec::with_capacity(head.len() + data.len() + data.len() / line * 2 + 128);
    out.extend_from_slice(head.as_bytes());
    encode_data(data, line, &mut out);
    let mut tail = format!("=yend size={}", data.len());
    if let Some(p) = opts.part {
        let _ = write!(tail, " part={}", p.part_no);
    }
    let _ = write!(tail, " pcrc32={crc:08x}");
    match (opts.part, opts.file_crc32) {
        (None, _) => {
            let _ = write!(tail, " crc32={crc:08x}");
        }
        (Some(_), Some(c)) => {
            let _ = write!(tail, " crc32={c:08x}");
        }
        (Some(_), None) => {}
    }
    tail.push_str("\r\n");
    out.extend_from_slice(tail.as_bytes());
    out
}

fn encode_data(data: &[u8], line: usize, out: &mut Vec<u8>) {
    let mut col = 0;
    let last_idx = data.len().wrapping_sub(1);
    for (i, &b) in data.iter().enumerate() {
        let e = b.wrapping_add(42);
        let last = i == last_idx;
        let escape = matches!(e, 0 | 10 | 13 | b'=')
            || (matches!(e, b' ' | b'\t') && (col == 0 || col + 1 >= line || last))
            || (e == b'.' && col == 0);
        if escape {
            out.push(b'=');
            out.push(e.wrapping_add(64));
            col += 2;
        } else {
            out.push(e);
            col += 1;
        }
        if col >= line && !last {
            out.extend_from_slice(b"\r\n");
            col = 0;
        }
    }
    if col > 0 {
        out.extend_from_slice(b"\r\n");
    }
}

/// NNTP dot-stuff `body`: every line starting with `.` gets an extra leading `.`.
/// The terminating `".\r\n"` is *not* appended.
pub fn dot_stuff(body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(body.len() + 16);
    let mut at_start = true;
    for chunk in body.split_inclusive(|&c| c == b'\n') {
        if at_start && chunk.starts_with(b".") {
            out.push(b'.');
        }
        out.extend_from_slice(chunk);
        at_start = chunk.ends_with(b"\n");
    }
    out
}

/// UUencode `data` as a complete single-part body (`begin 644 name` ... `end`),
/// 45 bytes per line, CRLF endings. Not dot-stuffed (a line can start with `..`);
/// use [`dot_stuff`] before decoding with `Dots::Stuffed`.
pub fn encode_uu(data: &[u8], name: &str) -> Vec<u8> {
    let enc = |v: u8| if v == 0 { b'`' } else { v + 32 };
    let mut out = format!("begin 644 {name}\r\n").into_bytes();
    for chunk in data.chunks(45) {
        out.push(enc(chunk.len() as u8));
        for g in chunk.chunks(3) {
            let b = [g[0], *g.get(1).unwrap_or(&0), *g.get(2).unwrap_or(&0)];
            out.push(enc(b[0] >> 2));
            out.push(enc(((b[0] & 3) << 4) | (b[1] >> 4)));
            out.push(enc(((b[1] & 15) << 2) | (b[2] >> 6)));
            out.push(enc(b[2] & 63));
        }
        out.extend_from_slice(b"\r\n");
    }
    out.extend_from_slice(b"`\r\nend\r\n");
    out
}
