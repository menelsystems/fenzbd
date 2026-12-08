//! Identifiers.

use std::fmt;

/// The external job id shown in the API (`nzo_id`), e.g. `SABnzbd_nzo_kq3x1f2a`.
///
/// sabnzbd generates `SABnzbd_nzo_` + 8 random lowercase alphanumerics; clients treat it as
/// opaque but some log-parse the prefix, so we keep the format.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NzoId(String);

impl NzoId {
    /// Prefix used by sabnzbd for job ids.
    pub const PREFIX: &'static str = "SABnzbd_nzo_";

    /// Wraps an existing id string (e.g. one received over the API or loaded from the store).
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    /// Generates a fresh id from 8 random symbols supplied by the caller's RNG.
    ///
    /// Taking the random part as an argument keeps this crate free of an RNG dependency and
    /// makes ids deterministic in tests.
    pub fn from_random(random: [u8; 8]) -> Self {
        const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
        let suffix: String = random
            .iter()
            .map(|b| char::from(ALPHABET[usize::from(*b) % ALPHABET.len()]))
            .collect();
        Self(format!("{}{suffix}", Self::PREFIX))
    }

    /// The id as a string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for NzoId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<NzoId> for String {
    fn from(id: NzoId) -> Self {
        id.0
    }
}

/// Engine-internal compact job handle (stable for the lifetime of the process).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct JobKey(pub u64);

/// Index of a configured server in the engine's current server table.
///
/// Indices are reassigned when the server configuration changes; the engine resets
/// per-article server bookkeeping accordingly.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ServerIdx(pub u16);

/// Identifies one article (segment) of one file of one job.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct ArticleKey {
    /// Owning job.
    pub job: JobKey,
    /// Index of the file within the job's NZB file list.
    pub file: u32,
    /// Index of the article within the file's (part-number sorted) segment list.
    pub index: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nzo_id_format() {
        let id = NzoId::from_random([0, 1, 25, 26, 35, 36, 255, 7]);
        assert_eq!(id.as_str(), "SABnzbd_nzo_abz09_7h");
        assert!(id.as_str().starts_with(NzoId::PREFIX));
    }
}
