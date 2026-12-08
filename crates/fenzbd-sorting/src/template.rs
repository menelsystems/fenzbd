//! Sort-string machinery: token substitution, `{...}` lowercasing, path element cleaning, and the
//! title/episode-title formatting helpers behind `%t`, `%sn`, `%en` and friends.

use std::sync::LazyLock;

use regex::Regex;

use crate::guess::Guess;
use crate::sanitize::sanitize_foldername;

/// Words that stay lower-case in title-cased titles (`%sn`).
const LOWERCASE_WORDS: [&str; 14] = [
    "the", "of", "and", "at", "vs", "a", "an", "but", "nor", "for", "on", "so", "yet", "with",
];
/// Words that stay upper-case in title-cased titles.
const UPPERCASE_WORDS: [&str; 3] = ["III", "II", "IV"];

/// Substitutions applied (in order, one pass each) after token expansion.
const REPLACE_AFTER: [(&str, &str); 5] = [
    ("()", ""),
    ("..", "."),
    ("__", "_"),
    ("  ", " "),
    (" .%ext", ".%ext"),
];

static RE_GI: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"(%G([._]?)I<(\w+)>)").expect("static regex is valid")
});
static RE_LOWERCASE: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"\{([^{]*)\}").expect("static regex is valid")
});
static RE_ENDEXT: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"(?i)\.%ext\}?$").expect("static regex is valid")
});
static RE_ENDFN: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"(?i)%fn\}?$").expect("static regex is valid")
});
static RE_MULTI_DOT: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"\.{2,}").expect("static regex is valid")
});
static RE_MULTI_UNDERSCORE: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"_{2,}").expect("static regex is valid")
});

/// One `(marker, value)` pair of the substitution table. Earlier pairs win at a given position.
pub(crate) type Mapping = Vec<(String, String)>;

/// Parse sabnzbd's size notation (`50M`, `1.5G`, `1024`, `-1`) into bytes. Unparseable input
/// and negative values give `0` (meaning "no limit").
#[must_use]
pub fn from_units(value: &str) -> u64 {
    let v = value.trim().to_uppercase();
    if v == "-1" {
        return 0;
    }
    let digits_end = v
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(v.len());
    let Ok(number) = v[..digits_end].trim_end_matches('.').parse::<f64>() else {
        return 0;
    };
    let unit = v[digits_end..].trim_start().chars().next();
    let mult = match unit {
        Some('K') => 1024.0,
        Some('M') => 1024.0 * 1024.0,
        Some('G') => 1024.0 * 1024.0 * 1024.0,
        Some('T') => 1024.0_f64.powi(4),
        Some('P') => 1024.0_f64.powi(5),
        _ => 1.0,
    };
    (number * mult) as u64
}

/// True when the sort string ends in `.%ext` or `%fn` (optionally followed by one `}`), i.e.
/// when the last path element names the renamed file.
#[must_use]
pub fn ends_in_file(path: &str) -> bool {
    RE_ENDEXT.is_match(path) || RE_ENDFN.is_match(path)
}

/// Replace sort-string markers with their values; anything else is copied verbatim.
///
/// At every `%` the first pair of `mapping` whose marker matches wins, which is why the table is
/// ordered (`%title` before `%t`, `%dn` before `%d`). `%ext` is never matched by a shorter
/// marker such as `%e`; it is only replaced when the table has an explicit `%ext` entry.
pub(crate) fn path_subst(path: &str, mapping: &[(String, String)]) -> String {
    let mut out = String::with_capacity(path.len());
    let mut rest = path;
    while let Some(c) = rest.chars().next() {
        if c == '%' {
            // `%ext` may only be matched by its own key, never by a shorter one such as `%e`.
            let protect = rest.starts_with("%ext");
            if let Some((key, value)) = mapping
                .iter()
                .find(|(k, _)| rest.starts_with(k.as_str()) && (!protect || k == "%ext"))
            {
                out.push_str(value);
                rest = &rest[key.len()..];
                continue;
            }
        }
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// Apply [`REPLACE_AFTER`].
pub(crate) fn replace_after(s: &str) -> String {
    REPLACE_AFTER
        .iter()
        .fold(s.to_owned(), |acc, (from, to)| acc.replace(from, to))
}

/// Lower-case everything wrapped in `{}` and drop all braces.
pub(crate) fn to_lowercase(path: &str) -> String {
    let mut path = path.to_owned();
    while let Some(caps) = RE_LOWERCASE.captures(&path) {
        let (Some(whole), Some(inner)) = (caps.get(0), caps.get(1)) else {
            break;
        };
        let replacement = inner.as_str().to_lowercase();
        path.replace_range(whole.range(), &replacement);
    }
    path.replace(['{', '}'], "")
}

/// Strip whitespace and underscores from every `/`-separated element and drop empty, `.` and
/// `..` elements, so the result can never climb out of its base. A leading `/` is preserved.
#[must_use]
pub fn strip_path_elements(path: &str) -> String {
    let path = path.trim();
    let windows = cfg!(windows);
    let owned;
    let path = if windows {
        owned = path.replace('\\', "/");
        owned.as_str()
    } else {
        path
    };
    let prefix = if path.starts_with('/') { "/" } else { "" };
    let elements: Vec<&str> = path
        .split('/')
        .map(|e| e.trim_matches(|c: char| c.is_whitespace() || c == '_' || (windows && c == '.')))
        .filter(|e| !matches!(*e, "" | "." | ".."))
        .collect();
    if elements.is_empty() {
        return if prefix.is_empty() {
            ".".to_owned()
        } else {
            prefix.to_owned()
        };
    }
    format!("{prefix}{}", elements.join("/"))
}

/// Python's `str.title()`: upper-case a letter that follows a non-letter, lower-case the rest.
fn py_title(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_cased = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            if prev_cased {
                out.extend(c.to_lowercase());
            } else {
                out.extend(c.to_uppercase());
            }
            prev_cased = true;
        } else {
            out.push(c);
            prev_cased = false;
        }
    }
    out
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Replace whole words equal (ignoring case) to `word` by `replacement`, except the very first
/// word of the string.
fn replace_word(input: &str, word: &str, replacement: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.char_indices().peekable();
    let mut first = true;
    while let Some((i, c)) = chars.next() {
        if !is_word_char(c) {
            out.push(c);
            continue;
        }
        let mut end = i + c.len_utf8();
        while let Some(&(j, n)) = chars.peek() {
            if is_word_char(n) {
                end = j + n.len_utf8();
                chars.next();
            } else {
                break;
            }
        }
        let w = &input[i..end];
        if !first && w.to_lowercase() == word.to_lowercase() {
            out.push_str(replacement);
        } else {
            out.push_str(w);
        }
        first = false;
    }
    out
}

/// A title in its three spellings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Titles {
    /// As-is (spaces).
    pub plain: String,
    /// Dots instead of spaces.
    pub dots: String,
    /// Underscores instead of spaces.
    pub underscores: String,
}

impl Titles {
    fn from_title(title: &str) -> Self {
        let dotted = title.replace(" - ", "-").replace([' ', '_', '(', ')'], ".");
        let dots = RE_MULTI_DOT
            .replace_all(&dotted, ".")
            .trim_end_matches('.')
            .to_owned();
        let under = title.replace([' ', '.'], "_");
        let underscores = RE_MULTI_UNDERSCORE
            .replace_all(&under, "_")
            .trim_end_matches('_')
            .to_owned();
        Titles {
            plain: title.to_owned(),
            dots,
            underscores,
        }
    }
}

/// Title from NZB metadata, the guess or the job name, optionally title-cased (`%sn`).
pub(crate) fn titles(
    proper_name: Option<&str>,
    guess: &Guess,
    job_name: &str,
    title_case: bool,
) -> Titles {
    let meta = proper_name.map(sanitize_foldername).unwrap_or_default();
    if !meta.is_empty() {
        return Titles::from_title(&meta);
    }
    let mut title = guess.title.clone().unwrap_or_default();
    if title.is_empty() {
        title = job_name
            .replace(['.', '_'], " ")
            .trim_matches(|c: char| c.is_whitespace() || c == '.' || c == '_' || c == '-')
            .to_owned();
    }
    if title_case {
        title = py_title(&title).replace("'S", "'s");
        for w in LOWERCASE_WORDS {
            title = replace_word(&title, w, w);
        }
        for w in UPPERCASE_WORDS {
            title = replace_word(&title, w, w);
        }
        if let Some(first) = title.chars().next() {
            let upper: String = first.to_uppercase().collect();
            title = upper + &title[first.len_utf8()..];
        }
    }
    if let Some(country) = &guess.country {
        title.push(' ');
        title.push_str(country);
    }
    Titles::from_title(&title)
}

/// Episode title / description in its three spellings (spaces, dots, underscores).
pub(crate) fn descriptions(episode_name: Option<&str>, guess: &Guess) -> Titles {
    let meta = episode_name.map(sanitize_foldername).unwrap_or_default();
    let mut ep = if meta.is_empty() {
        guess.episode_title.clone().unwrap_or_default()
    } else {
        meta
    };
    ep = ep
        .trim_matches(|c: char| matches!(c, '-' | ' ' | '_' | '.'))
        .to_owned();
    if ep.contains('.') && !ep.contains(' ') {
        ep = ep.replace('.', " ");
    }
    Titles {
        plain: ep.replace('_', " "),
        dots: ep.replace(" - ", "-").replace(' ', "."),
        underscores: ep.replace(' ', "_"),
    }
}

/// `%GI<prop>` markers found in a sort string: `(marker, spacer, property)`.
pub(crate) fn generic_markers(sort_string: &str) -> Vec<(String, String, String)> {
    RE_GI
        .captures_iter(sort_string)
        .filter_map(|c| {
            Some((
                c.get(1)?.as_str().to_owned(),
                c.get(2)?.as_str().to_owned(),
                c.get(3)?.as_str().to_owned(),
            ))
        })
        .collect()
}

/// Season/episode number formatting: plain and zero-padded, `-` joined for several numbers.
pub(crate) fn format_numbers(numbers: &[u32]) -> (String, String) {
    let plain = numbers
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join("-");
    let padded = numbers
        .iter()
        .map(|n| format!("{n:02}"))
        .collect::<Vec<_>>()
        .join("-");
    (plain, padded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_lowercase_cases() {
        for (input, expected) in [
            ("/Foo/Bar", "/Foo/Bar"),
            ("/{Foo}/Bar", "/foo/Bar"),
            ("{/Foo/B}ar", "/foo/bar"),
            ("/{F}oo/B{AR}", "/foo/Bar"),
            ("/F{{O}O/{B}A}R", "/Foo/baR"),
            ("/F}oo/B{ar", "/Foo/Bar"),
            ("", ""),
        ] {
            assert_eq!(to_lowercase(input), expected, "{input}");
        }
    }

    #[test]
    fn ends_in_file_cases() {
        let cases = [
            ("/Foo/Bar", false),
            ("", false),
            ("%fn", true),
            (".%ext", true),
            ("%fn.%ext", true),
            ("{%fn}", true),
            ("{.%ext}", true),
            ("%fn{}", false),
            (".%ext{}", false),
            ("%fn}}", false),
            (".%ext}}", false),
            ("%ext.%fn", true),
            ("%ext", false),
            ("%fn.ext", false),
            (".ext", false),
            (".fn", false),
        ];
        for (path, expected) in cases {
            assert_eq!(ends_in_file(path), expected, "{path}");
            assert_eq!(
                ends_in_file(&format!("/tmp/{path}")),
                expected,
                "/tmp/{path}"
            );
            assert_eq!(
                ends_in_file(&format!("foo.bar-{path}")),
                expected,
                "foo.bar-{path}"
            );
            assert!(!ends_in_file(&format!("{path}-foo.bar")), "{path}-foo.bar");
            assert!(!ends_in_file(&format!("/tmp/{path}-foo.bar")));
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn strip_path_elements_unix_cases() {
        for (input, expected) in [
            ("/foo/bar", "/foo/bar"),
            ("FOO/bar/", "FOO/bar"),
            ("foo/_bar_", "foo/bar"),
            ("foo/__bar", "foo/bar"),
            ("foo/bar__", "foo/bar"),
            ("foo/ bar ", "foo/bar"),
            ("foo/  bar", "foo/bar"),
            ("/foo/bar  _", "/foo/bar"),
            ("/foo_/_bar", "/foo/bar"),
            ("/foo._/bar", "/foo./bar"),
            (".foo/bar", ".foo/bar"),
            ("/foo/bar/...", "/foo/bar/..."),
            ("foo_\\bar\\...", "foo_\\bar\\..."),
            ("foo_./bar", "foo_./bar"),
            ("foo_ _/bar", "foo/bar"),
            ("foo. _/bar", "foo./bar"),
            ("foo. ./bar", "foo. ./bar"),
            ("/foo. ./bar", "/foo. ./bar"),
            ("/__/foo/bar", "/foo/bar"),
            ("foo/../_.._/./bar", "foo/bar"),
            ("../../foo", "foo"),
            ("/foo/_.._/_.._/bar", "/foo/bar"),
        ] {
            assert_eq!(strip_path_elements(input), expected, "{input}");
        }
        assert_eq!(strip_path_elements(""), ".");
        assert_eq!(strip_path_elements("/"), "/");
    }

    fn map(pairs: &[(&str, &str)]) -> Mapping {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    #[test]
    fn path_subst_first_key_wins_and_ext_is_protected() {
        let m = map(&[("%title", "T"), ("%t", "short"), ("%e", "7"), ("%0e", "07")]);
        assert_eq!(path_subst("%title/%t/%e.%ext", &m), "T/short/7.%ext");
        assert_eq!(path_subst("%x unknown 100%", &m), "%x unknown 100%");
        assert_eq!(path_subst("%0e", &m), "07");
    }

    #[test]
    fn path_subst_values_are_not_rescanned() {
        let m = map(&[("%t", "%e"), ("%e", "BAD")]);
        assert_eq!(path_subst("%t", &m), "%e");
    }

    #[test]
    fn replace_after_rules() {
        assert_eq!(replace_after("a () b"), "a b");
        assert_eq!(replace_after("a..b__c  d"), "a.b_c d");
        assert_eq!(replace_after("name .%ext"), "name.%ext");
    }

    #[test]
    fn py_title_matches_python() {
        assert_eq!(py_title("rose's BEAUTY parlour"), "Rose'S Beauty Parlour");
        assert_eq!(py_title("me!"), "Me!");
        assert_eq!(py_title("2147 confinement"), "2147 Confinement");
        assert_eq!(py_title("john hamburger iii"), "John Hamburger Iii");
    }

    #[test]
    fn replace_word_is_word_bounded_and_skips_first() {
        assert_eq!(
            replace_word("Bruce And Violet", "and", "and"),
            "Bruce and Violet"
        );
        assert_eq!(
            replace_word("And Then There Were None", "and", "and"),
            "And Then There Were None"
        );
        assert_eq!(
            replace_word("Andy And Sandy", "and", "and"),
            "Andy and Sandy"
        );
        assert_eq!(replace_word("Henry Iii", "iii", "III"), "Henry III");
    }

    fn guess(title: Option<&str>, country: Option<&str>) -> Guess {
        Guess {
            title: title.map(ToOwned::to_owned),
            country: country.map(ToOwned::to_owned),
            ..Guess::default()
        }
    }

    #[test]
    fn titles_title_cased() {
        let t = titles(None, &guess(Some("bruce and violet"), None), "job", true);
        assert_eq!(t.plain, "Bruce and Violet");
        assert_eq!(t.dots, "Bruce.and.Violet");
        assert_eq!(t.underscores, "Bruce_and_Violet");
        let t = titles(
            None,
            &guess(Some("rose's BEAUTY parlour"), None),
            "job",
            true,
        );
        assert_eq!(t.plain, "Rose's Beauty Parlour");
        let t = titles(
            None,
            &guess(Some("john hamburger iii"), Some("US")),
            "job",
            true,
        );
        assert_eq!(t.plain, "John Hamburger III US");
        let t = titles(None, &guess(Some("the lucky dog"), None), "job", true);
        assert_eq!(t.plain, "The Lucky Dog");
    }

    #[test]
    fn titles_plain_keeps_case_and_falls_back_to_job_name() {
        let t = titles(None, &guess(Some("ME!"), None), "job", false);
        assert_eq!(t.plain, "ME!");
        let t = titles(None, &guess(None, None), "..Some.Job_Name-", false);
        assert_eq!(t.plain, "Some Job Name");
    }

    #[test]
    fn titles_dots_rules() {
        let t = titles(None, &guess(Some("A - B (C) D"), None), "job", false);
        assert_eq!(t.dots, "A-B.C.D");
        assert_eq!(t.underscores, "A_-_B_(C)_D");
    }

    #[test]
    fn titles_from_meta_are_sanitised_and_untouched() {
        let t = titles(
            Some("My: Show/Name"),
            &guess(Some("x"), Some("US")),
            "job",
            true,
        );
        assert_eq!(t.plain, "My_ Show_Name");
    }

    #[test]
    fn descriptions_rules() {
        let g = Guess {
            episode_title: Some("Elite.Soups".to_owned()),
            ..Guess::default()
        };
        let d = descriptions(None, &g);
        assert_eq!(d.plain, "Elite Soups");
        assert_eq!(d.dots, "Elite.Soups");
        assert_eq!(d.underscores, "Elite_Soups");
        let g = Guess {
            episode_title: Some("- Great Success .".to_owned()),
            ..Guess::default()
        };
        assert_eq!(descriptions(None, &g).plain, "Great Success");
        assert_eq!(descriptions(Some("Meta Name"), &g).plain, "Meta Name");
        assert_eq!(descriptions(None, &Guess::default()).plain, "");
    }

    #[test]
    fn from_units_cases() {
        assert_eq!(from_units("50M"), 50 * 1024 * 1024);
        assert_eq!(from_units("1.5K"), 1536);
        assert_eq!(from_units("1G"), 1024 * 1024 * 1024);
        assert_eq!(from_units("1234"), 1234);
        assert_eq!(from_units("512 k"), 512 * 1024);
        assert_eq!(from_units("-1"), 0);
        assert_eq!(from_units("garbage"), 0);
        assert_eq!(from_units(""), 0);
    }

    #[test]
    fn format_numbers_cases() {
        assert_eq!(format_numbers(&[1]), ("1".to_owned(), "01".to_owned()));
        assert_eq!(
            format_numbers(&[1, 2, 10]),
            ("1-2-10".to_owned(), "01-02-10".to_owned())
        );
        assert_eq!(format_numbers(&[126]), ("126".to_owned(), "126".to_owned()));
        assert_eq!(format_numbers(&[]), (String::new(), String::new()));
    }

    #[test]
    fn generic_marker_parsing() {
        let m = generic_markers("%GI<website>/%G.I<audio_codec>-%G_I<video_codec>");
        assert_eq!(m.len(), 3);
        assert_eq!(
            m[1],
            (
                "%G.I<audio_codec>".to_owned(),
                ".".to_owned(),
                "audio_codec".to_owned()
            )
        );
    }
}
