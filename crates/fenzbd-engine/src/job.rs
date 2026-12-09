//! Job bookkeeping rules: applying article outcomes, hopeless detection, par2 handling.
//!
//! Everything here is synchronous and side-effect free apart from mutating the [`Job`]; the
//! actor turns the returned [`Applied`] into store writes, file finalisation and wakeups.

use std::collections::BTreeMap;

use fenzbd_core::work::{ArticleOutcome, ArticleResult};
use fenzbd_core::{ServerIdx, ServerSet};
use fenzbd_nzb::FsRules;

use crate::dispatch::ServerTable;
use crate::model::{ArtState, FilePhase, Job, Written};
use crate::naming::{NameSources, decide_name, unique_name};
use crate::par2::Par2Info;

/// sabnzbd `MAX_BAD_ARTICLES`.
pub(crate) const MAX_BAD_ARTICLES: u32 = 5;
/// Failure message of hopeless jobs.
pub(crate) const HOPELESS_MSG: &str =
    "Aborted, cannot be completed - https://sabnzbd.org/not-complete";

/// Final state of a settled article, for persistence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Settled {
    Done,
    Failed,
}

/// What applying one outcome changed.
#[derive(Debug, Default)]
pub(crate) struct Applied {
    /// The outcome did not match an in-flight article (job/file gone, duplicate report).
    pub stale: bool,
    /// `(file, number, state)` when the article settled.
    pub settled: Option<(usize, u32, Settled)>,
    /// `(file, number, tried)` when the try-set grew but the article stays pending.
    pub tried: Option<(usize, u32, ServerSet)>,
    /// File whose last article just settled.
    pub file_done: Option<usize>,
    /// File whose first-article facts were learned.
    pub first_info: Option<usize>,
    /// All first articles are settled now.
    pub first_phase_complete: bool,
    /// The article settled as failed.
    pub failed: bool,
    /// The server answered "not available" (article-failed statistic).
    pub server_failed: bool,
    /// The article went back to the pool (work may be available).
    pub requeued: bool,
    /// Writing failed: `(reason, disk_full)`.
    pub write_error: Option<(String, bool)>,
}

/// Applies one downloader outcome to `job`.
pub(crate) fn apply_outcome(
    job: &mut Job,
    o: &ArticleOutcome,
    table: &ServerTable,
    max_art_tries: u8,
) -> Applied {
    let mut ap = Applied::default();
    let fi = o.key.file as usize;
    let ai = o.key.index as usize;
    let in_flight_here = job
        .files
        .get(fi)
        .and_then(|f| f.articles.get(ai))
        .is_some_and(|a| matches!(a.state, ArtState::InFlight(_)));
    if !in_flight_here {
        ap.stale = true;
        return ap;
    }
    {
        let f = &mut job.files[fi];
        f.in_flight = f.in_flight.saturating_sub(1);
        job.in_flight = job.in_flight.saturating_sub(1);
        f.articles[ai].state = ArtState::Pending;
    }
    let server = o.server;
    match &o.result {
        ArticleResult::Written {
            offset,
            len,
            crc_ok,
            crc32,
            first,
        } => {
            let first_article = ai == 0 && !job.files[fi].first_settled;
            if let Some(info) = first.as_deref()
                && first_article
            {
                let f = &mut job.files[fi];
                f.encoded_name = info.encoded_name.clone().filter(|n| !n.is_empty());
                f.yenc_size = info.file_size.or(f.yenc_size);
                f.md5_16k = info.md5_16k.or(f.md5_16k);
                ap.first_info = Some(fi);
            }
            job.files[fi].articles[ai].written = Some(Written {
                offset: *offset,
                len: *len,
                crc32: *crc32,
                crc_ok: *crc_ok,
            });
            if *crc_ok {
                settle(job, fi, ai, Settled::Done, &mut ap);
                job.files[fi].articles[ai].set_delivered_by(Some(server));
            } else {
                // Bad data: try another server first; keep it for par2 if none is left.
                ap.server_failed = true;
                fail_on_server(job, fi, ai, server, table, FailKind::Malformed, &mut ap);
            }
        }
        ArticleResult::Exists => {
            settle(job, fi, ai, Settled::Done, &mut ap);
            job.files[fi].articles[ai].set_delivered_by(Some(server));
        }
        ArticleResult::NotFound => {
            ap.server_failed = true;
            fail_on_server(job, fi, ai, server, table, FailKind::Missing, &mut ap);
        }
        ArticleResult::Undecodable => {
            ap.server_failed = true;
            fail_on_server(job, fi, ai, server, table, FailKind::Malformed, &mut ap);
        }
        ArticleResult::ConnectionFailed => {
            let a = &mut job.files[fi].articles[ai];
            a.conn_failures = a.conn_failures.saturating_add(1);
            if !table.is_required(server) && a.conn_failures > max_art_tries {
                a.conn_failures = 0;
                fail_on_server(job, fi, ai, server, table, FailKind::Missing, &mut ap);
            } else {
                requeue(job, fi, ai, &mut ap);
            }
        }
        ArticleResult::WriteFailed { reason, disk_full } => {
            ap.write_error = Some((reason.clone(), *disk_full));
            requeue(job, fi, ai, &mut ap);
        }
        // Cancelled, and anything a future downloader may add: back to the pool untouched.
        _ => requeue(job, fi, ai, &mut ap),
    }
    ap
}

#[derive(Clone, Copy)]
enum FailKind {
    Missing,
    Malformed,
}

fn requeue(job: &mut Job, fi: usize, ai: usize, ap: &mut Applied) {
    job.invalidate(Some((fi, ai)), None);
    ap.requeued = true;
}

fn fail_on_server(
    job: &mut Job,
    fi: usize,
    ai: usize,
    server: ServerIdx,
    table: &ServerTable,
    kind: FailKind,
    ap: &mut Applied,
) {
    let excluded = job.retention_excluded.clone();
    let f = &mut job.files[fi];
    let a = &mut f.articles[ai];
    let first_try = a.tried.is_empty();
    a.tried.insert(server);
    a.conn_failures = 0;
    if first_try {
        f.retry.push(ai as u32);
    }
    let a = &job.files[fi].articles[ai];
    if table.has_untried(&a.tried, &excluded) {
        ap.tried = Some((fi, a.number, a.tried.clone()));
        job.invalidate(Some((fi, ai)), Some(server));
        ap.requeued = true;
    } else {
        match kind {
            FailKind::Missing => job.missing_articles += 1,
            FailKind::Malformed => job.malformed_articles += 1,
        }
        job.bad_articles += 1;
        settle(job, fi, ai, Settled::Failed, ap);
    }
}

/// Fails a pending article that no server can fetch any more (counted as missing), through
/// the same bookkeeping as a downloader outcome.
pub(crate) fn fail_stalled_article(job: &mut Job, fi: usize, ai: usize) -> Applied {
    let mut ap = Applied::default();
    let pending = job
        .files
        .get(fi)
        .and_then(|f| f.articles.get(ai))
        .is_some_and(|a| a.state == ArtState::Pending);
    if !pending {
        ap.stale = true;
        return ap;
    }
    job.missing_articles += 1;
    job.bad_articles += 1;
    settle(job, fi, ai, Settled::Failed, &mut ap);
    ap
}

fn settle(job: &mut Job, fi: usize, ai: usize, how: Settled, ap: &mut Applied) {
    let f = &mut job.files[fi];
    let a = &mut f.articles[ai];
    a.state = match how {
        Settled::Done => ArtState::Done,
        Settled::Failed => ArtState::Failed,
    };
    let bytes = u64::from(a.bytes);
    let number = a.number;
    f.unsettled = f.unsettled.saturating_sub(1);
    f.bytes_left = f.bytes_left.saturating_sub(bytes);
    match how {
        Settled::Done => job.bytes_downloaded += bytes,
        Settled::Failed => {
            f.failed_articles += 1;
            f.failed_bytes += bytes;
            if !f.is_par2() {
                job.bytes_missing += bytes;
            }
            ap.failed = true;
        }
    }
    if ai == 0 && !f.first_settled {
        f.first_settled = true;
        job.first_pending = job.first_pending.saturating_sub(1);
        ap.first_phase_complete = job.first_pending == 0;
    }
    if f.unsettled == 0 && f.phase == FilePhase::Downloading {
        ap.file_done = Some(fi);
    }
    ap.settled = Some((fi, number, how));
}

/// sabnzbd `check_first_article_availability`: with ≥ 10 files, ≥ 80 % bad first articles.
pub(crate) fn fast_fail_hopeless(job: &Job) -> bool {
    !job.reuse
        && job.bad_articles > 0
        && job.first_count >= 10
        && f64::from(job.bad_articles) / f64::from(job.first_count) >= 0.8
}

/// sabnzbd `check_availability_ratio` (inverted: `true` = hopeless).
pub(crate) fn availability_hopeless(job: &Job, req_completion_rate: f64) -> bool {
    if job.reuse || job.bad_articles <= MAX_BAD_ARTICLES {
        return false;
    }
    if job.bytes <= job.bytes_par2 {
        return false;
    }
    let ratio = 100.0 * (job.bytes - job.bytes_missing.min(job.bytes)) as f64
        / (job.bytes - job.bytes_par2) as f64;
    ratio < req_completion_rate
}

/// par2 blocks lost in file `fi`: per run of consecutive failed articles,
/// `ceil(run_bytes / slice) + 1`, capped at the file's block count (sabnzbd `lost_blocks`).
pub(crate) fn lost_blocks(job: &Job, fi: usize, slice: u64) -> u32 {
    let f = &job.files[fi];
    if slice == 0 || f.failed_articles == 0 {
        return 0;
    }
    let mut total = 0u64;
    let mut run = 0u64;
    let mut prev: Option<u32> = None;
    for a in &f.articles {
        let contiguous = prev.is_some_and(|p| a.number == p + 1);
        if a.state == ArtState::Failed {
            if !contiguous && run > 0 {
                total += run.div_ceil(slice) + 1;
                run = 0;
            }
            run += u64::from(a.bytes);
        } else if run > 0 {
            total += run.div_ceil(slice) + 1;
            run = 0;
        }
        prev = Some(a.number);
    }
    if run > 0 {
        total += run.div_ceil(slice) + 1;
    }
    let size = job
        .par2
        .files
        .get(&f.display_name().to_lowercase())
        .map_or(f.bytes, |(_, s)| *s);
    let cap = size.div_ceil(slice).max(1);
    u32::try_from(total.min(cap)).unwrap_or(u32::MAX)
}

/// Per par2 set (lower-cased name): `(index file present, [(file, blocks, postponed, complete)])`.
/// `(file, blocks, postponed, complete)` of one par2 volume.
pub(crate) type VolInfo = (usize, u32, bool, bool);
/// Set name → (index file present, volumes).
pub(crate) type SetMap = BTreeMap<String, (bool, Vec<VolInfo>)>;

pub(crate) fn par2_sets(job: &Job) -> SetMap {
    let mut sets: SetMap = BTreeMap::new();
    for (fi, f) in job.files.iter().enumerate() {
        if f.removed {
            continue;
        }
        let Some(p) = &f.par2 else { continue };
        let e = sets.entry(p.set.clone()).or_default();
        match p.blocks {
            None => e.0 = true,
            Some(b) => {
                e.1.push((fi, b, f.postponed, f.phase == FilePhase::Complete));
            }
        }
    }
    sets
}

/// Damaged non-par2 files mapped to a set: `(set → destroyed blocks, unmapped damage)`.
fn damage_by_set(job: &Job, slice: Option<u64>) -> (BTreeMap<String, u32>, bool) {
    let sets = par2_sets(job);
    let only_set = (sets.len() == 1)
        .then(|| sets.keys().next().cloned())
        .flatten();
    let mut out: BTreeMap<String, u32> = BTreeMap::new();
    let mut unmapped = false;
    for (fi, f) in job.files.iter().enumerate() {
        if f.removed || f.is_par2() || f.failed_articles == 0 {
            continue;
        }
        let set = job
            .par2
            .files
            .get(&f.display_name().to_lowercase())
            .map(|(s, _)| s.clone())
            .or_else(|| only_set.clone());
        match (set, slice) {
            (Some(s), Some(slice)) => *out.entry(s).or_default() += lost_blocks(job, fi, slice),
            _ => unmapped = true,
        }
    }
    (out, unmapped)
}

/// sabnzbd `blocks_beyond_recovery`: some set lost more blocks than all its volumes hold.
pub(crate) fn blocks_beyond_recovery(job: &Job) -> bool {
    if job.reuse {
        return false;
    }
    let Some(slice) = job.par2.slice_size else {
        return false;
    };
    let sets = par2_sets(job);
    let (damage, _) = damage_by_set(job, Some(slice));
    damage.iter().any(|(set, destroyed)| {
        let total: u32 = sets
            .get(set)
            .map_or(0, |(_, vols)| vols.iter().map(|v| v.1).sum());
        *destroyed > total
    })
}

/// sabnzbd `prospective_add`: promotes postponed volumes (smallest first) until each damaged
/// set has as many blocks queued as it needs. Returns the promoted files.
pub(crate) fn prospective_add(job: &mut Job) -> Vec<usize> {
    let (damage, unmapped) = damage_by_set(job, job.par2.slice_size);
    let sets = par2_sets(job);
    let mut promoted = Vec::new();
    for (set, (_, vols)) in &sets {
        let mut needed = damage.get(set).copied().unwrap_or(0);
        if unmapped || job.par2.slice_size.is_none() {
            needed = needed.max(job.bad_articles);
        }
        if needed == 0 {
            continue;
        }
        let mut have: u32 = vols.iter().filter(|v| !v.2).map(|v| v.1).sum();
        let mut candidates: Vec<&(usize, u32, bool, bool)> = vols.iter().filter(|v| v.2).collect();
        candidates.sort_by_key(|v| v.1);
        for v in candidates {
            if have >= needed {
                break;
            }
            promote_file(job, v.0);
            have += v.1;
            promoted.push(v.0);
        }
    }
    promoted
}

/// Promotes postponed volumes of `set` (or of the only/most similar set) until at least
/// `blocks` were added; returns the blocks added, 0 if not enough are available
/// (sabnzbd `get_extra_blocks`).
pub(crate) fn promote_blocks(job: &mut Job, set: &str, blocks: u32) -> u32 {
    let sets = par2_sets(job);
    let want = set.to_lowercase();
    let chosen = sets
        .keys()
        .find(|k| **k == want)
        .or_else(|| (sets.len() == 1).then(|| sets.keys().next()).flatten())
        .or_else(|| {
            sets.keys()
                .find(|k| k.contains(want.as_str()) || want.contains(k.as_str()))
        })
        .cloned();
    let Some(chosen) = chosen else { return 0 };
    let mut candidates: Vec<(usize, u32)> = sets[&chosen]
        .1
        .iter()
        .filter(|v| v.2)
        .map(|v| (v.0, v.1))
        .collect();
    candidates.sort_by_key(|v| v.1);
    let available: u32 = candidates.iter().map(|v| v.1).sum();
    if available < blocks {
        return 0;
    }
    let mut added = 0;
    for (fi, b) in candidates {
        if added >= blocks {
            break;
        }
        promote_file(job, fi);
        added += b;
    }
    added
}

/// sabnzbd `promote_par2`: a par2 file of `set` was broken; queue its smallest postponed
/// volume. Returns the promoted file.
pub(crate) fn promote_next_volume(job: &mut Job, set: &str) -> Option<usize> {
    let sets = par2_sets(job);
    let fi = sets
        .get(set)?
        .1
        .iter()
        .filter(|v| v.2)
        .min_by_key(|v| v.1)?
        .0;
    promote_file(job, fi);
    Some(fi)
}

/// Moves a postponed file to the front of the download order.
pub(crate) fn promote_file(job: &mut Job, fi: usize) {
    if let Some(f) = job.files.get_mut(fi)
        && f.postponed
    {
        f.postponed = false;
        if !job.order.contains(&(fi as u32)) {
            job.order.insert(0, fi as u32);
        }
        job.invalidate_all();
    }
}

/// Applies the metadata of a parsed par2 file of set `set`.
pub(crate) fn apply_par2_info(job: &mut Job, set: &str, info: &Par2Info) {
    if info.slice_size.is_some() {
        job.par2.slice_size = info.slice_size;
    }
    for d in &info.files {
        job.par2
            .files
            .insert(d.name.to_lowercase(), (set.to_owned(), d.size));
    }
    for h in &info.ambiguous {
        job.par2.dup_hashes.insert(*h);
        job.par2.md5_names.remove(h);
    }
    for (h, name) in &info.hash16k {
        if job.par2.dup_hashes.contains(h) {
            continue;
        }
        match job.par2.md5_names.get(h) {
            Some(existing) if existing != name => {
                job.par2.md5_names.remove(h);
                job.par2.dup_hashes.insert(*h);
            }
            _ => {
                job.par2.md5_names.insert(*h, name.clone());
            }
        }
    }
    if !info.files.is_empty() {
        job.par2.parsed_sets.insert(set.to_owned());
    }
}

/// Picks and reserves the final name of file `fi` (par2 > yEnc > subject, de-collided
/// against names already used in the job).
pub(crate) fn reserve_final_name(job: &mut Job, fi: usize, rules: &FsRules) -> String {
    let f = &job.files[fi];
    let par2_name = f
        .md5_16k
        .and_then(|h| job.par2.md5_names.get(&h))
        .map(String::as_str);
    let name = decide_name(
        NameSources {
            subject_name: &f.subject_name,
            par2_name,
            encoded_name: f.encoded_name.as_deref(),
        },
        rules,
    );
    let name = unique_name(&name, &job.used_names, |_| false);
    job.used_names.insert(name.clone());
    name
}

/// Resets a pre-checked job for the real download (sabnzbd `send_back`).
pub(crate) fn reset_after_precheck(job: &mut Job) {
    job.precheck = false;
    job.bytes_downloaded = 0;
    job.bytes_missing = 0;
    job.bad_articles = 0;
    job.missing_articles = 0;
    job.malformed_articles = 0;
    job.first_pending = 0;
    job.used_names.clear();
    job.renames.clear();
    for f in &mut job.files {
        f.final_name = None;
        f.crc32 = None;
        f.final_size = 0;
        f.finalize_attempts = 0;
        if f.removed {
            continue;
        }
        for a in &mut f.articles {
            a.state = ArtState::Pending;
            a.tried.clear();
            a.conn_failures = 0;
            a.written = None;
        }
        f.bytes_left = f.articles.iter().map(|a| u64::from(a.bytes)).sum();
        f.phase = FilePhase::Downloading;
        f.recount();
        f.first_settled = false;
        job.first_pending += 1;
    }
    job.invalidate_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Par2Name;
    use crate::testutil::{job_with_files, spec};
    use fenzbd_core::ArticleKey;
    use fenzbd_core::work::FirstArticleInfo;

    fn table(prios: &[u8]) -> ServerTable {
        ServerTable::new(
            prios
                .iter()
                .enumerate()
                .map(|(i, p)| spec(i as u16, *p))
                .collect(),
        )
    }

    fn dispatch_all(job: &mut Job, server: u16, t: &ServerTable) -> Vec<ArticleKey> {
        let mut out = Vec::new();
        crate::dispatch::collect(job, ServerIdx(server), t, usize::MAX, &mut out);
        out.into_iter().map(|r| r.key).collect()
    }

    fn outcome(key: ArticleKey, server: u16, result: ArticleResult) -> ArticleOutcome {
        ArticleOutcome {
            key,
            server: ServerIdx(server),
            result,
            wire_bytes: 0,
        }
    }

    fn written(offset: u64) -> ArticleResult {
        ArticleResult::Written {
            offset,
            len: 10,
            crc_ok: true,
            crc32: 0,
            first: None,
        }
    }

    #[test]
    fn success_settles_and_completes_file() {
        let t = table(&[0]);
        let mut job = job_with_files(&[2]);
        let keys = dispatch_all(&mut job, 0, &t);
        let mut first = written(0);
        if let ArticleResult::Written { first: f, .. } = &mut first {
            *f = Some(Box::new(FirstArticleInfo {
                encoded_name: Some("Real.Name.bin".into()),
                file_size: Some(20),
                md5_16k: Some([9; 16]),
            }));
        }
        let ap = apply_outcome(&mut job, &outcome(keys[0], 0, first), &t, 3);
        assert_eq!(ap.first_info, Some(0));
        assert!(ap.first_phase_complete);
        assert_eq!(ap.settled, Some((0, 1, Settled::Done)));
        assert_eq!(job.files[0].encoded_name.as_deref(), Some("Real.Name.bin"));
        let ap = apply_outcome(&mut job, &outcome(keys[1], 0, written(10)), &t, 3);
        assert_eq!(ap.file_done, Some(0));
        assert_eq!(job.bytes_downloaded, 2000);
        assert_eq!(job.remaining(), 0);
        // A duplicate report is stale.
        assert!(apply_outcome(&mut job, &outcome(keys[1], 0, written(10)), &t, 3).stale);
    }

    #[test]
    fn not_found_moves_to_backup_then_missing() {
        let t = table(&[0, 1]);
        let mut job = job_with_files(&[1]);
        let k = dispatch_all(&mut job, 0, &t)[0];
        let ap = apply_outcome(&mut job, &outcome(k, 0, ArticleResult::NotFound), &t, 3);
        assert!(ap.requeued && ap.server_failed && ap.settled.is_none());
        assert!(dispatch_all(&mut job, 0, &t).is_empty());
        let k = dispatch_all(&mut job, 1, &t)[0];
        let ap = apply_outcome(&mut job, &outcome(k, 1, ArticleResult::NotFound), &t, 3);
        assert_eq!(ap.settled, Some((0, 1, Settled::Failed)));
        assert_eq!(ap.file_done, Some(0));
        assert_eq!(
            (job.bad_articles, job.missing_articles, job.bytes_missing),
            (1, 1, 1000)
        );
    }

    #[test]
    fn connection_failures_are_bounded() {
        let t = table(&[0, 1]);
        let mut job = job_with_files(&[1]);
        for _ in 0..3 {
            let k = dispatch_all(&mut job, 0, &t)[0];
            let ap = apply_outcome(
                &mut job,
                &outcome(k, 0, ArticleResult::ConnectionFailed),
                &t,
                3,
            );
            assert!(ap.requeued && ap.tried.is_none());
        }
        let k = dispatch_all(&mut job, 0, &t)[0];
        let ap = apply_outcome(
            &mut job,
            &outcome(k, 0, ArticleResult::ConnectionFailed),
            &t,
            3,
        );
        assert!(ap.tried.is_some());
        assert_eq!(dispatch_all(&mut job, 1, &t).len(), 1);
    }

    #[test]
    fn cancelled_and_write_failed_requeue() {
        let t = table(&[0]);
        let mut job = job_with_files(&[1]);
        let k = dispatch_all(&mut job, 0, &t)[0];
        let ap = apply_outcome(&mut job, &outcome(k, 0, ArticleResult::Cancelled), &t, 3);
        assert!(ap.requeued);
        let k = dispatch_all(&mut job, 0, &t)[0];
        let ap = apply_outcome(
            &mut job,
            &outcome(
                k,
                0,
                ArticleResult::WriteFailed {
                    reason: "full".into(),
                    disk_full: true,
                },
            ),
            &t,
            3,
        );
        assert_eq!(ap.write_error, Some(("full".into(), true)));
        assert_eq!(dispatch_all(&mut job, 0, &t).len(), 1);
    }

    #[test]
    fn bad_crc_retries_elsewhere_then_keeps_data() {
        let t = table(&[0, 1]);
        let mut job = job_with_files(&[1]);
        let bad = ArticleResult::Written {
            offset: 0,
            len: 10,
            crc_ok: false,
            crc32: 1,
            first: None,
        };
        let k = dispatch_all(&mut job, 0, &t)[0];
        assert!(apply_outcome(&mut job, &outcome(k, 0, bad.clone()), &t, 3).requeued);
        let k = dispatch_all(&mut job, 1, &t)[0];
        let ap = apply_outcome(&mut job, &outcome(k, 1, bad), &t, 3);
        assert_eq!(ap.settled, Some((0, 1, Settled::Failed)));
        assert_eq!(job.malformed_articles, 1);
    }

    #[test]
    fn hopeless_rules() {
        let mut job = job_with_files(&[10, 10]);
        job.bad_articles = 5;
        job.bytes_missing = 5000;
        assert!(!availability_hopeless(&job, 100.2));
        job.bad_articles = 6;
        assert!(availability_hopeless(&job, 100.2));
        job.reuse = true;
        assert!(!availability_hopeless(&job, 100.2));
        job.reuse = false;
        // Par2-only bytes: ratio check skipped.
        job.bytes_par2 = job.bytes;
        assert!(!availability_hopeless(&job, 100.2));

        let mut job = job_with_files(&[1; 10]);
        job.bad_articles = 7;
        assert!(!fast_fail_hopeless(&job));
        job.bad_articles = 8;
        assert!(fast_fail_hopeless(&job));
    }

    fn par2_job() -> Job {
        // data.rar (10 articles), set.par2, set.vol00+01, set.vol01+02, set.vol03+04
        let mut job = job_with_files(&[10, 1, 1, 1, 1]);
        let names = [
            "data.rar",
            "set.par2",
            "set.vol00+01.par2",
            "set.vol01+02.par2",
            "set.vol03+04.par2",
        ];
        for (f, n) in job.files.iter_mut().zip(names) {
            f.subject_name = n.into();
            f.par2 = Par2Name::from_filename(n);
            if f.par2.as_ref().is_some_and(|p| p.blocks.is_some()) {
                f.postponed = true;
            }
        }
        job.order = vec![1, 0];
        job.par2.slice_size = Some(1000);
        job
    }

    #[test]
    fn prospective_add_promotes_smallest_first() {
        let mut job = par2_job();
        // Two separate failed runs → 2 * (1 + 1) = 4 blocks needed.
        for i in [2usize, 6] {
            job.files[0].articles[i].state = ArtState::Failed;
            job.files[0].failed_articles += 1;
        }
        assert_eq!(lost_blocks(&job, 0, 1000), 4);
        let promoted = prospective_add(&mut job);
        assert_eq!(promoted, vec![2, 3, 4]);
        assert_eq!(&job.order[..3], &[4, 3, 2]);
        assert!(!blocks_beyond_recovery(&job));
        // Damage beyond 7 recovery blocks.
        for i in 0..10 {
            if i % 2 == 0 {
                job.files[0].articles[i].state = ArtState::Failed;
            }
        }
        job.files[0].failed_articles = 5;
        assert!(blocks_beyond_recovery(&job));
    }

    #[test]
    fn fetch_more_blocks() {
        let mut job = par2_job();
        assert_eq!(promote_blocks(&mut job, "SET", 8), 0);
        assert_eq!(promote_blocks(&mut job, "set", 2), 3);
        assert!(!job.files[2].postponed && !job.files[3].postponed && job.files[4].postponed);
        assert_eq!(promote_next_volume(&mut job, "set"), Some(4));
        assert_eq!(promote_next_volume(&mut job, "set"), None);
    }

    #[test]
    fn par2_naming() {
        let mut job = job_with_files(&[1, 1]);
        job.files[0].md5_16k = Some([1; 16]);
        job.files[1].md5_16k = Some([2; 16]);
        job.files[1].subject_name = "file0.bin".into();
        let info = Par2Info {
            slice_size: Some(100),
            files: vec![],
            hash16k: vec![([1; 16], "movie.mkv".into())],
            ambiguous: vec![],
            recovery_blocks: 0,
        };
        apply_par2_info(&mut job, "set", &info);
        let rules = FsRules::default();
        assert_eq!(reserve_final_name(&mut job, 0, &rules), "movie.mkv");
        // Second file falls back to its subject name, colliding names get `.1`.
        job.files[0].subject_name = "file0.bin".into();
        job.used_names.insert("file0.bin".into());
        assert_eq!(reserve_final_name(&mut job, 1, &rules), "file0.1.bin");
    }

    /// 100k articles; the primary misses every 10th, the backup polls after every primary
    /// batch. Backup polls must only look at retry candidates, not rescan the file.
    #[test]
    fn dispatch_100k_articles_with_backup_is_fast() {
        let t = table(&[0, 1]);
        let mut job = job_with_files(&[100_000]);
        let start = std::time::Instant::now();
        let mut backup_served = 0usize;
        let mut polls = 0usize;
        loop {
            let mut out = Vec::new();
            crate::dispatch::collect(&mut job, ServerIdx(0), &t, 50, &mut out);
            let primary_done = out.is_empty();
            for r in out {
                let res = if r.key.index % 10 == 0 {
                    ArticleResult::NotFound
                } else {
                    written(0)
                };
                apply_outcome(&mut job, &outcome(r.key, 0, res), &t, 3);
            }
            let mut out = Vec::new();
            crate::dispatch::collect(&mut job, ServerIdx(1), &t, 10, &mut out);
            polls += 1;
            let backup_done = out.is_empty();
            for r in out {
                backup_served += 1;
                apply_outcome(&mut job, &outcome(r.key, 1, written(0)), &t, 3);
            }
            if primary_done && backup_done {
                break;
            }
        }
        let elapsed = start.elapsed();
        assert_eq!(backup_served, 10_000);
        assert_eq!(job.files[0].unsettled, 0);
        assert!(polls >= 2000);
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "dispatch too slow: {elapsed:?}"
        );
    }

    #[test]
    fn precheck_reset() {
        let t = table(&[0]);
        let mut job = job_with_files(&[2]);
        job.precheck = true;
        for k in dispatch_all(&mut job, 0, &t) {
            apply_outcome(&mut job, &outcome(k, 0, ArticleResult::Exists), &t, 3);
        }
        assert_eq!(job.remaining(), 0);
        reset_after_precheck(&mut job);
        assert_eq!(job.remaining(), 2000);
        assert!(!job.precheck);
        assert_eq!(dispatch_all(&mut job, 0, &t).len(), 2);
    }
}
