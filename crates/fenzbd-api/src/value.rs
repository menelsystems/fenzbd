//! A small ordered value tree that renders to both JSON and sabnzbd's XML dialect.
//!
//! Every `/api` response is first built as a [`Value`]; [`Value::to_json`] and
//! [`Value::to_xml`] then follow the rules of `docs/spec/api.md` section 2. Maps keep insertion
//! order, which gives the same key order as sabnzbd's Python dicts.

use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};

/// A JSON-like value with ordered maps.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// JSON `null`; XML empty element.
    Null,
    /// A boolean; XML `True` / `False`.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A float.
    Float(f64),
    /// A string.
    Str(String),
    /// An array; each item becomes one XML element.
    List(Vec<Value>),
    /// An insertion-ordered object.
    Map(Map),
}

/// An insertion-ordered string-keyed map.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Map(pub(crate) Vec<(String, Value)>);

impl Map {
    /// An empty map.
    pub fn new() -> Self {
        Self(Vec::new())
    }

    /// Appends (or replaces) a key.
    pub fn insert(&mut self, key: impl Into<String>, value: impl Into<Value>) {
        let key = key.into();
        let value = value.into();
        if let Some(slot) = self.0.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = value;
        } else {
            self.0.push((key, value));
        }
    }

    /// Builder-style [`Map::insert`].
    #[must_use]
    pub fn with(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.insert(key, value);
        self
    }

    /// Looks a key up.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    /// Iterates entries in order.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }
}

impl From<Map> for Value {
    fn from(m: Map) -> Self {
        Self::Map(m)
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Self::Bool(v)
    }
}
impl From<i64> for Value {
    fn from(v: i64) -> Self {
        Self::Int(v)
    }
}
impl From<i32> for Value {
    fn from(v: i32) -> Self {
        Self::Int(i64::from(v))
    }
}
impl From<u32> for Value {
    fn from(v: u32) -> Self {
        Self::Int(i64::from(v))
    }
}
impl From<u64> for Value {
    fn from(v: u64) -> Self {
        Self::Int(i64::try_from(v).unwrap_or(i64::MAX))
    }
}
impl From<usize> for Value {
    fn from(v: usize) -> Self {
        Self::Int(i64::try_from(v).unwrap_or(i64::MAX))
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Self::Float(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Self::Str(v.to_owned())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Self::Str(v)
    }
}
impl<T: Into<Value>> From<Option<T>> for Value {
    fn from(v: Option<T>) -> Self {
        v.map_or(Self::Null, Into::into)
    }
}
impl<T: Into<Value>> From<Vec<T>> for Value {
    fn from(v: Vec<T>) -> Self {
        Self::List(v.into_iter().map(Into::into).collect())
    }
}

impl From<serde_json::Value> for Value {
    fn from(v: serde_json::Value) -> Self {
        match v {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(b) => Self::Bool(b),
            serde_json::Value::Number(n) => n
                .as_i64()
                .map(Self::Int)
                .or_else(|| n.as_f64().map(Self::Float))
                .unwrap_or(Self::Null),
            serde_json::Value::String(s) => Self::Str(s),
            serde_json::Value::Array(a) => Self::List(a.into_iter().map(Self::from).collect()),
            serde_json::Value::Object(o) => Self::Map(Map(o
                .into_iter()
                .map(|(k, v)| (k, Self::from(v)))
                .collect())),
        }
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Null => s.serialize_none(),
            Self::Bool(b) => s.serialize_bool(*b),
            Self::Int(i) => s.serialize_i64(*i),
            Self::Float(f) => s.serialize_f64(*f),
            Self::Str(v) => s.serialize_str(v),
            Self::List(l) => {
                let mut seq = s.serialize_seq(Some(l.len()))?;
                for v in l {
                    seq.serialize_element(v)?;
                }
                seq.end()
            }
            Self::Map(m) => {
                let mut map = s.serialize_map(Some(m.0.len()))?;
                for (k, v) in &m.0 {
                    map.serialize_entry(k, v)?;
                }
                map.end()
            }
        }
    }
}

/// `_PLURAL_TO_SINGLE` from sabnzbd: item tag for list elements under a plural tag.
fn plural_to_single(key: &str, default: &'static str) -> String {
    match key {
        "categories" => "category",
        "servers" => "server",
        "rss" => "feed",
        "indexers" => "indexer",
        "scripts" => "script",
        "warnings" => "warning",
        "files" => "file",
        "jobs" => "job",
        _ => default,
    }
    .to_owned()
}

/// `xml.sax.saxutils.escape`: only `&`, `<`, `>`.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            c => out.push(c),
        }
    }
}

/// Python `str(float)`: `1.0`, `0.5`, `1e+16`; close enough for the few floats we emit.
fn py_float(f: f64) -> String {
    if f.is_finite() && f.fract() == 0.0 && f.abs() < 1e16 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

fn scalar_text(v: &Value, out: &mut String) {
    match v {
        Value::Null | Value::List(_) | Value::Map(_) => {}
        Value::Bool(true) => out.push_str("True"),
        Value::Bool(false) => out.push_str("False"),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => out.push_str(&py_float(*f)),
        Value::Str(s) => escape(s, out),
    }
}

fn xml_map(m: &Map, out: &mut String) {
    for (k, child) in &m.0 {
        xml_run(k, child, out);
    }
}

fn xml_scalar(name: &str, v: &Value, out: &mut String) {
    out.push('<');
    out.push_str(name);
    out.push('>');
    scalar_text(v, out);
    out.push_str("</");
    out.push_str(name);
    out.push_str(">\n");
}

fn xml_container(key: &str, out: &mut String, body: impl FnOnce(&mut String)) {
    if key.is_empty() {
        return;
    }
    out.push('<');
    out.push_str(key);
    out.push('>');
    body(out);
    out.push_str("</");
    out.push_str(key);
    out.push_str(">\n");
}

fn xml_run(key: &str, v: &Value, out: &mut String) {
    match v {
        Value::Map(m) => xml_container(key, out, |o| xml_map(m, o)),
        Value::List(items) => xml_container(key, out, |o| {
            for item in items {
                match item {
                    Value::Map(m) => {
                        xml_container(&plural_to_single(key, "slot"), o, |o| xml_map(m, o));
                    }
                    Value::List(_) => xml_run(&plural_to_single(key, "list"), item, o),
                    scalar => xml_scalar(&plural_to_single(key, "item"), scalar, o),
                }
            }
        }),
        scalar => {
            if !key.is_empty() {
                xml_scalar(key, scalar, out);
            }
        }
    }
}

impl Value {
    /// Compact JSON text.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| "null".to_owned())
    }

    /// The full XML document sabnzbd emits for `keyword` -> `self`.
    pub fn to_xml(&self, keyword: &str) -> String {
        let mut body = String::new();
        xml_run(keyword, self, &mut body);
        format!("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n{body}\n")
    }

    /// Whether this is a list or map (Python `hasattr(data, "__iter__")` for our purposes).
    pub fn is_container(&self) -> bool {
        matches!(self, Self::List(_) | Self::Map(_))
    }

    /// Borrow as a map.
    pub fn as_map(&self) -> Option<&Map> {
        match self {
            Self::Map(m) => Some(m),
            _ => None,
        }
    }

    /// Borrow as a list.
    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Self::List(l) => Some(l),
            _ => None,
        }
    }

    /// Borrow as a string.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }

    /// Look up a key in a map.
    pub fn get(&self, key: &str) -> Option<&Value> {
        self.as_map().and_then(|m| m.get(key))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_rules() {
        let v = Value::Map(
            Map::new()
                .with("a", true)
                .with("n", Value::Null)
                .with("s", "x<y&z")
                .with("cats", vec!["*", "tv"])
                .with("slots", Value::List(vec![Map::new().with("i", 1).into()])),
        );
        assert_eq!(
            v.to_xml("queue"),
            "<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<queue><a>True</a>\n<n></n>\n<s>x&lt;y&amp;z</s>\n\
             <cats><item>*</item>\n<item>tv</item>\n</cats>\n<slots><slot><i>1</i>\n</slot>\n</slots>\n</queue>\n\n"
        );
    }

    #[test]
    fn plural_names() {
        let v = Value::Map(Map::new().with("categories", vec!["*"]));
        assert!(
            v.to_xml("config")
                .contains("<categories><category>*</category>")
        );
    }

    #[test]
    fn json_keeps_order() {
        let v = Value::Map(Map::new().with("z", 1).with("a", 2));
        assert_eq!(v.to_json(), r#"{"z":1,"a":2}"#);
    }

    #[test]
    fn empty_list_is_empty_element() {
        let v = Value::List(vec![]);
        assert!(v.to_xml("slots").contains("<slots></slots>"));
    }
}
