//! The in-memory NZB model.

use std::fmt;
use std::sync::OnceLock;

use crate::subject;

/// A Usenet message-id, stored without the surrounding `<` `>` and whitespace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MessageId(String);

impl MessageId {
    /// Normalise `raw`: trim whitespace and strip one pair of angle brackets.
    /// Returns `None` when nothing is left.
    pub fn new(raw: &str) -> Option<Self> {
        let s = raw.trim();
        let s = s.strip_prefix('<').unwrap_or(s);
        let s = s.strip_suffix('>').unwrap_or(s);
        let s = s.trim();
        (!s.is_empty()).then(|| Self(s.to_owned()))
    }

    /// The id without angle brackets, as written in an NZB.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The id as sent on the wire: `<id>`.
    pub fn to_wire(&self) -> String {
        format!("<{}>", self.0)
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl AsRef<str> for MessageId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// One article (yEnc part) of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// 1-based part number.
    pub number: u32,
    /// Encoded article size in bytes, as claimed by the NZB.
    pub bytes: u64,
    /// Message-id of the article.
    pub message_id: MessageId,
}

/// A `<file>` element: one posted file made of segments.
///
/// Build with [`NzbFile::new`]. The derived filename and kind are computed on first use
/// and cached, so do not mutate `subject` after calling [`filename`](Self::filename).
#[derive(Debug, Clone)]
pub struct NzbFile {
    /// Poster (`From:`), may be empty.
    pub poster: String,
    /// Post date as a unix timestamp.
    pub date: i64,
    /// Raw subject line.
    pub subject: String,
    /// Newsgroups the file was posted to, de-duplicated, in document order.
    pub groups: Vec<String>,
    /// Segments, de-duplicated by number and sorted ascending.
    pub segments: Vec<Segment>,
    derived: OnceLock<Derived>,
}

#[derive(Debug, Clone)]
struct Derived {
    filename: String,
    kind: subject::FileKind,
}

impl PartialEq for NzbFile {
    fn eq(&self, o: &Self) -> bool {
        self.poster == o.poster
            && self.date == o.date
            && self.subject == o.subject
            && self.groups == o.groups
            && self.segments == o.segments
    }
}

impl Eq for NzbFile {}

impl NzbFile {
    /// Construct a file; `segments` should be sorted and unique by number.
    pub fn new(
        poster: String,
        date: i64,
        subject: String,
        groups: Vec<String>,
        segments: Vec<Segment>,
    ) -> Self {
        Self {
            poster,
            date,
            subject,
            groups,
            segments,
            derived: OnceLock::new(),
        }
    }

    fn derived(&self) -> &Derived {
        self.derived.get_or_init(|| {
            let mut filename =
                crate::sanitize_filename(self.raw_filename(), &crate::FsRules::default());
            if filename.is_empty() {
                filename = "unknown".to_owned();
            }
            let kind = subject::FileKind::from_filename(&filename);
            Derived { filename, kind }
        })
    }

    /// Sum of the encoded segment sizes.
    pub fn total_bytes(&self) -> u64 {
        self.segments.iter().map(|s| s.bytes).sum()
    }

    /// Numbers missing from `1..=max(number)` (empty when the file is gap-free).
    ///
    /// Relies on `segments` being sorted and unique, which the parser guarantees.
    pub fn missing_segments(&self) -> Vec<u32> {
        let mut missing = Vec::new();
        let mut expected = 1u32;
        for s in &self.segments {
            missing.extend(expected..s.number);
            expected = s.number.saturating_add(1);
        }
        missing
    }

    /// True when no segment number in `1..=max` is missing.
    pub fn is_contiguous(&self) -> bool {
        self.missing_segments().is_empty()
    }

    /// Filename guessed from the subject, *not* sanitised
    /// (see [`filename_from_subject`](crate::filename_from_subject)).
    pub fn raw_filename(&self) -> &str {
        subject::filename_from_subject(&self.subject)
    }

    /// Filename guessed from the subject and made safe to join onto a job directory:
    /// never empty, `.`, `..` or the admin folder name (those become `unknown`).
    /// Computed once and cached.
    pub fn filename(&self) -> &str {
        &self.derived().filename
    }

    /// Classification derived from [`filename`](Self::filename) (cached).
    pub fn kind(&self) -> subject::FileKind {
        self.derived().kind
    }

    /// True when the filename contains `.par2` anywhere (case-insensitive); sabnzbd uses
    /// this for its par2 byte accounting, so it also matches obfuscated `x.par2.1` names.
    pub fn has_par2_in_name(&self) -> bool {
        self.filename().to_ascii_lowercase().contains(".par2")
    }

    /// True for any `.par2` file (index or volume).
    pub fn is_par2(&self) -> bool {
        self.kind().is_par2()
    }

    /// Par2 volume info when the filename looks like `x.vol000+01.par2`.
    pub fn par2_volume(&self) -> Option<subject::Par2Volume> {
        match self.kind() {
            subject::FileKind::Par2Volume(v) => Some(v),
            _ => None,
        }
    }

    /// Key giving sabnzbd's download order: mini-par2 first, then data files grouped
    /// by release (main rar before its volumes), then par2 volumes, ties by name.
    pub fn download_order_key(&self) -> subject::DownloadOrderKey {
        subject::download_order_key(self.filename())
    }
}

/// `<head><meta type="...">` information.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    /// `type="title"`; the first occurrence wins.
    pub title: Option<String>,
    /// All `type="password"` values in order (the first is the primary one).
    pub passwords: Vec<String>,
    /// `type="category"`; the first occurrence wins.
    pub category: Option<String>,
    /// All `type="tag"` values.
    pub tags: Vec<String>,
    /// Every other meta entry as `(type, value)`, in document order.
    pub other: Vec<(String, String)>,
}

impl Meta {
    /// The first password, if any.
    pub fn password(&self) -> Option<&str> {
        self.passwords.first().map(String::as_str)
    }
}

/// Counters for input the parser repaired or dropped (sabnzbd shows these as "bad articles").
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParseReport {
    /// Repeated segment numbers with the *same* message-id.
    pub duplicate_segments: u32,
    /// Repeated segment numbers with a *different* message-id (the first one is kept).
    pub conflicting_segments: u32,
    /// Segments dropped for a missing/invalid attribute, empty id, or a size that is zero
    /// or at least 8 MiB.
    pub bad_segments: u32,
    /// Files dropped because no valid segment was left.
    pub empty_files: u32,
    /// Files dropped as duplicates of an earlier file (same size or segment count, same
    /// first article).
    pub duplicate_files: u32,
}

/// A parsed NZB document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Nzb {
    /// Header meta data.
    pub meta: Meta,
    /// Files in document order.
    pub files: Vec<NzbFile>,
    /// Hex MD5 over the raw text of every well-formed segment id in document order
    /// (including dropped duplicates and bad sizes), identical to sabnzbd's `md5sum`;
    /// used for duplicate detection. Empty for NZBs built in memory
    /// (see [`compute_md5sum`](Self::compute_md5sum)).
    pub md5sum: String,
    /// What the parser had to repair; all zero for NZBs built in memory.
    pub report: ParseReport,
}

impl Nzb {
    /// Total encoded bytes over all files.
    pub fn total_bytes(&self) -> u64 {
        self.files.iter().map(NzbFile::total_bytes).sum()
    }

    /// Total number of segments over all files.
    pub fn segment_count(&self) -> usize {
        self.files.iter().map(|f| f.segments.len()).sum()
    }

    /// Mean file date (unix seconds), `None` for an NZB without files.
    pub fn average_date(&self) -> Option<i64> {
        let n = i64::try_from(self.files.len()).ok().filter(|n| *n > 0)?;
        Some(self.files.iter().map(|f| f.date).sum::<i64>() / n)
    }

    /// Union of all file groups, first-seen order.
    pub fn groups(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for g in self.files.iter().flat_map(|f| &f.groups) {
            if !out.contains(&g.as_str()) {
                out.push(g);
            }
        }
        out
    }

    /// Files in sabnzbd's download order (par2 index first, par2 volumes last).
    pub fn files_in_download_order(&self) -> Vec<&NzbFile> {
        let mut v: Vec<(subject::DownloadOrderKey, &NzbFile)> = self
            .files
            .iter()
            .map(|f| (f.download_order_key(), f))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v.into_iter().map(|(_, f)| f).collect()
    }

    /// Hex MD5 over the kept segments' message-ids in order. Equals [`md5sum`](Self::md5sum)
    /// for a clean parsed NZB; use it to fill `md5sum` on NZBs built in memory.
    pub fn compute_md5sum(&self) -> String {
        use md5::Digest;
        let mut h = md5::Md5::new();
        for s in self.files.iter().flat_map(|f| &f.segments) {
            h.update(s.message_id.as_str().as_bytes());
        }
        hex(&h.finalize())
    }

    /// Bytes in files whose name contains `.par2`.
    pub fn par2_bytes(&self) -> u64 {
        self.files
            .iter()
            .filter(|f| f.has_par2_in_name())
            .map(NzbFile::total_bytes)
            .sum()
    }
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut acc, b| {
            let _ = write!(acc, "{b:02x}");
            acc
        })
}
