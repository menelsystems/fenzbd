//! Subject-line to filename extraction and filename classification.

use std::sync::LazyLock;

use regex::Regex;

use crate::jobname::splitext;

#[allow(clippy::expect_used)] // constant pattern, covered by tests
static RE_QUOTES: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#""([^"]*)""#).expect("valid regex"));

#[allow(clippy::expect_used)] // constant pattern, covered by tests
static RE_BASIC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b([\w\-+()' .,]+(?:\[[\w\-/+()' .,]*][\w\-+()' .,]*)*\.[A-Za-z0-9]{2,4})\b")
        .expect("valid regex")
});

#[allow(clippy::expect_used)] // constant pattern, covered by tests
static RE_PAR2_VOL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.vol(\d*)[+-](\d*)\.par2$").expect("valid regex"));

#[allow(clippy::expect_used)] // constant pattern, covered by tests
static RE_RAR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\.(part\d*\.rar|rar|r\d\d|s\d\d|t\d\d|u\d\d|v\d\d)$").expect("valid regex")
});

/// sabnzbd's `RAR_RE`, which additionally matches `.001`-style split files.
#[allow(clippy::expect_used)] // constant pattern, covered by tests
static RE_RAR_OR_SPLIT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\.(part\d*\.rar|rar|r\d\d|s\d\d|t\d\d|u\d\d|v\d\d|\d\d\d?\d)$")
        .expect("valid regex")
});

#[allow(clippy::expect_used)] // constant pattern, covered by tests
static RE_SPLIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.\d{3,4}$").expect("valid regex"));

#[allow(clippy::expect_used)] // constant pattern, covered by tests
static RE_7Z_MULTI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\.7z\.\d+$").expect("valid regex"));

/// Extract a filename from a Usenet subject line, returning the whole subject when in doubt.
///
/// Order of preference, as in sabnzbd:
/// 1. the first non-empty `"quoted"` string (a quoted name may have any extension),
/// 2. the first filename-like token (`name.ext` with a 2-4 character extension, possibly
///    inside `[...]`),
/// 3. the subject itself.
pub fn filename_from_subject(subject: &str) -> &str {
    for caps in RE_QUOTES.captures_iter(subject) {
        if let Some(m) = caps.get(1) {
            let name = m.as_str().trim_matches([' ', '"']);
            if !name.is_empty() {
                return name;
            }
        }
    }
    for caps in RE_BASIC.captures_iter(subject) {
        if let Some(m) = caps.get(1) {
            let name = m.as_str().trim();
            if !name.is_empty() {
                return name;
            }
        }
    }
    subject
}

/// Block range of a par2 recovery volume (`name.vol000+01.par2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Par2Volume {
    /// Index of the first recovery block.
    pub first_block: u32,
    /// Number of recovery blocks named in the file name (as sabnzbd reads it, also for the
    /// legacy `vol001-003` spelling); `None` when the name does not say (`vol01-`,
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

impl FileKind {
    /// Classify by (case-insensitive) filename.
    pub fn from_filename(name: &str) -> Self {
        let lower = name.to_lowercase();
        if lower.ends_with(".par2") {
            return match RE_PAR2_VOL.captures(&lower) {
                Some(c) => {
                    let num = |m: &str| m.parse::<u32>().ok();
                    // `volXX+YY`: start XX, YY blocks. `vol-YY` has no start: YY is the
                    // block count in sabnzbd's naming, stored as the start like sabnzbd.
                    // An empty count (`vol01-`) means "unknown from the name".
                    let (first_block, blocks) = if c[1].is_empty() {
                        (num(&c[2]).unwrap_or(0), None)
                    } else {
                        (num(&c[1]).unwrap_or(u32::MAX), num(&c[2]))
                    };
                    Self::Par2Volume(Par2Volume {
                        first_block,
                        blocks,
                    })
                }
                None => Self::Par2Index,
            };
        }
        if RE_7Z_MULTI.is_match(&lower) || lower.ends_with(".7z") {
            Self::SevenZip
        } else if lower.ends_with(".zip") {
            Self::Zip
        } else if RE_RAR.is_match(&lower) {
            Self::Rar
        } else if RE_SPLIT.is_match(&lower) {
            Self::Split
        } else if lower.ends_with(".sfv") {
            Self::Sfv
        } else if lower.ends_with(".nfo") {
            Self::Nfo
        } else {
            Self::Other
        }
    }

    /// True for par2 index and volume files.
    pub fn is_par2(self) -> bool {
        matches!(self, Self::Par2Index | Self::Par2Volume(_))
    }
}

/// Opaque sort key, see [`NzbFile::download_order_key`](crate::NzbFile::download_order_key).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct DownloadOrderKey {
    tier: u8,
    group_base: String,
    local_group: u8,
    type_rank: u8,
    name: String,
}

pub(crate) fn download_order_key(filename: &str) -> DownloadOrderKey {
    let name = filename.to_lowercase();
    let (base, ext) = splitext(&name);
    let is_par2 = ext == ".par2";
    let is_vol_par2 = is_par2 && base.contains(".vol");
    let is_mini_par2 = is_par2 && !is_vol_par2;
    let rar = RE_RAR_OR_SPLIT.captures(&name);

    let tier = if is_mini_par2 {
        0
    } else if is_vol_par2 {
        2
    } else {
        1
    };
    let (group_base, local_group, type_rank) = if tier == 1 {
        match rar {
            Some(c) => {
                let start = c.get(0).map_or(name.len(), |m| m.start());
                let main = c.get(1).is_some_and(|g| g.as_str() == "rar");
                (name[..start].to_owned(), 0, u8::from(!main))
            }
            None => (base.to_owned(), 1, 0),
        }
    } else {
        (String::new(), 0, 0)
    };
    DownloadOrderKey {
        tier,
        group_base,
        local_group,
        type_rank,
        name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extractor_cases_from_sabnzbd() {
        let cases: &[(&str, &str)] = &[
            (
                r#"Great stuff (001/143) - "Filename.txt" yEnc (1/1)"#,
                "Filename.txt",
            ),
            (
                r#""910a284f98ebf57f6a531cd96da48838.vol01-03.par2" yEnc (1/3)"#,
                "910a284f98ebf57f6a531cd96da48838.vol01-03.par2",
            ),
            (
                r#"Subject-KrzpfTest [02/30] - ""KrzpfTest.part.nzb"" yEnc"#,
                "KrzpfTest.part.nzb",
            ),
            (
                r#"[PRiVATE]-[WtFnZb]-[Supertje-_S03E11-12_-blabla_+_blabla_WEBDL-480p.mkv]-[4/12] - "" yEnc 9786 (1/1366)"#,
                "Supertje-_S03E11-12_-blabla_+_blabla_WEBDL-480p.mkv",
            ),
            (
                r#"[N3wZ] MAlXD245333\::[PRiVATE]-[WtFnZb]-[Show.S04E04.720p.AMZN.WEBRip.x264-GalaxyTV.mkv]-[1/2] - "" yEnc  293197257 (1/573)"#,
                "Show.S04E04.720p.AMZN.WEBRip.x264-GalaxyTV.mkv",
            ),
            (
                r#"reftestnzb bf1664007a71 [1/6] - "20b9152c-57eb-4d02-9586-66e30b8e3ac2" yEnc (1/22) 15728640"#,
                "20b9152c-57eb-4d02-9586-66e30b8e3ac2",
            ),
            (
                "Re: REQ Author Child's The Book-Thanks much - Child, Lee - Author - The Book.epub (1/1)",
                "REQ Author Child's The Book-Thanks much - Child, Lee - Author - The Book.epub",
            ),
            (
                r#"63258-0[001/101] - "63258-2.0" yEnc (1/250) (1/250)"#,
                "63258-2.0",
            ),
            (
                r#"63258-0[001/101] - "63258-2.0toolong" yEnc (1/250) (1/250)"#,
                "63258-2.0toolong",
            ),
            (
                "Singer - A Album (2005) - [04/25] - 02 Sweetest Somebody (I Know).flac",
                "Singer - A Album (2005) - [04/25] - 02 Sweetest Somebody (I Know).flac",
            ),
            ("<>random!>", "<>random!>"),
            ("nZb]-[Supertje-_S03E11-12_", "nZb]-[Supertje-_S03E11-12_"),
            ("Bla [Now it's done.exe]", "Now it's done.exe"),
            (
                "Bla [Now it's done.123nonsense]",
                "Bla [Now it's done.123nonsense]",
            ),
            (
                r#"[PRiVATE]-[WtFnZb]-[00000.clpi]-[1/46] - "" yEnc  788 (1/1)"#,
                "00000.clpi",
            ),
            (
                r#"[PRiVATE]-[WtFnZb]-[Video_(2001)_AC5.1_-RELEASE_[TAoE].mkv]-[1/23] - "" yEnc 1234567890 (1/23456)"#,
                "Video_(2001)_AC5.1_-RELEASE_[TAoE].mkv",
            ),
            (
                r#"[PRiVATE]-[WtFnZb]-[219]-[1/series.name.s01e01.1080p.web.h264-group.mkv] -  yEnc (1/[PRiVATE] \c2b510b594\::686ea969999193.155368eba4965e56a8cd263382e012.f2712fdc::/97bd201cf931/) 1 (1/0)"#,
                "series.name.s01e01.1080p.web.h264-group.mkv",
            ),
            (
                r#"[PRiVATE]-[WtFnZb]-[/More.Bla.S02E01.1080p.WEB.h264-EDITH[eztv.re].mkv-WtF[nZb]/More.Bla.S02E01.1080p.WEB.h264-EDITH.mkv]-[1/2] - "" yEnc  2990558544 (1/4173)"#,
                "More.Bla.S02E01.1080p.WEB.h264-EDITH[eztv.re].mkv",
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
        assert_eq!(FileKind::from_filename("a.7z"), SevenZip);
        assert_eq!(FileKind::from_filename("a.7z.002"), SevenZip);
        assert_eq!(FileKind::from_filename("a.zip"), Zip);
        assert_eq!(FileKind::from_filename("a.001"), Split);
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
                "hello.world.par2",
                "hello.world.part01.rar",
                "hello.world.part02.rar",
                "hello.world.part03.rar",
                "hello.world.sample.mkv",
                "hello.world.sfv",
                "hello.world.nfo",
                "hello.world.vol000-001.par2",
                "hello.world.vol001-003.par2",
            ],
            &[
                "a.s01e01.par2",
                "a.s01e01.vol000-001.par2",
                "a.s01e01.vol001-003.par2",
                "a.s01e02.par2",
                "a.s01e02.vol000-001.par2",
                "a.s01e02.rar",
                "a.s01e03.rar",
                "a.s01e03.r00",
                "a.s01e01.rar",
                "a.s01e01.sfv",
                "a.s01e03.r01",
                "a.s01e02.r00",
                "a.s01e03.par2",
                "a.s01e01.sample.mkv",
                "a.s01e02.sample.mkv",
                "a.s01e03.sample.mkv",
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
            "x.vol000+01.par2",
            "x.r00",
            "x.rar",
            "x.par2",
            "x.nfo",
            "x.r01",
        ]);
        assert_eq!(v.first().map(String::as_str), Some("x.par2"));
        assert_eq!(v.last().map(String::as_str), Some("x.vol000+01.par2"));
        let rar = v.iter().position(|n| n == "x.rar");
        let r00 = v.iter().position(|n| n == "x.r00");
        assert!(rar < r00, "main rar before volumes: {v:?}");
    }
}
