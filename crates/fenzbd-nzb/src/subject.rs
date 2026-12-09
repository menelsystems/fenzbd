//! Subject-line to filename extraction and filename classification.
//!
//! Usenet posters put the file name in the subject in a handful of styles:
//! quoted (`"name.ext"`), bare (`name.ext`), or inside square brackets used
//! as field separators (`[...]-[name.ext]-[3/9]`). The extractor below looks
//! for a quoted name first and then for the first token that reads like a
//! file name, falling back to the whole subject.

use crate::jobname::splitext;

/// Extract a filename from a Usenet subject line, returning the whole subject when in doubt.
///
/// Order of preference:
/// 1. the text of the first `"..."` pair that is not blank (any extension, or none),
/// 2. the first token that reads like `name.ext`: letters, digits and `_-+()' .,` (with optional
///    `[...]` groups) ending in a dot and a 2-4 character alphanumeric extension,
/// 3. the subject itself.
pub fn filename_from_subject(subject: &str) -> &str {
    quoted_name(subject)
        .or_else(|| find_name_token(subject))
        .unwrap_or(subject)
}

/// Text between the first pair of double quotes whose content is not blank.
/// Quotes pair up left to right: 1st with 2nd, 3rd with 4th and so on.
fn quoted_name(subject: &str) -> Option<&str> {
    let pieces: Vec<&str> = subject.split('"').collect();
    // Odd pieces lie between a quote pair, provided a closing quote follows.
    pieces
        .iter()
        .enumerate()
        .skip(1)
        .step_by(2)
        .take_while(|(i, _)| *i + 1 < pieces.len())
        .map(|(_, p)| p.trim_matches(' '))
        .find(|p| !p.is_empty())
}

/// Word characters in the sense of a regex `\w`: letters, digits, `_`.
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Characters a bare file name may consist of.
fn is_name_char(c: char) -> bool {
    is_word(c) || matches!(c, '-' | '+' | '(' | ')' | '\'' | ' ' | '.' | ',')
}

/// Whether there is a word boundary between `before` and `after`.
fn boundary(before: Option<char>, after: Option<char>) -> bool {
    before.is_some_and(is_word) != after.is_some_and(is_word)
}

/// Find the first token that looks like `name.ext` in free text.
///
/// A token is a run of name characters (letters, digits and `_-+()' .,`)
/// that may contain bracketed groups (`[...]`, which may also hold `/`), and
/// that ends in a dot plus a 2-4 character ASCII alphanumeric extension at a
/// word boundary. It must start at a word boundary with a name character. Of
/// the tokens starting at the earliest such position the longest wins; the
/// result is trimmed of surrounding whitespace.
fn find_name_token(text: &str) -> Option<&str> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let at = |i: usize| chars.get(i).map(|&(_, c)| c);
    let byte = |i: usize| chars.get(i).map_or(text.len(), |&(b, _)| b);

    for start in 0..chars.len() {
        let first = chars[start].1;
        if !is_name_char(first) || !boundary(start.checked_sub(1).and_then(at), Some(first)) {
            continue;
        }
        // Walk the token, remembering every position where the part before a
        // `.ext` could end (anywhere outside an unfinished bracket group).
        let mut best = None;
        let mut i = start;
        loop {
            match at(i) {
                Some(c) if is_name_char(c) => i += 1,
                Some('[') if i > start => {
                    let close = (i + 1..chars.len())
                        .find(|&k| !matches!(at(k), Some(c) if is_name_char(c) || c == '/'));
                    match close {
                        Some(k) if at(k) == Some(']') => i = k + 1,
                        _ => break,
                    }
                }
                _ => break,
            }
            if let Some(end) = extension_end(&chars, i) {
                best = Some(end);
            }
        }
        if let Some(end) = best {
            return Some(text[byte(start)..byte(end)].trim());
        }
    }
    None
}

/// If a `.ext` (2-4 ASCII alphanumerics, then a word boundary) starts at char
/// index `dot`, the char index just past it.
fn extension_end(chars: &[(usize, char)], dot: usize) -> Option<usize> {
    if chars.get(dot).map(|&(_, c)| c) != Some('.') {
        return None;
    }
    let alnum = chars[dot + 1..]
        .iter()
        .take_while(|&&(_, c)| c.is_ascii_alphanumeric())
        .count();
    // The extension may be a prefix of a longer alphanumeric run only if a
    // word boundary follows it, which an ASCII alphanumeric never gives.
    (2..=4).rev().find_map(|len| {
        let end = dot + 1 + len;
        let next = chars.get(end).map(|&(_, c)| c);
        (len <= alnum && boundary(Some('x'), next)).then_some(end)
    })
}

/// Block range of a par2 recovery volume (`name.vol000+01.par2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Par2Volume {
    /// Index of the first recovery block.
    pub first_block: u32,
    /// Number of recovery blocks named in the file name (also for the legacy
    /// `vol001-003` spelling); `None` when the name does not say (`vol01-`,
    /// `vol-01`), in which case it must come from the file contents.
    pub blocks: Option<u32>,
}

/// Coarse classification of a file by name, used for ordering and job-type decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileKind {
    /// `name.par2` without a volume part (the small index file).
    Par2Index,
    /// `name.volXXX+YY.par2`.
    Par2Volume(Par2Volume),
    /// `.rar`, `.partNN.rar`, `.r00`-style volumes.
    Rar,
    /// `.7z` or `.7z.001`.
    SevenZip,
    /// `.zip`.
    Zip,
    /// `.001`-style raw split files.
    Split,
    /// `.sfv` checksum file.
    Sfv,
    /// `.nfo` info file.
    Nfo,
    /// Anything else.
    Other,
}

/// `name.vol<a>(+|-)<b>.par2` (lower-case input): the two digit strings.
fn par2_volume_digits(lower: &str) -> Option<(&str, &str)> {
    let stem = lower.strip_suffix(".par2")?;
    let spec = &stem[stem.rfind(".vol")? + 4..];
    let sep = spec.find(['+', '-'])?;
    let (a, b) = (&spec[..sep], &spec[sep + 1..]);
    let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    (digits(a) && digits(b)).then_some((a, b))
}

/// Number of ASCII digits at the end of `s`.
fn trailing_digits(s: &str) -> usize {
    s.bytes().rev().take_while(u8::is_ascii_digit).count()
}

/// Where the archive-volume suffix of a lower-case name starts, and whether
/// it is the plain first volume (`.rar` alone).
///
/// Recognised: `.rar`, `.part<digits>.rar`, the old-style `.r00`..`.v99`
/// continuation volumes and, with `with_split`, numbered pieces `.001`/`.0001`.
fn archive_suffix(lower: &str, with_split: bool) -> Option<(usize, bool)> {
    if let Some(stem) = lower.strip_suffix(".rar") {
        let digits = trailing_digits(stem);
        if let Some(part) = stem[..stem.len() - digits].strip_suffix(".part") {
            return Some((part.len(), false));
        }
        return Some((stem.len(), true));
    }
    let dot = lower.rfind('.')?;
    let ext = &lower.as_bytes()[dot + 1..];
    let numbered = |n: usize| ext.len() == n && ext.iter().all(u8::is_ascii_digit);
    let old_style = ext.len() == 3
        && (b'r'..=b'v').contains(&ext[0])
        && ext[1..].iter().all(u8::is_ascii_digit);
    (old_style || (with_split && (numbered(3) || numbered(4)))).then_some((dot, false))
}

impl FileKind {
    /// Classify by (case-insensitive) filename.
    pub fn from_filename(name: &str) -> Self {
        let lower = name.to_lowercase();
        if lower.ends_with(".par2") {
            let Some((a, b)) = par2_volume_digits(&lower) else {
                return Self::Par2Index;
            };
            let num = |s: &str| s.parse::<u32>().ok();
            // `volA+B`: blocks A.. (B of them). A missing A (`vol-B`) leaves
            // only one number, which is taken as the start; a missing B
            // (`volA-`) means the name does not give the count.
            let volume = if a.is_empty() {
                Par2Volume {
                    first_block: num(b).unwrap_or(0),
                    blocks: None,
                }
            } else {
                Par2Volume {
                    first_block: num(a).unwrap_or(u32::MAX),
                    blocks: num(b),
                }
            };
            return Self::Par2Volume(volume);
        }
        let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
        let seven_zip_piece = lower.rsplit_once('.').is_some_and(|(stem, e)| {
            stem.ends_with(".7z") && !e.is_empty() && trailing_digits(e) == e.len()
        });
        match ext {
            "7z" => Self::SevenZip,
            _ if seven_zip_piece => Self::SevenZip,
            "zip" => Self::Zip,
            _ if archive_suffix(&lower, false).is_some() => Self::Rar,
            _ if (3..=4).contains(&ext.len()) && trailing_digits(ext) == ext.len() => Self::Split,
            "sfv" => Self::Sfv,
            "nfo" => Self::Nfo,
            _ => Self::Other,
        }
    }

    /// True for par2 index and volume files.
    pub fn is_par2(self) -> bool {
        matches!(self, Self::Par2Index | Self::Par2Volume(_))
    }
}

/// Opaque sort key, see [`NzbFile::download_order_key`](crate::NzbFile::download_order_key).
///
/// Download order: par2 index files, then the payload grouped by release
/// (archive volumes of a set together, its first `.rar` volume leading, then
/// the set's other files), and par2 recovery volumes last.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DownloadOrderKey {
    phase: Phase,
    group: String,
    member: Member,
    name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Phase {
    Par2Index,
    Payload,
    Par2Recovery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Member {
    FirstVolume,
    LaterVolume,
    Other,
}

pub(crate) fn download_order_key(filename: &str) -> DownloadOrderKey {
    let name = filename.to_lowercase();
    let (stem, ext) = splitext(&name);
    let (phase, group, member) = if ext == ".par2" {
        let phase = if stem.contains(".vol") {
            Phase::Par2Recovery
        } else {
            Phase::Par2Index
        };
        (phase, String::new(), Member::FirstVolume)
    } else if let Some((at, first)) = archive_suffix(&name, true) {
        let member = if first {
            Member::FirstVolume
        } else {
            Member::LaterVolume
        };
        (Phase::Payload, name[..at].to_owned(), member)
    } else {
        (Phase::Payload, stem.to_owned(), Member::Other)
    };
    DownloadOrderKey {
        phase,
        group,
        member,
        name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subject_extraction() {
        let cases: &[(&str, &str)] = &[
            // quoted names win, whatever their extension
            (
                r#"Weekly backup [03/17] - "photos-2019.tar" yEnc (1/40)"#,
                "photos-2019.tar",
            ),
            (
                r#""c3d9e2a1f0b4.vol07+08.par2" yEnc (2/9)"#,
                "c3d9e2a1f0b4.vol07+08.par2",
            ),
            // doubled quotes around the name
            (
                r#"Batch-Q [11/12] - ""batchq.sample.nzb"" yEnc"#,
                "batchq.sample.nzb",
            ),
            // an empty "" pair is skipped; the bracketed name is found instead
            (
                r#"[TEAM]-[upload]-[Garden_Tour_E02_-_tulips_+_roses_576p.mkv]-[2/7] - "" yEnc 4411 (1/90)"#,
                "Garden_Tour_E02_-_tulips_+_roses_576p.mkv",
            ),
            (
                r#"[ab12]\x[TEAM]-[up]-[Docs.E07.540p.WEB.x265-crew.mkv]-[1/3] - "" yEnc 778899 (1/12)"#,
                "Docs.E07.540p.WEB.x265-crew.mkv",
            ),
            // quoted text without an extension
            (
                r#"archive 77aa [2/5] - "4b8f1c2e-0d1e-4a55-9a77-1f2e3d4c5b6a" yEnc (1/8)"#,
                "4b8f1c2e-0d1e-4a55-9a77-1f2e3d4c5b6a",
            ),
            // a bare name ends at the extension; leading text that fits is kept
            (
                "Fwd: wanted - Smith, Ann - Field Notes, Vol 2.pdf (1/1)",
                "wanted - Smith, Ann - Field Notes, Vol 2.pdf",
            ),
            (r#"9921-3[002/050] - "9921-4.5" yEnc (1/3)"#, "9921-4.5"),
            (
                r#"9921-3[002/050] - "9921-4.5longer" yEnc (1/3)"#,
                "9921-4.5longer",
            ),
            (
                "Band - Live (1999) - [07/14] - 05 Night Drive (Remix).ogg",
                "Band - Live (1999) - [07/14] - 05 Night Drive (Remix).ogg",
            ),
            // nothing name-like: the subject comes back unchanged
            ("%%! ~~ ##", "%%! ~~ ##"),
            ("kit]-[Draft_part_", "kit]-[Draft_part_"),
            ("Note [We're there.doc]", "We're there.doc"),
            // the extension must end at a word boundary
            ("Note [We're there.12345x]", "Note [We're there.12345x]"),
            (
                r#"[TEAM]-[up]-[00012.mpls]-[1/9] - "" yEnc  512 (1/1)"#,
                "00012.mpls",
            ),
            // brackets inside the name are kept
            (
                r#"[TEAM]-[up]-[Clip_(2010)_DTS_-GRP_[XYZ].mp4]-[1/5] - "" yEnc 99 (1/50)"#,
                "Clip_(2010)_DTS_-GRP_[XYZ].mp4",
            ),
            // a slash-separated path: the last component
            (
                r#"[TEAM]-[up]-[77]-[1/show.title.s02e03.720p.web.h265-crew.mkv] -  yEnc (1/[x] \9f::1a2b::/c3/) 1 (1/0)"#,
                "show.title.s02e03.720p.web.h265-crew.mkv",
            ),
            // a bracket group with a slash continues the name
            (
                r#"[TEAM]-[up]-[/Other.Show.S03E09.1080p.WEB.h265-CREW[site.org].mkv-X[y]/Other.Show.S03E09.mkv]-[1/2] - "" yEnc 12 (1/3)"#,
                "Other.Show.S03E09.1080p.WEB.h265-CREW[site.org].mkv",
            ),
        ];
        for (subject, want) in cases {
            assert_eq!(filename_from_subject(subject), *want, "subject: {subject}");
        }
    }

    #[test]
    fn extra_extractor_cases() {
        assert_eq!(filename_from_subject(""), "");
        assert_eq!(filename_from_subject(r#"x "  " y file.rar"#), "y file.rar");
        assert_eq!(filename_from_subject(r#"a "  b.txt  " c"#), "b.txt");
        assert_eq!(filename_from_subject(r#"unbalanced "x.rar"#), "x.rar");
        assert_eq!(filename_from_subject("ab.c"), "ab.c");
        assert_eq!(filename_from_subject("ab.cdefg"), "ab.cdefg");
        assert_eq!(filename_from_subject("[x.mkv"), "x.mkv");
    }

    #[test]
    fn classifies() {
        use FileKind::*;
        assert_eq!(FileKind::from_filename("a.par2"), Par2Index);
        assert_eq!(FileKind::from_filename("A.PAR2"), Par2Index);
        assert_eq!(
            FileKind::from_filename("a.vol000+01.par2"),
            Par2Volume(super::Par2Volume {
                first_block: 0,
                blocks: Some(1)
            })
        );
        assert_eq!(
            FileKind::from_filename("a.VOL015+16.PAR2"),
            Par2Volume(super::Par2Volume {
                first_block: 15,
                blocks: Some(16)
            })
        );
        assert_eq!(
            FileKind::from_filename("a.vol001-003.par2"),
            Par2Volume(super::Par2Volume {
                first_block: 1,
                blocks: Some(3)
            })
        );
        assert_eq!(FileKind::from_filename("a.vol.par2"), Par2Index);
        assert_eq!(
            FileKind::from_filename("a.vol-01.par2"),
            Par2Volume(super::Par2Volume {
                first_block: 1,
                blocks: None
            })
        );
        assert_eq!(
            FileKind::from_filename("a.vol01-.par2"),
            Par2Volume(super::Par2Volume {
                first_block: 1,
                blocks: None
            })
        );
        assert_eq!(FileKind::from_filename("a.part01.rar"), Rar);
        assert_eq!(FileKind::from_filename("a.r00"), Rar);
        assert_eq!(FileKind::from_filename("a.V12"), Rar);
        assert_eq!(FileKind::from_filename("a.7z"), SevenZip);
        assert_eq!(FileKind::from_filename("a.7z.002"), SevenZip);
        assert_eq!(FileKind::from_filename("a.zip"), Zip);
        assert_eq!(FileKind::from_filename("a.001"), Split);
        assert_eq!(FileKind::from_filename("a.0001"), Split);
        assert_eq!(FileKind::from_filename("a.01"), Other);
        assert_eq!(FileKind::from_filename("a.sfv"), Sfv);
        assert_eq!(FileKind::from_filename("a.nfo"), Nfo);
        assert_eq!(FileKind::from_filename("a.mkv"), Other);
        assert!(Par2Index.is_par2() && !Rar.is_par2());
    }

    fn sorted(names: &[&str]) -> Vec<String> {
        let mut v: Vec<_> = names.iter().map(|n| (download_order_key(n), *n)).collect();
        v.sort();
        v.into_iter().map(|(_, n)| n.to_owned()).collect()
    }

    #[test]
    fn download_order_is_input_order_independent() {
        let sets: [&[&str]; 2] = [
            &[
                "trip.photos.par2",
                "trip.photos.part1.rar",
                "trip.photos.part2.rar",
                "trip.photos.part3.rar",
                "trip.photos.preview.jpg",
                "trip.photos.sfv",
                "trip.photos.nfo",
                "trip.photos.vol00+01.par2",
                "trip.photos.vol01+02.par2",
            ],
            &[
                "b.e01.par2",
                "b.e01.vol00+01.par2",
                "b.e02.par2",
                "b.e02.rar",
                "b.e03.rar",
                "b.e03.r00",
                "b.e01.rar",
                "b.e01.nfo",
                "b.e03.r01",
                "b.e02.r00",
                "b.e03.par2",
                "b.e01.cover.jpg",
                "b.e03.cover.jpg",
            ],
        ];
        for names in sets {
            let mut rev: Vec<&str> = names.to_vec();
            rev.reverse();
            assert_eq!(sorted(names), sorted(&rev));
        }
    }

    #[test]
    fn download_order_shape() {
        let v = sorted(&[
            "y.vol00+02.par2",
            "y.r01",
            "y.rar",
            "y.par2",
            "y.sfv",
            "y.r00",
            "y.001",
            "z.part1.rar",
            "z.part2.rar",
            "z.txt",
        ]);
        assert_eq!(
            v,
            [
                "y.par2",
                "y.rar",
                "y.001",
                "y.r00",
                "y.r01",
                "y.sfv",
                "z.part1.rar",
                "z.part2.rar",
                "z.txt",
                "y.vol00+02.par2",
            ]
        );
    }
}
