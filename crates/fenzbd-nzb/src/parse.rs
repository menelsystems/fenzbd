//! Streaming NZB parser.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use encoding_rs::{Encoding, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1252};
use md5::{Digest, Md5};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use crate::error::Error;
use crate::model::{MessageId, Meta, Nzb, NzbFile, ParseReport, Segment};

/// Segments of this size (8 MiB) or more are treated as corrupt, like sabnzbd does.
const MAX_SEGMENT_BYTES: i64 = 1 << 23;

/// Convert the raw document to UTF-8: honours a BOM, then the `encoding=` of the XML
/// declaration (latin-1, windows-1252, ...), and falls back to windows-1252 for
/// undeclared bytes that are not valid UTF-8.
pub(crate) fn decode_document(bytes: &[u8]) -> Cow<'_, str> {
    if let Some((enc, len)) = Encoding::for_bom(bytes) {
        return enc.decode_without_bom_handling(&bytes[len..]).0;
    }
    if let Some(enc) = declared_encoding(bytes)
        && enc != UTF_8
    {
        return enc.decode_without_bom_handling(bytes).0;
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => Cow::Borrowed(s),
        Err(_) => WINDOWS_1252.decode_without_bom_handling(bytes).0,
    }
}

fn declared_encoding(bytes: &[u8]) -> Option<&'static Encoding> {
    let head = &bytes[..bytes.len().min(256)];
    let text = String::from_utf8_lossy(head);
    let decl_end = text.find("?>")?;
    let decl = &text[..decl_end];
    if !decl.trim_start().starts_with("<?xml") {
        return None;
    }
    let after = &decl[decl.find("encoding")? + "encoding".len()..];
    let after = after.trim_start().strip_prefix('=')?.trim_start();
    let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let rest = &after[1..];
    let label = &rest[..rest.find(quote)?];
    let enc = Encoding::for_label(label.trim().as_bytes())?;
    // Without a BOM an ASCII-looking declaration cannot truthfully announce UTF-16.
    (enc != UTF_16LE && enc != UTF_16BE).then_some(enc)
}

fn resolve_ref(name: &str, out: &mut String) {
    let ch = match name {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => name.strip_prefix('#').and_then(|n| {
            let code = match n.strip_prefix(['x', 'X']) {
                Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                None => n.parse().ok()?,
            };
            char::from_u32(code)
        }),
    };
    match ch {
        Some(c) => out.push(c),
        // Unknown entity (e.g. `&nbsp;` in sloppy NZBs): keep it verbatim.
        None => {
            out.push('&');
            out.push_str(name);
            out.push(';');
        }
    }
}

/// Lenient attribute unescape: unknown entities are kept as written.
fn unescape(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_owned();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp + 1..];
        match tail.find(';') {
            Some(semi) if semi <= 12 && !tail[..semi].contains(['&', ' ']) => {
                resolve_ref(&tail[..semi], &mut out);
                rest = &tail[semi + 1..];
            }
            _ => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

#[derive(Default)]
struct FileBuilder {
    poster: String,
    date: i64,
    subject: String,
    groups: Vec<String>,
    segments: BTreeMap<u32, Segment>,
}

struct SegmentAttrs {
    number: Option<u32>,
    bytes: Option<i64>,
}

enum Ctx {
    None,
    Meta(String),
    Group,
    Segment(SegmentAttrs),
}

struct Parser {
    default_date: i64,
    nzb: Nzb,
    md5: Md5,
    file: Option<FileBuilder>,
    ctx: Ctx,
    text: String,
}

fn attr_map(e: &BytesStart<'_>) -> Result<Vec<(String, String)>, quick_xml::Error> {
    let mut out = Vec::new();
    for a in e.attributes() {
        let a = a.map_err(quick_xml::Error::from)?;
        let key = String::from_utf8_lossy(a.key.local_name().as_ref()).to_ascii_lowercase();
        let value = unescape(&String::from_utf8_lossy(&a.value));
        out.push((key, value));
    }
    Ok(out)
}

fn attr<'a>(attrs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
}

impl Parser {
    fn start(&mut self, name: &str, attrs: &[(String, String)]) {
        match name {
            "meta" => {
                self.ctx = match attr(attrs, "type") {
                    Some(t) if !t.is_empty() => Ctx::Meta(t.to_owned()),
                    _ => Ctx::None,
                };
            }
            "file" => {
                self.file = Some(FileBuilder {
                    poster: attr(attrs, "poster").unwrap_or_default().to_owned(),
                    date: attr(attrs, "date")
                        .and_then(|d| d.trim().parse().ok())
                        .unwrap_or(self.default_date),
                    subject: attr(attrs, "subject").unwrap_or_default().to_owned(),
                    ..FileBuilder::default()
                });
            }
            "group" if self.file.is_some() => self.ctx = Ctx::Group,
            "segment" if self.file.is_some() => {
                self.ctx = Ctx::Segment(SegmentAttrs {
                    number: attr(attrs, "number").and_then(|n| n.trim().parse().ok()),
                    bytes: attr(attrs, "bytes").and_then(|n| n.trim().parse().ok()),
                });
            }
            _ => return,
        }
        self.text.clear();
    }

    fn end(&mut self, name: &str) {
        match name {
            "meta" | "group" | "segment" => {
                let ctx = std::mem::replace(&mut self.ctx, Ctx::None);
                let text = std::mem::take(&mut self.text);
                match ctx {
                    Ctx::Meta(kind) => self.add_meta(&kind, text),
                    Ctx::Group => {
                        let g = text.trim();
                        if let Some(f) = &mut self.file
                            && !g.is_empty()
                            && !f.groups.iter().any(|x| x == g)
                        {
                            f.groups.push(g.to_owned());
                        }
                    }
                    Ctx::Segment(a) => self.add_segment(&a, &text),
                    Ctx::None => {}
                }
            }
            "file" => {
                if let Some(f) = self.file.take() {
                    if f.segments.is_empty() {
                        tracing::info!(subject = %f.subject, "no valid articles in NZB file, skipping");
                        self.nzb.report.empty_files += 1;
                    } else {
                        let file = NzbFile::new(
                            f.poster,
                            f.date,
                            f.subject,
                            f.groups,
                            f.segments.into_values().collect(),
                        );
                        if self.nzb.files.iter().any(|o| same_file(o, &file)) {
                            tracing::info!(subject = %file.subject, "file occurs twice in NZB, skipping");
                            self.nzb.report.duplicate_files += 1;
                        } else {
                            self.nzb.files.push(file);
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn add_meta(&mut self, kind: &str, value: String) {
        if value.is_empty() {
            return;
        }
        let m: &mut Meta = &mut self.nzb.meta;
        match kind.to_ascii_lowercase().as_str() {
            "title" => {
                m.title.get_or_insert(value);
            }
            "category" => {
                m.category.get_or_insert(value);
            }
            "password" => m.passwords.push(value),
            "tag" => m.tags.push(value),
            _ => m.other.push((kind.to_owned(), value)),
        }
    }

    fn add_segment(&mut self, a: &SegmentAttrs, text: &str) {
        let report: &mut ParseReport = &mut self.nzb.report;
        // sabnzbd hashes the raw text of every segment whose attributes parse, before the
        // duplicate and size checks.
        if a.number.is_some() && a.bytes.is_some() && !text.is_empty() {
            self.md5.update(text.as_bytes());
        }
        let Some(file) = &mut self.file else { return };
        let (Some(number), Some(bytes), Some(id)) = (a.number, a.bytes, MessageId::new(text))
        else {
            report.bad_segments += 1;
            return;
        };
        if let Some(existing) = file.segments.get(&number) {
            if existing.message_id == id {
                report.duplicate_segments += 1;
            } else {
                report.conflicting_segments += 1;
            }
            return;
        }
        if bytes <= 0 || bytes >= MAX_SEGMENT_BYTES {
            tracing::info!(%id, bytes, "skipping article with strange size");
            report.bad_segments += 1;
            return;
        }
        file.segments.insert(
            number,
            Segment {
                number,
                bytes: bytes.unsigned_abs(),
                message_id: id,
            },
        );
    }
}

/// sabnzbd's `NzbFile.__eq__`: same size or segment count, and the same first article.
fn same_file(a: &NzbFile, b: &NzbFile) -> bool {
    let first = |f: &NzbFile| f.segments.first().map(|s| s.message_id.clone());
    (a.total_bytes() == b.total_bytes() || a.segments.len() == b.segments.len())
        && first(a) == first(b)
}

fn xml_err(reader: &Reader<&[u8]>, e: impl std::fmt::Display) -> Error {
    Error::Xml {
        position: reader.buffer_position(),
        message: e.to_string(),
    }
}

/// Parse an already-plain NZB document.
pub(crate) fn parse_plain(bytes: &[u8], default_date: i64) -> Result<Nzb, Error> {
    let doc = decode_document(bytes);
    let mut reader = Reader::from_str(&doc);
    let mut p = Parser {
        default_date,
        nzb: Nzb::default(),
        md5: Md5::new(),
        file: None,
        ctx: Ctx::None,
        text: String::new(),
    };
    let mut depth = 0usize;
    let mut saw_root = false;
    loop {
        let event = reader.read_event().map_err(|e| xml_err(&reader, e))?;
        match event {
            Event::Start(e) => {
                depth += 1;
                saw_root = true;
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                let attrs = attr_map(&e).map_err(|err| xml_err(&reader, err))?;
                p.start(&name, &attrs);
            }
            Event::Empty(e) => {
                saw_root = true;
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                let attrs = attr_map(&e).map_err(|err| xml_err(&reader, err))?;
                p.start(&name, &attrs);
                p.end(&name);
            }
            Event::End(e) => {
                depth = depth.saturating_sub(1);
                let name = String::from_utf8_lossy(e.local_name().as_ref()).to_ascii_lowercase();
                p.end(&name);
            }
            Event::Text(t) if !matches!(p.ctx, Ctx::None) => {
                p.text.push_str(&String::from_utf8_lossy(&t));
            }
            Event::CData(t) if !matches!(p.ctx, Ctx::None) => {
                p.text.push_str(&String::from_utf8_lossy(&t));
            }
            Event::GeneralRef(r) if !matches!(p.ctx, Ctx::None) => {
                resolve_ref(&String::from_utf8_lossy(&r), &mut p.text);
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !saw_root {
        return Err(Error::Xml {
            position: 0,
            message: "document has no root element".into(),
        });
    }
    if depth != 0 {
        return Err(xml_err(&reader, "unexpected end of document"));
    }
    if p.nzb.files.is_empty() {
        return Err(Error::NoFiles);
    }
    p.nzb.md5sum = crate::model::hex(&p.md5.finalize());
    Ok(p.nzb)
}

pub(crate) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0)
}
