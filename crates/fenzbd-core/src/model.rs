//! Domain enums with sabnzbd's exact API encodings.

use std::fmt;
use std::str::FromStr;

/// Error returned when parsing one of this module's enums from an API value fails.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {kind} value: {value:?}")]
pub struct ParseEnumError {
    kind: &'static str,
    value: String,
}

impl ParseEnumError {
    fn new(kind: &'static str, value: &str) -> Self {
        Self {
            kind,
            value: value.to_owned(),
        }
    }
}

/// Job priority. Numeric values are those used by the API and `sabnzbd.ini`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub enum Priority {
    /// `-100`: use the category's priority (resolved before a job is queued).
    #[default]
    Default,
    /// `-4`: stop; setting this ends the job immediately (sends it to post-processing).
    Stop,
    /// `-2`: add paused.
    Paused,
    /// `-1`
    Low,
    /// `0`
    Normal,
    /// `1`
    High,
    /// `2`: download even when the queue is paused; ignores propagation delay.
    Force,
    /// `3`: highest; used for repair (retry) jobs.
    Repair,
}

impl Priority {
    /// All values, highest queue precedence first.
    pub const ALL: [Self; 8] = [
        Self::Repair,
        Self::Force,
        Self::High,
        Self::Normal,
        Self::Low,
        Self::Paused,
        Self::Stop,
        Self::Default,
    ];

    /// Numeric API value.
    pub const fn as_i8(self) -> i8 {
        match self {
            Self::Default => -100,
            Self::Stop => -4,
            Self::Paused => -2,
            Self::Low => -1,
            Self::Normal => 0,
            Self::High => 1,
            Self::Force => 2,
            Self::Repair => 3,
        }
    }

    /// Exact numeric match.
    pub const fn from_i8(v: i8) -> Option<Self> {
        Some(match v {
            -100 => Self::Default,
            -4 => Self::Stop,
            -2 => Self::Paused,
            -1 => Self::Low,
            0 => Self::Normal,
            1 => Self::High,
            2 => Self::Force,
            3 => Self::Repair,
            _ => return None,
        })
    }

    /// sabnzbd's lenient conversion (`NzbObject.set_priority`): empty → `Default`,
    /// a known integer → itself, anything else → `Normal`.
    pub fn from_api_lenient(s: &str) -> Self {
        let s = s.trim();
        if s.is_empty() {
            return Self::Default;
        }
        s.parse::<i8>()
            .ok()
            .and_then(Self::from_i8)
            .unwrap_or(Self::Normal)
    }

    /// Human-readable name (UI, logs). Not the API slot value: see [`Self::queue_slot_label`].
    pub const fn label(self) -> &'static str {
        match self {
            Self::Force => "Force",
            Self::Repair => "Repair",
            Self::High => "High",
            Self::Normal | Self::Default => "Normal",
            Self::Low => "Low",
            Self::Paused => "Paused",
            Self::Stop => "Stop",
        }
    }

    /// Value of the `priority` field in API queue slots: the name for
    /// Force/Repair/High/Normal/Default/Low, `None` for Paused/Stop (sabnzbd then emits `0`).
    pub const fn queue_slot_label(self) -> Option<&'static str> {
        match self {
            Self::Paused | Self::Stop => None,
            other => Some(other.label()),
        }
    }
}

impl fmt::Display for Priority {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_i8())
    }
}

impl FromStr for Priority {
    type Err = ParseEnumError;

    /// Strict parse: accepts the numeric value or the label (case-insensitive).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let t = s.trim();
        if let Ok(n) = t.parse::<i8>() {
            return Self::from_i8(n).ok_or_else(|| ParseEnumError::new("priority", s));
        }
        Self::ALL
            .into_iter()
            .find(|p| p.label().eq_ignore_ascii_case(t) && *p != Self::Default)
            .or_else(|| t.eq_ignore_ascii_case("default").then_some(Self::Default))
            .ok_or_else(|| ParseEnumError::new("priority", s))
    }
}

/// Post-processing level (`pp`): each level includes the previous ones.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord, Default)]
pub enum PostProcessing {
    /// `0`: download only.
    Nothing,
    /// `1`: +repair.
    Repair,
    /// `2`: +unpack.
    Unpack,
    /// `3`: +delete source files after successful unpack.
    #[default]
    Delete,
}

impl PostProcessing {
    /// Numeric API value.
    pub const fn as_u8(self) -> u8 {
        match self {
            Self::Nothing => 0,
            Self::Repair => 1,
            Self::Unpack => 2,
            Self::Delete => 3,
        }
    }

    /// sabnzbd's `pp_to_opts`: 0,1,2 map directly; 3 **and any other value** mean `Delete`.
    pub const fn from_level(v: i64) -> Self {
        match v {
            0 => Self::Nothing,
            1 => Self::Repair,
            2 => Self::Unpack,
            _ => Self::Delete,
        }
    }

    /// Parses an API `pp` argument the way `cat_pp_script_sanitizer` does:
    /// `""`, `"-1"`, `"none"` → `None` (use category), `0..=3` → that level, otherwise `None`.
    ///
    /// Convention across fenzbd: "use the category default" is `Option::<PostProcessing>::None`
    /// (sabnzbd's `-1`), unlike [`Priority`], which has an explicit `Default` variant because
    /// `-100` is persisted and shown by the API.
    pub fn from_api(s: &str) -> Option<Self> {
        match s.trim() {
            "0" => Some(Self::Nothing),
            "1" => Some(Self::Repair),
            "2" => Some(Self::Unpack),
            "3" => Some(Self::Delete),
            _ => None,
        }
    }

    /// Whether par2 repair runs.
    pub const fn repair(self) -> bool {
        !matches!(self, Self::Nothing)
    }

    /// Whether archives are unpacked.
    pub const fn unpack(self) -> bool {
        matches!(self, Self::Unpack | Self::Delete)
    }

    /// Whether source archives/par2 files are deleted after a successful unpack.
    pub const fn delete(self) -> bool {
        matches!(self, Self::Delete)
    }

    /// The short label used in history/queue (`""`, `"R"`, `"U"`, `"D"`).
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Nothing => "",
            Self::Repair => "R",
            Self::Unpack => "U",
            Self::Delete => "D",
        }
    }
}

impl fmt::Display for PostProcessing {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_u8())
    }
}

/// Job status strings exactly as sabnzbd's API reports them.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum JobStatus {
    /// Waiting in the queue.
    Queued,
    /// Paused (by user, priority, duplicate, oversize, encryption, …).
    Paused,
    /// Actively downloading (display only).
    Downloading,
    /// Waiting for a URL to be fetched.
    Grabbing,
    /// URL job being fetched.
    Fetching,
    /// Pre-check (STAT-only availability check).
    Checking,
    /// Waiting for the propagation delay (display only).
    Propagating,
    /// Post-processing: waiting.
    QuickCheck,
    /// Post-processing: par2 verification.
    Verifying,
    /// Post-processing: par2 repair.
    Repairing,
    /// Post-processing: extracting archives.
    Extracting,
    /// Post-processing: moving to the complete dir.
    Moving,
    /// Post-processing: running the user script.
    Running,
    /// Finished successfully.
    Completed,
    /// Finished unsuccessfully.
    Failed,
    /// Removed.
    Deleted,
}

impl JobStatus {
    /// Every status.
    pub const ALL: [Self; 16] = [
        Self::Queued,
        Self::Paused,
        Self::Downloading,
        Self::Grabbing,
        Self::Fetching,
        Self::Checking,
        Self::Propagating,
        Self::QuickCheck,
        Self::Verifying,
        Self::Repairing,
        Self::Extracting,
        Self::Moving,
        Self::Running,
        Self::Completed,
        Self::Failed,
        Self::Deleted,
    ];

    /// API string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Paused => "Paused",
            Self::Downloading => "Downloading",
            Self::Grabbing => "Grabbing",
            Self::Fetching => "Fetching",
            Self::Checking => "Checking",
            Self::Propagating => "Propagating",
            Self::QuickCheck => "QuickCheck",
            Self::Verifying => "Verifying",
            Self::Repairing => "Repairing",
            Self::Extracting => "Extracting",
            Self::Moving => "Moving",
            Self::Running => "Running",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Deleted => "Deleted",
        }
    }

    /// Whether this is a post-processing stage status.
    pub const fn is_post_processing(self) -> bool {
        matches!(
            self,
            Self::QuickCheck
                | Self::Verifying
                | Self::Repairing
                | Self::Extracting
                | Self::Moving
                | Self::Running
        )
    }

    /// Whether the job has finished (terminal state).
    pub const fn is_finished(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Deleted)
    }
}

impl fmt::Display for JobStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for JobStatus {
    type Err = ParseEnumError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|v| v.as_str().eq_ignore_ascii_case(s.trim()))
            .ok_or_else(|| ParseEnumError::new("status", s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn priority_roundtrip() {
        for p in Priority::ALL {
            assert_eq!(Priority::from_i8(p.as_i8()), Some(p));
            assert_eq!(p.to_string().parse::<Priority>(), Ok(p));
        }
    }

    #[test]
    fn priority_lenient() {
        assert_eq!(Priority::from_api_lenient(""), Priority::Default);
        assert_eq!(Priority::from_api_lenient("2"), Priority::Force);
        assert_eq!(Priority::from_api_lenient("7"), Priority::Normal);
        assert_eq!(Priority::from_api_lenient("abc"), Priority::Normal);
        assert_eq!("high".parse::<Priority>(), Ok(Priority::High));
        assert!("7".parse::<Priority>().is_err());
    }

    #[test]
    fn pp_levels() {
        assert_eq!(PostProcessing::from_level(9), PostProcessing::Delete);
        assert_eq!(PostProcessing::from_api("-1"), None);
        assert_eq!(PostProcessing::from_api("none"), None);
        assert_eq!(PostProcessing::from_api("2"), Some(PostProcessing::Unpack));
        assert!(PostProcessing::Unpack.repair() && PostProcessing::Unpack.unpack());
        assert!(!PostProcessing::Unpack.delete());
    }

    #[test]
    fn status_strings() {
        for s in JobStatus::ALL {
            assert_eq!(s.as_str().parse::<JobStatus>(), Ok(s));
        }
    }
}
