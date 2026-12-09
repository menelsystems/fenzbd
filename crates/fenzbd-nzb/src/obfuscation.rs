//! Telling random-looking file names from human-readable ones.
//!
//! Posters often replace file names by hashes or random strings. Several
//! places need to decide whether a name is worth keeping: the downloader when
//! a yEnc header offers a better name than the subject, and post-processing
//! when it renames the main file after the job. The rules (documented in
//! `docs/spec/engine.md` §2.7 and `docs/spec/postproc.md` §4.3) are:
//!
//! * names that are clearly machine-made are obfuscated: a 32 character
//!   lower-case hex string (an MD5), 40 or more characters of lower-case hex
//!   and dots, a 30 character hex run decorated with at least two `[tag]`
//!   groups, or a name starting with `abc.xyz`;
//! * otherwise a name is readable when it shows the shape of words: mixed
//!   case with a separator, three or more separators, letters and digits
//!   with a separator, or a capitalised word that is mostly lower case;
//! * anything else is treated as obfuscated.
//!
//! Only the final path component without its extension is judged.

use crate::jobname::splitext;

/// Whether `c` is a lower-case hexadecimal digit.
fn is_lower_hex(c: char) -> bool {
    matches!(c, '0'..='9' | 'a'..='f')
}

/// Character counts that hint at a human-written name.
#[derive(Debug, Default)]
struct Shape {
    digits: usize,
    upper: usize,
    lower: usize,
    /// Spaces, dots and underscores.
    separators: usize,
    starts_upper: bool,
}

impl Shape {
    fn of(stem: &str) -> Self {
        let mut shape = Self {
            starts_upper: stem.chars().next().is_some_and(char::is_uppercase),
            ..Self::default()
        };
        for c in stem.chars() {
            if c.is_numeric() {
                shape.digits += 1;
            }
            if c.is_uppercase() {
                shape.upper += 1;
            }
            if c.is_lowercase() {
                shape.lower += 1;
            }
            if matches!(c, ' ' | '.' | '_') {
                shape.separators += 1;
            }
        }
        shape
    }

    /// Any of the patterns of a readable name.
    fn reads_like_words(&self) -> bool {
        let mixed_case_words = self.upper >= 2 && self.lower >= 2 && self.separators >= 1;
        let many_words = self.separators >= 3;
        let words_and_numbers =
            self.upper + self.lower >= 4 && self.digits >= 4 && self.separators >= 1;
        // A capital followed by mostly lower case: at most one capital per
        // four lower-case letters, and more than two of those.
        let capitalised = self.starts_upper && self.lower > 2 && self.upper * 4 <= self.lower;
        mixed_case_words || many_words || words_and_numbers || capitalised
    }
}

/// Longest run of lower-case hex digits.
fn longest_hex_run(stem: &str) -> usize {
    stem.split(|c: char| !is_lower_hex(c))
        .map(str::len)
        .max()
        .unwrap_or(0)
}

/// Number of `[tag]` groups whose content is one or more word characters.
fn tag_groups(stem: &str) -> usize {
    stem.split('[')
        .skip(1)
        .filter(|piece| {
            let word = piece
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(piece.len());
            word > 0 && piece[word..].starts_with(']')
        })
        .count()
}

/// Signs that a name was generated rather than written.
fn machine_made(stem: &str) -> bool {
    let len = stem.chars().count();
    (len == 32 && stem.chars().all(is_lower_hex))
        || (len >= 40 && stem.chars().all(|c| is_lower_hex(c) || c == '.'))
        || (longest_hex_run(stem) >= 30 && tag_groups(stem) >= 2)
        || stem.starts_with("abc.xyz")
}

/// Whether a file name (or path) looks obfuscated. Errs on the side of
/// `true`: only names with clear signs of being human-readable pass.
#[must_use]
pub fn is_probably_obfuscated(name: &str) -> bool {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let stem = splitext(file).0;
    machine_made(stem) || !Shape::of(stem).reads_like_words()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn machine_made_names() {
        for name in [
            "0f1e2d3c4b5a69788796a5b4c3d2e1f0.mkv",
            "/data/jobs/x/0f1e2d3c4b5a69788796a5b4c3d2e1f0.mkv",
            // 40+ hex and dots
            "a1b2c3d4e5f6a7b8c9d0.e1f2a3b4c5d6e7f8a9b0c1d2.bin",
            // a long hex run between tags
            "[Grp] release [x2] 9e8d7c6b5a49382716051f2e3d4c5b6a.7 [Tag]",
            "abc.xyz.0011aabbcc.DAT",
            "abc.xyz.mp4",
        ] {
            assert!(
                machine_made(splitext(name.rsplit('/').next().unwrap()).0),
                "{name}"
            );
            assert!(is_probably_obfuscated(name), "{name}");
        }
        // 31 or 33 hex characters are not an MD5
        assert!(!machine_made("0f1e2d3c4b5a69788796a5b4c3d2e1f"));
        assert!(!machine_made("0f1e2d3c4b5a69788796a5b4c3d2e1f0a"));
        // upper-case hex is not machine-made by these rules
        assert!(!machine_made("0F1E2D3C4B5A69788796A5B4C3D2E1F0"));
        // one tag is not enough
        assert!(!machine_made("[Tag] 9e8d7c6b5a49382716051f2e3d4c5b6a"));
    }

    #[test]
    fn shapeless_names_count_as_obfuscated() {
        for name in [
            "QwErTy7uIoP.mkv",
            "K482913.avi",
            "zxq7lmnoprst.mkv",
            "9aBB-xyzw720p.bin",
            "Vq3XkP0zLm8NbR4tYw6HsJ2dFg5CaE1uIo9yTr7eWq0PlKjHgFd.bin",
            "plainword.iso",
            "two.words.1999",
        ] {
            assert!(is_probably_obfuscated(name), "{name}");
        }
    }

    #[test]
    fn readable_names_are_kept() {
        for name in [
            // mixed case with a separator
            "/srv/in/Holiday Video Part 2.mkv",
            "Garden.Tour.WEBRip-GRP.mkv",
            // three separators
            "red_green_blue_white.avi",
            "a.b.c.d.e",
            // letters, four digits and a separator
            "debian.1203.iso",
            "Notes.1999",
            // capitalised, mostly lower case
            "Marmalade.avi",
            "Seaside Walk",
            "Seaside Walk.ogg",
            "Season One E07",
            "harbor_lights_S02E14",
            "Season_One_E07",
        ] {
            assert!(!is_probably_obfuscated(name), "{name}");
        }
    }

    #[test]
    fn capital_ratio_boundary() {
        // one capital per four lower-case letters is still readable
        assert!(!is_probably_obfuscated("Abcde"));
        assert!(!is_probably_obfuscated("Abcdefgh"));
        assert!(is_probably_obfuscated("AbcdefGh"));
        // two lower-case letters are too few
        assert!(is_probably_obfuscated("Abc"));
    }

    #[test]
    fn counting_helpers() {
        assert_eq!(longest_hex_run("xx0123456789abcdefyy"), 16);
        assert_eq!(longest_hex_run("ABC"), 0);
        assert_eq!(tag_groups("[a] [b_1] [] [c d] [[e]"), 3);
        assert_eq!(tag_groups("no tags"), 0);
    }
}
