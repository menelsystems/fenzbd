//! Line-oriented parser reproducing configobj's grammar.
//!
//! Deliberate leniency (superset of configobj, since the original text is kept
//! verbatim anyway): empty list items (`a,,b`) and malformed quoting fall back to
//! unquoted text instead of failing the whole file.

use super::{Document, Entry, Section, Value};
use crate::error::{Error, Result};

fn syntax(line: usize, msg: &str) -> Error {
    Error::Syntax {
        line,
        msg: msg.to_owned(),
    }
}

pub(super) fn parse_document(text: &str) -> Result<Document> {
    let mut doc = Document::default();
    let text = match text.strip_prefix('\u{feff}') {
        Some(t) => {
            doc.bom = true;
            t
        }
        None => text,
    };
    doc.crlf = text
        .find('\n')
        .is_some_and(|i| i > 0 && text.as_bytes()[i - 1] == b'\r');
    doc.final_newline = text.ends_with('\n');
    // `raw_lines` keep their own '\r' so mixed line endings round-trip exactly;
    // `lines` are what the grammar sees.
    let mut raw_lines: Vec<&str> = text.split('\n').collect();
    if doc.final_newline || text.is_empty() {
        raw_lines.pop();
    }
    let lines: Vec<&str> = raw_lines
        .iter()
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    if text.is_empty() {
        doc.final_newline = true;
    }

    // stack[0] is the root; stack.len() - 1 is the current depth.
    let mut root0 = Section::new("", 0);
    root0.cr = doc.crlf;
    let mut stack: Vec<Section> = vec![root0];
    let mut comments: Vec<String> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let sline = line.trim();
        if sline.is_empty() || sline.starts_with('#') {
            comments.push(raw_lines[i].to_owned());
            i += 1;
            continue;
        }
        let indent: String = line.chars().take_while(|c| c.is_whitespace()).collect();
        let rest = &line[indent.len()..];
        if let Some(h) = parse_header(rest) {
            let (depth, name, comment) = h.map_err(|m| syntax(i + 1, m))?;
            if depth > stack.len() {
                return Err(syntax(i + 1, "section too nested"));
            }
            while stack.len() > depth {
                let done = stack.pop().ok_or_else(|| syntax(i + 1, "internal"))?;
                if let Some(parent) = stack.last_mut() {
                    parent.sections.push(done);
                }
            }
            let Some(parent) = stack.last() else {
                return Err(syntax(i + 1, "internal"));
            };
            if parent.sections.iter().any(|s| s.name == name) {
                return Err(syntax(i + 1, "duplicate section name"));
            }
            let mut sec = Section::new(&name, depth);
            sec.before = std::mem::take(&mut comments);
            sec.indent = indent;
            sec.comment = comment;
            sec.raw = raw_lines[i].to_owned();
            sec.cr = doc.crlf;
            stack.push(sec);
            i += 1;
            continue;
        }
        // key = value
        let (key, value_text) = split_keyword(rest).ok_or_else(|| syntax(i + 1, "invalid line"))?;
        let start_line = i;
        let (value, comment) = if value_text.starts_with("\"\"\"") || value_text.starts_with("'''")
        {
            let (v, c, last) =
                parse_multiline(value_text, &lines, i).map_err(|m| syntax(i + 1, m))?;
            i = last;
            (v, c)
        } else {
            parse_value(value_text)
        };
        let Some(cur) = stack.last_mut() else {
            return Err(syntax(i + 1, "internal"));
        };
        if cur.entries.iter().any(|e| e.key == key) {
            // configobj refuses duplicates; we keep both lines (lossless) and the last wins.
            tracing::warn!(line = i + 1, key = %key, "duplicate key in config file; the last one wins");
        }
        cur.entries.push(Entry {
            before: std::mem::take(&mut comments),
            indent,
            key,
            value,
            comment,
            raw: raw_lines[start_line..=i].join("\n"),
        });
        i += 1;
    }
    while stack.len() > 1 {
        let done = stack.pop().ok_or_else(|| syntax(lines.len(), "internal"))?;
        if let Some(parent) = stack.last_mut() {
            parent.sections.push(done);
        }
    }
    let mut root = stack.pop().ok_or_else(|| syntax(lines.len(), "internal"))?;
    root.trailing = comments;
    doc.root = root;
    Ok(doc)
}

type Header = std::result::Result<(usize, String, Option<String>), &'static str>;

/// `Some` when the line looks like a section marker (even a malformed one is reported).
fn parse_header(rest: &str) -> Option<Header> {
    if !rest.starts_with('[') {
        return None;
    }
    let bytes = rest.as_bytes();
    // opening brackets (with optional whitespace between them)
    let mut pos = 0;
    let mut opens = 0;
    loop {
        let p = skip_ws(rest, pos);
        if p < bytes.len() && bytes[p] == b'[' {
            opens += 1;
            pos = p + 1;
        } else {
            pos = p;
            break;
        }
    }
    if pos >= bytes.len() {
        return None;
    }
    // name
    let (name, after_name) = match bytes[pos] {
        q @ (b'"' | b'\'') => {
            // quoted: closing quote followed by closing brackets
            let mut found = None;
            let mut search = pos + 1;
            while let Some(off) = rest[search..].find(q as char) {
                let end = search + off;
                if closers_then_comment(&rest[end + 1..]).is_some() {
                    found = Some(end);
                    break;
                }
                search = end + 1;
            }
            let end = found?;
            (rest[pos + 1..end].trim().to_owned(), end + 1)
        }
        _ => {
            // unquoted: lazily extend until the remainder is closers + comment
            let mut end = None;
            for (off, ch) in rest[pos..].char_indices() {
                if ch == ']' || ch.is_whitespace() {
                    let cand = pos + off;
                    if cand > pos && closers_then_comment(&rest[cand..]).is_some() {
                        end = Some(cand);
                        break;
                    }
                }
            }
            let e = end?;
            (rest[pos..e].to_owned(), e)
        }
    };
    let (closes, comment) = closers_then_comment(&rest[after_name..])?;
    if closes != opens {
        return Some(Err("mismatched section brackets"));
    }
    if name.is_empty() {
        return None;
    }
    Some(Ok((opens, name, comment)))
}

/// Matches `(\s*\])+ \s*(#.*)?$`, returning the number of closers and the comment.
fn closers_then_comment(s: &str) -> Option<(usize, Option<String>)> {
    let mut pos = 0;
    let mut n = 0;
    loop {
        let p = skip_ws(s, pos);
        if s[p..].starts_with(']') {
            n += 1;
            pos = p + 1;
        } else {
            pos = p;
            break;
        }
    }
    if n == 0 {
        return None;
    }
    let rest = &s[pos..];
    if rest.is_empty() {
        Some((n, None))
    } else if rest.starts_with('#') {
        Some((n, Some(rest.to_owned())))
    } else {
        None
    }
}

fn skip_ws(s: &str, mut pos: usize) -> usize {
    while let Some(c) = s[pos..].chars().next() {
        if c.is_whitespace() {
            pos += c.len_utf8();
        } else {
            break;
        }
    }
    pos
}

/// Split `key = value` (key may be quoted). Returns the key and the value text
/// (leading whitespace removed).
fn split_keyword(rest: &str) -> Option<(String, &str)> {
    let first = rest.chars().next()?;
    if first == '"' || first == '\'' {
        let mut search = 1;
        while let Some(off) = rest[search..].find(first) {
            let end = search + off;
            let after = skip_ws(rest, end + 1);
            if rest[after..].starts_with('=') {
                let v = skip_ws(rest, after + 1);
                return Some((rest[1..end].to_owned(), &rest[v..]));
            }
            search = end + 1;
        }
        return None;
    }
    if first == '=' {
        return None;
    }
    let eq = rest.find('=')?;
    let key = rest[..eq].trim_end();
    let v = skip_ws(rest, eq + 1);
    Some((key.to_owned(), &rest[v..]))
}

fn unquote(s: &str) -> String {
    let b = s.as_bytes();
    if b.len() >= 2 && b[0] == b[b.len() - 1] && (b[0] == b'"' || b[0] == b'\'') {
        s[1..s.len() - 1].to_owned()
    } else {
        s.to_owned()
    }
}

/// Parse a value text (the part after `=`), returning the value and any inline comment.
///
/// Implements configobj's list syntax: top-level commas make a list, a trailing
/// comma gives a one element list, a lone `,` an empty list.
///
/// Malformed quoting degrades to unquoted text, so this never fails.
#[must_use]
pub fn parse_value(s: &str) -> (Value, Option<String>) {
    let len = s.len();
    let mut pos = 0;
    let mut items: Vec<String> = Vec::new();
    let mut last: Option<String> = None;
    loop {
        pos = skip_ws(s, pos);
        if pos >= len || s[pos..].starts_with('#') {
            break;
        }
        let c = s.as_bytes()[pos];
        if c == b',' {
            if items.is_empty() {
                let after = skip_ws(s, pos + 1);
                if after >= len || s[after..].starts_with('#') {
                    let comment = (after < len).then(|| s[after..].to_owned());
                    return (Value::List(Vec::new()), comment);
                }
            }
            items.push(String::new());
            pos += 1;
            continue;
        }
        if c == b'"' || c == b'\'' {
            let mut search = pos + 1;
            let mut found: Option<(usize, usize, bool)> = None;
            while let Some(off) = s[search..].find(c as char) {
                let end = search + off;
                let after = skip_ws(s, end + 1);
                if after >= len || s[after..].starts_with('#') {
                    found = Some((end, after, false));
                    break;
                }
                if s.as_bytes()[after] == b',' {
                    found = Some((end, after, true));
                    break;
                }
                search = end + 1;
            }
            if let Some((end, after, comma)) = found {
                let item = unquote(&s[pos..=end]);
                if comma {
                    items.push(item);
                    pos = after + 1;
                    continue;
                }
                last = Some(item);
                pos = after;
                break;
            }
            // malformed quoting: fall through to unquoted handling
        }
        let end = s[pos..].find([',', '#']).map_or(len, |off| pos + off);
        let item = s[pos..end].trim_end().to_owned();
        if end < len && s.as_bytes()[end] == b',' {
            items.push(item);
            pos = end + 1;
            continue;
        }
        last = Some(item);
        pos = end;
        break;
    }
    let comment = (pos < len && s[pos..].starts_with('#')).then(|| s[pos..].to_owned());
    let value = if items.is_empty() {
        Value::Str(last.unwrap_or_default())
    } else {
        if let Some(l) = last {
            items.push(l);
        }
        Value::List(items)
    };
    (value, comment)
}

/// Triple-quoted (possibly multi-line) value starting at `lines[start]`.
/// Returns the value, comment and the index of the last line consumed.
fn parse_multiline(
    value_text: &str,
    lines: &[&str],
    start: usize,
) -> std::result::Result<(Value, Option<String>, usize), &'static str> {
    let quote = &value_text[..3];
    let after_open = &value_text[3..];
    // single-line form: closing triple followed by ws and optional comment
    if let Some((text, comment)) = find_closing(after_open, quote) {
        return Ok((Value::Str(text), comment, start));
    }
    if after_open.contains(quote) {
        return Err("parse error in multiline value");
    }
    let mut acc = after_open.to_owned();
    let mut i = start + 1;
    while i < lines.len() {
        acc.push('\n');
        let line = lines[i];
        if let Some((tail, comment)) = find_closing(line, quote) {
            acc.push_str(&tail);
            return Ok((Value::Str(acc), comment, i));
        }
        if line.contains(quote) {
            return Err("parse error in multiline value");
        }
        acc.push_str(line);
        i += 1;
    }
    Err("unterminated multiline value")
}

/// Find the first `quote` in `s` followed by `\s*(#.*)?$`.
fn find_closing(s: &str, quote: &str) -> Option<(String, Option<String>)> {
    let mut search = 0;
    while let Some(off) = s[search..].find(quote) {
        let end = search + off;
        let rest = s[end + quote.len()..].trim_start();
        if rest.is_empty() {
            return Some((s[..end].to_owned(), None));
        }
        if rest.starts_with('#') {
            return Some((s[..end].to_owned(), Some(rest.to_owned())));
        }
        search = end + 1;
    }
    None
}
