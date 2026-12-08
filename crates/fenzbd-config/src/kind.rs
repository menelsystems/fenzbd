//! Option kinds: how a typed value is parsed from, and rendered to, an ini value.
//!
//! Each kind implements sabnzbd's `Option*` class semantics (quirky booleans,
//! clamped numbers, whitespace-split lists, plaintext passwords, ...). The
//! `option_struct!` macro combines a kind with a default and a [`Constraint`]
//! per option.

use std::fmt::Debug;
use std::path::PathBuf;

use serde_json::Value as Json;

use crate::ini::Value;
use crate::password::decode_password;
use crate::secret::Secret;
use crate::types::{PostProc, Priority, SortType, SslVerify};

/// Value normalisation applied by sabnzbd's pure validators.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Norm {
    None,
    /// `all_lowercase`
    Lower,
    /// `lower_case_ext`
    LowerExt,
    /// `cleanup_list_validator`
    Cleanup,
    /// `validate_url_base`
    UrlBase,
    /// `validate_permissions` (octal, non-zero; empty allowed)
    Permissions,
    /// `validate_default_if_empty`
    DefaultIfEmpty(&'static str),
    /// `validate_single_tag`
    SingleTag,
    /// `validate_feed_uris`
    FeedUris,
}

/// Per-option constraints (min/max, validator, flags).
#[derive(Clone, Copy, Debug)]
pub struct Constraint {
    pub(crate) min: Option<i64>,
    pub(crate) max: Option<i64>,
    pub(crate) fmin: Option<f64>,
    pub(crate) fmax: Option<f64>,
    pub(crate) norm: Norm,
    /// Not settable through the API / config restore.
    pub(crate) protect: bool,
    /// Shown in the public API.
    pub(crate) public: bool,
    /// Strip whitespace from string values.
    pub(crate) strip: bool,
}

impl Constraint {
    pub(crate) const NONE: Constraint = Constraint {
        min: None,
        max: None,
        fmin: None,
        fmax: None,
        norm: Norm::None,
        protect: false,
        public: true,
        strip: true,
    };
    pub(crate) const fn min(mut self, v: i64) -> Self {
        self.min = Some(v);
        self
    }
    pub(crate) const fn max(mut self, v: i64) -> Self {
        self.max = Some(v);
        self
    }
    pub(crate) const fn fmin(mut self, v: f64) -> Self {
        self.fmin = Some(v);
        self
    }
    pub(crate) const fn fmax(mut self, v: f64) -> Self {
        self.fmax = Some(v);
        self
    }
    pub(crate) const fn lower(mut self) -> Self {
        self.norm = Norm::Lower;
        self
    }
    pub(crate) const fn lower_ext(mut self) -> Self {
        self.norm = Norm::LowerExt;
        self
    }
    pub(crate) const fn cleanup(mut self) -> Self {
        self.norm = Norm::Cleanup;
        self
    }
    pub(crate) const fn url_base(mut self) -> Self {
        self.norm = Norm::UrlBase;
        self
    }
    pub(crate) const fn permissions(mut self) -> Self {
        self.norm = Norm::Permissions;
        self
    }
    pub(crate) const fn default_if_empty(mut self, d: &'static str) -> Self {
        self.norm = Norm::DefaultIfEmpty(d);
        self
    }
    pub(crate) const fn single_tag(mut self) -> Self {
        self.norm = Norm::SingleTag;
        self
    }
    pub(crate) const fn feed_uris(mut self) -> Self {
        self.norm = Norm::FeedUris;
        self
    }
    pub(crate) const fn protect(mut self) -> Self {
        self.protect = true;
        self
    }
    pub(crate) const fn hidden(mut self) -> Self {
        self.public = false;
        self
    }
    pub(crate) const fn no_strip(mut self) -> Self {
        self.strip = false;
        self
    }

    fn clamp_int(&self, mut v: i64) -> i64 {
        if let Some(max) = self.max
            && v > max
        {
            v = max;
        }
        if let Some(min) = self.min
            && v < min
        {
            v = min;
        }
        v
    }

    fn clamp_float(&self, mut v: f64) -> f64 {
        if let Some(max) = self.fmax
            && v > max
        {
            v = max;
        }
        if let Some(min) = self.fmin
            && v < min
        {
            v = min;
        }
        v
    }
}

/// Result of applying a value to an option.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetOutcome {
    /// The option now holds the (normalised) value.
    Applied,
    /// The value was deliberately ignored (masked password placeholder).
    Ignored,
    /// The validator rejected the value; the option is unchanged.
    Invalid,
}

/// Behaviour of one option type.
pub trait Kind {
    /// The typed value.
    type T: Clone + PartialEq + Debug;
    /// Type of the default as written in the option table.
    type Def;
    /// On an invalid value sabnzbd resets numbers to their default.
    const RESET_ON_INVALID: bool = false;
    /// Build the default value.
    fn make(d: Self::Def) -> Self::T;
    /// Parse an ini/API value. `None` = invalid (keep default / previous).
    fn parse(v: &Value, c: &Constraint) -> Option<Self::T>;
    /// Value to write to the ini.
    fn render(t: &Self::T) -> Value;
    /// Should this value be silently ignored (not an error)?
    fn ignores(_v: &Value) -> bool {
        false
    }
    /// Re-apply constraints after in-memory mutation.
    fn normalize(t: &Self::T, c: &Constraint) -> Self::T {
        Self::parse(&Self::render(t), c).unwrap_or_else(|| t.clone())
    }
    /// JSON as the sabnzbd API shows it (`mask` hides passwords).
    fn json(t: &Self::T, mask: bool) -> Json;
}

/// Python `int(str)` semantics (whitespace, sign, single underscores between digits).
pub(crate) fn python_int(s: &str) -> Option<i64> {
    let s = s.trim();
    let (neg, digits) = match s.as_bytes().first()? {
        b'-' => (true, &s[1..]),
        b'+' => (false, &s[1..]),
        _ => (false, s),
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
    {
        return None;
    }
    let clean: String = digits.chars().filter(|c| *c != '_').collect();
    if !clean.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let n: i64 = clean.parse().ok().or_else(|| {
        // magnitude of i64::MIN
        (neg && clean == "9223372036854775808").then_some(i64::MIN)
    })?;
    Some(if neg { n.wrapping_neg() } else { n })
}

fn as_scalar(v: &Value) -> Option<&str> {
    match v {
        Value::Str(s) => Some(s),
        Value::List(_) => None,
    }
}

/// `OptionBool`: only integers parse; any non-zero integer is true.
#[derive(Debug)]
pub struct Bool;
impl Kind for Bool {
    type T = bool;
    type Def = bool;
    fn make(d: bool) -> bool {
        d
    }
    fn parse(v: &Value, _c: &Constraint) -> Option<bool> {
        Some(as_scalar(v).and_then(python_int).is_some_and(|n| n != 0))
    }
    fn render(t: &bool) -> Value {
        Value::Str(if *t { "1" } else { "0" }.to_owned())
    }
    fn json(t: &bool, _m: bool) -> Json {
        Json::from(i64::from(*t))
    }
}

/// `OptionNumber` with an integer default.
#[derive(Debug)]
pub struct Int;
impl Kind for Int {
    type T = i64;
    type Def = i64;
    const RESET_ON_INVALID: bool = true;
    fn make(d: i64) -> i64 {
        d
    }
    fn parse(v: &Value, c: &Constraint) -> Option<i64> {
        as_scalar(v).and_then(python_int).map(|n| c.clamp_int(n))
    }
    fn render(t: &i64) -> Value {
        Value::Str(t.to_string())
    }
    fn json(t: &i64, _m: bool) -> Json {
        Json::from(*t)
    }
}

/// `OptionNumber` with a float default.
#[derive(Debug)]
pub struct Float;
impl Kind for Float {
    type T = f64;
    type Def = f64;
    const RESET_ON_INVALID: bool = true;
    fn make(d: f64) -> f64 {
        d
    }
    fn parse(v: &Value, c: &Constraint) -> Option<f64> {
        let s = as_scalar(v)?.trim().replace('_', "");
        let f: f64 = s.parse().ok()?;
        Some(c.clamp_float(f))
    }
    fn render(t: &f64) -> Value {
        Value::Str(format!("{t:?}"))
    }
    fn json(t: &f64, _m: bool) -> Json {
        serde_json::Number::from_f64(*t).map_or(Json::Null, Json::Number)
    }
}

fn apply_str_norm(norm: Norm, s: String) -> Option<String> {
    match norm {
        Norm::None | Norm::SingleTag | Norm::FeedUris => Some(s),
        Norm::Lower => Some(s.to_lowercase().trim().to_owned()),
        Norm::LowerExt => Some(s.to_lowercase().trim_matches([' ', '.']).to_owned()),
        Norm::Cleanup => Some(cleanup_entry(&s)),
        Norm::UrlBase => Some(if s.is_empty() {
            s
        } else {
            let s = if s.starts_with('/') {
                s
            } else {
                format!("/{s}")
            };
            s.trim_end_matches('/').to_owned()
        }),
        Norm::Permissions => {
            if s.is_empty() {
                return Some(s);
            }
            match i64::from_str_radix(s.trim(), 8) {
                Ok(n) if n != 0 => Some(s),
                _ => None,
            }
        }
        Norm::DefaultIfEmpty(d) => Some(if s.is_empty() { d.to_owned() } else { s }),
    }
}

fn cleanup_entry(e: &str) -> String {
    let e = e.to_lowercase();
    let e = e.trim();
    if !e.contains('/') && !e.contains('\\') {
        e.trim_matches([' ', '.']).to_owned()
    } else {
        e.to_owned()
    }
}

fn apply_list_norm(norm: Norm, l: Vec<String>) -> Option<Vec<String>> {
    match norm {
        Norm::None | Norm::Permissions | Norm::UrlBase | Norm::DefaultIfEmpty(_) => Some(l),
        Norm::Lower | Norm::LowerExt | Norm::Cleanup => l
            .into_iter()
            .map(|s| apply_str_norm(norm, s))
            .collect::<Option<Vec<_>>>(),
        Norm::SingleTag => {
            if l.len() == 3 && l[1] == ">" {
                Some(vec![l.join(" ")])
            } else {
                Some(l)
            }
        }
        Norm::FeedUris => {
            let out: Vec<String> = l
                .into_iter()
                .map(|u| u.trim().to_owned())
                .filter(|u| !u.is_empty())
                .collect();
            (!out.is_empty()).then_some(out)
        }
    }
}

/// `OptionStr`. A list value is joined with `", "`.
#[derive(Debug)]
pub struct Str;
impl Kind for Str {
    type T = String;
    type Def = &'static str;
    fn make(d: &'static str) -> String {
        d.to_owned()
    }
    fn parse(v: &Value, c: &Constraint) -> Option<String> {
        let s = v.to_joined();
        let s = if c.strip { s.trim().to_owned() } else { s };
        apply_str_norm(c.norm, s)
    }
    fn render(t: &String) -> Value {
        Value::Str(t.clone())
    }
    fn json(t: &String, _m: bool) -> Json {
        Json::from(t.as_str())
    }
}

/// Normalise path separators for the current platform (`OptionDir.get`).
fn normalize_separators(s: &str) -> String {
    if cfg!(windows) {
        s.replace('/', "\\")
    } else {
        s.replace('\\', "/")
    }
}

/// `OptionDir`: a path stored as given, separators normalised for the platform.
#[derive(Debug)]
pub struct Dir;
impl Kind for Dir {
    type T = PathBuf;
    type Def = &'static str;
    fn make(d: &'static str) -> PathBuf {
        PathBuf::from(normalize_separators(d))
    }
    fn parse(v: &Value, c: &Constraint) -> Option<PathBuf> {
        let s = apply_str_norm(c.norm, v.to_joined().trim().to_owned())?;
        Some(PathBuf::from(normalize_separators(&s)))
    }
    fn render(t: &PathBuf) -> Value {
        Value::Str(t.to_string_lossy().into_owned())
    }
    fn json(t: &PathBuf, _m: bool) -> Json {
        Json::from(t.to_string_lossy().as_ref())
    }
}

/// Split a plain string into list items: whitespace split when it has neither
/// quotes nor commas, otherwise sabnzbd's `RE_PARAMFINDER`.
pub(crate) fn split_list_string(s: &str) -> Vec<String> {
    if !s.contains('"') && !s.contains(',') {
        return s.split_whitespace().map(str::to_owned).collect();
    }
    // '.*?' | ".*?" | [^'",\s][^,]*
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < s.len() {
        let Some(c) = s[pos..].chars().next() else {
            break;
        };
        if c == '\'' || c == '"' {
            if let Some(off) = s[pos + 1..].find(c) {
                let end = pos + 1 + off + 1;
                out.push(s[pos..end].to_owned());
                pos = end;
                continue;
            }
            pos += 1;
            continue;
        }
        if c == ',' || c.is_whitespace() {
            pos += c.len_utf8();
            continue;
        }
        let end = s[pos..].find(',').map_or(s.len(), |o| pos + o);
        out.push(s[pos..end].to_owned());
        pos = end;
    }
    out
}

fn list_items(v: &Value) -> Vec<String> {
    match v {
        Value::List(l) => l.clone(),
        Value::Str(s) => split_list_string(s),
    }
}

/// `OptionList`.
#[derive(Debug)]
pub struct List;
impl Kind for List {
    type T = Vec<String>;
    type Def = &'static [&'static str];
    fn make(d: &'static [&'static str]) -> Vec<String> {
        d.iter().map(|s| (*s).to_owned()).collect()
    }
    fn parse(v: &Value, c: &Constraint) -> Option<Vec<String>> {
        apply_list_norm(c.norm, list_items(v))
    }
    fn render(t: &Vec<String>) -> Value {
        Value::List(t.clone())
    }
    fn json(t: &Vec<String>, _m: bool) -> Json {
        Json::from(t.clone())
    }
}

/// A list written as one `", "`-joined string (category `newzbin`).
#[derive(Debug)]
pub struct TagList;
impl Kind for TagList {
    type T = Vec<String>;
    type Def = &'static [&'static str];
    fn make(d: &'static [&'static str]) -> Vec<String> {
        d.iter().map(|s| (*s).to_owned()).collect()
    }
    fn parse(v: &Value, c: &Constraint) -> Option<Vec<String>> {
        List::parse(v, c)
    }
    fn render(t: &Vec<String>) -> Value {
        Value::Str(t.join(", "))
    }
    fn json(t: &Vec<String>, _m: bool) -> Json {
        Json::from(t.join(", "))
    }
}

/// `OptionPassword`: stored plaintext, `!!!encoded!!!` decoded on read, masked in the API.
#[derive(Debug)]
pub struct Password;
impl Kind for Password {
    type T = Secret;
    type Def = &'static str;
    fn make(d: &'static str) -> Secret {
        Secret::new(d)
    }
    fn parse(v: &Value, _c: &Constraint) -> Option<Secret> {
        let s = v.to_joined();
        if !s.is_empty() && s.chars().all(|c| c == '*') {
            return None;
        }
        Some(Secret::new(decode_password(&s)))
    }
    fn ignores(v: &Value) -> bool {
        let s = v.to_joined();
        !s.is_empty() && s.chars().all(|c| c == '*')
    }
    fn render(t: &Secret) -> Value {
        Value::Str(t.expose().to_owned())
    }
    fn json(t: &Secret, mask: bool) -> Json {
        if mask {
            Json::from(if t.is_empty() { "" } else { "**********" })
        } else {
            Json::from(t.expose())
        }
    }
}

/// A plain string option holding a secret (API keys, tokens): like [`Str`] but
/// redacted in `Debug`. Not masked in the API (sabnzbd shows these).
#[derive(Debug)]
pub struct SecretStr;
impl Kind for SecretStr {
    type T = Secret;
    type Def = &'static str;
    fn make(d: &'static str) -> Secret {
        Secret::new(d)
    }
    fn parse(v: &Value, c: &Constraint) -> Option<Secret> {
        Str::parse(v, c).map(Secret::new)
    }
    fn render(t: &Secret) -> Value {
        Value::Str(t.expose().to_owned())
    }
    fn json(t: &Secret, _m: bool) -> Json {
        Json::from(t.expose())
    }
}

/// Priority stored as an integer, mapped to [`Priority`].
#[derive(Debug)]
pub struct PriorityK;
impl Kind for PriorityK {
    type T = Priority;
    type Def = Priority;
    const RESET_ON_INVALID: bool = true;
    fn make(d: Priority) -> Priority {
        d
    }
    fn parse(v: &Value, c: &Constraint) -> Option<Priority> {
        as_scalar(v)
            .and_then(python_int)
            .map(|n| Priority::from_i64(c.clamp_int(n)))
    }
    fn render(t: &Priority) -> Value {
        Value::Str(t.as_i64().to_string())
    }
    fn json(t: &Priority, _m: bool) -> Json {
        Json::from(t.as_i64())
    }
}

/// Post-processing string mapped to [`PostProc`].
#[derive(Debug)]
pub struct PpK;
impl Kind for PpK {
    type T = PostProc;
    type Def = PostProc;
    fn make(d: PostProc) -> PostProc {
        d
    }
    fn parse(v: &Value, _c: &Constraint) -> Option<PostProc> {
        Some(PostProc::parse(&v.to_joined()))
    }
    fn render(t: &PostProc) -> Value {
        Value::Str(t.as_str().to_owned())
    }
    fn json(t: &PostProc, _m: bool) -> Json {
        Json::from(t.as_str())
    }
}

/// `ssl_verify` integer mapped to [`SslVerify`].
#[derive(Debug)]
pub struct SslVerifyK;
impl Kind for SslVerifyK {
    type T = SslVerify;
    type Def = SslVerify;
    const RESET_ON_INVALID: bool = true;
    fn make(d: SslVerify) -> SslVerify {
        d
    }
    fn parse(v: &Value, _c: &Constraint) -> Option<SslVerify> {
        as_scalar(v).and_then(python_int).map(SslVerify::from_i64)
    }
    fn render(t: &SslVerify) -> Value {
        Value::Str(t.as_i64().to_string())
    }
    fn json(t: &SslVerify, _m: bool) -> Json {
        Json::from(t.as_i64())
    }
}

/// List of integers mapped to [`SortType`]s (written as ints, e.g. `1,`).
#[derive(Debug)]
pub struct SortTypes;
impl Kind for SortTypes {
    type T = Vec<SortType>;
    type Def = Vec<SortType>;
    fn make(d: Vec<SortType>) -> Vec<SortType> {
        d
    }
    fn parse(v: &Value, _c: &Constraint) -> Option<Vec<SortType>> {
        Some(
            list_items(v)
                .iter()
                .filter_map(|s| python_int(s))
                .map(SortType::from_i64)
                .collect(),
        )
    }
    fn render(t: &Vec<SortType>) -> Value {
        Value::List(t.iter().map(|s| s.as_i64().to_string()).collect())
    }
    fn json(t: &Vec<SortType>, _m: bool) -> Json {
        Json::from(t.iter().map(|s| s.as_i64()).collect::<Vec<_>>())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(x: &str) -> Value {
        Value::Str(x.to_owned())
    }

    #[test]
    fn bool_quirks() {
        let c = Constraint::NONE;
        for (raw, want) in [
            ("1", true),
            ("0", false),
            ("", false),
            ("true", false),
            ("True", false),
            ("yes", false),
            ("on", false),
            ("2", true),
            ("-1", true),
            (" 1 ", true),
            ("+1", true),
            ("1_0", true),
            ("1.0", false),
            ("0x1", false),
        ] {
            assert_eq!(Bool::parse(&s(raw), &c), Some(want), "{raw:?}");
        }
        assert_eq!(Bool::parse(&Value::List(vec!["1".into()]), &c), Some(false));
        assert_eq!(Bool::render(&true), s("1"));
    }

    #[test]
    fn int_clamps_and_invalid() {
        let c = Constraint::NONE.min(10).max(20);
        assert_eq!(Int::parse(&s("15"), &c), Some(15));
        assert_eq!(Int::parse(&s("99"), &c), Some(20));
        assert_eq!(Int::parse(&s("-5"), &c), Some(10));
        assert_eq!(Int::parse(&s("1.5"), &c), None);
        assert_eq!(Int::parse(&s("abc"), &c), None);
        assert_eq!(Int::parse(&s(""), &c), None);
    }

    #[test]
    fn float_clamps() {
        let c = Constraint::NONE.fmin(100.0).fmax(200.0);
        assert_eq!(Float::parse(&s("100.2"), &c), Some(100.2));
        assert_eq!(Float::parse(&s("50"), &c), Some(100.0));
        assert_eq!(Float::render(&100.2), s("100.2"));
        assert_eq!(Float::render(&100.0), s("100.0"));
        assert_eq!(Float::parse(&s("x"), &c), None);
    }

    #[test]
    fn str_strip_and_norms() {
        let c = Constraint::NONE;
        assert_eq!(Str::parse(&s("  hi  "), &c).as_deref(), Some("hi"));
        assert_eq!(
            Str::parse(&s("  hi  "), &Constraint::NONE.no_strip()).as_deref(),
            Some("  hi  ")
        );
        assert_eq!(
            Str::parse(&s("abc/"), &Constraint::NONE.url_base()).as_deref(),
            Some("/abc")
        );
        assert_eq!(
            Str::parse(&s(""), &Constraint::NONE.url_base()).as_deref(),
            Some("")
        );
        assert_eq!(Str::parse(&s("0"), &Constraint::NONE.permissions()), None);
        assert_eq!(Str::parse(&s("9"), &Constraint::NONE.permissions()), None);
        assert_eq!(
            Str::parse(&s("755"), &Constraint::NONE.permissions()).as_deref(),
            Some("755")
        );
        assert_eq!(
            Str::parse(&s(""), &Constraint::NONE.default_if_empty("logs")).as_deref(),
            Some("logs")
        );
        assert_eq!(
            Str::parse(&Value::List(vec!["a".into(), "b".into()]), &c).as_deref(),
            Some("a, b")
        );
    }

    #[test]
    fn list_splitting() {
        assert_eq!(split_list_string("a b  c"), ["a", "b", "c"]);
        assert_eq!(split_list_string(""), Vec::<String>::new());
        assert_eq!(split_list_string("a, b"), ["a", "b"]);
        assert_eq!(split_list_string("'a b', c"), ["'a b'", "c"]);
        assert_eq!(split_list_string("a b, c d"), ["a b", "c d"]);
    }

    #[test]
    fn list_norms() {
        let c = Constraint::NONE.lower_ext();
        let v = Value::List(vec![" .EXE ".into(), "Nfo".into()]);
        assert_eq!(List::parse(&v, &c), Some(vec!["exe".into(), "nfo".into()]));
        let c = Constraint::NONE.cleanup();
        let v = Value::List(vec![".TMP".into(), "Images/*".into(), " Thumbs.db ".into()]);
        assert_eq!(
            List::parse(&v, &c),
            Some(vec!["tmp".into(), "images/*".into(), "thumbs.db".into()])
        );
        let c = Constraint::NONE.single_tag();
        let v = Value::List(vec!["TV".into(), ">".into(), "HD".into()]);
        assert_eq!(List::parse(&v, &c), Some(vec!["TV > HD".into()]));
        let c = Constraint::NONE.feed_uris();
        assert_eq!(List::parse(&Value::List(vec![" ".into()]), &c), None);
    }

    #[test]
    fn password_stars_ignored_and_encoded_decoded() {
        let c = Constraint::NONE;
        assert_eq!(Password::parse(&s("**********"), &c), None);
        assert!(Password::ignores(&s("***")));
        assert!(!Password::ignores(&s("")));
        assert_eq!(Password::parse(&s(""), &c), Some(Secret::default()));
        assert_eq!(
            Password::parse(&s("!!!encoded!!!7061737323"), &c)
                .map(|p| p.expose().to_owned())
                .as_deref(),
            Some("pass#")
        );
        assert_eq!(
            Password::json(&Secret::new("x"), true),
            Json::from("**********")
        );
        assert_eq!(Password::json(&Secret::default(), true), Json::from(""));
    }

    #[test]
    fn python_int_cases() {
        assert_eq!(python_int("12"), Some(12));
        assert_eq!(python_int("-0"), Some(0));
        assert_eq!(python_int("_1"), None);
        assert_eq!(python_int("1__0"), None);
        assert_eq!(python_int(""), None);
        assert_eq!(python_int("99999999999999999999"), None);
    }
}
