//! Pure naming rules: final file names, de-collision, obfuscation heuristics, wildcards.

use std::collections::HashSet;

use fenzbd_nzb::{FsRules, sanitize_path};

/// Splits like Python's `os.path.splitext` on the last path component.
pub(crate) fn splitext(name: &str) -> (&str, &str) {
    let sep = name.rfind('/').map_or(0, |i| i + 1);
    match name.rfind('.') {
        Some(dot) if dot > sep && !name[sep..dot].bytes().all(|b| b == b'.') => name.split_at(dot),
        _ => (name, ""),
    }
}

/// Inputs to the final-name decision for one completed file.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NameSources<'a> {
    /// Name derived from the NZB subject (already sanitised).
    pub subject_name: &'a str,
    /// Name the par2 index gives the file (matched by its first-16 KiB MD5).
    pub par2_name: Option<&'a str>,
    /// Name from the yEnc/UU header of the first article.
    pub encoded_name: Option<&'a str>,
}

/// Decides a completed file's name: par2 16k-hash match > non-obfuscated yEnc name (only
/// when the subject name is not a par2 file) > subject name. The result is sanitised
/// (sub-directories allowed for par2 names) but not yet de-collided.
pub(crate) fn decide_name(src: NameSources<'_>, rules: &FsRules) -> String {
    let chosen = if let Some(p) = src.par2_name.filter(|p| !p.trim().is_empty()) {
        p
    } else if let Some(y) = src.encoded_name.filter(|y| {
        !y.trim().is_empty()
            && *y != src.subject_name
            && !is_probably_obfuscated(y)
            && !src.subject_name.to_lowercase().contains(".par2")
    }) {
        y
    } else {
        src.subject_name
    };
    let name = sanitize_path(chosen, rules);
    if name.is_empty() {
        "unknown".to_owned()
    } else {
        name
    }
}

/// Makes `name` unique among `taken` (and anything `exists` reports) by inserting `.N`
/// before the extension, N counting from 1 (sabnzbd `get_unique_filepath`).
pub(crate) fn unique_name(
    name: &str,
    taken: &HashSet<String>,
    exists: impl Fn(&str) -> bool,
) -> String {
    if !taken.contains(name) && !exists(name) {
        return name.to_owned();
    }
    let (base, ext) = splitext(name);
    (1u32..)
        .map(|n| format!("{base}.{n}{ext}"))
        .find(|c| !taken.contains(c) && !exists(c))
        .unwrap_or_else(|| name.to_owned())
}

/// sabnzbd's `is_probably_obfuscated` (deobfuscate_filenames.py): `true` unless the base name
/// looks like a human-readable release/file name.
pub fn is_probably_obfuscated(name: &str) -> bool {
    let file = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (base, _) = splitext(file);
    let is_hex = |c: char| c.is_ascii_digit() || ('a'..='f').contains(&c);
    if base.chars().count() == 32 && base.chars().all(is_hex) {
        return true;
    }
    if base.chars().count() >= 40 && base.chars().all(|c| is_hex(c) || c == '.') {
        return true;
    }
    if has_hex_run(base, 30) && bracket_word_groups(base) >= 2 {
        return true;
    }
    if base.starts_with("abc.xyz") {
        return true;
    }
    let decimals = base.chars().filter(|c| c.is_numeric()).count();
    let upper = base.chars().filter(|c| c.is_uppercase()).count();
    let lower = base.chars().filter(|c| c.is_lowercase()).count();
    let spaces = base
        .chars()
        .filter(|c| matches!(c, ' ' | '.' | '_'))
        .count();
    if upper >= 2 && lower >= 2 && spaces >= 1 {
        return false;
    }
    if spaces >= 3 {
        return false;
    }
    if upper + lower >= 4 && decimals >= 4 && spaces >= 1 {
        return false;
    }
    if base.chars().next().is_some_and(char::is_uppercase)
        && lower > 2
        && (upper as f64) / (lower as f64) <= 0.25
    {
        return false;
    }
    true
}

fn has_hex_run(s: &str, len: usize) -> bool {
    let mut run = 0;
    for c in s.chars() {
        if c.is_ascii_digit() || ('a'..='f').contains(&c) {
            run += 1;
            if run >= len {
                return true;
            }
        } else {
            run = 0;
        }
    }
    false
}

/// Counts non-overlapping `[\w+]` groups.
fn bracket_word_groups(s: &str) -> usize {
    let mut count = 0;
    let mut rest = s;
    while let Some(open) = rest.find('[') {
        let after = &rest[open + 1..];
        let word_len: usize = after
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .map(char::len_utf8)
            .sum();
        if word_len > 0 && after[word_len..].starts_with(']') {
            count += 1;
            rest = &after[word_len + 1..];
        } else {
            rest = after;
        }
    }
    count
}

/// Case-insensitive whole-string wildcard match (`*` = any run, `?` = any one character).
pub(crate) fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// sabnzbd-style file id shown by `get_files` (`SABnzbd_nzf_` + 8 base-36 digits).
pub(crate) fn nzf_id(index: u32) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut n = index;
    let mut buf = [b'0'; 8];
    for slot in buf.iter_mut().rev() {
        *slot = DIGITS[(n % 36) as usize];
        n /= 36;
    }
    format!("SABnzbd_nzf_{}", String::from_utf8_lossy(&buf))
}

/// Parses an id produced by [`nzf_id`].
pub(crate) fn parse_nzf_id(id: &str) -> Option<u32> {
    let digits = id.strip_prefix("SABnzbd_nzf_")?;
    if digits.is_empty() {
        return None;
    }
    digits.chars().try_fold(0u32, |acc, c| {
        let d = c.to_digit(36)?;
        acc.checked_mul(36)?.checked_add(d)
    })
}

/// Applies the `replace_spaces` / `replace_dots` / `replace_underscores` options to a job's
/// display name (sabnzbd O:393-401).
pub(crate) fn apply_name_replacements(
    name: &str,
    spaces: bool,
    dots: bool,
    underscores: bool,
) -> String {
    let mut s = name.to_owned();
    if spaces {
        s = s.replace(' ', "_");
    }
    if dots {
        s = s.replace('.', " ");
    }
    if underscores {
        s = s.replace('_', " ");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn obfuscation_cases_from_sabnzbd() {
        // tests/test_deobfuscate_filenames.py
        assert!(is_probably_obfuscated(
            "599c1c9e2bdfb5114044bf25152b7eaa.mkv"
        ));
        assert!(is_probably_obfuscated(
            "/my/blabla/directory/stuff/599c1c9e2bdfb5114044bf25152b7eaa.mkv"
        ));
        assert!(is_probably_obfuscated(
            "/my/blabla/directory/stuff/afgm.avi"
        ));
        assert!(is_probably_obfuscated(
            "/my/blabla/directory/stuff/afgm2020.avi"
        ));
        assert!(is_probably_obfuscated("MUGNjK3zi65TtN.mkv"));
        assert!(is_probably_obfuscated("T306077.avi"));
        assert!(is_probably_obfuscated("bar10nmbkkjjdfr.mkv"));
        assert!(is_probably_obfuscated("4rFF-fdtd480p.bin"));
        assert!(is_probably_obfuscated(
            "e0nFmxBNTprpbQiVQ44WeEwSrBkLlJ7IgaSj3uzFu455FVYG3q.bin"
        ));
        assert!(is_probably_obfuscated(
            "e0nFmxBNTprpbQiVQ44WeEwSrBkLlJ7IgaSj3uzFu455FVYG3q"
        ));
        assert!(is_probably_obfuscated(
            "0675e29e9abfd2.f7d069dab0b853283cc1b069a25f82.6547"
        ));
        assert!(is_probably_obfuscated(
            "[BlaBla] something [More] something b2.bef89a622e4a23f07b0d3757ad5e8a.a0 [Brrr]"
        ));
        assert!(is_probably_obfuscated("abc.xyz.a4c567edbcbf27.BLA"));
        assert!(is_probably_obfuscated("abc.xyz.iso"));
        assert!(is_probably_obfuscated("greatdistro.iso"));
        assert!(is_probably_obfuscated("my.download.2020"));

        assert!(!is_probably_obfuscated(
            "/my/blabla/directory/stuff/My Favorite Distro S03E04.iso"
        ));
        assert!(!is_probably_obfuscated(
            "/my/blabla/directory/stuff/Great Distro (2020).iso"
        ));
        assert!(!is_probably_obfuscated("ubuntu.2004.iso"));
        assert!(!is_probably_obfuscated(
            "/my/blabla/directory/stuff/GreatDistro2020.iso"
        ));
        assert!(!is_probably_obfuscated("Catullus.avi"));
        assert!(!is_probably_obfuscated("Der.Mechaniker.HDRip.XviD-SG.avi"));
        assert!(!is_probably_obfuscated(
            "Bonjour.1969.FRENCH.BRRiP.XviD.AC3-HuSh.avi"
        ));
        assert!(!is_probably_obfuscated("Bonjour.1969.avi"));
        assert!(!is_probably_obfuscated("This That S01E11"));
        assert!(!is_probably_obfuscated("This_That_S01E11"));
        assert!(!is_probably_obfuscated("this_that_S01E11"));
        assert!(!is_probably_obfuscated("My.Download.2020"));
        assert!(!is_probably_obfuscated("this_that_there_here.avi"));
        assert!(!is_probably_obfuscated("Lorem Ipsum.avi"));
        assert!(!is_probably_obfuscated("Lorem Ipsum"));
    }

    #[test]
    fn decide_name_priority() {
        let rules = FsRules::default();
        let src = NameSources {
            subject_name: "abc123.bin",
            par2_name: Some("Real.Name.mkv"),
            encoded_name: Some("Other Name.mkv"),
        };
        assert_eq!(decide_name(src, &rules), "Real.Name.mkv");
        let src = NameSources {
            par2_name: None,
            ..src
        };
        assert_eq!(decide_name(src, &rules), "Other Name.mkv");
        let src = NameSources {
            encoded_name: Some("599c1c9e2bdfb5114044bf25152b7eaa.mkv"),
            ..src
        };
        assert_eq!(decide_name(src, &rules), "abc123.bin");
        // par2 subject names never take the yEnc name.
        let src = NameSources {
            subject_name: "set.vol00+01.par2",
            par2_name: None,
            encoded_name: Some("Nice Name.par2"),
        };
        assert_eq!(decide_name(src, &rules), "set.vol00+01.par2");
        // par2 names may contain sub-directories; unsafe parts are dropped.
        let src = NameSources {
            subject_name: "x",
            par2_name: Some("sub/../dir/file.txt"),
            encoded_name: None,
        };
        assert_eq!(decide_name(src, &rules), "sub/dir/file.txt");
    }

    #[test]
    fn unique_names() {
        let mut taken = HashSet::new();
        taken.insert("a.rar".to_owned());
        taken.insert("a.1.rar".to_owned());
        assert_eq!(unique_name("a.rar", &taken, |_| false), "a.2.rar");
        assert_eq!(unique_name("b.rar", &taken, |_| false), "b.rar");
        assert_eq!(unique_name("b.rar", &taken, |n| n == "b.rar"), "b.1.rar");
        assert_eq!(unique_name("noext", &taken, |n| n == "noext"), "noext.1");
    }

    #[test]
    fn wildcards() {
        assert!(wildcard_match("alt.binaries.*", "ALT.binaries.tv"));
        assert!(wildcard_match("tv?hd", "tv-hd"));
        assert!(!wildcard_match("tv", "tv > hd"));
        assert!(wildcard_match("*", ""));
        assert!(wildcard_match("a*b*c", "aXXbYYc"));
        assert!(!wildcard_match("a*b*c", "aXXbYY"));
    }

    #[test]
    fn nzf_ids_roundtrip() {
        for i in [0u32, 1, 35, 36, 12345, 999_999] {
            assert_eq!(parse_nzf_id(&nzf_id(i)), Some(i));
        }
        assert_eq!(nzf_id(0), "SABnzbd_nzf_00000000");
        assert_eq!(parse_nzf_id("SABnzbd_nzo_1"), None);
    }

    #[test]
    fn replacements() {
        assert_eq!(
            apply_name_replacements("a b.c_d", true, false, false),
            "a_b.c_d"
        );
        assert_eq!(
            apply_name_replacements("a b.c_d", false, true, true),
            "a b c d"
        );
    }
}
