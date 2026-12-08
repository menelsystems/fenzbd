//! The rule pipeline: every rule scans the name for one kind of token and records a [`Claim`]
//! (a byte span plus a typed value). Rules run in priority order and a rule may only claim text
//! that no earlier rule claimed. Afterwards `assemble` derives title, episode title and
//! release group from the text *between* the claims.

use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::Date;

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| {
            // The patterns are literals checked by the unit tests.
            #[allow(clippy::expect_used)]
            Regex::new($pat).expect("static regex is valid")
        });
    };
}

/// What a claim means.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Prop {
    Date(Date),
    Year(u32),
    Episodic {
        seasons: Vec<u32>,
        episodes: Vec<u32>,
    },
    ScreenSize(String),
    Source(String),
    VideoCodec(String),
    AudioCodec {
        codec: String,
        channels: Option<String>,
    },
    AudioChannels(String),
    ColorDepth(String),
    Other(String),
    Edition(String),
    Language(String),
    Website(String),
    Crc32(String),
    Cd(u32),
    Part(u32),
    GroupBracket(String),
}

impl Prop {
    /// Leading decoration that is not part of the title (`[www.site.org]`, `[Group]`).
    pub(super) fn is_prefix(&self) -> bool {
        matches!(self, Prop::Website(_) | Prop::GroupBracket(_))
    }

    /// Technical properties; a release group can only follow one of these.
    pub(super) fn is_tech(&self) -> bool {
        matches!(
            self,
            Prop::ScreenSize(_)
                | Prop::Source(_)
                | Prop::VideoCodec(_)
                | Prop::AudioCodec { .. }
                | Prop::AudioChannels(_)
                | Prop::ColorDepth(_)
                | Prop::Crc32(_)
        )
    }

    pub(super) fn is_episodic(&self) -> bool {
        matches!(self, Prop::Episodic { .. } | Prop::Date(_))
    }

    /// Kinds that are ordinary words and therefore ambiguous at the very start of a name.
    fn is_wordlike(&self) -> bool {
        matches!(
            self,
            Prop::ScreenSize(_)
                | Prop::Source(_)
                | Prop::VideoCodec(_)
                | Prop::AudioCodec { .. }
                | Prop::AudioChannels(_)
                | Prop::ColorDepth(_)
                | Prop::Other(_)
                | Prop::Edition(_)
                | Prop::Language(_)
        )
    }
}

/// A span of the name that a rule recognised.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Claim {
    pub start: usize,
    pub end: usize,
    pub prop: Prop,
    /// Weak claims are ordinary words that only count as properties once a strong claim
    /// (year, episode, resolution...) came before them, e.g. `French` in `The.French.Connection`.
    pub weak: bool,
}

#[derive(Debug, Default)]
pub(super) struct Claims {
    pub items: Vec<Claim>,
}

impl Claims {
    fn free(&self, start: usize, end: usize) -> bool {
        !self.items.iter().any(|c| start < c.end && c.start < end)
    }

    fn push(&mut self, start: usize, end: usize, prop: Prop, weak: bool) {
        self.items.push(Claim {
            start,
            end,
            prop,
            weak,
        });
    }

    fn has_episodic(&self) -> bool {
        self.items
            .iter()
            .any(|c| matches!(c.prop, Prop::Episodic { .. }))
    }

    fn has_date(&self) -> bool {
        self.items.iter().any(|c| matches!(c.prop, Prop::Date(_)))
    }

    fn has_year(&self) -> bool {
        self.items.iter().any(|c| matches!(c.prop, Prop::Year(_)))
    }
}

/// Run all rules over `text` (the name without its container extension).
pub(super) fn run(text: &str, parts: bool) -> Claims {
    let mut claims = Claims::default();
    website(text, &mut claims);
    crc32(text, &mut claims);
    dates(text, &mut claims);
    screen_size(text, &mut claims);
    episodic(text, &mut claims);
    video_codec(text, &mut claims);
    audio(text, &mut claims);
    color_depth(text, &mut claims);
    source_strong(text, &mut claims);
    if parts {
        part_indicators(text, &mut claims);
    }
    year(text, &mut claims);
    weak_season_episode(text, &mut claims);
    weak_words(text, &mut claims);
    finalize(text, &mut claims);
    real_tag(text, &mut claims);
    group_bracket(text, &mut claims);
    claims.items.sort_by_key(|c| c.start);
    claims
}

// ---------------------------------------------------------------------------------------------
// helpers

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// A span is bounded when it is not glued to alphanumerics on either side.
fn bounded(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    !before.is_some_and(is_word_char) && !after.is_some_and(is_word_char)
}

/// Scan `text` with `re`; `make` turns a match into `(end, prop, weak)` or rejects it.
fn scan(
    re: &Regex,
    text: &str,
    claims: &mut Claims,
    mut make: impl FnMut(&Captures<'_>) -> Option<(usize, Prop, bool)>,
) {
    for caps in re.captures_iter(text) {
        let Some(m) = caps.get(0) else { continue };
        let Some((end, prop, weak)) = make(&caps) else {
            continue;
        };
        if bounded(text, m.start(), end) && claims.free(m.start(), end) {
            claims.push(m.start(), end, prop, weak);
        }
    }
}

fn num(caps: &Captures<'_>, i: usize) -> Option<u32> {
    caps.get(i)?.as_str().parse().ok()
}

fn valid_date(year: i32, month: u32, day: u32) -> bool {
    (1900..=2099).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn make_date(year: i32, month: u32, day: u32) -> Option<Date> {
    valid_date(year, month, day).then_some(Date {
        year,
        month: month as u8,
        day: day as u8,
    })
}

// ---------------------------------------------------------------------------------------------
// rules

re!(
    RE_WEBSITE,
    r"(?i)www\.[a-z0-9-]+(?:\.[a-z0-9-]+)*?\.(?:com|net|org|info|tv|to|cc|me|us|ws|nl|de|uk|se|nu|biz|eu|ru|fr|it|nz|au|ca|io|xyz)"
);
re!(
    RE_WEBSITE_BRACKET,
    r"(?i)\[([a-z0-9-]+(?:\.[a-z0-9-]+)*\.(?:com|net|org|info|tv|to|cc|me|us|ws|nl|de|uk|se|nu|biz|eu|ru|fr|it|nz|au|ca|io|xyz))\]"
);

fn website(text: &str, claims: &mut Claims) {
    scan(&RE_WEBSITE_BRACKET, text, claims, |c| {
        let m = c.get(0)?;
        Some((m.end(), Prop::Website(c.get(1)?.as_str().to_owned()), false))
    });
    scan(&RE_WEBSITE, text, claims, |c| {
        let m = c.get(0)?;
        Some((m.end(), Prop::Website(m.as_str().to_owned()), false))
    });
}

re!(RE_CRC, r"(?i)\[([0-9a-f]{8})\]");

fn crc32(text: &str, claims: &mut Claims) {
    scan(&RE_CRC, text, claims, |c| {
        let m = c.get(0)?;
        Some((
            m.end(),
            Prop::Crc32(c.get(1)?.as_str().to_uppercase()),
            false,
        ))
    });
}

re!(RE_DATE_YMD, r"(\d{4})[-._ /](\d{1,2})[-._ /](\d{1,2})");
re!(RE_DATE_COMPACT, r"(\d{4})(\d{2})(\d{2})");
re!(RE_DATE_DMY, r"(\d{1,2})[-._ ](\d{1,2})[-._ ](\d{4})");
re!(
    RE_DATE_DMONY,
    r"(?i)(\d{1,2})[-._ ](jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*[-._ ](\d{4})"
);
re!(RE_DATE_YYMMDD, r"(\d{2})[-.](\d{2})[-.](\d{2})");

fn month_from_name(name: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let lower = name.to_lowercase();
    MONTHS
        .iter()
        .position(|m| lower.starts_with(m))
        .map(|i| i as u32 + 1)
}

fn dates(text: &str, claims: &mut Claims) {
    scan(&RE_DATE_YMD, text, claims, |c| {
        let d = make_date(num(c, 1)? as i32, num(c, 2)?, num(c, 3)?)?;
        Some((c.get(0)?.end(), Prop::Date(d), false))
    });
    scan(&RE_DATE_COMPACT, text, claims, |c| {
        let d = make_date(num(c, 1)? as i32, num(c, 2)?, num(c, 3)?)?;
        Some((c.get(0)?.end(), Prop::Date(d), false))
    });
    scan(&RE_DATE_DMONY, text, claims, |c| {
        let d = make_date(
            num(c, 3)? as i32,
            month_from_name(c.get(2)?.as_str())?,
            num(c, 1)?,
        )?;
        Some((c.get(0)?.end(), Prop::Date(d), false))
    });
    scan(&RE_DATE_DMY, text, claims, |c| {
        let (a, b, y) = (num(c, 1)?, num(c, 2)?, num(c, 3)? as i32);
        // Day first unless that is impossible (guessit's default for ambiguous numeric dates).
        let d = if b <= 12 {
            make_date(y, b, a).or_else(|| make_date(y, a, b))
        } else {
            make_date(y, a, b)
        }?;
        Some((c.get(0)?.end(), Prop::Date(d), false))
    });
    scan(&RE_DATE_YYMMDD, text, claims, |c| {
        let yy = num(c, 1)? as i32;
        let year = if yy <= 30 { 2000 + yy } else { 1900 + yy };
        let d = make_date(year, num(c, 2)?, num(c, 3)?)?;
        Some((c.get(0)?.end(), Prop::Date(d), false))
    });
}

const SCREEN_HEIGHTS: [u32; 12] = [
    240, 360, 368, 480, 540, 576, 720, 900, 1080, 1440, 2160, 4320,
];

re!(RE_SCREEN_I, r"(?i)(\d{3,4})([pi])");
re!(RE_SCREEN_WXH, r"(?i)(\d{3,4})x(\d{3,4})");
re!(RE_SCREEN_K, r"(?i)([48])k");

fn screen_size(text: &str, claims: &mut Claims) {
    scan(&RE_SCREEN_I, text, claims, |c| {
        let n = num(c, 1)?;
        SCREEN_HEIGHTS.contains(&n).then_some(())?;
        let scan = c.get(2)?.as_str().to_lowercase();
        Some((
            c.get(0)?.end(),
            Prop::ScreenSize(format!("{n}{scan}")),
            false,
        ))
    });
    scan(&RE_SCREEN_WXH, text, claims, |c| {
        let h = num(c, 2)?;
        SCREEN_HEIGHTS.contains(&h).then_some(())?;
        Some((c.get(0)?.end(), Prop::ScreenSize(format!("{h}p")), false))
    });
    scan(&RE_SCREEN_K, text, claims, |c| {
        let v = if c.get(1)?.as_str() == "4" {
            "2160p"
        } else {
            "4320p"
        };
        Some((c.get(0)?.end(), Prop::ScreenSize(v.to_owned()), false))
    });
}

re!(RE_SE, r"(?i)s(\d{1,4})[ ._-]?e(\d{1,4})");
re!(RE_ANIME, r"(?i)s(\d{1,2})[ ._]*-[ ._]*(\d{1,3})");
re!(RE_ABSOLUTE, r"(?i)-[ ._](\d{1,4})(?:v\d)?");
re!(RE_NXNN, r"(?i)(\d{1,2})x(\d{2,3})");
re!(RE_SEASON_WORD, r"(?i)season[ ._-]?(\d{1,3})");
re!(RE_EPISODE_WORD, r"(?i)(?:episode|ep)[ ._-]?(\d{1,4})");
re!(RE_SEASON_ONLY, r"(?i)s(\d{1,3})");
re!(RE_EPISODE_ONLY, r"(?i)e(\d{1,4})");
re!(
    RE_EP_TAIL,
    r"(?i)^(?:([ ._]?e)(\d{1,4})|([ ._]?[-~][ ._]?e?)(\d{1,4})|([ ._]?\+[ ._]?e?)(\d{1,4}))"
);
re!(
    RE_SEASON_TAIL,
    r"(?i)^(?:([ ._]?-[ ._]?s)(\d{1,3})|([ ._]?s)(\d{1,3}))"
);

/// Extend an episode list from `pos` with further `E02`, `-E03`, `-03` or `+04` parts. Dash
/// ranges are expanded (`E01-E03` is 1, 2, 3); repeated `E` markers are taken literally.
fn episode_tail(text: &str, mut pos: usize, episodes: &mut Vec<u32>) -> usize {
    while let Some(c) = RE_EP_TAIL.captures(&text[pos..]) {
        let (value, ranged, literal_e) = if let Some(v) = c.get(2) {
            (v, false, true)
        } else if let Some(v) = c.get(4) {
            (v, true, false)
        } else if let Some(v) = c.get(6) {
            (v, false, false)
        } else {
            break;
        };
        let end = pos + value.end();
        let next = text[end..].chars().next();
        let accepted = match next {
            None => true,
            Some(ch) if literal_e => !is_word_char(ch) || ch.eq_ignore_ascii_case(&'e'),
            Some(ch) => !is_word_char(ch),
        };
        let Ok(n) = value.as_str().parse::<u32>() else {
            break;
        };
        if !accepted {
            break;
        }
        match episodes.last().copied() {
            Some(last) if ranged && n > last && n - last <= 200 => episodes.extend(last + 1..=n),
            _ => episodes.push(n),
        }
        pos = end;
    }
    pos
}

fn episodic(text: &str, claims: &mut Claims) {
    scan(&RE_SE, text, claims, |c| {
        let m = c.get(0)?;
        let mut episodes = vec![num(c, 2)?];
        let end = episode_tail(text, m.end(), &mut episodes);
        Some((
            end,
            Prop::Episodic {
                seasons: vec![num(c, 1)?],
                episodes,
            },
            false,
        ))
    });
    scan(&RE_ANIME, text, claims, |c| {
        Some((
            c.get(0)?.end(),
            Prop::Episodic {
                seasons: vec![num(c, 1)?],
                episodes: vec![num(c, 2)?],
            },
            false,
        ))
    });
    scan(&RE_NXNN, text, claims, |c| {
        let m = c.get(0)?;
        let mut episodes = vec![num(c, 2)?];
        let end = episode_tail(text, m.end(), &mut episodes);
        Some((
            end,
            Prop::Episodic {
                seasons: vec![num(c, 1)?],
                episodes,
            },
            false,
        ))
    });
    scan(&RE_SEASON_WORD, text, claims, |c| {
        Some((
            c.get(0)?.end(),
            Prop::Episodic {
                seasons: vec![num(c, 1)?],
                episodes: Vec::new(),
            },
            false,
        ))
    });
    scan(&RE_EPISODE_WORD, text, claims, |c| {
        let m = c.get(0)?;
        let mut episodes = vec![num(c, 1)?];
        let end = episode_tail(text, m.end(), &mut episodes);
        Some((
            end,
            Prop::Episodic {
                seasons: Vec::new(),
                episodes,
            },
            false,
        ))
    });
    scan(&RE_SEASON_ONLY, text, claims, |c| {
        let m = c.get(0)?;
        let mut seasons = vec![num(c, 1)?];
        let mut pos = m.end();
        while let Some(t) = RE_SEASON_TAIL.captures(&text[pos..]) {
            let (ranged, v) = match (t.get(2), t.get(4)) {
                (Some(v), _) => (true, v),
                (_, Some(v)) => (false, v),
                _ => break,
            };
            let end = pos + v.end();
            if text[end..].chars().next().is_some_and(is_word_char) {
                break;
            }
            let Ok(n) = v.as_str().parse::<u32>() else {
                break;
            };
            match seasons.last().copied() {
                Some(last) if ranged && n > last && n - last <= 50 => seasons.extend(last + 1..=n),
                _ => seasons.push(n),
            }
            pos = end;
        }
        Some((
            pos,
            Prop::Episodic {
                seasons,
                episodes: Vec::new(),
            },
            false,
        ))
    });
    // Fansub style absolute numbering: "[Group] Show Name - 05 [720p]".
    if !claims.has_episodic() && text.starts_with('[') {
        scan(&RE_ABSOLUTE, text, claims, |c| {
            let n = num(c, 1)?;
            let end = c.get(0)?.end();
            // "- 1080" next to a hash tag is a resolution, not an episode.
            if SCREEN_HEIGHTS.contains(&n) {
                return Some((end, Prop::ScreenSize(format!("{n}p")), false));
            }
            Some((
                end,
                Prop::Episodic {
                    seasons: Vec::new(),
                    episodes: vec![n],
                },
                false,
            ))
        });
    }
    if !claims.has_episodic() {
        scan(&RE_EPISODE_ONLY, text, claims, |c| {
            let m = c.get(0)?;
            let mut episodes = vec![num(c, 1)?];
            let end = episode_tail(text, m.end(), &mut episodes);
            Some((
                end,
                Prop::Episodic {
                    seasons: Vec::new(),
                    episodes,
                },
                false,
            ))
        });
    }
}

re!(
    RE_VIDEO,
    r"(?i)x[ ._]?26[45]|h[ ._]?26[45]|hevc|avc|xvid|divx|mpeg[ ._-]?2|vc[ ._-]?1|av1|vp9"
);

fn video_codec(text: &str, claims: &mut Claims) {
    scan(&RE_VIDEO, text, claims, |c| {
        let m = c.get(0)?;
        let key: String = m
            .as_str()
            .to_lowercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let value = match key.as_str() {
            "x264" | "h264" | "avc" => "H.264",
            "x265" | "h265" | "hevc" => "H.265",
            "xvid" => "Xvid",
            "divx" => "DivX",
            "mpeg2" => "MPEG-2",
            "vc1" => "VC-1",
            "av1" => "AV1",
            "vp9" => "VP9",
            _ => return None,
        };
        Some((m.end(), Prop::VideoCodec(value.to_owned()), false))
    });
}

re!(
    RE_AUDIO,
    r"(?i)(e[ ._-]?ac[ ._-]?3|dd\+|ddp|dolby[ ._-]?digital[ ._-]?plus|dolby[ ._-]?digital|dolby[ ._-]?truehd|true[ ._-]?hd|atmos|dts[ ._-]?hd(?:[ ._-]?ma)?|dts[ ._-]?x|dts|dd|ac[ ._-]?3|aac|flac|mp3|opus|l?pcm)(?:[ ._-]?([1-9][.][01]))?"
);
re!(RE_CHANNELS, r"([1-9][.][01])");
re!(RE_CHANNELS_WORD, r"(?i)mono|stereo");

fn audio(text: &str, claims: &mut Claims) {
    scan(&RE_AUDIO, text, claims, |c| {
        let m = c.get(0)?;
        let key: String = c
            .get(1)?
            .as_str()
            .to_lowercase()
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '+')
            .collect();
        let value = match key.as_str() {
            "eac3" | "dd+" | "ddp" | "dolbydigitalplus" => "Dolby Digital Plus",
            "dolbydigital" | "dd" | "ac3" => "Dolby Digital",
            "dolbytruehd" | "truehd" => "Dolby TrueHD",
            "atmos" => "Dolby Atmos",
            "dtshd" | "dtshdma" => "DTS-HD",
            "dtsx" => "DTS:X",
            "dts" => "DTS",
            "aac" => "AAC",
            "flac" => "FLAC",
            "mp3" => "MP3",
            "opus" => "Opus",
            "pcm" | "lpcm" => "PCM",
            _ => return None,
        };
        Some((
            m.end(),
            Prop::AudioCodec {
                codec: value.to_owned(),
                channels: c.get(2).map(|ch| ch.as_str().to_owned()),
            },
            false,
        ))
    });
    scan(&RE_CHANNELS, text, claims, |c| {
        let m = c.get(0)?;
        Some((m.end(), Prop::AudioChannels(m.as_str().to_owned()), true))
    });
    scan(&RE_CHANNELS_WORD, text, claims, |c| {
        let m = c.get(0)?;
        let v = if m.as_str().eq_ignore_ascii_case("mono") {
            "1.0"
        } else {
            "2.0"
        };
        Some((m.end(), Prop::AudioChannels(v.to_owned()), true))
    });
}

re!(RE_COLOR, r"(?i)hi[ ._-]?10p?|(10|8)[ ._-]?bits?");

fn color_depth(text: &str, claims: &mut Claims) {
    scan(&RE_COLOR, text, claims, |c| {
        let m = c.get(0)?;
        let v = if m.as_str().starts_with('8') {
            "8-bit"
        } else {
            "10-bit"
        };
        Some((m.end(), Prop::ColorDepth(v.to_owned()), false))
    });
}

re!(
    RE_SOURCE_STRONG,
    r"(?i)web[ ._-]?dl|web[ ._-]?rip|blu[ ._-]?ray|bd[ ._-]?rip|br[ ._-]?rip|dvd[ ._-]?rip|dvd[ ._-]?r|hd[ ._-]?dvd|hd[ ._-]?tv|hdtv|pdtv|dsr|tvrip|vhs[ ._-]?rip|hdrip"
);

fn source_strong(text: &str, claims: &mut Claims) {
    scan(&RE_SOURCE_STRONG, text, claims, |c| {
        let m = c.get(0)?;
        let key: String = m
            .as_str()
            .to_lowercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let value = if key.starts_with("web") {
            "Web"
        } else if key.starts_with("blu") || key.starts_with("bd") || key.starts_with("br") {
            "Blu-ray"
        } else if key.starts_with("hddvd") {
            "HD-DVD"
        } else if key.starts_with("dvd") {
            "DVD"
        } else if key.starts_with("vhs") {
            "VHS"
        } else {
            "HDTV"
        };
        Some((m.end(), Prop::Source(value.to_owned()), false))
    });
}

re!(RE_CD, r"(?i)cd[ ._-]?(\d{1,2})");
re!(RE_PART, r"(?i)part[ ._-]?(\d{1,2})");

fn part_indicators(text: &str, claims: &mut Claims) {
    scan(&RE_CD, text, claims, |c| {
        Some((c.get(0)?.end(), Prop::Cd(num(c, 1)?), false))
    });
    scan(&RE_PART, text, claims, |c| {
        Some((c.get(0)?.end(), Prop::Part(num(c, 1)?), false))
    });
}

re!(RE_YEAR, r"(19[2-9]\d|20[0-2]\d)");

/// The year is the last plausible year that has title text before it.
fn year(text: &str, claims: &mut Claims) {
    let mut best: Option<(usize, usize, u32)> = None;
    for m in RE_YEAR.find_iter(text) {
        if !bounded(text, m.start(), m.end()) || !claims.free(m.start(), m.end()) {
            continue;
        }
        if !text[..m.start()].chars().any(char::is_alphanumeric) {
            continue;
        }
        if let Ok(y) = m.as_str().parse() {
            best = Some((m.start(), m.end(), y));
        }
    }
    if let Some((s, e, y)) = best {
        claims.push(s, e, Prop::Year(y), false);
    }
}

re!(RE_SSEE, r"(\d{1,2})(\d{2})");

/// `817` meaning season 8 episode 17, only when nothing else explains the name: no year, no
/// explicit episode or date, but some technical property and a title in front.
fn weak_season_episode(text: &str, claims: &mut Claims) {
    if claims.has_episodic() || claims.has_date() || claims.has_year() {
        return;
    }
    if !claims.items.iter().any(|c| c.prop.is_tech() && !c.weak) {
        return;
    }
    for m in RE_SSEE.find_iter(text) {
        let digits = m.as_str();
        if !(3..=4).contains(&digits.len()) || !bounded(text, m.start(), m.end()) {
            continue;
        }
        let Ok(n) = digits.parse::<u32>() else {
            continue;
        };
        if SCREEN_HEIGHTS.contains(&n) || n == 264 || n == 265 {
            continue;
        }
        if !claims.free(m.start(), m.end()) || !text[..m.start()].chars().any(char::is_alphabetic) {
            continue;
        }
        let split = digits.len() - 2;
        let (Ok(season), Ok(episode)) = (
            digits[..split].parse::<u32>(),
            digits[split..].parse::<u32>(),
        ) else {
            continue;
        };
        if season == 0 || season > 40 || episode == 0 {
            continue;
        }
        claims.push(
            m.start(),
            m.end(),
            Prop::Episodic {
                seasons: vec![season],
                episodes: vec![episode],
            },
            false,
        );
        return;
    }
}

re!(RE_SOURCE_WEAK, r"(?i)web|dvd|tape|bd");
re!(
    RE_OTHER,
    r"(?i)proper|repack|rerip|convert(?:ed)?|sample|proof|remux|hdr10|hdr|uhd|3d|internal|limited|dubbed|subbed|dual[ ._-]?audio"
);
re!(
    RE_EDITION,
    r"(?i)extended|unrated|uncut|remastered|theatrical|director'?s[ ._-]?cut|imax|final[ ._-]?cut|criterion|special[ ._-]?edition|ultimate[ ._-]?edition|anniversary"
);
re!(
    RE_LANGUAGE,
    r"(?i)french|truefrench|german|spanish|italian|dutch|swedish|danish|norwegian|finnish|russian|polish|korean|japanese|chinese|portuguese|hindi|multi|vostfr|nordic"
);

fn capitalize(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map_or_else(String::new, |f| {
        f.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase()
    })
}

fn weak_words(text: &str, claims: &mut Claims) {
    scan(&RE_SOURCE_WEAK, text, claims, |c| {
        let m = c.get(0)?;
        let v = match m.as_str().to_lowercase().as_str() {
            "web" => "Web",
            "dvd" => "DVD",
            "bd" => "Blu-ray",
            _ => "Tape",
        };
        Some((m.end(), Prop::Source(v.to_owned()), true))
    });
    scan(&RE_OTHER, text, claims, |c| {
        let m = c.get(0)?;
        let lower = m.as_str().to_lowercase();
        let v = match lower.as_str() {
            "proper" | "repack" | "rerip" => "Proper".to_owned(),
            "convert" | "converted" => "Converted".to_owned(),
            "sample" => "Sample".to_owned(),
            "proof" => "Proof".to_owned(),
            "remux" => "Remux".to_owned(),
            "hdr10" | "hdr" => "HDR10".to_owned(),
            "uhd" => "Ultra HD".to_owned(),
            "3d" => "3D".to_owned(),
            "internal" => "Internal".to_owned(),
            "limited" => "Limited".to_owned(),
            "dubbed" => "Dubbed".to_owned(),
            "subbed" => "Subbed".to_owned(),
            _ => "Dual Audio".to_owned(),
        };
        Some((m.end(), Prop::Other(v), true))
    });
    scan(&RE_EDITION, text, claims, |c| {
        let m = c.get(0)?;
        let key: String = m
            .as_str()
            .to_lowercase()
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .collect();
        let v = match key.as_str() {
            "directorscut" | "directorcut" => "Director's Cut".to_owned(),
            "finalcut" => "Final Cut".to_owned(),
            "specialedition" => "Special Edition".to_owned(),
            "ultimateedition" => "Ultimate Edition".to_owned(),
            "imax" => "IMAX".to_owned(),
            other => capitalize(other),
        };
        Some((m.end(), Prop::Edition(v), true))
    });
    scan(&RE_LANGUAGE, text, claims, |c| {
        let m = c.get(0)?;
        let lower = m.as_str().to_lowercase();
        let v = match lower.as_str() {
            "truefrench" => "French".to_owned(),
            "vostfr" => "French".to_owned(),
            "nordic" => "Nordic".to_owned(),
            other => capitalize(other),
        };
        Some((m.end(), Prop::Language(v), true))
    });
}

/// Drop claims that cannot be real: weak ones before any strong claim, and wordlike ones at the
/// very start of the name (a title such as `Web.Of.Lies` must not lose its first word).
fn finalize(text: &str, claims: &mut Claims) {
    let first_strong_end = |items: &[Claim]| {
        items
            .iter()
            .filter(|c| {
                !c.weak && !c.prop.is_prefix() && !(c.prop.is_wordlike() && at_start(text, c))
            })
            .map(|c| c.end)
            .min()
    };
    let strong_end = first_strong_end(&claims.items);
    claims.items.retain(|c| {
        if c.prop.is_prefix() {
            return true;
        }
        if c.prop.is_wordlike() && at_start(text, c) {
            return false;
        }
        !c.weak || strong_end.is_some_and(|e| e <= c.start)
    });
}

fn at_start(text: &str, c: &Claim) -> bool {
    !text[..c.start].chars().any(char::is_alphanumeric)
}

re!(RE_REAL, r"(?i)real");

/// `REAL` is a proper-tag only when it sits at the end of a run of plain words that is followed
/// by another property (`The.Details.REAL.AC3`), not inside a title (`The.Real.Details`).
fn real_tag(text: &str, claims: &mut Claims) {
    for m in RE_REAL.find_iter(text) {
        if !bounded(text, m.start(), m.end()) || !claims.free(m.start(), m.end()) {
            continue;
        }
        let strong_before = claims
            .items
            .iter()
            .any(|c| !c.weak && !c.prop.is_prefix() && c.end <= m.start());
        if !strong_before {
            continue;
        }
        let rest = &text[m.end()..];
        let skipped = rest.len()
            - rest
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .len();
        let next_pos = m.end() + skipped;
        let followed_by_claim =
            next_pos >= text.len() || claims.items.iter().any(|c| c.start == next_pos);
        if followed_by_claim {
            claims.push(m.start(), m.end(), Prop::Other("Proper".to_owned()), false);
        }
    }
}

re!(RE_GROUP_BRACKET, r"^\[([^\]]*[A-Za-z][^\]]*)\]");

fn group_bracket(text: &str, claims: &mut Claims) {
    if let Some(c) = RE_GROUP_BRACKET.captures(text) {
        let (Some(m), Some(g)) = (c.get(0), c.get(1)) else {
            return;
        };
        if claims.free(m.start(), m.end()) {
            claims.push(
                m.start(),
                m.end(),
                Prop::GroupBracket(g.as_str().to_owned()),
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_static_regexes_compile() {
        let _ = (
            &*RE_WEBSITE,
            &*RE_WEBSITE_BRACKET,
            &*RE_CRC,
            &*RE_DATE_YMD,
            &*RE_DATE_COMPACT,
            &*RE_DATE_DMY,
            &*RE_DATE_DMONY,
            &*RE_DATE_YYMMDD,
            &*RE_SCREEN_I,
            &*RE_SCREEN_WXH,
            &*RE_SCREEN_K,
            &*RE_SE,
            &*RE_ANIME,
            &*RE_NXNN,
            &*RE_ABSOLUTE,
            &*RE_SEASON_WORD,
            &*RE_EPISODE_WORD,
            &*RE_SEASON_ONLY,
            &*RE_EPISODE_ONLY,
            &*RE_EP_TAIL,
            &*RE_SEASON_TAIL,
            &*RE_VIDEO,
            &*RE_AUDIO,
            &*RE_CHANNELS,
            &*RE_CHANNELS_WORD,
            &*RE_COLOR,
            &*RE_SOURCE_STRONG,
            &*RE_CD,
            &*RE_PART,
            &*RE_YEAR,
            &*RE_SSEE,
            &*RE_SOURCE_WEAK,
            &*RE_OTHER,
            &*RE_EDITION,
            &*RE_LANGUAGE,
            &*RE_REAL,
            &*RE_GROUP_BRACKET,
        );
    }

    #[test]
    fn episode_tail_expands_ranges_only_with_dash() {
        let mut eps = vec![1];
        let end = episode_tail("-E03.x", 0, &mut eps);
        assert_eq!(eps, vec![1, 2, 3]);
        assert_eq!(end, 4);
        let mut eps = vec![4];
        episode_tail("E05E08.x", 0, &mut eps);
        assert_eq!(eps, vec![4, 5, 8]);
        let mut eps = vec![1];
        episode_tail("-1080p", 0, &mut eps);
        assert_eq!(eps, vec![1], "a resolution is not an episode range");
    }
}
