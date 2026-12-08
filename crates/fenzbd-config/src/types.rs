//! Enum types for options with a fixed value set.
//!
//! Every enum has an `Other` variant so values written by newer or third-party
//! tools survive a load/save cycle unchanged.

/// Job priority as used by categories and RSS feeds (`const.py` priorities).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Priority {
    /// -100: use the default (category -> `*` -> normal).
    Default,
    /// -4: stop duplicate/stop job.
    Stop,
    /// -2: add paused.
    Paused,
    /// -1
    Low,
    /// 0
    Normal,
    /// 1
    High,
    /// 2
    Force,
    /// 3: repair priority.
    Repair,
    /// Any other number.
    Other(i64),
}

impl Priority {
    /// Parse the numeric value.
    #[must_use]
    pub fn from_i64(n: i64) -> Self {
        match n {
            -100 => Self::Default,
            -4 => Self::Stop,
            -2 => Self::Paused,
            -1 => Self::Low,
            0 => Self::Normal,
            1 => Self::High,
            2 => Self::Force,
            3 => Self::Repair,
            other => Self::Other(other),
        }
    }

    /// The numeric value written to the ini and shown by the API.
    #[must_use]
    pub fn as_i64(self) -> i64 {
        match self {
            Self::Default => -100,
            Self::Stop => -4,
            Self::Paused => -2,
            Self::Low => -1,
            Self::Normal => 0,
            Self::High => 1,
            Self::Force => 2,
            Self::Repair => 3,
            Self::Other(n) => n,
        }
    }
}

/// Post-processing level of a category or feed (`PP_LOOKUP`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PostProc {
    /// `""`: use the `*` category's setting.
    Inherit,
    /// `"0"`: download only.
    None,
    /// `"1"`: +Repair.
    Repair,
    /// `"2"`: +Unpack.
    Unpack,
    /// `"3"`: +Delete.
    Delete,
    /// Anything else, verbatim.
    Other(String),
}

impl PostProc {
    /// Parse the stored string.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s.trim() {
            "" => Self::Inherit,
            "0" => Self::None,
            "1" => Self::Repair,
            "2" => Self::Unpack,
            "3" => Self::Delete,
            other => Self::Other(other.to_owned()),
        }
    }

    /// The stored string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Inherit => "",
            Self::None => "0",
            Self::Repair => "1",
            Self::Unpack => "2",
            Self::Delete => "3",
            Self::Other(s) => s,
        }
    }
}

/// Server certificate verification level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SslVerify {
    /// 0: no verification.
    No,
    /// 1: minimal (certificate chain only).
    Minimal,
    /// 2: medium (legacy, converted to strict on load of old files).
    Medium,
    /// 3: strict (hostname and chain).
    Strict,
    /// Any other number.
    Other(i64),
}

impl SslVerify {
    /// Parse the numeric value.
    #[must_use]
    pub fn from_i64(n: i64) -> Self {
        match n {
            0 => Self::No,
            1 => Self::Minimal,
            2 => Self::Medium,
            3 => Self::Strict,
            other => Self::Other(other),
        }
    }

    /// Numeric value.
    #[must_use]
    pub fn as_i64(self) -> i64 {
        match self {
            Self::No => 0,
            Self::Minimal => 1,
            Self::Medium => 2,
            Self::Strict => 3,
            Self::Other(n) => n,
        }
    }
}

/// Which kind of release a sorter applies to (`GUESSIT_SORT_TYPES`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SortType {
    /// 0
    All,
    /// 1
    Tv,
    /// 2
    Date,
    /// 3
    Movie,
    /// 4
    Unknown,
    /// Any other number.
    Other(i64),
}

impl SortType {
    /// Parse the numeric value.
    #[must_use]
    pub fn from_i64(n: i64) -> Self {
        match n {
            0 => Self::All,
            1 => Self::Tv,
            2 => Self::Date,
            3 => Self::Movie,
            4 => Self::Unknown,
            other => Self::Other(other),
        }
    }

    /// Numeric value.
    #[must_use]
    pub fn as_i64(self) -> i64 {
        match self {
            Self::All => 0,
            Self::Tv => 1,
            Self::Date => 2,
            Self::Movie => 3,
            Self::Unknown => 4,
            Self::Other(n) => n,
        }
    }
}

/// RSS filter type letter (`rss.py:86-100`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FilterType {
    /// `A`: accept matching titles.
    Accept,
    /// `M`: titles must match.
    MustMatch,
    /// `R`: reject matching titles.
    Reject,
    /// `C`: require category match.
    Category,
    /// `<`: at most this size.
    AtMost,
    /// `>`: at least this size.
    AtLeast,
    /// `F`: from (feed field match).
    From,
    /// `S`: from-show.
    FromShow,
    /// `G`: age filter.
    Age,
    /// Any other text.
    Other(String),
}

impl FilterType {
    /// Parse the stored letter.
    #[must_use]
    pub fn parse(s: &str) -> Self {
        match s {
            "A" => Self::Accept,
            "M" => Self::MustMatch,
            "R" => Self::Reject,
            "C" => Self::Category,
            "<" => Self::AtMost,
            ">" => Self::AtLeast,
            "F" => Self::From,
            "S" => Self::FromShow,
            "G" => Self::Age,
            other => Self::Other(other.to_owned()),
        }
    }

    /// The stored letter.
    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Accept => "A",
            Self::MustMatch => "M",
            Self::Reject => "R",
            Self::Category => "C",
            Self::AtMost => "<",
            Self::AtLeast => ">",
            Self::From => "F",
            Self::FromShow => "S",
            Self::Age => "G",
            Self::Other(s) => s,
        }
    }
}

/// One RSS filter (`filterN = cat, pp, script, type, value, priority, enabled`).
#[derive(Clone, Debug, PartialEq)]
pub struct RssFilter {
    /// Category to assign (`""` = feed/default).
    pub category: String,
    /// Post-processing override.
    pub pp: PostProc,
    /// Script override (`""` = none).
    pub script: String,
    /// Filter type.
    pub filter_type: FilterType,
    /// Pattern or size text, depending on the type.
    pub value: String,
    /// Priority override.
    pub priority: Priority,
    /// Whether the filter is active.
    pub enabled: bool,
}

impl Default for RssFilter {
    /// The filter sabnzbd adds to a feed with none: accept everything.
    fn default() -> Self {
        RssFilter {
            category: String::new(),
            pp: PostProc::Inherit,
            script: String::new(),
            filter_type: FilterType::Accept,
            value: "*".to_owned(),
            priority: Priority::Default,
            enabled: true,
        }
    }
}

impl RssFilter {
    /// Build from the 7 stored fields. Missing trailing fields take the default
    /// filter's values; extra fields are ignored.
    #[must_use]
    pub fn from_fields(fields: &[String]) -> Self {
        let d = RssFilter::default();
        let get = |i: usize| fields.get(i).map(|s| s.trim());
        RssFilter {
            category: get(0).map_or(d.category, str::to_owned),
            pp: get(1).map_or(d.pp, PostProc::parse),
            script: get(2).map_or(d.script, str::to_owned),
            filter_type: get(3).map_or(d.filter_type, FilterType::parse),
            // The pattern itself is kept verbatim (it may be meaningful with spaces).
            value: fields.get(4).cloned().unwrap_or(d.value),
            priority: get(5)
                .and_then(crate::kind::python_int)
                .map_or(d.priority, Priority::from_i64),
            enabled: get(6).map_or(d.enabled, |s| {
                crate::kind::python_int(s).is_some_and(|n| n != 0)
            }),
        }
    }

    /// The 7 stored fields.
    #[must_use]
    pub fn to_fields(&self) -> Vec<String> {
        vec![
            self.category.clone(),
            self.pp.as_str().to_owned(),
            self.script.clone(),
            self.filter_type.as_str().to_owned(),
            self.value.clone(),
            self.priority.as_i64().to_string(),
            if self.enabled { "1" } else { "0" }.to_owned(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_roundtrip() {
        for n in [-100, -4, -2, -1, 0, 1, 2, 3, 7, -3] {
            assert_eq!(Priority::from_i64(n).as_i64(), n);
        }
        assert_eq!(Priority::from_i64(-100), Priority::Default);
    }

    #[test]
    fn pp_other_preserved() {
        assert_eq!(PostProc::parse("3"), PostProc::Delete);
        assert_eq!(PostProc::parse(""), PostProc::Inherit);
        assert_eq!(PostProc::parse("x").as_str(), "x");
    }

    #[test]
    fn filter_fields() {
        let f = RssFilter::from_fields(&["tv".into(), "3".into()]);
        assert_eq!(f.category, "tv");
        assert_eq!(f.pp, PostProc::Delete);
        assert_eq!(f.value, "*");
        assert!(f.enabled);
        let d = RssFilter::default();
        assert_eq!(d.to_fields(), ["", "", "", "A", "*", "-100", "1"]);
        assert_eq!(RssFilter::from_fields(&d.to_fields()), d);
    }
}
