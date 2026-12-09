//! Sort strings: marker expansion, `{...}` lowercasing, path element cleaning, and the
//! title/episode-title spellings behind `%t`, `%sn`, `%en` and friends.
//!
//! A sort string is a path template. `%`-markers stand for properties of the job (the
//! vocabulary is the user-facing format documented in `docs/spec/postproc.md` §5.3);
//! text in `{}` is lower-cased; everything else is copied.

use crate::guess::Guess;
use crate::sanitize::sanitize_foldername;

/// Every fixed marker. Where one is a prefix of another (`%t` / `%title`) the longer one
/// is preferred, falling back to the shorter one when the longer has no value.
const FIXED_MARKERS: &[&str] = &[
    "%title", "%.title", "%_title", "%t", "%.t", "%_t", "%sN", "%s.N", "%s_N", "%sn", "%s.n",
    "%s_n", "%dn", "%r", "%year", "%y", "%decade", "%0decade", "%en", "%e.n", "%e_n", "%desc",
    "%s", "%0s", "%m", "%0m", "%d", "%0d", "%e", "%0e", "%ext", "%fn", "%1",
];

/// A marker found in a sort string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Marker<'a> {
    /// One of [`FIXED_MARKERS`].
    Fixed(&'static str),
    /// `%GI<property>`; `%G.I<..>` and `%G_I<..>` put a `.` or `_` where the value has spaces.
    Guessed {
        spacer: Option<char>,
        property: &'a str,
    },
}

impl Marker<'_> {
    /// Whether this marker stands for the episode number(s).
    pub(crate) fn is_episode(&self) -> bool {
        match self {
            Self::Fixed(m) => matches!(*m, "%e" | "%0e"),
            Self::Guessed { property, .. } => *property == "episode",
        }
    }
}

/// Read a `%G[._]I<word>` marker at the start of `s`.
fn guessed_marker(s: &str) -> Option<(Marker<'_>, usize)> {
    let rest = s.strip_prefix("%G")?;
    let (spacer, rest) = match rest.chars().next() {
        Some(c @ ('.' | '_')) => (Some(c), &rest[1..]),
        _ => (None, rest),
    };
    let body = rest.strip_prefix("I<")?;
    let name_len = body
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(body.len());
    if name_len == 0 || !body[name_len..].starts_with('>') {
        return None;
    }
    let total = s.len() - body.len() + name_len + 1;
    Some((
        Marker::Guessed {
            spacer,
            property: &body[..name_len],
        },
        total,
    ))
}

/// Markers that could start at the beginning of `s`, best first.
fn candidates(s: &str) -> Vec<(Marker<'_>, usize)> {
    if let Some(found) = guessed_marker(s) {
        return vec![found];
    }
    // `%ext` is only ever itself, never `%e` followed by `xt`.
    if s.starts_with("%ext") {
        return vec![(Marker::Fixed("%ext"), 4)];
    }
    let mut found: Vec<(Marker<'_>, usize)> = FIXED_MARKERS
        .iter()
        .filter(|m| s.starts_with(**m))
        .map(|m| (Marker::Fixed(m), m.len()))
        .collect();
    found.sort_by_key(|(_, len)| std::cmp::Reverse(*len));
    found
}

/// Expand the markers of `template`. `value` gives the text for a marker, or `None` to
/// leave it as written; values are inserted as they are, never expanded again.
pub(crate) fn expand<'a>(
    template: &'a str,
    mut value: impl FnMut(&Marker<'a>) -> Option<String>,
) -> String {
    let mut out = String::with_capacity(template.len());
    let mut pos = 0;
    while let Some(offset) = template[pos..].find('%') {
        let at = pos + offset;
        out.push_str(&template[pos..at]);
        let hit = candidates(&template[at..])
            .into_iter()
            .find_map(|(marker, len)| value(&marker).map(|v| (v, len)));
        match hit {
            Some((text, len)) => {
                out.push_str(&text);
                pos = at + len;
            }
            None => {
                out.push('%');
                pos = at + 1;
            }
        }
    }
    out.push_str(&template[pos..]);
    out
}

/// Every `%GI<..>` marker of a sort string (for listing which properties it uses).
#[cfg(test)]
pub(crate) fn guessed_markers(template: &str) -> Vec<Marker<'_>> {
    template
        .match_indices('%')
        .filter_map(|(i, _)| guessed_marker(&template[i..]).map(|(m, _)| m))
        .collect()
}

/// Parse a size with an optional binary unit (`50M`, `1.5G`, `1024`, `-1`) into bytes.
/// Unparseable input and negative values give `0` (meaning "no limit").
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
    let power = match v[digits_end..].trim_start().chars().next() {
        Some('K') => 1,
        Some('M') => 2,
        Some('G') => 3,
        Some('T') => 4,
        Some('P') => 5,
        _ => 0,
    };
    (number * 1024f64.powi(power)) as u64
}

/// True when the sort string ends in `.%ext` or `%fn` (either may be followed by a single
/// `}`, any case), i.e. when its last path element names the renamed file.
#[must_use]
pub fn ends_in_file(path: &str) -> bool {
    let tail = path.strip_suffix('}').unwrap_or(path);
    let lower = tail.to_lowercase();
    lower.ends_with(".%ext") || lower.ends_with("%fn")
}

/// Tidy the joints that empty values leave behind: an empty `()`, doubled separators, and a
/// space before the extension. Each rule is one replace-all pass, in this order.
pub(crate) fn tidy_joints(s: &str) -> String {
    s.replace("()", "")
        .replace("..", ".")
        .replace("__", "_")
        .replace("  ", " ")
        .replace(" .%ext", ".%ext")
}

/// Lower-case text inside `{}` and remove the braces.
///
/// Pairs are resolved from the left: an opening brace pairs with the last `}` before the next
/// `{` (later `}` in that stretch stay inside the pair). Once paired, the braces vanish and
/// the search starts over, so an outer `{` can then reach a `}` beyond an inner pair. Braces
/// left unpaired are dropped.
pub(crate) fn lowercase_braced(path: &str) -> String {
    let mut text: Vec<char> = path.chars().collect();
    'pairs: loop {
        let mut open = None;
        for (i, &c) in text.iter().enumerate() {
            match c {
                '{' => open = Some(i),
                '}' => {
                    if let Some(o) = open {
                        // extend to the last `}` before the next `{`
                        let close = (i..text.len())
                            .take_while(|&k| text[k] != '{')
                            .filter(|&k| text[k] == '}')
                            .last()
                            .unwrap_or(i);
                        let inner: String = text[o + 1..close].iter().collect();
                        let lowered: Vec<char> = inner.to_lowercase().chars().collect();
                        text.splice(o..=close, lowered);
                        continue 'pairs;
                    }
                }
                _ => {}
            }
        }
        break;
    }
    text.into_iter()
        .filter(|c| !matches!(c, '{' | '}'))
        .collect()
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

/// Small words that stay lower case inside a title-cased title: articles, short
/// conjunctions and prepositions.
const MINOR_WORDS: [&str; 14] = [
    "a", "an", "and", "at", "but", "for", "nor", "of", "on", "so", "the", "vs", "with", "yet",
];
/// Roman numerals that stay upper case.
const NUMERALS: [&str; 3] = ["II", "III", "IV"];

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Title-case a title: every letter that follows a non-letter is upper case, others lower
/// case (`'S` after an apostrophe is lowered back); then, except for the first word, minor
/// words are lower case and roman numerals upper case; the first character is upper case.
fn title_case(s: &str) -> String {
    let mut cased = String::with_capacity(s.len());
    let mut after_letter = false;
    for c in s.chars() {
        if c.is_alphabetic() {
            if after_letter {
                cased.extend(c.to_lowercase());
            } else {
                cased.extend(c.to_uppercase());
            }
        } else {
            cased.push(c);
        }
        after_letter = c.is_alphabetic();
    }
    let cased = cased.replace("'S", "'s");

    let mut out = String::with_capacity(cased.len());
    let mut word = String::new();
    let mut words_seen = 0usize;
    let flush = |word: &mut String, out: &mut String, words_seen: &mut usize| {
        if word.is_empty() {
            return;
        }
        let lower = word.to_lowercase();
        if *words_seen > 0 && MINOR_WORDS.contains(&lower.as_str()) {
            out.push_str(&lower);
        } else if let Some(n) = NUMERALS
            .iter()
            .find(|n| *words_seen > 0 && n.to_lowercase() == lower)
        {
            out.push_str(n);
        } else {
            out.push_str(word);
        }
        *words_seen += 1;
        word.clear();
    };
    for c in cased.chars() {
        if is_word_char(c) {
            word.push(c);
        } else {
            flush(&mut word, &mut out, &mut words_seen);
            out.push(c);
        }
    }
    flush(&mut word, &mut out, &mut words_seen);

    let mut chars = out.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => out,
    }
}

/// Collapse runs of `sep` into one and drop trailing ones.
fn squeeze(s: &str, sep: char) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if !(c == sep && out.ends_with(sep)) {
            out.push(c);
        }
    }
    out.trim_end_matches(sep).to_owned()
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
        Titles {
            plain: title.to_owned(),
            dots: squeeze(&dotted, '.'),
            underscores: squeeze(&title.replace([' ', '.'], "_"), '_'),
        }
    }
}

/// Title from NZB metadata, the guess or the job name, optionally title-cased (`%sn`).
pub(crate) fn titles(
    proper_name: Option<&str>,
    guess: &Guess,
    job_name: &str,
    want_title_case: bool,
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
    if want_title_case {
        title = title_case(&title);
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

/// Season/episode number formatting: plain and zero-padded, `-` joined for several numbers.
pub(crate) fn format_numbers(numbers: &[u32]) -> (String, String) {
    let join =
        |f: &dyn Fn(u32) -> String| numbers.iter().map(|&n| f(n)).collect::<Vec<_>>().join("-");
    (join(&|n| n.to_string()), join(&|n| format!("{n:02}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn braces_lower_case_their_content() {
        for (input, expected) in [
            ("/Abc/Def", "/Abc/Def"),
            ("/{Abc}/Def", "/abc/Def"),
            ("{/Abc/D}ef", "/abc/def"),
            ("/{A}bc/D{EF}", "/abc/Def"),
            // the outer pair reaches past the inner one once that is resolved
            ("/A{{B}C/{D}E}F", "/Abc/deF"),
            // a `}` before any `{` and an unclosed `{` are just dropped
            ("/A}bc/D{ef", "/Abc/Def"),
            ("{XY}Z}", "xyz"),
            ("", ""),
        ] {
            assert_eq!(lowercase_braced(input), expected, "{input}");
        }
    }

    #[test]
    fn ends_in_file_cases() {
        let cases = [
            ("/Abc/Def", false),
            ("", false),
            ("%fn", true),
            ("%FN", true),
            (".%ext", true),
            (".%EXT", true),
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
                ends_in_file(&format!("/srv/{path}")),
                expected,
                "/srv/{path}"
            );
            assert_eq!(ends_in_file(&format!("x.y-{path}")), expected, "x.y-{path}");
            assert!(!ends_in_file(&format!("{path}-x.y")), "{path}-x.y");
            assert!(!ends_in_file(&format!("/srv/{path}-x.y")));
        }
    }

    #[cfg(not(windows))]
    #[test]
    fn strip_path_elements_unix_cases() {
        for (input, expected) in [
            ("/one/two", "/one/two"),
            ("ONE/two/", "ONE/two"),
            ("one/_two_", "one/two"),
            ("one/__two", "one/two"),
            ("one/two__", "one/two"),
            ("one/ two ", "one/two"),
            ("one/  two", "one/two"),
            ("/one/two  _", "/one/two"),
            ("/one_/_two", "/one/two"),
            ("/one._/two", "/one./two"),
            (".one/two", ".one/two"),
            ("/one/two/...", "/one/two/..."),
            ("one_\\two\\...", "one_\\two\\..."),
            ("one_./two", "one_./two"),
            ("one_ _/two", "one/two"),
            ("one. _/two", "one./two"),
            ("one. ./two", "one. ./two"),
            ("/one. ./two", "/one. ./two"),
            ("/__/one/two", "/one/two"),
            ("one/../_.._/./two", "one/two"),
            ("../../one", "one"),
            ("/one/_.._/_.._/two", "/one/two"),
        ] {
            assert_eq!(strip_path_elements(input), expected, "{input}");
        }
        assert_eq!(strip_path_elements(""), ".");
        assert_eq!(strip_path_elements("/"), "/");
    }

    fn fixed<'a>(
        pairs: &'a [(&'a str, &'a str)],
    ) -> impl FnMut(&Marker<'_>) -> Option<String> + 'a {
        move |m| match m {
            Marker::Fixed(k) => pairs
                .iter()
                .find(|(p, _)| p == k)
                .map(|(_, v)| (*v).to_owned()),
            Marker::Guessed { .. } => None,
        }
    }

    #[test]
    fn longest_marker_wins_and_ext_is_protected() {
        let m = [
            ("%title", "Long"),
            ("%t", "short"),
            ("%e", "9"),
            ("%0e", "09"),
        ];
        assert_eq!(expand("%title/%t/%e.%ext", fixed(&m)), "Long/short/9.%ext");
        assert_eq!(
            expand("%q not a marker 50%", fixed(&m)),
            "%q not a marker 50%"
        );
        assert_eq!(expand("%0e", fixed(&m)), "09");
        assert_eq!(expand("%%t", fixed(&m)), "%short");
    }

    #[test]
    fn shorter_marker_is_used_when_the_longer_has_no_value() {
        let m = [("%e", "4")];
        assert_eq!(expand("%en", fixed(&m)), "4n");
        assert_eq!(expand("%ext", fixed(&m)), "%ext");
        let m = [("%e", "4"), ("%ext", "mkv")];
        assert_eq!(expand("x.%ext", fixed(&m)), "x.mkv");
    }

    #[test]
    fn values_are_not_expanded_again() {
        let m = [("%t", "%e"), ("%e", "NO")];
        assert_eq!(expand("%t", fixed(&m)), "%e");
    }

    #[test]
    fn guessed_markers_are_parsed() {
        let found = guessed_markers("%GI<website>/%G.I<audio_codec>-%G_I<video_codec>/%GI<>/%GX");
        assert_eq!(
            found,
            vec![
                Marker::Guessed {
                    spacer: None,
                    property: "website"
                },
                Marker::Guessed {
                    spacer: Some('.'),
                    property: "audio_codec"
                },
                Marker::Guessed {
                    spacer: Some('_'),
                    property: "video_codec"
                },
            ]
        );
        assert!(found[0..1].iter().all(|m| !m.is_episode()));
        assert!(
            Marker::Guessed {
                spacer: None,
                property: "episode"
            }
            .is_episode()
        );
        let out = expand("[%G_I<audio>]", |m| match m {
            Marker::Guessed {
                property: "audio", ..
            } => Some("DTS HD".to_owned()),
            _ => None,
        });
        assert_eq!(out, "[DTS HD]");
    }

    #[test]
    fn tidy_joint_rules() {
        assert_eq!(tidy_joints("x () y"), "x y");
        assert_eq!(tidy_joints("x..y__z  w"), "x.y_z w");
        assert_eq!(tidy_joints("file .%ext"), "file.%ext");
    }

    #[test]
    fn title_casing() {
        assert_eq!(title_case("sam's GARDEN shed"), "Sam's Garden Shed");
        assert_eq!(title_case("wow!"), "Wow!");
        assert_eq!(title_case("1984 revisited"), "1984 Revisited");
        assert_eq!(title_case("king charles ii"), "King Charles II");
        assert_eq!(title_case("cats and dogs"), "Cats and Dogs");
        assert_eq!(title_case("and so it begins"), "And so It Begins");
        assert_eq!(title_case("andrew and sandra"), "Andrew and Sandra");
        assert_eq!(title_case("the end of the road"), "The End of the Road");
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
        let t = titles(None, &guess(Some("cats and dogs"), None), "job", true);
        assert_eq!(t.plain, "Cats and Dogs");
        assert_eq!(t.dots, "Cats.and.Dogs");
        assert_eq!(t.underscores, "Cats_and_Dogs");
        let t = titles(None, &guess(Some("sam's GARDEN shed"), None), "job", true);
        assert_eq!(t.plain, "Sam's Garden Shed");
        let t = titles(
            None,
            &guess(Some("king charles ii"), Some("UK")),
            "job",
            true,
        );
        assert_eq!(t.plain, "King Charles II UK");
        let t = titles(None, &guess(Some("the quiet harbour"), None), "job", true);
        assert_eq!(t.plain, "The Quiet Harbour");
    }

    #[test]
    fn titles_plain_keeps_case_and_falls_back_to_job_name() {
        let t = titles(None, &guess(Some("WOW!"), None), "job", false);
        assert_eq!(t.plain, "WOW!");
        let t = titles(None, &guess(None, None), "__Other.Job_Title.", false);
        assert_eq!(t.plain, "Other Job Title");
    }

    #[test]
    fn titles_dots_rules() {
        let t = titles(None, &guess(Some("X - Y (Z) W"), None), "job", false);
        assert_eq!(t.dots, "X-Y.Z.W");
        assert_eq!(t.underscores, "X_-_Y_(Z)_W");
    }

    #[test]
    fn titles_from_meta_are_sanitised_and_untouched() {
        let t = titles(
            Some("Our: Series/Title"),
            &guess(Some("x"), Some("UK")),
            "job",
            true,
        );
        assert_eq!(t.plain, "Our_ Series_Title");
    }

    #[test]
    fn descriptions_rules() {
        let g = Guess {
            episode_title: Some("Night.Market".to_owned()),
            ..Guess::default()
        };
        let d = descriptions(None, &g);
        assert_eq!(d.plain, "Night Market");
        assert_eq!(d.dots, "Night.Market");
        assert_eq!(d.underscores, "Night_Market");
        let g = Guess {
            episode_title: Some("_ Final Cut -".to_owned()),
            ..Guess::default()
        };
        assert_eq!(descriptions(None, &g).plain, "Final Cut");
        assert_eq!(descriptions(Some("From Meta"), &g).plain, "From Meta");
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
        assert_eq!(format_numbers(&[3]), ("3".to_owned(), "03".to_owned()));
        assert_eq!(
            format_numbers(&[4, 5, 11]),
            ("4-5-11".to_owned(), "04-05-11".to_owned())
        );
        assert_eq!(format_numbers(&[205]), ("205".to_owned(), "205".to_owned()));
        assert_eq!(format_numbers(&[]), (String::new(), String::new()));
    }
}
