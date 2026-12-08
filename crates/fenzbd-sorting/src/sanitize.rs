//! File and folder name sanitisation.
//!
//! Mirrors sabnzbd's `sanitize_filename` / `sanitize_foldername`: illegal characters become `_`,
//! reserved Windows device names get a `_` prefix (when "safe" mode is on), over-long names are
//! truncated (keeping the extension for files) and folder names never end in a dot or space.

use unicode_normalization::UnicodeNormalization;

/// Default maximum folder name length in bytes (sabnzbd `DEF_FOLDER_MAX`).
pub const DEFAULT_MAX_FOLDER_LEN: usize = 256 - 10;
/// Default maximum file name length in bytes (sabnzbd `DEF_FILE_MAX`).
pub const DEFAULT_MAX_FILE_LEN: usize = 255 - 10;
/// Maximum extension length kept when truncating a file name (sabnzbd `DEX_FILE_EXTENSION_MAX`).
const MAX_EXTENSION_LEN: usize = 20;

const WIN_DEVICES: [&str; 22] = [
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// Knobs for [`sanitize_filename_with`] and [`sanitize_foldername_with`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SanitizeOptions {
    /// Also strip everything Windows dislikes (`\ / < > ? * | " :`, control chars, device names).
    /// On by default on Windows; corresponds to sabnzbd's `sanitize_safe`.
    pub windows_safe: bool,
    /// Treat `:` as illegal in file names (macOS compensates for par2 quirks this way).
    pub colon_illegal: bool,
    /// Folder names with at least this many bytes are truncated to this many bytes.
    pub max_folder_len: usize,
    /// File names longer than this many bytes are truncated, keeping the extension.
    pub max_file_len: usize,
}

impl Default for SanitizeOptions {
    fn default() -> Self {
        Self {
            windows_safe: cfg!(windows),
            colon_illegal: cfg!(target_os = "macos"),
            max_folder_len: DEFAULT_MAX_FOLDER_LEN,
            max_file_len: DEFAULT_MAX_FILE_LEN,
        }
    }
}

fn is_win_illegal(c: char) -> bool {
    matches!(c, '\\' | '/' | '<' | '>' | '?' | '*' | '|' | '"' | ':')
        || ('\u{1}'..='\u{1f}').contains(&c)
}

/// Prefix reserved Windows device names with `_` and defuse `$MFT`.
fn replace_win_devices(name: String) -> String {
    let lower = name.to_lowercase();
    let mut name = name;
    for dev in WIN_DEVICES {
        if lower == dev || lower.starts_with(&format!("{dev}.")) {
            name.insert(0, '_');
            break;
        }
    }
    if lower.starts_with("$mft") {
        name = name.replacen('$', "S", 1);
    }
    name
}

/// Truncate to at most `max` bytes without splitting a character.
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

/// Split into (stem, extension-with-dot) like Python's `os.path.splitext`.
pub(crate) fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && name[..i].chars().any(|c| c != '.') => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// Sanitise a file name with platform defaults. See [`sanitize_filename_with`].
#[must_use]
pub fn sanitize_filename(name: &str) -> String {
    sanitize_filename_with(name, &SanitizeOptions::default())
}

/// Return `name` with illegal characters replaced by `_`.
///
/// `/` and NUL are always replaced. The result is never empty (empty input stays empty, but input
/// that sanitises to nothing becomes `unknown`), is NFC normalised, and is truncated to
/// [`SanitizeOptions::max_file_len`] bytes while preserving the extension. A `.par2` extension is
/// forced to lowercase.
#[must_use]
pub fn sanitize_filename_with(name: &str, opts: &SanitizeOptions) -> String {
    if name.is_empty() {
        return String::new();
    }
    let name: String = name.nfc().collect();
    let mut out: String = name
        .trim()
        .chars()
        .map(|c| {
            let bad = c == '\0'
                || c == '/'
                || (opts.windows_safe && is_win_illegal(c))
                || (opts.colon_illegal && c == ':');
            if bad { '_' } else { c }
        })
        .collect();
    if opts.windows_safe {
        out = replace_win_devices(out);
    }
    if out.is_empty() {
        out = "unknown".to_owned();
    }
    let (stem, ext) = split_ext(&out);
    let (mut stem, mut ext) = (stem.to_owned(), ext.to_owned());
    if out.len() > opts.max_file_len {
        ext = limit_bytes(&ext, MAX_EXTENSION_LEN).to_owned();
        stem = limit_bytes(&stem, opts.max_file_len.saturating_sub(ext.len())).to_owned();
    }
    if ext.eq_ignore_ascii_case(".par2") {
        ext = ".par2".to_owned();
    }
    stem + &ext
}

/// Sanitise a folder name with platform defaults. See [`sanitize_foldername_with`].
#[must_use]
pub fn sanitize_foldername(name: &str) -> String {
    sanitize_foldername_with(name, &SanitizeOptions::default())
}

/// Return `name` with dodgy characters replaced by `_` and with leading/trailing whitespace and
/// trailing dots removed.
///
/// `/`, NUL, `:` and `"` are always replaced. Empty input stays empty; anything that sanitises to
/// nothing becomes `unknown`.
#[must_use]
pub fn sanitize_foldername_with(name: &str, opts: &SanitizeOptions) -> String {
    if name.is_empty() {
        return String::new();
    }
    let name: String = name.nfc().collect();
    let mut out: String = name
        .trim()
        .chars()
        .map(|c| {
            let bad =
                matches!(c, '\0' | '/' | ':' | '"') || (opts.windows_safe && is_win_illegal(c));
            if bad { '_' } else { c }
        })
        .collect();
    if opts.windows_safe {
        out = replace_win_devices(out);
    }
    if out.len() >= opts.max_folder_len {
        out = limit_bytes(&out, opts.max_folder_len).to_owned();
    }
    if out != "." && out != ".." {
        // Trimming dots can expose whitespace and vice versa, so trim both together.
        out = out
            .trim_end_matches(|c: char| c == '.' || c.is_whitespace())
            .trim_start()
            .to_owned();
    }
    if out.is_empty() {
        out = "unknown".to_owned();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unix() -> SanitizeOptions {
        SanitizeOptions {
            windows_safe: false,
            colon_illegal: false,
            ..SanitizeOptions::default()
        }
    }
    fn mac() -> SanitizeOptions {
        SanitizeOptions {
            colon_illegal: true,
            ..unix()
        }
    }
    fn win() -> SanitizeOptions {
        SanitizeOptions {
            windows_safe: true,
            ..unix()
        }
    }

    #[test]
    fn filename_colon_rules() {
        assert_eq!(
            sanitize_filename_with("test:aftertest", &unix()),
            "test:aftertest"
        );
        assert_eq!(sanitize_filename_with(":", &unix()), ":");
        assert_eq!(sanitize_filename_with("test: ", &unix()), "test:");
        assert_eq!(
            sanitize_filename_with("test:aftertest", &mac()),
            "test_aftertest"
        );
        assert_eq!(sanitize_filename_with(":aftertest", &mac()), "_aftertest");
        assert_eq!(sanitize_filename_with("::aftertest", &mac()), "__aftertest");
        assert_eq!(sanitize_filename_with(":after:test", &mac()), "_after_test");
        assert_eq!(sanitize_filename_with(":", &mac()), "_");
        assert_eq!(sanitize_filename_with("test:", &mac()), "test_");
        assert_eq!(sanitize_filename_with("test: ", &mac()), "test_");
        assert_eq!(
            sanitize_filename_with("test:aftertest", &win()),
            "test_aftertest"
        );
    }

    #[test]
    fn filename_slash_and_nul_always_replaced() {
        assert_eq!(sanitize_filename_with("a/b\0c", &unix()), "a_b_c");
    }

    #[test]
    fn filename_windows_safe() {
        assert_eq!(
            sanitize_filename_with("a<b>c?d*e|f\"g\\h", &win()),
            "a_b_c_d_e_f_g_h"
        );
        assert_eq!(sanitize_filename_with("aux.txt", &win()), "_aux.txt");
        assert_eq!(sanitize_filename_with("AUX", &win()), "_AUX");
        assert_eq!(sanitize_filename_with("txt.aux", &win()), "txt.aux");
        assert_eq!(
            sanitize_filename_with("auxiliary.txt", &win()),
            "auxiliary.txt"
        );
        assert_eq!(sanitize_filename_with("$MFT", &win()), "SMFT");
        assert_eq!(sanitize_filename_with("a\u{3}b", &win()), "a_b");
        // not touched when not in safe mode
        assert_eq!(sanitize_filename_with("aux.txt", &unix()), "aux.txt");
    }

    #[test]
    fn filename_empty_and_unknown() {
        assert_eq!(sanitize_filename_with("", &unix()), "");
        assert_eq!(sanitize_filename_with("   ", &unix()), "unknown");
    }

    #[test]
    fn filename_par2_extension_lowercased() {
        assert_eq!(sanitize_filename_with("Some.PAR2", &unix()), "Some.par2");
        assert_eq!(
            sanitize_filename_with("Some.vol01+02.Par2", &unix()),
            "Some.vol01+02.par2"
        );
        assert_eq!(sanitize_filename_with("Some.MKV", &unix()), "Some.MKV");
    }

    #[test]
    fn filename_truncation_keeps_extension() {
        let long = format!("{}.mkv", "a".repeat(400));
        let out = sanitize_filename_with(&long, &unix());
        assert_eq!(out.len(), DEFAULT_MAX_FILE_LEN);
        assert!(out.ends_with(".mkv"));
        // multibyte characters are never split
        let long = format!("{}.mkv", "é".repeat(200));
        let out = sanitize_filename_with(&long, &unix());
        assert!(out.len() <= DEFAULT_MAX_FILE_LEN);
        assert!(out.ends_with(".mkv"));
        // absurd extensions are truncated too
        let long = format!("a.{}", "b".repeat(300));
        let out = sanitize_filename_with(&long, &unix());
        assert!(out.len() <= DEFAULT_MAX_FILE_LEN);
        assert_eq!(out, format!("a.{}", "b".repeat(MAX_EXTENSION_LEN - 1)));
    }

    #[test]
    fn filename_nfc_normalised() {
        // "e" + combining acute becomes a single precomposed character
        assert_eq!(
            sanitize_filename_with("e\u{301}.txt", &unix()),
            "\u{e9}.txt"
        );
    }

    #[test]
    fn foldername_basics() {
        assert_eq!(
            sanitize_foldername_with("test:aftertest", &unix()),
            "test_aftertest"
        );
        assert_eq!(sanitize_foldername_with("a\"b", &unix()), "a_b");
        assert_eq!(sanitize_foldername_with("a/b", &unix()), "a_b");
        assert_eq!(sanitize_foldername_with("", &unix()), "");
        assert_eq!(sanitize_foldername_with("  ", &unix()), "unknown");
        assert_eq!(sanitize_foldername_with("...", &unix()), "unknown");
        assert_eq!(sanitize_foldername_with(".", &unix()), ".");
        assert_eq!(sanitize_foldername_with("..", &unix()), "..");
    }

    #[test]
    fn foldername_trailing_dots_and_spaces() {
        assert_eq!(sanitize_foldername_with("Name. . ", &unix()), "Name");
        assert_eq!(sanitize_foldername_with("Name...", &unix()), "Name");
        assert_eq!(sanitize_foldername_with(" Name ", &unix()), "Name");
        assert_eq!(sanitize_foldername_with(".hidden", &unix()), ".hidden");
    }

    #[test]
    fn foldername_length_limit() {
        let opts = SanitizeOptions {
            max_folder_len: 20,
            ..unix()
        };
        assert_eq!(sanitize_foldername_with(&"x".repeat(19), &opts).len(), 19);
        assert_eq!(sanitize_foldername_with(&"x".repeat(50), &opts).len(), 20);
        // truncation can expose a trailing dot which is removed again
        let name = format!("{}.{}", "x".repeat(19), "y".repeat(10));
        assert_eq!(sanitize_foldername_with(&name, &opts), "x".repeat(19));
    }

    #[test]
    fn foldername_windows_devices() {
        assert_eq!(sanitize_foldername_with("con", &win()), "_con");
        assert_eq!(sanitize_foldername_with("nul.txt", &win()), "_nul.txt");
    }

    #[test]
    fn split_ext_matches_python() {
        assert_eq!(split_ext("a.b"), ("a", ".b"));
        assert_eq!(split_ext("a.tar.gz"), ("a.tar", ".gz"));
        assert_eq!(split_ext(".hidden"), (".hidden", ""));
        assert_eq!(split_ext("..x"), ("..x", ""));
        assert_eq!(split_ext("noext"), ("noext", ""));
        assert_eq!(split_ext("a."), ("a", "."));
    }
}
