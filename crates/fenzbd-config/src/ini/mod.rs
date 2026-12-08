//! Lossless reader/writer for the `configobj` ini dialect used by `sabnzbd.ini`.
//!
//! The [`Document`] keeps every line it read: comments, blank lines, key order,
//! unknown keys and sections, indentation and the original text of each entry.
//! Rendering an unmodified document returns the input byte for byte. Editing a
//! value (via [`Section::set`]) regenerates only that one line (keeping its
//! indentation and inline comment); adding keys or sections appends them in
//! canonical configobj form (`key = value`, lists as `a, b`, single element
//! `a,`, empty list `,`).
//!
//! Layout rules that follow configobj: inside a section all scalar keys come
//! before the sub-sections, so new keys are inserted after the last existing
//! scalar and new sub-sections are appended at the end.

mod parse;
mod quote;

use crate::error::{Error, Result};

pub use parse::parse_value;
pub use quote::quote_value;

/// A parsed ini value. configobj only distinguishes strings and lists of strings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// A scalar (quotes already removed).
    Str(String),
    /// A comma separated list.
    List(Vec<String>),
}

impl Value {
    /// Scalar text, or the list joined with `", "` (how the API shows lists).
    #[must_use]
    pub fn to_joined(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            Value::List(l) => l.join(", "),
        }
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Self {
        Value::Str(s.to_owned())
    }
}

impl From<String> for Value {
    fn from(s: String) -> Self {
        Value::Str(s)
    }
}

impl From<Vec<String>> for Value {
    fn from(l: Vec<String>) -> Self {
        Value::List(l)
    }
}

/// One `key = value` entry together with the comment lines that precede it.
#[derive(Debug, Clone)]
pub(crate) struct Entry {
    /// Comment and blank lines directly above the entry (verbatim).
    before: Vec<String>,
    indent: String,
    key: String,
    value: Value,
    /// Inline comment including the leading `#`.
    comment: Option<String>,
    /// Current text of the entry (may span lines for triple-quoted values).
    /// Equal to the original text until the entry is edited.
    raw: String,
}

/// A `[section]` (or `[[sub]]`, ...) or the document root (depth 0).
#[derive(Debug, Clone)]
pub struct Section {
    name: String,
    depth: usize,
    before: Vec<String>,
    indent: String,
    comment: Option<String>,
    /// Header line text (empty for the root).
    raw: String,
    entries: Vec<Entry>,
    sections: Vec<Section>,
    /// Comment lines after the last entry of the document (root only).
    trailing: Vec<String>,
    /// New lines written into this section end in `\r\n` (file uses CRLF).
    cr: bool,
}

impl Section {
    fn new(name: &str, depth: usize) -> Self {
        Section {
            name: name.to_owned(),
            depth,
            before: Vec::new(),
            indent: String::new(),
            comment: None,
            raw: String::new(),
            entries: Vec::new(),
            sections: Vec::new(),
            trailing: Vec::new(),
            cr: false,
        }
    }

    /// The section name (empty for the document root).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Nesting depth: 0 for the root, 1 for `[x]`, 2 for `[[x]]`.
    #[must_use]
    pub fn depth(&self) -> usize {
        self.depth
    }

    /// Value of `key`, if present.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries
            .iter()
            .rev()
            .find(|e| e.key == key)
            .map(|e| &e.value)
    }

    /// Does the key exist?
    #[must_use]
    pub fn contains_key(&self, key: &str) -> bool {
        self.entries.iter().any(|e| e.key == key)
    }

    /// Keys of this section in file order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|e| e.key.as_str())
    }

    /// Number of scalar keys.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when the section has no scalar keys.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Set `key` to `value`. A no-op (keeping the original text) when the value
    /// is already equal; otherwise only that entry's line is regenerated.
    ///
    /// # Errors
    /// [`Error::Unquotable`] if the value cannot be represented.
    pub fn set(&mut self, key: &str, value: Value) -> Result<()> {
        // With duplicate keys the last one is the effective one.
        if let Some(e) = self.entries.iter_mut().rev().find(|e| e.key == key) {
            if e.value == value {
                return Ok(());
            }
            let mut line = format_entry(&e.indent, key, &value, e.comment.as_deref())?;
            if e.raw.ends_with('\r') {
                line.push('\r');
            }
            e.value = value;
            e.raw = line;
            return Ok(());
        }
        let indent = self
            .entries
            .last()
            .map(|e| e.indent.clone())
            .or_else(|| self.sections.first().map(|s| s.indent.clone()))
            .unwrap_or_else(|| self.indent.clone());
        let mut line = format_entry(&indent, key, &value, None)?;
        if self.cr {
            line.push('\r');
        }
        self.entries.push(Entry {
            before: Vec::new(),
            indent,
            key: key.to_owned(),
            value,
            comment: None,
            raw: line,
        });
        Ok(())
    }

    /// Remove a key (all duplicates, with the comment lines directly above them).
    /// Returns the effective (last) old value.
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let old = self.get(key).cloned();
        self.entries.retain(|e| e.key != key);
        old
    }

    /// Direct sub-sections in file order.
    pub fn sections(&self) -> impl Iterator<Item = &Section> {
        self.sections.iter()
    }

    /// Look up a direct sub-section.
    #[must_use]
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.sections.iter().find(|s| s.name == name)
    }

    /// Look up a direct sub-section mutably.
    pub fn section_mut(&mut self, name: &str) -> Option<&mut Section> {
        self.sections.iter_mut().find(|s| s.name == name)
    }

    /// Get the sub-section, appending an empty one if missing.
    ///
    /// # Errors
    /// [`Error::Unquotable`] if the name cannot be written in a header.
    pub fn ensure_section(&mut self, name: &str) -> Result<&mut Section> {
        if let Some(pos) = self.sections.iter().position(|s| s.name == name) {
            return Ok(&mut self.sections[pos]);
        }
        let depth = self.depth + 1;
        let indent = self
            .sections
            .last()
            .map(|s| s.indent.clone())
            .unwrap_or_default();
        let mut sec = Section::new(name, depth);
        sec.cr = self.cr;
        sec.raw = format_header(&indent, depth, name, None)?;
        if self.cr {
            sec.raw.push('\r');
        }
        sec.indent = indent;
        self.sections.push(sec);
        // Just pushed; last_mut always exists.
        self.sections
            .last_mut()
            .ok_or_else(|| Error::Unquotable(name.to_owned()))
    }

    /// Remove a sub-section (and everything below it).
    pub fn remove_section(&mut self, name: &str) -> bool {
        let before = self.sections.len();
        self.sections.retain(|s| s.name != name);
        self.sections.len() != before
    }

    /// Keep only the sub-sections for which the predicate holds.
    pub fn retain_sections(&mut self, mut keep: impl FnMut(&Section) -> bool) {
        self.sections.retain(|s| keep(s));
    }
}

fn format_entry(indent: &str, key: &str, value: &Value, comment: Option<&str>) -> Result<String> {
    let mut s = String::new();
    s.push_str(indent);
    s.push_str(&quote::quote_key(key)?);
    s.push_str(" = ");
    s.push_str(&quote_value(value)?);
    if let Some(c) = comment {
        s.push(' ');
        s.push_str(c);
    }
    Ok(s)
}

fn format_header(indent: &str, depth: usize, name: &str, comment: Option<&str>) -> Result<String> {
    let mut s = String::new();
    s.push_str(indent);
    s.push_str(&"[".repeat(depth));
    s.push_str(&quote::quote_key(name)?);
    s.push_str(&"]".repeat(depth));
    if let Some(c) = comment {
        s.push(' ');
        s.push_str(c);
    }
    Ok(s)
}

/// A whole ini file.
#[derive(Debug, Clone)]
pub struct Document {
    bom: bool,
    crlf: bool,
    final_newline: bool,
    root: Section,
}

impl Default for Document {
    fn default() -> Self {
        Document {
            bom: false,
            crlf: false,
            final_newline: true,
            root: Section::new("", 0),
        }
    }
}

impl Document {
    /// An empty document.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Parse configobj-style text.
    ///
    /// # Errors
    /// [`Error::Syntax`] on malformed lines, duplicate keys or sections, or
    /// sections nested too deeply.
    pub fn parse(text: &str) -> Result<Self> {
        parse::parse_document(text)
    }

    /// Parse UTF-8 bytes (a leading BOM is remembered and re-emitted).
    ///
    /// # Errors
    /// [`Error::Encoding`] for invalid UTF-8, otherwise as [`Document::parse`].
    pub fn parse_bytes(bytes: &[u8]) -> Result<Self> {
        let text = std::str::from_utf8(bytes).map_err(|_| Error::Encoding)?;
        Self::parse(text)
    }

    /// Top-level (before the first section) keys and sections.
    #[must_use]
    pub fn root(&self) -> &Section {
        &self.root
    }

    /// Mutable root.
    pub fn root_mut(&mut self) -> &mut Section {
        &mut self.root
    }

    /// A top-level section such as `[misc]`.
    #[must_use]
    pub fn section(&self, name: &str) -> Option<&Section> {
        self.root.section(name)
    }

    /// A top-level section, mutably.
    pub fn section_mut(&mut self, name: &str) -> Option<&mut Section> {
        self.root.section_mut(name)
    }

    /// A top-level section, created when missing.
    ///
    /// # Errors
    /// [`Error::Unquotable`] for names that cannot be written.
    pub fn ensure_section(&mut self, name: &str) -> Result<&mut Section> {
        self.root.ensure_section(name)
    }

    /// Serialise. Unmodified parts reproduce the input exactly.
    #[must_use]
    pub fn render(&self) -> String {
        let mut lines: Vec<&str> = Vec::new();
        collect_lines(&self.root, &mut lines);
        let mut out = String::new();
        if self.bom {
            out.push('\u{feff}');
        }
        let n = lines.len();
        for (i, l) in lines.iter().enumerate() {
            out.push_str(l);
            if i + 1 < n || self.final_newline {
                out.push('\n');
            }
        }
        out
    }
}

fn collect_lines<'a>(sec: &'a Section, out: &mut Vec<&'a str>) {
    // Header (not for the root).
    if sec.depth > 0 {
        out.extend(sec.before.iter().map(String::as_str));
        out.extend(sec.raw.split('\n'));
    }
    for e in &sec.entries {
        out.extend(e.before.iter().map(String::as_str));
        out.extend(e.raw.split('\n'));
    }
    for s in &sec.sections {
        collect_lines(s, out);
    }
    out.extend(sec.trailing.iter().map(String::as_str));
}

#[cfg(test)]
mod tests;
