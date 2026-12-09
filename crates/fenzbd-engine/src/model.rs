//! In-memory job state owned by the engine actor.
//!
//! Plain data plus cheap derived values. The rules that mutate it live in [`crate::dispatch`]
//! (handing out work) and [`crate::job`] (applying outcomes); persistence in
//! [`crate::persist`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use fenzbd_core::work::FileTarget;
use fenzbd_core::{JobKey, JobStatus, NzoId, PostProcessing, Priority, ServerIdx, ServerSet};
use serde::{Deserialize, Serialize};

/// Download state of one article.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtState {
    /// Waiting to be handed out.
    Pending,
    /// Handed to a connection of this server.
    InFlight(ServerIdx),
    /// Downloaded and written (or confirmed present in pre-check mode).
    Done,
    /// Given up: missing or undecodable on every usable server.
    Failed,
}

impl ArtState {
    pub(crate) fn settled(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }
}

/// Where and how an article's data was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Written {
    pub offset: u64,
    pub len: u32,
    pub crc32: u32,
    pub crc_ok: bool,
}

/// One article (segment).
#[derive(Debug, Clone)]
pub(crate) struct Article {
    /// NZB part number.
    pub number: u32,
    /// Encoded size from the NZB.
    pub bytes: u32,
    pub message_id: Arc<str>,
    pub state: ArtState,
    /// Servers that failed to deliver it.
    pub tried: ServerSet,
    /// Connection failures since the last server change.
    pub conn_failures: u8,
    pub written: Option<Written>,
    /// Server that delivered the article: `0` = unknown (or not delivered), else the
    /// server's [`ServerIdx`] plus one. One byte per article; not persisted.
    pub delivered_by: u8,
}

impl Article {
    /// Records `server` as the deliverer (unknown when its index does not fit a byte).
    pub(crate) fn set_delivered_by(&mut self, server: Option<ServerIdx>) {
        self.delivered_by = server
            .and_then(|s| u8::try_from(s.0.checked_add(1)?).ok())
            .unwrap_or(0);
    }

    /// The server that delivered the article, if known.
    pub(crate) fn delivered_by(&self) -> Option<ServerIdx> {
        self.delivered_by
            .checked_sub(1)
            .map(|i| ServerIdx(u16::from(i)))
    }

    pub(crate) fn new(number: u32, bytes: u32, message_id: Arc<str>) -> Self {
        Self {
            number,
            bytes,
            message_id,
            state: ArtState::Pending,
            tried: ServerSet::new(),
            conn_failures: 0,
            written: None,
            delivered_by: 0,
        }
    }
}

/// Lifecycle of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum FilePhase {
    /// Articles outstanding.
    Downloading,
    /// All articles reported; closing/renaming in progress.
    Finalizing,
    /// Renamed into the job directory.
    Complete,
}

/// par2 facts derived from a file name.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Par2Name {
    /// Lower-cased set name.
    pub set: String,
    /// Recovery blocks named by a `volXX+YY` file name (`None` for the index file).
    pub blocks: Option<u32>,
}

impl Par2Name {
    /// Analyses a file name (sabnzbd `analyse_par2`): `name.volXX+YY.par2` → (set, YY);
    /// `name.par2` → (set, index).
    pub(crate) fn from_filename(name: &str) -> Option<Self> {
        let lower = name.to_lowercase();
        let stem = lower.strip_suffix(".par2")?;
        if let Some(pos) = stem.rfind(".vol") {
            let tail = &stem[pos + 4..];
            if let Some((a, b)) = tail.split_once(['+', '-'])
                && a.chars().all(|c| c.is_ascii_digit())
                && b.chars().all(|c| c.is_ascii_digit())
            {
                // `vol-01` / `vol01-`: the count is unknown from the name; assume one.
                let blocks: Option<u32> = if a.is_empty() || b.is_empty() {
                    Some(1)
                } else {
                    b.parse().ok()
                };
                return Some(Self {
                    set: stem[..pos].trim().to_owned(),
                    blocks: Some(blocks.unwrap_or(1)),
                });
            }
        }
        Some(Self {
            set: stem.trim().to_owned(),
            blocks: None,
        })
    }
}

/// One file of a job.
#[derive(Debug, Clone)]
pub(crate) struct JobFile {
    pub subject: String,
    /// Sanitised name derived from the subject.
    pub subject_name: String,
    pub date: i64,
    pub bytes: u64,
    /// Bytes of articles not yet settled.
    pub bytes_left: u64,
    /// Outstanding articles first; after a restart, already-done articles are absent.
    pub articles: Vec<Article>,
    /// Whether the file's first article has been settled (its facts are then known).
    pub first_settled: bool,
    /// Index of the first article that may be unsettled.
    pub cursor: usize,
    /// Articles Pending or InFlight.
    pub unsettled: u32,
    pub in_flight: u32,
    /// Servers for which a full scan of this file found nothing eligible.
    pub exhausted: ServerSet,
    /// Per server: index from which a scan must resume (articles before it were taken or
    /// not eligible for that server when last looked at). Absent = 0.
    pub server_cursor: Vec<(ServerIdx, usize)>,
    /// Pending articles some server already tried: the only candidates for servers that
    /// have a better active server. May hold settled entries (pruned while scanning).
    pub retry: Vec<u32>,
    pub par2: Option<Par2Name>,
    /// par2 volume held back until repair needs it.
    pub postponed: bool,
    pub phase: FilePhase,
    pub encoded_name: Option<String>,
    pub yenc_size: Option<u64>,
    pub md5_16k: Option<[u8; 16]>,
    /// Final name relative to the work dir, once renamed.
    pub final_name: Option<String>,
    pub final_size: u64,
    /// Whole-file CRC32 computed at completion.
    pub crc32: Option<u32>,
    pub failed_articles: u32,
    pub failed_bytes: u64,
    pub target: Arc<FileTarget>,
    /// Dropped by the user (`delete_nzf`).
    pub removed: bool,
    /// Failed close/rename attempts.
    pub finalize_attempts: u8,
}

impl JobFile {
    /// Where a scan for `server` starts.
    pub(crate) fn scan_start(&self, server: ServerIdx) -> usize {
        let c = self
            .server_cursor
            .iter()
            .find(|(s, _)| *s == server)
            .map_or(0, |(_, c)| *c);
        c.max(self.cursor)
    }

    /// Records where the scan for `server` stopped.
    pub(crate) fn set_scan_start(&mut self, server: ServerIdx, at: usize) {
        match self.server_cursor.iter_mut().find(|(s, _)| *s == server) {
            Some(e) => e.1 = at,
            None => self.server_cursor.push((server, at)),
        }
    }

    /// Article `idx` may have become eligible for every server but `except`.
    pub(crate) fn rewind(&mut self, idx: usize, except: Option<ServerIdx>) {
        for (s, c) in &mut self.server_cursor {
            if Some(*s) != except && *c > idx {
                *c = idx;
            }
        }
        clear_except(&mut self.exhausted, except);
    }

    pub(crate) fn is_par2(&self) -> bool {
        self.par2.is_some()
    }

    /// The name the file currently goes by (final name once known).
    pub(crate) fn display_name(&self) -> &str {
        self.final_name.as_deref().unwrap_or(&self.subject_name)
    }

    /// Recomputes counters from the article list (after loading).
    pub(crate) fn recount(&mut self) {
        self.unsettled = self.articles.iter().filter(|a| !a.state.settled()).count() as u32;
        self.retry = self
            .articles
            .iter()
            .enumerate()
            .filter(|(_, a)| !a.state.settled() && !a.tried.is_empty())
            .map(|(i, _)| i as u32)
            .collect();
        self.in_flight = 0;
        self.failed_articles = self
            .articles
            .iter()
            .filter(|a| a.state == ArtState::Failed)
            .count() as u32;
        self.failed_bytes = self
            .articles
            .iter()
            .filter(|a| a.state == ArtState::Failed)
            .map(|a| u64::from(a.bytes))
            .sum();
        self.cursor = 0;
    }

    /// Whole-file CRC32 when every article was written contiguously with a valid CRC.
    pub(crate) fn combined_crc32(&self) -> Option<u32> {
        let mut parts: Vec<Written> = Vec::with_capacity(self.articles.len());
        for a in &self.articles {
            match (a.state, a.written) {
                (ArtState::Done, Some(w)) if w.crc_ok => parts.push(w),
                _ => return None,
            }
        }
        parts.sort_by_key(|w| w.offset);
        let mut pos = 0u64;
        let mut hasher = crc32fast::Hasher::new();
        for w in parts {
            if w.offset != pos {
                return None;
            }
            hasher.combine(&crc32fast::Hasher::new_with_initial_len(
                w.crc32,
                u64::from(w.len),
            ));
            pos += u64::from(w.len);
        }
        if let Some(size) = self.yenc_size
            && size != pos
        {
            return None;
        }
        Some(hasher.finalize())
    }
}

/// Duplicate status of a job (sabnzbd `DuplicateStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DuplicateStatus {
    Duplicate,
    DuplicateAlternative,
    SmartDuplicate,
    SmartDuplicateAlternative,
    Ignored,
}

/// par2 knowledge collected while downloading.
#[derive(Debug, Clone, Default)]
pub(crate) struct Par2State {
    /// First-16 KiB MD5 → file name (ambiguous hashes removed).
    pub md5_names: HashMap<[u8; 16], String>,
    pub dup_hashes: HashSet<[u8; 16]>,
    pub slice_size: Option<u64>,
    /// Lower-cased protected file name → (set, size).
    pub files: HashMap<String, (String, u64)>,
    /// Sets whose index has been parsed.
    pub parsed_sets: HashSet<String>,
}

/// A queued (or post-processing) job.
#[derive(Debug, Clone)]
pub(crate) struct Job {
    pub key: JobKey,
    pub nzo_id: NzoId,
    pub name: String,
    pub nzb_name: String,
    pub password: Option<String>,
    pub category: String,
    pub script: Option<String>,
    pub priority: Priority,
    pub pp: PostProcessing,
    pub status: JobStatus,
    pub time_added: i64,
    pub avg_stamp: i64,
    pub url: Option<String>,
    pub md5sum: Option<String>,
    pub duplicate_key: Option<String>,
    pub duplicate: Option<DuplicateStatus>,
    pub oversized: bool,
    pub unwanted: bool,
    pub fail_message: String,
    pub work_dir: PathBuf,
    pub nzb_path: Option<PathBuf>,
    pub meta: BTreeMap<String, Vec<String>>,
    pub files: Vec<JobFile>,
    /// Download order of non-postponed files (indexes into `files`).
    pub order: Vec<u32>,
    pub bytes: u64,
    pub bytes_par2: u64,
    pub bytes_downloaded: u64,
    pub bytes_missing: u64,
    /// sabnzbd's `bad_articles` (missing + malformed + NZB duplicates).
    pub bad_articles: u32,
    pub missing_articles: u32,
    pub malformed_articles: u32,
    pub duplicate_articles: u32,
    /// Files whose first article is not settled yet.
    pub first_pending: u32,
    /// Files at ingest (for the 80 % fast-fail rule).
    pub first_count: u32,
    pub in_flight: u32,
    pub exhausted: ServerSet,
    /// Servers whose retention excludes this job.
    pub retention_excluded: ServerSet,
    pub precheck: bool,
    /// Retried job (re-using an existing work dir): hopeless checks are skipped.
    pub reuse: bool,
    /// Not served before this unix time (propagation delay).
    pub propagate_until: Option<i64>,
    pub par2: Par2State,
    /// Bytes received per server name.
    pub server_bytes: BTreeMap<String, u64>,
    /// Seconds spent with articles in flight (download time).
    pub download_ms: u64,
    pub finalizing: u32,
    /// Monotonic seconds of the last prospective par2 add.
    pub last_prospective: Option<std::time::Instant>,
    /// Final name -> original name.
    pub renames: BTreeMap<String, String>,
    /// Names reserved in the work dir.
    pub used_names: HashSet<String>,
    /// Number of times post-processing asked for more blocks.
    pub refetches: u32,
    /// Being ended early (Stop priority, hopeless): finish once finalising drains.
    pub ending: bool,
    /// Cleared when the job leaves the engine; finalisation tasks check it before touching
    /// the work dir.
    pub alive: Arc<std::sync::atomic::AtomicBool>,
    /// A prospective par2 add was skipped by the rate limit and is still due.
    pub prospective_pending: bool,
    /// The user resumed a job paused for unwanted extensions (keep them).
    pub unwanted_override: bool,
}

impl Job {
    /// Bytes still to download in non-postponed files.
    pub(crate) fn remaining(&self) -> u64 {
        self.files
            .iter()
            .filter(|f| !f.postponed && !f.removed)
            .map(|f| f.bytes_left)
            .sum()
    }

    /// Size shown in the queue (postponed par2 volumes excluded until promoted, like
    /// sabnzbd which counts them as already tried).
    pub(crate) fn active_bytes(&self) -> u64 {
        self.files
            .iter()
            .filter(|f| !f.postponed && !f.removed)
            .map(|f| f.bytes)
            .sum()
    }

    /// Whether every non-postponed file is complete and nothing is being finalised.
    pub(crate) fn download_finished(&self) -> bool {
        self.finalizing == 0
            && (self.ending
                || self
                    .files
                    .iter()
                    .filter(|f| !f.postponed && !f.removed)
                    .all(|f| f.phase == FilePhase::Complete))
    }

    /// Article `(file, index)` may have become eligible for every server but `except`:
    /// clears the job's "nothing for this server" set and rewinds the file's scan cursors.
    pub(crate) fn invalidate(
        &mut self,
        article: Option<(usize, usize)>,
        except: Option<ServerIdx>,
    ) {
        clear_except(&mut self.exhausted, except);
        if let Some((fi, ai)) = article
            && let Some(f) = self.files.get_mut(fi)
        {
            f.rewind(ai, except);
        }
    }

    /// Clears every cache in the job.
    pub(crate) fn invalidate_all(&mut self) {
        self.exhausted.clear();
        for f in &mut self.files {
            f.exhausted.clear();
            f.server_cursor.clear();
        }
    }

    /// Labels shown in the queue slot.
    pub(crate) fn labels(&self, now: i64) -> Vec<String> {
        let mut l = Vec::new();
        match self.duplicate {
            Some(DuplicateStatus::Duplicate | DuplicateStatus::SmartDuplicate) => {
                l.push("DUPLICATE".to_owned());
            }
            Some(
                DuplicateStatus::DuplicateAlternative | DuplicateStatus::SmartDuplicateAlternative,
            ) => l.push("ALTERNATIVE".to_owned()),
            _ => {}
        }
        if self.oversized {
            l.push("TOO LARGE".to_owned());
        }
        if self.unwanted {
            l.push("UNWANTED".to_owned());
        }
        if let Some(left) = self.propagation_left_min(now)
            && self.priority != Priority::Force
        {
            l.push(format!("PROPAGATING {left} min"));
        }
        l
    }

    /// Minutes of propagation delay left (rounded like sabnzbd), if any.
    pub(crate) fn propagation_left_min(&self, now: i64) -> Option<i64> {
        let until = self.propagate_until?;
        (until > now).then(|| ((until - now) as f64 / 60.0 + 0.5) as i64)
    }

    /// Whether the job may be served now (queue-level pause handled by the caller).
    pub(crate) fn servable(&self, globally_paused: bool, now: i64) -> bool {
        if !matches!(self.status, JobStatus::Queued | JobStatus::Checking) {
            return false;
        }
        if self.ending {
            return false;
        }
        if self.priority == Priority::Force {
            return true;
        }
        !globally_paused && self.propagate_until.is_none_or(|t| t <= now)
    }
}

fn clear_except(set: &mut ServerSet, except: Option<ServerIdx>) {
    let keep = except.filter(|s| set.contains(*s));
    set.clear();
    if let Some(s) = keep {
        set.insert(s);
    }
}

/// Engine-private per-job state persisted in the store's `extra` JSON column.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct JobExtra {
    #[serde(default)]
    pub order: Vec<u32>,
    #[serde(default)]
    pub files: Vec<FileExtra>,
    #[serde(default)]
    pub duplicate: Option<DuplicateStatus>,
    #[serde(default)]
    pub oversized: bool,
    #[serde(default)]
    pub unwanted: bool,
    #[serde(default)]
    pub unwanted_override: bool,
    #[serde(default)]
    pub precheck: bool,
    #[serde(default)]
    pub reuse: bool,
    #[serde(default)]
    pub propagate_until: Option<i64>,
    #[serde(default)]
    pub bad_articles: u32,
    #[serde(default)]
    pub missing_articles: u32,
    #[serde(default)]
    pub malformed_articles: u32,
    #[serde(default)]
    pub duplicate_articles: u32,
    #[serde(default)]
    pub first_count: u32,
    #[serde(default)]
    pub server_bytes: BTreeMap<String, u64>,
    #[serde(default)]
    pub download_ms: u64,
    #[serde(default)]
    pub renames: BTreeMap<String, String>,
    #[serde(default)]
    pub work_dir: Option<PathBuf>,
    #[serde(default)]
    pub nzb_path: Option<PathBuf>,
    #[serde(default)]
    pub refetches: u32,
    #[serde(default)]
    pub par2_md5: Vec<(String, String)>,
    #[serde(default)]
    pub par2_slice: Option<u64>,
}

/// Engine-private per-file state.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct FileExtra {
    #[serde(default)]
    pub first_settled: bool,
    #[serde(default)]
    pub postponed: bool,
    #[serde(default)]
    pub phase: Option<FilePhase>,
    #[serde(default)]
    pub encoded_name: Option<String>,
    #[serde(default)]
    pub yenc_size: Option<u64>,
    #[serde(default)]
    pub final_name: Option<String>,
    #[serde(default)]
    pub final_size: u64,
    #[serde(default)]
    pub removed: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn par2_names() {
        let v = Par2Name::from_filename("My.Set.vol07+08.PAR2").unwrap();
        assert_eq!((v.set.as_str(), v.blocks), ("my.set", Some(8)));
        let i = Par2Name::from_filename("My.Set.par2").unwrap();
        assert_eq!((i.set.as_str(), i.blocks), ("my.set", None));
        let odd = Par2Name::from_filename("x.vol-01.par2").unwrap();
        assert_eq!((odd.set.as_str(), odd.blocks), ("x", Some(1)));
        assert!(Par2Name::from_filename("x.rar").is_none());
    }

    #[test]
    fn crc_combination() {
        let data = b"hello world, this is a test";
        let (a, b) = data.split_at(10);
        let mk = |offset: u64, chunk: &[u8]| {
            let mut art = Article::new(1, 1, Arc::from("x"));
            art.state = ArtState::Done;
            art.written = Some(Written {
                offset,
                len: chunk.len() as u32,
                crc32: crc32fast::hash(chunk),
                crc_ok: true,
            });
            art
        };
        let mut f = test_file(vec![mk(10, b), mk(0, a)]);
        assert_eq!(f.combined_crc32(), Some(crc32fast::hash(data)));
        f.yenc_size = Some(999);
        assert_eq!(f.combined_crc32(), None);
        f.yenc_size = None;
        f.articles[0].state = ArtState::Failed;
        assert_eq!(f.combined_crc32(), None);
    }

    pub(crate) fn test_file(articles: Vec<Article>) -> JobFile {
        JobFile {
            subject: String::new(),
            subject_name: "f".into(),
            date: 0,
            bytes: 0,
            bytes_left: 0,
            articles,
            first_settled: false,
            cursor: 0,
            unsettled: 0,
            in_flight: 0,
            exhausted: ServerSet::new(),
            par2: None,
            postponed: false,
            phase: FilePhase::Downloading,
            encoded_name: None,
            yenc_size: None,
            md5_16k: None,
            final_name: None,
            final_size: 0,
            crc32: None,
            failed_articles: 0,
            failed_bytes: 0,
            target: Arc::new(FileTarget {
                job: JobKey(0),
                file: 0,
                part_path: PathBuf::new(),
                expected_size: None,
            }),
            removed: false,
            server_cursor: Vec::new(),
            retry: Vec::new(),
            finalize_attempts: 0,
        }
    }
}
