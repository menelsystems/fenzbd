//! Request parameters: query string and form body merged (body wins per key).

use std::collections::HashMap;
use std::sync::Arc;

use bytes::Bytes;

/// Content of an uploaded file: in memory, or spooled to a temporary file when large.
#[derive(Debug, Clone)]
pub enum UploadContent {
    /// Held in memory.
    Memory(Bytes),
    /// Spooled to disk; the file is deleted when the last clone is dropped.
    Spooled(Arc<tempfile::TempPath>),
}

/// An uploaded file from a multipart form.
#[derive(Debug, Clone)]
pub struct Upload {
    /// The client's file name (non-empty).
    pub filename: String,
    /// File content.
    pub content: UploadContent,
}

impl Upload {
    /// An in-memory upload.
    pub fn memory(filename: impl Into<String>, data: Bytes) -> Self {
        Self {
            filename: filename.into(),
            content: UploadContent::Memory(data),
        }
    }

    /// The whole content as bytes (reads a spooled file back).
    ///
    /// # Errors
    /// IO errors reading the spooled file.
    pub fn bytes(&self) -> std::io::Result<Bytes> {
        match &self.content {
            UploadContent::Memory(b) => Ok(b.clone()),
            UploadContent::Spooled(p) => std::fs::read(&**p).map(Bytes::from),
        }
    }
}

/// Merged request parameters.
///
/// `mode`, `name`, `value`, `value2`, `value3`, `start`, `limit` and `search` collapse to the
/// first value when repeated ([`Params::get`]); other keys keep all values
/// ([`Params::get_all`]).
#[derive(Debug, Clone, Default)]
pub struct Params {
    values: HashMap<String, Vec<String>>,
    files: HashMap<String, Vec<Upload>>,
}

impl Params {
    /// Empty parameters.
    pub fn new() -> Self {
        Self::default()
    }

    /// Builds parameters from `key=value` pairs (as from a query string).
    pub fn from_pairs<K: Into<String>, V: Into<String>>(
        pairs: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        let mut p = Self::new();
        for (k, v) in pairs {
            p.values.entry(k.into()).or_default().push(v.into());
        }
        p
    }

    /// Parses an urlencoded string.
    pub fn from_urlencoded(s: &str) -> Self {
        Self::from_pairs(
            s.split('&')
                .filter(|kv| !kv.is_empty())
                .map(|kv| {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                    (decode(k), decode(v))
                })
                .collect::<Vec<_>>(),
        )
    }

    /// Merges `body` over `self`: keys present in the body replace the query's values.
    #[must_use]
    pub fn merged_with(mut self, body: Self) -> Self {
        for (k, v) in body.values {
            self.values.insert(k, v);
        }
        for (k, v) in body.files {
            self.files.insert(k, v);
        }
        self
    }

    /// Adds an uploaded file.
    pub fn add_file(&mut self, field: impl Into<String>, upload: Upload) {
        self.files.entry(field.into()).or_default().push(upload);
    }

    /// Adds a plain value.
    pub fn add(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.values
            .entry(key.into())
            .or_default()
            .push(value.into());
    }

    /// Sets a key to a single value.
    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.values.insert(key.into(), vec![value.into()]);
    }

    /// First value of `key`.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.values
            .get(key)
            .and_then(|v| v.first())
            .map(String::as_str)
    }

    /// First value of `key`, treating empty as missing.
    pub fn get_nonempty(&self, key: &str) -> Option<&str> {
        self.get(key).filter(|v| !v.is_empty())
    }

    /// Names of all plain (non-file) parameters.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.values.keys().map(String::as_str)
    }

    /// All values of `key`.
    pub fn get_all(&self, key: &str) -> &[String] {
        self.values.get(key).map_or(&[], Vec::as_slice)
    }

    /// First uploaded file in field `field` (must have a file name).
    pub fn file(&self, field: &str) -> Option<&Upload> {
        self.files.get(field).and_then(|v| v.first())
    }

    /// Whether `key` holds a truthy value (`1`, `true`, `yes`, ...), like `bool_conv`.
    pub fn flag(&self, key: &str) -> bool {
        self.get(key).is_some_and(bool_conv)
    }

    /// `int_conv`: integer value or `default`.
    pub fn int(&self, key: &str, default: i64) -> i64 {
        self.get(key)
            .and_then(|v| v.trim().parse().ok())
            .unwrap_or(default)
    }

    /// Whether the requested output is XML.
    pub fn wants_xml(&self) -> bool {
        self.get("output") == Some("xml")
    }
}

/// sabnzbd's `bool_conv`: true for non-zero integers and the words `true`, `yes`, `on`.
pub fn bool_conv(v: &str) -> bool {
    let v = v.trim().to_ascii_lowercase();
    match v.parse::<i64>() {
        Ok(n) => n != 0,
        Err(_) => matches!(v.as_str(), "true" | "yes" | "on"),
    }
}

/// `clean_comma_separated_list`: split on commas, trim, drop empties.
pub fn comma_list(v: Option<&str>) -> Vec<String> {
    v.map(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default()
}

fn decode(s: &str) -> String {
    let s = s.replace('+', " ");
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(h * 16 + l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn body_wins_and_query_fills() {
        // T2 TestGetRequestParams: body overrides query per key, query adds missing keys.
        let q = Params::from_urlencoded("mode=queue&name=a&extra=1");
        let b = Params::from_urlencoded("name=b&other=2");
        let m = q.merged_with(b);
        assert_eq!(m.get("mode"), Some("queue"));
        assert_eq!(m.get("name"), Some("b"));
        assert_eq!(m.get("extra"), Some("1"));
        assert_eq!(m.get("other"), Some("2"));
    }

    #[test]
    fn repeated_keys() {
        let p = Params::from_urlencoded("mode=a&mode=b&keyword=x&keyword=y");
        assert_eq!(p.get("mode"), Some("a"));
        assert_eq!(p.get_all("keyword"), ["x", "y"]);
    }

    #[test]
    fn decoding_and_flags() {
        let p = Params::from_urlencoded("a=hello%20w%C3%B6rld+x&b=1&c=0&d=true");
        assert_eq!(p.get("a"), Some("hello wörld x"));
        assert!(p.flag("b") && !p.flag("c") && p.flag("d") && !p.flag("zz"));
        assert_eq!(p.int("b", 7), 1);
        assert_eq!(p.int("zz", 7), 7);
    }

    #[test]
    fn comma_lists() {
        assert_eq!(comma_list(Some(" a, b,,c ")), ["a", "b", "c"]);
        assert!(comma_list(None).is_empty());
    }
}
