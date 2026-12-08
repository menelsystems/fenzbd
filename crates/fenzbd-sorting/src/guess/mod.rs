//! Release-name parser, the Rust stand-in for Python's `guessit`.
//!
//! Only the properties sabnzbd's sorting uses are produced: title, year, season(s), episode(s),
//! date, resolution, codecs, release group, country, episode title, edition, `other` tags
//! (proper/repack/...), website, container, colour depth and CD/part numbers.
//!
//! # Design
//!
//! Parsing is a small rule pipeline (`rules` submodule): each rule is a regex that *claims* spans of
//! the name (`S01E02`, `2160p`, `H.264`, ...), never overlapping an earlier claim. What remains
//! unclaimed is interpreted by position: text before the first claim is the title, text right
//! after the episode/date marker is the episode title, and a dashed tail after the last technical
//! property is the release group. Ambiguous words (`web`, `French`, `Proper`) only count when a
//! stronger claim came before them, so titles like `The.French.Connection.1971` survive.
//!
//! [`guess_release`] adds sabnzbd's post-processing on top (`guess_what`): password stripping,
//! the digit fix, forcing `season = 1`, and demoting movie guesses that are really arbitrary
//! files to [`MediaKind::Unknown`].

mod rules;

use std::fmt;

use rules::{Claim, Prop};

use crate::error::{Error, Result};

/// A calendar date found in a release name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    /// Four-digit year.
    pub year: i32,
    /// Month, 1-12.
    pub month: u8,
    /// Day of month, 1-31.
    pub day: u8,
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// The kind of media a name looks like.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaKind {
    /// A TV episode, season or dated show.
    Episode,
    /// A movie (the default guess when nothing else matches).
    #[default]
    Movie,
    /// Not recognisably media; [`guess_release`] demotes unlikely movie guesses to this.
    Unknown,
}

impl MediaKind {
    /// guessit's name for the type.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            MediaKind::Episode => "episode",
            MediaKind::Movie => "movie",
            MediaKind::Unknown => "unknown",
        }
    }
}

/// Parser switches.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParseOptions {
    /// Recognise `CD1` / `Part 2` indicators ([`Guess::cd`], [`Guess::part`]). sabnzbd disables
    /// this for the job name (so `Part 2` stays in the title) and enables it when looking for
    /// multi-part files.
    pub parts: bool,
}

/// Everything learned from a release name.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Guess {
    /// Episode, movie or unknown.
    pub kind: MediaKind,
    /// Title with dots/underscores turned into spaces.
    pub title: Option<String>,
    /// Release year (not set for dated shows unless a separate year is present).
    pub year: Option<u32>,
    /// Season numbers, in order of appearance.
    pub seasons: Vec<u32>,
    /// Episode numbers, in order of appearance.
    pub episodes: Vec<u32>,
    /// Air date for date-based shows.
    pub date: Option<Date>,
    /// Resolution, e.g. `1080p`, `480i`.
    pub screen_size: Option<String>,
    /// Release source, e.g. `Web`, `Blu-ray`, `HDTV`.
    pub source: Option<String>,
    /// Video codec, e.g. `H.264`, `H.265`.
    pub video_codec: Option<String>,
    /// Audio codec, e.g. `DTS`, `Dolby Digital Plus`.
    pub audio_codec: Option<String>,
    /// Audio channel layout, e.g. `5.1`.
    pub audio_channels: Option<String>,
    /// Colour depth, e.g. `10-bit`.
    pub color_depth: Option<String>,
    /// Release group.
    pub release_group: Option<String>,
    /// Country code appended to a title (`US`, `GB`).
    pub country: Option<String>,
    /// Episode title (also used as description for dated shows).
    pub episode_title: Option<String>,
    /// Website tag such as `www.example.org`.
    pub website: Option<String>,
    /// Container (file extension) such as `mkv`.
    pub container: Option<String>,
    /// CRC32 tag in brackets (anime releases).
    pub crc32: Option<String>,
    /// Other tags (`Proper`, `Sample`, `Remux`, ...), unique, in order of appearance.
    pub other: Vec<String>,
    /// Edition tags (`Extended`, `Director's Cut`, ...).
    pub edition: Vec<String>,
    /// Languages.
    pub language: Vec<String>,
    /// CD number (only with [`ParseOptions::parts`]).
    pub cd: Option<u32>,
    /// Part number (only with [`ParseOptions::parts`]).
    pub part: Option<u32>,
}

impl Guess {
    /// True when the guess carries a `Proper` tag (also set for repack/rerip/real).
    #[must_use]
    pub fn is_proper(&self) -> bool {
        self.other.iter().any(|o| o == "Proper")
    }

    /// Look up a property by guessit name (as used by `%GI<name>` in sort strings). Lists are
    /// joined with `-`; unknown or missing properties yield `None`.
    #[must_use]
    pub fn property(&self, name: &str) -> Option<String> {
        fn join<T: ToString>(v: &[T]) -> Option<String> {
            (!v.is_empty()).then(|| {
                v.iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("-")
            })
        }
        match name {
            "type" => Some(self.kind.as_str().to_owned()),
            "title" => self.title.clone(),
            "year" => self.year.map(|y| y.to_string()),
            "season" => join(&self.seasons),
            "episode" => join(&self.episodes),
            "date" => self.date.map(|d| d.to_string()),
            "screen_size" => self.screen_size.clone(),
            "source" => self.source.clone(),
            "video_codec" => self.video_codec.clone(),
            "audio_codec" => self.audio_codec.clone(),
            "audio_channels" => self.audio_channels.clone(),
            "color_depth" => self.color_depth.clone(),
            "release_group" => self.release_group.clone(),
            "country" => self.country.clone(),
            "episode_title" => self.episode_title.clone(),
            "website" => self.website.clone(),
            "container" => self.container.clone(),
            "crc32" => self.crc32.clone(),
            "other" => join(&self.other),
            "edition" => join(&self.edition),
            "language" => join(&self.language),
            "cd" => self.cd.map(|n| n.to_string()),
            "part" => self.part.map(|n| n.to_string()),
            _ => None,
        }
    }
}

const CONTAINERS: [&str; 22] = [
    "mkv", "avi", "mp4", "m4v", "mov", "wmv", "mpg", "mpeg", "m2ts", "iso", "nzb", "srt", "sub",
    "idx", "ass", "ssa", "divx", "flv", "webm", "ogm", "rmvb", "3gp",
];

const COUNTRIES: [(&str, &str); 10] = [
    ("US", "US"),
    ("UK", "GB"),
    ("GB", "GB"),
    ("AU", "AU"),
    ("CA", "CA"),
    ("NZ", "NZ"),
    ("IE", "IE"),
    ("FR", "FR"),
    ("DE", "DE"),
    ("JP", "JP"),
];

/// Parse a release name without sabnzbd's post-processing. See [`guess_release`] for the
/// version the sorters use.
#[must_use]
pub fn parse_release(name: &str, opts: ParseOptions) -> Guess {
    let mut text = name;
    let mut container = None;
    if let Some(dot) = name.rfind('.') {
        let ext = &name[dot + 1..];
        if CONTAINERS.iter().any(|c| c.eq_ignore_ascii_case(ext)) && dot > 0 {
            container = Some(ext.to_lowercase());
            text = &name[..dot];
        }
    }
    let claims = rules::run(text, opts.parts);
    let mut guess = assemble(text, &claims.items);
    guess.container = container;
    guess
}

/// Characters that separate words inside a title or episode title.
fn clean_text(raw: &str) -> String {
    let spaced: String = raw
        .chars()
        .map(|c| if c == '.' || c == '_' { ' ' } else { c })
        .collect();
    let joined = spaced.split_whitespace().collect::<Vec<_>>().join(" ");
    joined
        .trim_matches(|c: char| " -_.([{)]}".contains(c))
        .to_owned()
}

fn has_alnum(s: &str) -> bool {
    s.chars().any(char::is_alphanumeric)
}

/// Unclaimed gaps between sorted claims as `(start, end)` byte ranges.
fn gaps(text: &str, claims: &[Claim]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut cursor = 0;
    for c in claims {
        if c.start > cursor {
            out.push((cursor, c.start));
        }
        cursor = cursor.max(c.end);
    }
    if cursor < text.len() {
        out.push((cursor, text.len()));
    }
    out
}

fn push_unique(list: &mut Vec<String>, value: &str) {
    if !list.iter().any(|v| v == value) {
        list.push(value.to_owned());
    }
}

fn assemble(text: &str, claims: &[Claim]) -> Guess {
    let mut g = Guess::default();
    let mut leading_group = None;
    for c in claims {
        match &c.prop {
            Prop::Date(d) => g.date = g.date.or(Some(*d)),
            Prop::Year(y) => g.year = Some(*y),
            Prop::Episodic { seasons, episodes } => {
                for s in seasons {
                    if !g.seasons.contains(s) {
                        g.seasons.push(*s);
                    }
                }
                for e in episodes {
                    if !g.episodes.contains(e) {
                        g.episodes.push(*e);
                    }
                }
            }
            Prop::ScreenSize(v) => {
                g.screen_size.get_or_insert_with(|| v.clone());
            }
            Prop::Source(v) => {
                g.source.get_or_insert_with(|| v.clone());
            }
            Prop::VideoCodec(v) => {
                g.video_codec.get_or_insert_with(|| v.clone());
            }
            Prop::AudioCodec { codec, channels } => {
                g.audio_codec.get_or_insert_with(|| codec.clone());
                if let Some(ch) = channels {
                    g.audio_channels.get_or_insert_with(|| ch.clone());
                }
            }
            Prop::AudioChannels(v) => {
                g.audio_channels.get_or_insert_with(|| v.clone());
            }
            Prop::ColorDepth(v) => {
                g.color_depth.get_or_insert_with(|| v.clone());
            }
            Prop::Other(v) => push_unique(&mut g.other, v),
            Prop::Edition(v) => push_unique(&mut g.edition, v),
            Prop::Language(v) => push_unique(&mut g.language, v),
            Prop::Website(v) => {
                g.website.get_or_insert_with(|| v.clone());
            }
            Prop::Crc32(v) => g.crc32 = Some(v.clone()),
            Prop::Cd(n) => g.cd = g.cd.or(Some(*n)),
            Prop::Part(n) => g.part = g.part.or(Some(*n)),
            Prop::GroupBracket(v) => leading_group = Some(v.clone()),
        }
    }

    g.kind = if !g.seasons.is_empty() || !g.episodes.is_empty() || g.date.is_some() {
        MediaKind::Episode
    } else {
        MediaKind::Movie
    };

    // Title: text before the first non-prefix claim, after any leading website/group tag.
    let mut lead_end = 0;
    let mut first_body = claims.len();
    for (i, c) in claims.iter().enumerate() {
        if c.prop.is_prefix() && !has_alnum(&text[lead_end..c.start]) {
            lead_end = c.end;
        } else {
            first_body = i;
            break;
        }
    }
    let title_end = claims.get(first_body).map_or(text.len(), |c| c.start);
    let mut title = clean_text(&text[lead_end.min(title_end)..title_end]);

    // Country: a trailing upper-case country code that is followed by a year or episode.
    let followed = claims
        .get(first_body)
        .is_some_and(|c| matches!(c.prop, Prop::Year(_)) || c.prop.is_episodic());
    if followed {
        if let Some((head, last)) = title.rsplit_once(' ') {
            if let Some((_, code)) = COUNTRIES.iter().find(|(k, _)| *k == last) {
                g.country = Some((*code).to_owned());
                title = head.to_owned();
            }
        }
    }
    g.title = (!title.is_empty()).then_some(title);

    let all_gaps = gaps(text, claims);

    // Episode title: the gap right after the last episode/date marker.
    if let Some(last) = claims.iter().rev().find(|c| c.prop.is_episodic()) {
        if let Some(&(s, e)) = all_gaps.iter().find(|(s, _)| *s == last.end) {
            let ep = clean_text(&text[s..e]);
            if has_alnum(&ep) {
                g.episode_title = Some(ep);
            }
        }
    }

    // Release group: first gap after the last technical claim, when it is dash-joined.
    let tail_start = claims
        .iter()
        .filter(|c| c.prop.is_tech())
        .map(|c| c.end)
        .max();
    if let Some(tail_start) = tail_start {
        if let Some(&(s, e)) = all_gaps
            .iter()
            .find(|(s, e)| *s >= tail_start && has_alnum(&text[*s..*e]))
        {
            let raw = &text[s..e];
            if raw.contains('-') {
                let trimmed = raw.trim_matches(|c: char| " ._-[]()".contains(c));
                let group = trimmed.split_whitespace().next().unwrap_or("");
                if !group.is_empty() {
                    g.release_group = Some(group.to_owned());
                }
            }
        }
    }
    if g.release_group.is_none() {
        g.release_group = leading_group;
    }
    g
}

/// Split a trailing password off a job name, returning `(name, password)`.
///
/// Understands `name{{password}}`, `name/password`, `name / password` and `name password=pw`
/// (port of sabnzbd's `scan_password`). Names containing a URL are left alone, and trailing
/// `.nzb`/`.par`/`.par2` extensions are stripped first.
#[must_use]
pub fn scan_password(name: &str) -> (String, Option<String>) {
    if name.contains("http://") || name.contains("https://") {
        return (name.to_owned(), None);
    }
    let name = strip_usenet_extensions(name);
    let chars: Vec<char> = name.chars().collect();
    let len = chars.len();
    let find = |needle: &str, from: usize| -> Option<usize> {
        let n: Vec<char> = needle.chars().collect();
        if n.is_empty() || len < n.len() {
            return None;
        }
        (from..=len - n.len()).find(|&i| chars[i..i + n.len()] == n[..])
    };
    let slice = |a: usize, b: usize| -> String { chars[a.min(len)..b.min(len)].iter().collect() };
    let strip = |s: String| s.trim_matches(|c| c == '.' || c == ' ').to_owned();

    let braces = match find("{{", 1) {
        Some(i) => i,
        None => len,
    };
    let slash = find("/", 0);

    if let Some(sl) = slash {
        if sl > 0 && sl < braces && find("password=", 0).is_none() {
            let spaced = find(" / ", 0).map(|i| i + 1);
            if spaced == Some(sl) && !strip(slice(0, sl - 1)).is_empty() {
                return (strip(slice(0, sl - 1)), Some(slice(sl + 2, len)));
            }
            if !strip(slice(0, sl)).is_empty() {
                return (strip(slice(0, sl)), Some(slice(sl + 1, len)));
            }
        }
    }
    if let Some(pw) = find("password=", 0) {
        if pw > 0 && !strip(slice(0, pw)).is_empty() {
            return (strip(slice(0, pw)), Some(slice(pw + 9, len)));
        }
    }
    if braces < len {
        let closing = (0..len.saturating_sub(1))
            .rev()
            .find(|&i| chars[i] == '}' && chars[i + 1] == '}');
        if let Some(cl) = closing {
            if cl > braces && !strip(slice(0, braces)).is_empty() {
                return (strip(slice(0, braces)), Some(slice(braces + 2, cl)));
            }
        }
    }
    if let Some(sl) = slash {
        if sl > 0 && !strip(slice(0, sl)).is_empty() {
            return (strip(slice(0, sl)), Some(slice(sl + 1, len)));
        }
    }
    (name, None)
}

fn strip_usenet_extensions(name: &str) -> String {
    let mut name = name;
    loop {
        let (base, ext) = crate::sanitize::split_ext(name);
        if matches!(ext.to_lowercase().as_str(), ".nzb" | ".par" | ".par2") {
            name = base;
        } else {
            return name.to_owned();
        }
    }
}

fn is_ascii_punct_or_space(c: char) -> bool {
    c.is_whitespace() || c.is_ascii_punctuation()
}

/// Guess what a job or file name is, with sabnzbd's adjustments on top of [`parse_release`]:
///
/// * a trailing password is ignored,
/// * names starting with a digit are guessed with a `FIX` prefix so a leading number is a title,
/// * episodes without a date and without season get `season = 1`,
/// * a movie guess becomes [`MediaKind::Unknown`] when the title is just the name, the release
///   group looks like junk, none of year/resolution/video codec is present, or the name is a URL
///   to an NZB.
///
/// # Errors
/// [`Error::EmptyName`] for an empty name.
pub fn guess_release(name: &str) -> Result<Guess> {
    if name.is_empty() {
        return Err(Error::EmptyName);
    }
    let name = scan_password(name).0;
    let Some(first) = name.chars().next() else {
        return Err(Error::EmptyName);
    };
    let digit_fix = if first.is_numeric() { "FIX" } else { "" };
    let mut guess = parse_release(&format!("{digit_fix}{name}"), ParseOptions::default());
    if !digit_fix.is_empty() {
        if let Some(t) = guess.title.take() {
            let t = t.strip_prefix(digit_fix).unwrap_or(&t).to_owned();
            guess.title = (!t.is_empty()).then_some(t);
        }
    }

    // Anime style "S6 - 42" sometimes parses with the number as episode title.
    if guess.kind == MediaKind::Episode && guess.episodes.is_empty() && !guess.seasons.is_empty() {
        if let Some(n) = guess
            .episode_title
            .as_deref()
            .filter(|t| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit()))
            .and_then(|t| t.parse::<u32>().ok())
        {
            guess.episodes.push(n);
            guess.episode_title = None;
        }
    }

    if guess.kind == MediaKind::Episode && guess.date.is_none() && guess.seasons.is_empty() {
        guess.seasons.push(1);
    }

    if guess.kind == MediaKind::Movie {
        let strip = |s: &str| -> String {
            s.chars()
                .filter(|c| !(c.is_whitespace() || "_.-()[]{}".contains(*c)))
                .collect()
        };
        let lower = name.to_lowercase();
        let title_is_name = strip(guess.title.as_deref().unwrap_or("")) == strip(&name);
        let junk_group = guess
            .release_group
            .as_deref()
            .is_some_and(|g| g.chars().any(is_ascii_punct_or_space));
        let no_movie_props =
            guess.year.is_none() && guess.screen_size.is_none() && guess.video_codec.is_none();
        let nzb_url = (lower.starts_with("http://") || lower.starts_with("https://"))
            && lower.ends_with(".nzb")
            && guess.container.as_deref() == Some("nzb");
        if title_is_name || junk_group || no_movie_props || nzb_url {
            guess.kind = MediaKind::Unknown;
        }
    }
    Ok(guess)
}

#[cfg(test)]
mod tests;
