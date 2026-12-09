//! Job names, embedded passwords and filesystem-safe names.
//!
//! Behaviour follows the job-naming rules of `docs/spec/engine.md` §1.6:
//! passwords and categories embedded in NZB names, and file/folder name
//! sanitising.

use unicode_normalization::UnicodeNormalization;

/// Default maximum length in bytes of a file name (sabnzbd `DEF_FILE_MAX`).
pub const DEFAULT_FILE_MAX: usize = 255 - 10;
/// Default maximum length in bytes of a job folder name (sabnzbd `DEF_FOLDER_MAX`).
pub const DEFAULT_FOLDER_MAX: usize = 256 - 10;
const EXTENSION_MAX: usize = 20;

const WINDOWS_DEVICES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Which characters and lengths the target filesystem tolerates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FsRules {
    /// Also replace characters Windows rejects and rename reserved device names
    /// (sabnzbd's `sanitize_safe`, always on for Windows).
    pub windows_safe: bool,
    /// Replace `:` in file names (par2 on macOS mangles it; implied by `windows_safe`).
    pub replace_colon: bool,
    /// Maximum file name length in bytes.
    pub max_file_len: usize,
    /// Maximum folder name length in bytes (sabnzbd option `max_foldername_length`).
    pub max_folder_len: usize,
}

impl Default for FsRules {
    fn default() -> Self {
        Self {
            windows_safe: cfg!(windows),
            replace_colon: cfg!(target_os = "macos"),
            max_file_len: DEFAULT_FILE_MAX,
            max_folder_len: DEFAULT_FOLDER_MAX,
        }
    }
}

impl FsRules {
    /// Strictest rules; produces names valid on every common filesystem.
    pub fn strict() -> Self {
        Self {
            windows_safe: true,
            replace_colon: true,
            ..Self::default()
        }
    }
}

/// Split off the extension like Python's `os.path.splitext`: leading dots of the last
/// path component do not start an extension. The extension includes its dot.
pub(crate) fn splitext(name: &str) -> (&str, &str) {
    let sep = name.rfind('/').map_or(0, |i| i + 1);
    let Some(dot) = name.rfind('.') else {
        return (name, "");
    };
    if dot < sep {
        return (name, "");
    }
    // A name made only of leading dots has no extension.
    if name[sep..dot].bytes().all(|b| b == b'.') {
        return (name, "");
    }
    name.split_at(dot)
}

/// Truncate to at most `max` bytes on a char boundary.
fn limit_bytes(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn replace_win_devices(name: String) -> String {
    let lower = name.to_lowercase();
    let mut name = name;
    if WINDOWS_DEVICES
        .iter()
        .any(|d| lower == *d || lower.strip_prefix(d).is_some_and(|r| r.starts_with('.')))
    {
        name.insert(0, '_');
    }
    if lower.starts_with("$mft") {
        name = name.replacen('$', "S", 1);
    }
    name
}

fn replace_illegal(s: &str, extra: &[char], windows: bool) -> String {
    s.chars()
        .map(|c| {
            let bad = c == '\0'
                || c == '/'
                || extra.contains(&c)
                || (windows
                    && (matches!(c, '\\' | '<' | '>' | '?' | '*' | '|' | '"' | ':')
                        || ('\u{1}'..='\u{1f}').contains(&c)));
            if bad { '_' } else { c }
        })
        .collect()
}

/// Make a file name safe: NFC-normalise, replace illegal characters with `_`, truncate to
/// the length limit keeping the extension, lowercase a `.par2` extension.
///
/// An empty input stays empty; any other input yields a non-empty single path component
/// (`"unknown"` for blank input and for the unsafe names `.`, `..` and the job admin
/// folder `__ADMIN__`, a divergence from sabnzbd which lets those through).
pub fn sanitize_filename(name: &str, rules: &FsRules) -> String {
    if name.is_empty() {
        return String::new();
    }
    let normalized: String = name.nfc().collect();
    let extra: &[char] = if rules.replace_colon && !rules.windows_safe {
        &[':']
    } else {
        &[]
    };
    let mut out = replace_illegal(normalized.trim(), extra, rules.windows_safe);
    if rules.windows_safe {
        out = replace_win_devices(out);
    }
    if out.is_empty() {
        out = "unknown".to_owned();
    }

    let (base, ext) = splitext(&out);
    let (mut base, mut ext) = (base.to_owned(), ext.to_owned());
    if out.len() > rules.max_file_len {
        ext = limit_bytes(&ext, EXTENSION_MAX).to_owned();
        base = limit_bytes(&base, rules.max_file_len.saturating_sub(ext.len())).to_owned();
    }
    if ext.eq_ignore_ascii_case(".par2") {
        ext = ".par2".to_owned();
    }
    let out = base + &ext;
    if is_unsafe_component(&out) {
        return "unknown".to_owned();
    }
    out
}

/// Name of the per-job admin folder that downloaded names must never point into.
pub const JOB_ADMIN: &str = "__ADMIN__";

fn is_unsafe_component(s: &str) -> bool {
    s.is_empty() || s == "." || s == ".." || s.eq_ignore_ascii_case(JOB_ADMIN)
}

/// Sanitise a relative path whose parts are separated by `/` (par2 names may point into
/// sub-directories). Each part is sanitised on its own; empty, `.`, `..` and admin-folder
/// parts are dropped, so the result is always local to the job folder. Returns
/// `"unknown"` when nothing is left. The result uses `/` separators.
pub fn sanitize_path(name: &str, rules: &FsRules) -> String {
    let parts: Vec<String> = name
        .split('/')
        .filter(|p| !is_unsafe_component(p.trim()))
        .map(|p| sanitize_filename(p, rules))
        .collect();
    if parts.is_empty() {
        "unknown".to_owned()
    } else {
        parts.join("/")
    }
}

/// Make a job folder name safe: like [`sanitize_filename`] but `:` and `"` are always
/// replaced, the length limit is `max_folder_len` and trailing dots/spaces are removed.
///
/// Divergence: sabnzbd returns `.` and `..` unchanged; we map them to `unknown`.
pub fn sanitize_foldername(name: &str, rules: &FsRules) -> String {
    if name.is_empty() {
        return String::new();
    }
    let normalized: String = name.nfc().collect();
    let mut out = replace_illegal(normalized.trim(), &[':', '"'], rules.windows_safe);
    if rules.windows_safe {
        out = replace_win_devices(out);
    }
    if out.len() >= rules.max_folder_len {
        out = limit_bytes(&out, rules.max_folder_len).to_owned();
    }
    loop {
        let trimmed = out.trim().trim_end_matches('.');
        if trimmed.len() == out.len() {
            break;
        }
        out = trimmed.to_owned();
    }
    if out.is_empty() || out == "." || out == ".." {
        out = "unknown".to_owned();
    }
    out
}

/// Remove trailing `.nzb`, `.par`, `.par2` (repeatedly, case-insensitive).
fn strip_extensions(name: &str) -> &str {
    let mut name = name;
    loop {
        let (base, ext) = splitext(name);
        if matches!(ext.to_ascii_lowercase().as_str(), ".nzb" | ".par" | ".par2") {
            name = base;
        } else {
            return name;
        }
    }
}

/// Trim the separators that surround an embedded password.
fn trim_separators(s: &str) -> &str {
    s.trim_matches(['.', ' '])
}

/// The ways a password can be written into a job name.
#[derive(Clone, Copy, Debug)]
enum Notation {
    /// `name / secret`: a slash with a space on each side.
    SpacedSlash,
    /// `name/secret`, only considered while the slash comes before any `{{`.
    EarlySlash,
    /// `name password=secret`.
    Keyword,
    /// `name{{secret}}`, up to the last `}}`.
    Braces,
    /// `name/secret` with the slash anywhere (after a `{{`, say).
    AnySlash,
}

const KEYWORD: &str = "password=";

/// Byte positions of the markers that can introduce a password.
#[derive(Debug)]
struct Markers {
    /// First `/`, unless it is the very first character.
    slash: Option<usize>,
    /// First `{{` that is not at the very start (a leading `{{` names a category).
    braces: Option<usize>,
    /// Last `}}`.
    closing: Option<usize>,
    /// First `password=`.
    keyword: Option<usize>,
}

impl Markers {
    fn find(text: &str) -> Self {
        let skip = text.chars().next().map_or(0, char::len_utf8);
        Self {
            slash: text.find('/').filter(|&i| i > 0),
            braces: text[skip..].find("{{").map(|i| i + skip),
            closing: text.rfind("}}"),
            keyword: text.find(KEYWORD),
        }
    }

    /// The first slash, if it precedes any `{{` and no `password=` occurs.
    fn early_slash(&self) -> Option<usize> {
        self.slash
            .filter(|&s| self.braces.is_none_or(|b| s < b) && self.keyword.is_none())
    }
}

impl Notation {
    const ORDER: [Self; 5] = [
        Self::SpacedSlash,
        Self::EarlySlash,
        Self::Keyword,
        Self::Braces,
        Self::AnySlash,
    ];

    /// Where this notation splits `text`: `(name end, password start, password end)`.
    fn locate(self, text: &str, m: &Markers) -> Option<(usize, usize, usize)> {
        match self {
            Self::SpacedSlash => {
                let s = m.early_slash()?;
                let spaced = text[..s].ends_with(' ') && text[s + 1..].starts_with(' ');
                spaced.then_some((s - 1, s + 2, text.len()))
            }
            Self::EarlySlash => m.early_slash().map(|s| (s, s + 1, text.len())),
            Self::Keyword => m
                .keyword
                .filter(|&k| k > 0)
                .map(|k| (k, k + KEYWORD.len(), text.len())),
            Self::Braces => {
                let (open, close) = (m.braces?, m.closing?);
                (close > open).then_some((open, open + 2, close))
            }
            Self::AnySlash => m.slash.map(|s| (s, s + 1, text.len())),
        }
    }
}

/// Split an embedded password off a job name.
///
/// After removing `.nzb`/`.par`/`.par2` suffixes, the notations are tried in
/// this order and the first that leaves a non-blank name wins:
/// `name / secret` and `name/secret` (only when that slash comes before any
/// `{{` and the text has no `password=`), `name password=secret`,
/// `name{{secret}}` (up to the last `}}`), and finally `name/secret` with
/// the slash anywhere. A leading `/` or `{{` never starts a password.
/// Names containing `http://` or `https://` are returned unchanged.
///
/// The name is trimmed of surrounding dots and spaces; the password is
/// returned as written.
pub fn scan_password(name: &str) -> (String, Option<String>) {
    if name.contains("http://") || name.contains("https://") {
        return (name.to_owned(), None);
    }
    let text = strip_extensions(name);
    let markers = Markers::find(text);
    Notation::ORDER
        .iter()
        .filter_map(|n| n.locate(text, &markers))
        .find_map(|(name_end, pw_start, pw_end)| {
            let job = trim_separators(&text[..name_end]);
            (!job.is_empty()).then(|| (job.to_owned(), Some(text[pw_start..pw_end].to_owned())))
        })
        .unwrap_or_else(|| (text.to_owned(), None))
}

/// Split a leading `{{category}}` prefix off a name.
fn split_category(name: &str) -> (&str, Option<&str>) {
    if let Some(rest) = name.strip_prefix("{{")
        && let Some(end) = rest.find("}}")
        && end > 0
    {
        return (rest[end + 2..].trim(), Some(rest[..end].trim()));
    }
    (name, None)
}

/// What a queued job is called, derived from an NZB file name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobName {
    /// Folder-safe job name (the `{{password}}`, extension and category parts removed).
    pub name: String,
    /// Password embedded in the file name, if any (not sanitised).
    pub password: Option<String>,
    /// Category from a `{{category}}name.nzb` prefix, if any.
    pub category: Option<String>,
}

impl JobName {
    /// Derive the job name with default [`FsRules`].
    ///
    /// ```
    /// use fenzbd_nzb::JobName;
    /// let j = JobName::from_filename("My.Release{{secret}}.nzb.gz");
    /// assert_eq!(j.name, "My.Release");
    /// assert_eq!(j.password.as_deref(), Some("secret"));
    /// ```
    pub fn from_filename(filename: &str) -> Self {
        Self::from_filename_with(filename, &FsRules::default())
    }

    /// Derive the job name with explicit [`FsRules`].
    ///
    /// Steps: take the final path component, drop compression suffixes (`.gz`, `.bz2`,
    /// `.zip`), split a `{{category}}` prefix, split the password, strip `.nzb`/`.par2`,
    /// and sanitise the name as a folder name.
    pub fn from_filename_with(filename: &str, rules: &FsRules) -> Self {
        // Drop directories (either separator); a password may legitimately contain '/'
        // only in names passed through `from_job_name`, not in upload filenames.
        let base = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
        let mut base = base;
        for suffix in [".gz", ".bz2", ".zip"] {
            if base.len() > suffix.len() && base.to_ascii_lowercase().ends_with(suffix) {
                base = &base[..base.len() - suffix.len()];
            }
        }
        Self::from_job_name_with(base, rules)
    }

    /// Like [`from_filename`](Self::from_filename) for a user-supplied job name such as the
    /// API's `nzbname` parameter: no directory or compression handling, so `/` stays
    /// available as the password separator.
    pub fn from_job_name(name: &str) -> Self {
        Self::from_job_name_with(name, &FsRules::default())
    }

    /// [`from_job_name`](Self::from_job_name) with explicit rules.
    pub fn from_job_name_with(name: &str, rules: &FsRules) -> Self {
        let (name, category) = split_category(name);
        let (name, password) = scan_password(name);
        Self {
            name: sanitize_foldername(name.trim(), rules),
            password,
            category: category.map(str::to_owned),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_password_notations() {
        let cases: &[(&str, &str, Option<&str>)] = &[
            // braces
            ("holiday_clips{{s3same}}", "holiday_clips", Some("s3same")),
            ("report_q3{{k3y}}_[2024-10]", "report_q3", Some("k3y")),
            ("plain_job_name", "plain_job_name", None),
            ("twice{{one}}-{{two}}", "twice", Some("one}}-{{two")),
            ("ヘルプ", "ヘルプ", None),
            ("Garden Notes {{hidden}}", "Garden Notes", Some("hidden")),
            ("Sample {{hidden}}.nzb", "Sample", Some("hidden")),
            ("Outer{{in{{ner}}", "Outer", Some("in{{ner")),
            ("Время}}{{Пароль}}", "Время}}", Some("Пароль")),
            // a leading `{{` is not a password marker
            ("{{Label{{Code}}", "{{Label", Some("Code")),
            // slash forms
            ("Album/xYz", "Album", Some("xYz")),
            ("Album/xYz.par2", "Album", Some("xYz")),
            ("/Album", "/Album", None),
            ("Album/Key{{Part}}", "Album", Some("Key{{Part}}")),
            ("Album / Key{{Part}}", "Album", Some("Key{{Part}}")),
            ("Album / Key{{Part}}.NZB", "Album", Some("Key{{Part}}")),
            ("שלום/כלמה סודית", "שלום", Some("כלמה סודית")),
            ("שלום{{כלמה סודית}}", "שלום", Some("כלמה סודית")),
            // keyword
            ("tệp mới password=khóa_bí", "tệp mới", Some("khóa_bí")),
            ("password=OnlyTheName", "password=OnlyTheName", None),
            ("Batch password=Abc.par2", "Batch", Some("Abc")),
            // closing before opening: no password
            ("Odd}}Order{{X", "Odd}}Order{{X", None),
            // nothing left of the slash once dots are trimmed
            ("./Data", "./Data", None),
            // a slash after `{{` only counts when nothing else matched
            ("Name{{x/y", "Name{{x", Some("y")),
            // `password=` disables the early slash forms
            ("a/b password=c", "a/b", Some("c")),
        ];
        for (arg, name, pw) in cases {
            assert_eq!(
                scan_password(arg),
                ((*name).to_owned(), pw.map(str::to_owned)),
                "input: {arg}"
            );
        }
    }

    #[test]
    fn scan_password_urls_untouched() {
        assert_eq!(
            scan_password("https://x.org/a{{b}}.nzb"),
            ("https://x.org/a{{b}}.nzb".to_owned(), None)
        );
    }

    #[test]
    fn splitext_matches_python() {
        assert_eq!(splitext("a.nzb"), ("a", ".nzb"));
        assert_eq!(splitext(".nzb"), (".nzb", ""));
        assert_eq!(splitext("..nzb"), ("..nzb", ""));
        assert_eq!(splitext("a.b.c"), ("a.b", ".c"));
        assert_eq!(splitext("dir.x/file"), ("dir.x/file", ""));
        assert_eq!(splitext("noext"), ("noext", ""));
        assert_eq!(splitext("a."), ("a", "."));
    }

    fn unix() -> FsRules {
        FsRules {
            windows_safe: false,
            replace_colon: false,
            ..FsRules::default()
        }
    }

    #[test]
    fn filename_sanitising() {
        let r = unix();
        assert_eq!(sanitize_filename("a/b\0c.txt", &r), "a_b_c.txt");
        assert_eq!(sanitize_filename("  x.txt  ", &r), "x.txt");
        assert_eq!(sanitize_filename("a:b?.txt", &r), "a:b?.txt");
        assert_eq!(sanitize_filename("   ", &r), "unknown");
        assert_eq!(sanitize_filename("", &r), "");
        assert_eq!(sanitize_filename("X.PAR2", &r), "X.par2");
        assert_eq!(sanitize_filename("x.Rar", &r), "x.Rar");
        // NFC normalisation: e + combining acute -> e-acute
        assert_eq!(sanitize_filename("e\u{301}.txt", &r), "\u{e9}.txt");
    }

    #[test]
    fn unsafe_names_are_neutralised() {
        let r = unix();
        for n in [".", "..", "__ADMIN__", "__admin__", " .. "] {
            assert_eq!(sanitize_filename(n, &r), "unknown", "{n:?}");
        }
        assert_eq!(sanitize_filename("...", &r), "...");
    }

    #[test]
    fn subpath_sanitising() {
        let r = unix();
        assert_eq!(sanitize_path("a/b/c.txt", &r), "a/b/c.txt");
        assert_eq!(sanitize_path("/abs/../../x/./y", &r), "abs/x/y");
        assert_eq!(sanitize_path("__ADMIN__/pickle", &r), "pickle");
        assert_eq!(sanitize_path("a/__admin__/b", &r), "a/b");
        assert_eq!(sanitize_path("", &r), "unknown");
        assert_eq!(sanitize_path("../..", &r), "unknown");
        assert_eq!(sanitize_path("a\0b/c:d", &r), "a_b/c:d");
        assert_eq!(sanitize_path("x/Y.PAR2", &r), "x/Y.par2");
        assert_eq!(sanitize_path("dir/ /f", &r), "dir/f");
    }

    #[test]
    fn filename_platform_rules() {
        let w = FsRules::strict();
        assert_eq!(sanitize_filename("a:b?*<>|\"\\.txt", &w), "a_b_______.txt");
        assert_eq!(sanitize_filename("aux.txt", &w), "_aux.txt");
        assert_eq!(sanitize_filename("txt.aux", &w), "txt.aux");
        assert_eq!(sanitize_filename("$MFT", &w), "SMFT");
        let mac = FsRules {
            replace_colon: true,
            ..unix()
        };
        assert_eq!(sanitize_filename("a:b.txt", &mac), "a_b.txt");
    }

    #[test]
    fn filename_length_limit_keeps_extension() {
        let r = unix();
        let long = format!("{}.mkv", "a".repeat(400));
        let out = sanitize_filename(&long, &r);
        assert_eq!(out.len(), DEFAULT_FILE_MAX);
        assert!(out.ends_with(".mkv"));
        // multibyte names are cut on a char boundary
        let long = format!("{}.mkv", "é".repeat(300));
        let out = sanitize_filename(&long, &r);
        assert!(out.len() <= DEFAULT_FILE_MAX);
        assert!(out.ends_with(".mkv"));
        // absurdly long extension is clamped
        let long = format!("a.{}", "b".repeat(300));
        assert!(sanitize_filename(&long, &r).len() <= DEFAULT_FILE_MAX);
    }

    #[test]
    fn foldername_sanitising() {
        let r = unix();
        assert_eq!(sanitize_foldername("a:b\"c/d", &r), "a_b_c_d");
        assert_eq!(sanitize_foldername("name. . ", &r), "name");
        assert_eq!(sanitize_foldername("  ...  ", &r), "unknown");
        assert_eq!(sanitize_foldername("..", &r), "unknown");
        assert_eq!(sanitize_foldername(".hidden", &r), ".hidden");
        assert_eq!(sanitize_foldername("", &r), "");
        let long = "x".repeat(500);
        assert_eq!(sanitize_foldername(&long, &r).len(), DEFAULT_FOLDER_MAX);
        let small = FsRules {
            max_folder_len: 20,
            ..unix()
        };
        assert_eq!(sanitize_foldername(&"y".repeat(50), &small).len(), 20);
        assert_eq!(sanitize_foldername("con", &FsRules::strict()), "_con");
    }

    #[test]
    fn job_names_from_filenames() {
        let r = unix();
        let j = |f: &str| JobName::from_filename_with(f, &r);
        assert_eq!(
            j("Movie.2020.nzb"),
            JobName {
                name: "Movie.2020".into(),
                password: None,
                category: None
            }
        );
        assert_eq!(j("Movie.2020.nzb.gz").name, "Movie.2020");
        assert_eq!(j("Movie.2020.nzb.bz2").name, "Movie.2020");
        assert_eq!(j("/tmp/up/Movie.2020.nzb").name, "Movie.2020");
        assert_eq!(j("C:\\up\\Movie.2020.nzb").name, "Movie.2020");
        let p = j("Show{{s3cret}}.nzb");
        assert_eq!(
            (p.name.as_str(), p.password.as_deref()),
            ("Show", Some("s3cret"))
        );
        let p = j("Show password=abc.nzb");
        assert_eq!(
            (p.name.as_str(), p.password.as_deref()),
            ("Show", Some("abc"))
        );
        let p = j("{{tv}}Show{{pw}}.nzb");
        assert_eq!(p.category.as_deref(), Some("tv"));
        assert_eq!(
            (p.name.as_str(), p.password.as_deref()),
            ("Show", Some("pw"))
        );
        assert_eq!(j("trailing dots...nzb").name, "trailing dots");
        assert_eq!(j("a:b.nzb").name, "a_b");
        assert_eq!(j(".nzb").name, ".nzb");
        assert_eq!(j("").name, "");
    }

    #[test]
    fn job_name_from_api_name_keeps_slash_password() {
        let r = unix();
        let p = JobName::from_job_name_with("Album / Key{{Part}}", &r);
        assert_eq!(p.name, "Album");
        assert_eq!(p.password.as_deref(), Some("Key{{Part}}"));
    }
}
