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

/// Obfuscated-name heuristic, shared with post-processing (lives in `fenzbd-nzb`).
pub use fenzbd_nzb::is_probably_obfuscated;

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
            encoded_name: Some("0f1e2d3c4b5a69788796a5b4c3d2e1f0.mkv"),
            ..src
        };
        assert_eq!(decide_name(src, &rules), "abc123.bin");
        // par2 subject names never take the yEnc name.
        let src = NameSources {
            subject_name: "pack.vol03+04.par2",
            par2_name: None,
            encoded_name: Some("Nice Name.par2"),
        };
        assert_eq!(decide_name(src, &rules), "pack.vol03+04.par2");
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
