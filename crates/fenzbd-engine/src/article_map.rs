//! The per-article state map behind the dashboard's article view.
//!
//! Built on demand from the job's in-memory state in a single pass (O(articles)); nothing is
//! cached or persisted. State codes (one byte per article, in download order):
//!
//! | code | meaning |
//! |------|---------|
//! | 0 | waiting |
//! | 1 | in flight |
//! | 2 | missing on every server |
//! | 3 | done, server unknown (e.g. settled before a restart) |
//! | 4 + idx | delivered by the server with [`ServerIdx`] `idx` |
//!
//! Postponed par2 volumes and removed files are not part of the map (they are not being
//! downloaded); the recovery blocks they hold are reported in [`RepairOutlook`] instead.
//! Files that completed before a restart have no article records left and are absent too.

use std::collections::HashMap;

use fenzbd_core::ServerIdx;

use crate::dispatch::ServerState;
use crate::model::{ArtState, FilePhase, Job};

/// Highest server index representable in a state code (`4 + idx` must fit a byte).
const MAX_SERVER_IDX: u16 = 251;
/// Recovery blocks assumed to be needed per missing article.
pub(crate) const BLOCKS_PER_MISSING_ARTICLE: u64 = 3;

/// Kind of archive detected from a job's file names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveType {
    /// `.rar`, `.r00`, `.part01.rar`, ...
    Rar,
    /// `.7z`, `.7z.001`, ...
    SevenZip,
    /// `.zip`, `.z01`, ...
    Zip,
}

/// A server as listed in an [`ArticleMapData`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapServer {
    /// Index used in the state codes (`4 + idx`).
    pub idx: ServerIdx,
    /// Config section name.
    pub name: String,
    /// Display name.
    pub display_name: String,
}

/// Article counts of a job.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArticleCounts {
    /// Waiting (state 0).
    pub waiting: u64,
    /// In flight (state 1).
    pub in_flight: u64,
    /// Missing everywhere (state 2).
    pub missing: u64,
    /// Done, including those of unknown origin (states 3 and 4+).
    pub done: u64,
    /// Done per server, in [`ArticleMapData::servers`] order.
    pub by_server: Vec<u64>,
}

/// What repairing the job would take.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepairOutlook {
    /// Missing articles in non-par2 files.
    pub missing_articles: u64,
    /// Estimated recovery blocks needed (3 per missing article).
    pub blocks_needed: u64,
    /// Recovery blocks in postponed par2 volumes.
    pub blocks_available: u64,
    /// Number of postponed par2 volumes.
    pub volumes_postponed: u64,
}

/// The article map of one job (see the module docs for the codes).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ArticleMapData {
    /// Job name.
    pub name: String,
    /// Job category.
    pub category: String,
    /// The job's post-processing script.
    pub script: Option<String>,
    /// One state code per article, in download order.
    pub states: Vec<u8>,
    /// Servers of the current table.
    pub servers: Vec<MapServer>,
    /// Counts.
    pub counts: ArticleCounts,
    /// Repair outlook.
    pub repair: RepairOutlook,
    /// Archive type detected from file names.
    pub archive: Option<ArchiveType>,
    /// Number of volumes of that archive.
    pub archive_volumes: u64,
}

/// Whether the extension of `lower` is `prefix` followed by at least `min_digits` digits.
fn numbered_ext(lower: &str, prefix: &str, min_digits: usize) -> bool {
    lower.rsplit_once('.').is_some_and(|(_, ext)| {
        ext.strip_prefix(prefix)
            .is_some_and(|d| d.len() >= min_digits && d.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Archive kind of one file name.
fn archive_of(name: &str) -> Option<ArchiveType> {
    let n = name.to_ascii_lowercase();
    if n.ends_with(".rar") || numbered_ext(&n, "r", 2) {
        Some(ArchiveType::Rar)
    } else if n.ends_with(".7z")
        || (numbered_ext(&n, "", 3) && n.rsplit_once('.').is_some_and(|(s, _)| s.ends_with(".7z")))
    {
        Some(ArchiveType::SevenZip)
    } else if n.ends_with(".zip") || numbered_ext(&n, "z", 2) {
        Some(ArchiveType::Zip)
    } else {
        None
    }
}

/// Detects the archive type and volume count from the names of `job`'s files.
fn detect_archive(job: &Job) -> (Option<ArchiveType>, u64) {
    let mut counts = [0u64; 3];
    for f in job.files.iter().filter(|f| !f.removed && !f.is_par2()) {
        match archive_of(f.display_name()) {
            Some(ArchiveType::Rar) => counts[0] += 1,
            Some(ArchiveType::SevenZip) => counts[1] += 1,
            Some(ArchiveType::Zip) => counts[2] += 1,
            None => {}
        }
    }
    let kinds = [ArchiveType::Rar, ArchiveType::SevenZip, ArchiveType::Zip];
    let mut best: Option<(ArchiveType, u64)> = None;
    for (kind, n) in kinds.into_iter().zip(counts) {
        if n > best.map_or(0, |b| b.1) {
            best = Some((kind, n));
        }
    }
    match best {
        Some((k, n)) => (Some(k), n),
        None => (None, 0),
    }
}

/// Translation table for `Article::delivered_by` bytes when the server table changes from
/// `old` to `new`: entry `b` is the new byte for old byte `b`, matched by server name; servers
/// that are gone (or whose new index does not fit a byte) become 0 (unknown).
pub(crate) fn delivered_remap(
    old: &[ServerState],
    new: &[fenzbd_core::work::ServerSpec],
) -> Vec<u8> {
    let mut table = vec![0u8];
    for o in old {
        let byte = usize::from(o.spec.idx.0) + 1;
        if table.len() <= byte {
            table.resize(byte + 1, 0);
        }
        table[byte] = new
            .iter()
            .find(|n| n.name == o.spec.name)
            .and_then(|n| u8::try_from(n.idx.0.checked_add(1)?).ok())
            .unwrap_or(0);
    }
    table
}

/// Builds the map of `job` against the current server table.
pub(crate) fn build(job: &Job, servers: &[ServerState]) -> ArticleMapData {
    let mut seen = vec![false; job.files.len()];
    let mut order: Vec<usize> = Vec::with_capacity(job.files.len());
    for i in job.order.iter().map(|i| *i as usize) {
        if i < seen.len() && !seen[i] {
            seen[i] = true;
            order.push(i);
        }
    }
    for (i, f) in job.files.iter().enumerate() {
        if !seen[i] && !f.postponed {
            order.push(i);
        }
    }

    let by_idx: HashMap<u16, usize> = servers
        .iter()
        .enumerate()
        .map(|(pos, s)| (s.spec.idx.0, pos))
        .collect();
    let mut counts = ArticleCounts {
        by_server: vec![0; servers.len()],
        ..ArticleCounts::default()
    };
    let total: usize = order
        .iter()
        .filter_map(|i| job.files.get(*i))
        .map(|f| f.articles.len())
        .sum();
    let mut states = Vec::with_capacity(total);
    let mut missing_non_par2 = 0u64;
    for fi in order {
        let Some(f) = job.files.get(fi) else { continue };
        if f.removed {
            continue;
        }
        for a in &f.articles {
            let code = match a.state {
                ArtState::Pending => {
                    counts.waiting += 1;
                    0
                }
                ArtState::InFlight(_) => {
                    counts.in_flight += 1;
                    1
                }
                ArtState::Failed => {
                    counts.missing += 1;
                    if !f.is_par2() {
                        missing_non_par2 += 1;
                    }
                    2
                }
                ArtState::Done => {
                    counts.done += 1;
                    match a.delivered_by().filter(|s| s.0 <= MAX_SERVER_IDX) {
                        Some(s) => {
                            if let Some(pos) = by_idx.get(&s.0) {
                                counts.by_server[*pos] += 1;
                            }
                            // `s.0 <= MAX_SERVER_IDX` (251), so `4 + s.0` fits a byte.
                            u8::try_from(4 + s.0).unwrap_or(3)
                        }
                        None => 3,
                    }
                }
            };
            states.push(code);
        }
    }

    let mut repair = RepairOutlook {
        missing_articles: missing_non_par2,
        blocks_needed: missing_non_par2 * BLOCKS_PER_MISSING_ARTICLE,
        ..RepairOutlook::default()
    };
    for f in &job.files {
        if f.postponed
            && !f.removed
            && f.phase != FilePhase::Complete
            && let Some(blocks) = f.par2.as_ref().and_then(|p| p.blocks)
        {
            repair.volumes_postponed += 1;
            repair.blocks_available += u64::from(blocks);
        }
    }
    let (archive, archive_volumes) = detect_archive(job);
    ArticleMapData {
        name: job.name.clone(),
        category: job.category.clone(),
        script: job.script.clone(),
        states,
        servers: servers
            .iter()
            .map(|s| MapServer {
                idx: s.spec.idx,
                name: s.spec.name.clone(),
                display_name: s.spec.display_name.clone(),
            })
            .collect(),
        counts,
        repair,
        archive,
        archive_volumes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::ServerTable;
    use crate::model::Par2Name;
    use crate::testutil::{job_with_files, spec};

    #[test]
    fn archive_names() {
        for (n, k) in [
            ("a.rar", Some(ArchiveType::Rar)),
            ("a.part01.rar", Some(ArchiveType::Rar)),
            ("a.R00", Some(ArchiveType::Rar)),
            ("a.r100", Some(ArchiveType::Rar)),
            ("a.7z", Some(ArchiveType::SevenZip)),
            ("a.7z.001", Some(ArchiveType::SevenZip)),
            ("a.zip", Some(ArchiveType::Zip)),
            ("a.z01", Some(ArchiveType::Zip)),
            ("a.mkv", None),
            ("a.001", None),
            ("a.r", None),
        ] {
            assert_eq!(archive_of(n), k, "{n}");
        }
    }

    #[test]
    fn codes_counts_and_repair() {
        let mut job = job_with_files(&[4, 2]);
        let table = ServerTable::new(vec![spec(0, 0), spec(1, 0)]);
        {
            let arts = &mut job.files[0].articles;
            arts[0].state = ArtState::Done;
            arts[0].set_delivered_by(Some(ServerIdx(0)));
            arts[1].state = ArtState::Done;
            arts[1].set_delivered_by(Some(ServerIdx(1)));
            arts[2].state = ArtState::Failed;
            arts[3].state = ArtState::InFlight(ServerIdx(0));
        }
        job.files[1].articles[0].state = ArtState::Done; // unknown server
        let m = build(&job, table.servers());
        assert_eq!(m.states, vec![4, 5, 2, 1, 3, 0]);
        assert_eq!(
            m.counts,
            ArticleCounts {
                waiting: 1,
                in_flight: 1,
                missing: 1,
                done: 3,
                by_server: vec![1, 1],
            }
        );
        assert_eq!(m.servers.len(), 2);
        assert_eq!(m.repair.missing_articles, 1);
        assert_eq!(m.repair.blocks_needed, 3);
    }

    #[test]
    fn postponed_par2_is_outlook_not_map() {
        let mut job = job_with_files(&[2, 3, 1]);
        job.files[0].subject_name = "x.part1.rar".into();
        job.files[1].subject_name = "x.part2.rar".into();
        job.files[2].subject_name = "x.vol00+10.par2".into();
        job.files[2].par2 = Par2Name::from_filename("x.vol00+10.par2");
        job.files[2].postponed = true;
        job.order = vec![0, 1];
        // A postponed par2 index (no `.volNN`) holds no recovery blocks and is no volume.
        let mut idx = job.files[1].clone();
        idx.subject_name = "x.par2".into();
        idx.par2 = Par2Name::from_filename("x.par2");
        idx.postponed = true;
        job.files.push(idx);
        let m = build(&job, &[]);
        assert_eq!(m.states.len(), 5);
        assert_eq!(m.repair.volumes_postponed, 1);
        assert_eq!(m.repair.blocks_available, 10);
        assert_eq!((m.archive, m.archive_volumes), (Some(ArchiveType::Rar), 2));
    }

    #[test]
    fn download_order_follows_job_order() {
        let mut job = job_with_files(&[1, 2]);
        job.order = vec![1, 0];
        job.files[1].articles[0].state = ArtState::Failed;
        let m = build(&job, &[]);
        assert_eq!(m.states, vec![2, 0, 0]);
    }

    #[test]
    fn reconfigure_remaps_by_name_and_drops_removed() {
        let old = ServerTable::new(vec![spec(0, 0), spec(1, 0), spec(2, 0)]);
        // server0 removed, server1 moves to index 0, server2 to 1, a new server3 at 2.
        let mut s1 = spec(0, 0);
        s1.name = "server1".into();
        let mut s2 = spec(1, 0);
        s2.name = "server2".into();
        let mut s3 = spec(2, 0);
        s3.name = "server3".into();
        let new = [s1, s2, s3];
        let remap = delivered_remap(old.servers(), &new);
        let mut job = job_with_files(&[3]);
        for (i, by) in [0u16, 1, 2].into_iter().enumerate() {
            let a = &mut job.files[0].articles[i];
            a.state = ArtState::Done;
            a.set_delivered_by(Some(ServerIdx(by)));
            a.delivered_by = remap[usize::from(a.delivered_by)];
        }
        let table = ServerTable::new(new.to_vec());
        let m = build(&job, table.servers());
        // removed server0 -> unknown (3); server1 -> idx 0 (4); server2 -> idx 1 (5).
        assert_eq!(m.states, vec![3, 4, 5]);
        assert_eq!(m.counts.by_server, vec![1, 1, 0]);
    }

    #[test]
    fn server_index_beyond_byte_is_unknown() {
        let mut job = job_with_files(&[1]);
        job.files[0].articles[0].state = ArtState::Done;
        job.files[0].articles[0].set_delivered_by(Some(ServerIdx(300)));
        assert_eq!(build(&job, &[]).states, vec![3]);
    }
}
