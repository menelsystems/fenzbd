//! Handing out articles to servers.
//!
//! **Eligibility** (docs/design/core.md): an article may go to server `s` iff it is pending,
//! `s` has not tried it, and every *active* server with a strictly better priority (lower
//! number) has tried it. Servers whose retention excludes the job count as having tried every
//! article of it (sabnzbd treats such articles as failed on that server without asking).
//!
//! **Order** within a job: the first article of every file (NZB order) so names and 16 KiB
//! hashes are learned early, then files in download order, articles in part order. Postponed
//! par2 volumes only take part in the first-article phase.
//!
//! **Efficiency**: for 100k+ articles a full scan per request would be too slow, so each
//! file keeps a cursor past its settled prefix, and each job and file keeps a per-server
//! "nothing eligible" set. Whatever can make an article newly eligible clears those sets
//! ([`crate::model::Job::invalidate`]): an article returned to the pool (all servers), an
//! article failing on a server (all other servers), server activity or table changes (all).

use std::collections::HashMap;
use std::sync::Arc;

use fenzbd_core::work::{ArticleRequest, ServerSpec};
use fenzbd_core::{ArticleKey, ServerIdx, ServerSet};

use crate::model::{ArtState, FilePhase, Job};

/// Runtime state of one configured server.
#[derive(Debug, Clone)]
pub(crate) struct ServerState {
    pub spec: ServerSpec,
    pub active: bool,
    pub error: Option<String>,
    pub warning: Option<String>,
    /// Unix time after which an inactive server is assumed usable again.
    pub inactive_until: Option<i64>,
}

/// The server table with precomputed priority relations.
#[derive(Debug, Clone, Default)]
pub(crate) struct ServerTable {
    servers: Vec<ServerState>,
    by_idx: HashMap<ServerIdx, usize>,
    /// Per server position: active servers with a strictly better priority.
    better_active: Vec<ServerSet>,
    active: ServerSet,
}

impl ServerTable {
    /// Builds a table; every server starts active.
    pub(crate) fn new(specs: Vec<ServerSpec>) -> Self {
        let servers = specs
            .into_iter()
            .map(|spec| ServerState {
                spec,
                active: true,
                error: None,
                warning: None,
                inactive_until: None,
            })
            .collect();
        let mut t = Self {
            servers,
            ..Self::default()
        };
        t.rebuild();
        t
    }

    fn rebuild(&mut self) {
        self.by_idx = self
            .servers
            .iter()
            .enumerate()
            .map(|(i, s)| (s.spec.idx, i))
            .collect();
        self.active = self
            .servers
            .iter()
            .filter(|s| s.active)
            .map(|s| s.spec.idx)
            .collect();
        self.better_active = self
            .servers
            .iter()
            .map(|me| {
                self.servers
                    .iter()
                    .filter(|o| o.active && o.spec.priority < me.spec.priority)
                    .map(|o| o.spec.idx)
                    .collect()
            })
            .collect();
    }

    pub(crate) fn servers(&self) -> &[ServerState] {
        &self.servers
    }

    pub(crate) fn get(&self, idx: ServerIdx) -> Option<&ServerState> {
        self.by_idx.get(&idx).map(|i| &self.servers[*i])
    }

    pub(crate) fn get_mut(&mut self, idx: ServerIdx) -> Option<&mut ServerState> {
        self.by_idx.get(&idx).map(|i| &mut self.servers[*i])
    }

    /// Changes a server's activity; returns whether it changed.
    pub(crate) fn set_active(&mut self, idx: ServerIdx, active: bool) -> bool {
        let Some(s) = self.get_mut(idx) else {
            return false;
        };
        if s.active == active {
            return false;
        }
        s.active = active;
        if active {
            s.inactive_until = None;
            s.error = None;
        }
        self.rebuild();
        true
    }

    pub(crate) fn is_active(&self, idx: ServerIdx) -> bool {
        self.active.contains(idx)
    }

    /// Whether `server` may fetch an article with this try-set.
    pub(crate) fn eligible(
        &self,
        server: ServerIdx,
        tried: &ServerSet,
        excluded: &ServerSet,
    ) -> bool {
        let Some(&pos) = self.by_idx.get(&server) else {
            return false;
        };
        if !self.servers[pos].active || tried.contains(server) || excluded.contains(server) {
            return false;
        }
        self.better_active[pos]
            .iter()
            .all(|b| tried.contains(b) || excluded.contains(b))
    }

    /// Whether some server that is active, or will become active again after its penalty,
    /// has not tried the article yet. Only when this is false is an article missing: a
    /// failure while every other server is penalised waits for them instead of failing.
    pub(crate) fn has_untried(&self, tried: &ServerSet, excluded: &ServerSet) -> bool {
        self.servers
            .iter()
            .map(|s| s.spec.idx)
            .any(|s| !tried.contains(s) && !excluded.contains(s))
    }

    /// Servers whose retention is shorter than the job's age.
    pub(crate) fn retention_excluded(&self, avg_stamp: i64, now: i64) -> ServerSet {
        self.servers
            .iter()
            .filter(|s| {
                s.spec.retention.is_some_and(|r| {
                    let secs = i64::try_from(r.as_secs()).unwrap_or(i64::MAX);
                    avg_stamp < now.saturating_sub(secs)
                })
            })
            .map(|s| s.spec.idx)
            .collect()
    }

    /// Whether an active server with a better priority (not excluded by retention) exists:
    /// then only articles some server already tried can be eligible for `idx`.
    pub(crate) fn has_better_active(&self, idx: ServerIdx, excluded: &ServerSet) -> bool {
        self.by_idx
            .get(&idx)
            .is_some_and(|p| self.better_active[*p].iter().any(|b| !excluded.contains(b)))
    }

    /// Whether the server is required (its connection failures are never final).
    pub(crate) fn is_required(&self, idx: ServerIdx) -> bool {
        self.get(idx).is_some_and(|s| s.spec.required)
    }

    /// Display name used in stats and download reports.
    pub(crate) fn name(&self, idx: ServerIdx) -> Option<&str> {
        self.get(idx).map(|s| s.spec.name.as_str())
    }
}

/// Appends up to `max - out.len()` eligible articles of `job` for `server` to `out`.
/// The caller has checked that the job is servable.
pub(crate) fn collect(
    job: &mut Job,
    server: ServerIdx,
    table: &ServerTable,
    max: usize,
    out: &mut Vec<ArticleRequest>,
) {
    if out.len() >= max || job.exhausted.contains(server) {
        return;
    }
    if job.retention_excluded.contains(server) {
        job.exhausted.insert(server);
        return;
    }
    let excluded = job.retention_excluded.clone();
    let stat_only = job.precheck;
    let backup = table.has_better_active(server, &excluded);

    // Phase 1: first articles, NZB order.
    if job.first_pending > 0 {
        for fi in 0..job.files.len() {
            let f = &job.files[fi];
            if f.first_settled || f.removed || f.phase != FilePhase::Downloading {
                continue;
            }
            let Some(a) = f.articles.first() else {
                continue;
            };
            if a.state == ArtState::Pending && table.eligible(server, &a.tried, &excluded) {
                take(job, fi, 0, server, stat_only, out);
                if out.len() >= max {
                    return;
                }
            }
        }
    }

    // Phase 2: files in download order.
    for oi in 0..job.order.len() {
        let fi = job.order[oi] as usize;
        let Some(f) = job.files.get_mut(fi) else {
            continue;
        };
        if f.removed
            || f.postponed
            || f.phase != FilePhase::Downloading
            || f.exhausted.contains(server)
            || f.unsettled == f.in_flight
        {
            continue;
        }
        while f.cursor < f.articles.len() && f.articles[f.cursor].state.settled() {
            f.cursor += 1;
        }
        if backup {
            // Only articles a better server already tried can be eligible here.
            f.retry.retain(|i| {
                f.articles
                    .get(*i as usize)
                    .is_some_and(|a| !a.state.settled())
            });
            let mut k = 0;
            while k < job.files[fi].retry.len() {
                let i = job.files[fi].retry[k] as usize;
                let a = &job.files[fi].articles[i];
                if a.state == ArtState::Pending && table.eligible(server, &a.tried, &excluded) {
                    take(job, fi, i, server, stat_only, out);
                    if out.len() >= max {
                        return;
                    }
                }
                k += 1;
            }
        } else {
            let mut i = f.scan_start(server);
            while i < job.files[fi].articles.len() {
                let a = &job.files[fi].articles[i];
                if a.state == ArtState::Pending && table.eligible(server, &a.tried, &excluded) {
                    take(job, fi, i, server, stat_only, out);
                    if out.len() >= max {
                        job.files[fi].set_scan_start(server, i + 1);
                        return;
                    }
                }
                i += 1;
            }
            let len = job.files[fi].articles.len();
            job.files[fi].set_scan_start(server, len);
        }
        job.files[fi].exhausted.insert(server);
    }
    job.exhausted.insert(server);
}

fn take(
    job: &mut Job,
    fi: usize,
    ai: usize,
    server: ServerIdx,
    stat_only: bool,
    out: &mut Vec<ArticleRequest>,
) {
    let key = job.key;
    let f = &mut job.files[fi];
    let first_of_file = ai == 0 && !f.first_settled;
    let a = &mut f.articles[ai];
    a.state = ArtState::InFlight(server);
    out.push(ArticleRequest {
        key: ArticleKey {
            job: key,
            file: fi as u32,
            index: ai as u32,
        },
        message_id: Arc::clone(&a.message_id),
        nzb_bytes: a.bytes,
        target: Arc::clone(&f.target),
        first_of_file,
        stat_only,
    });
    f.in_flight += 1;
    job.in_flight += 1;
}

/// Pending articles that no configured server can still fetch (all tried them, e.g. after a
/// server table change); the caller fails them (sabnzbd `stop_idle_jobs`).
pub(crate) fn stalled_articles(job: &Job, table: &ServerTable) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for (fi, f) in job.files.iter().enumerate() {
        if f.removed || f.phase != FilePhase::Downloading {
            continue;
        }
        for (ai, a) in f.articles.iter().enumerate() {
            if f.postponed && !(ai == 0 && !f.first_settled) {
                continue;
            }
            if a.state == ArtState::Pending && !table.has_untried(&a.tried, &job.retention_excluded)
            {
                out.push((fi, ai));
            }
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::testutil::{job_with_files, spec};
    use std::time::Duration;

    fn table(prios: &[u8]) -> ServerTable {
        ServerTable::new(
            prios
                .iter()
                .enumerate()
                .map(|(i, p)| spec(i as u16, *p))
                .collect(),
        )
    }

    fn set(v: &[u16]) -> ServerSet {
        v.iter().map(|i| ServerIdx(*i)).collect()
    }

    #[test]
    fn eligibility_matrix_0_0_1() {
        let t = table(&[0, 0, 1]);
        let none = ServerSet::new();
        let (s0, s1, s2) = (ServerIdx(0), ServerIdx(1), ServerIdx(2));
        // Equal-priority servers are both eligible from the start.
        assert!(t.eligible(s0, &set(&[]), &none));
        assert!(t.eligible(s1, &set(&[]), &none));
        // The backup waits until both primaries tried.
        assert!(!t.eligible(s2, &set(&[]), &none));
        assert!(!t.eligible(s2, &set(&[0]), &none));
        assert!(t.eligible(s2, &set(&[0, 1]), &none));
        // Tried servers never get it again.
        assert!(!t.eligible(s0, &set(&[0]), &none));
        assert!(t.has_untried(&set(&[0, 1]), &none));
        assert!(!t.has_untried(&set(&[0, 1, 2]), &none));
    }

    #[test]
    fn inactive_better_server_is_skipped() {
        let mut t = table(&[0, 1]);
        let none = ServerSet::new();
        assert!(!t.eligible(ServerIdx(1), &set(&[]), &none));
        assert!(t.set_active(ServerIdx(0), false));
        assert!(!t.set_active(ServerIdx(0), false));
        assert!(t.eligible(ServerIdx(1), &set(&[]), &none));
        assert!(!t.eligible(ServerIdx(0), &set(&[]), &none));
        // Failure on the only active server: the penalised server will come back, so the
        // article is not missing yet.
        assert!(t.has_untried(&set(&[1]), &none));
        assert!(!t.has_untried(&set(&[0, 1]), &none));
        t.set_active(ServerIdx(0), true);
        assert!(t.has_untried(&set(&[1]), &none));
    }

    #[test]
    fn optional_server_same_rules() {
        let mut specs = vec![spec(0, 0), spec(1, 0)];
        specs[1].optional = true;
        let t = ServerTable::new(specs);
        assert!(t.eligible(ServerIdx(1), &ServerSet::new(), &ServerSet::new()));
    }

    #[test]
    fn retention_counts_as_tried() {
        let mut specs = vec![spec(0, 0), spec(1, 1)];
        specs[0].retention = Some(Duration::from_secs(10 * 86_400));
        let t = ServerTable::new(specs);
        let now = 100 * 86_400;
        let old = t.retention_excluded(now - 20 * 86_400, now);
        assert_eq!(old, set(&[0]));
        assert!(t.retention_excluded(now - 86_400, now).is_empty());
        assert!(!t.eligible(ServerIdx(0), &ServerSet::new(), &old));
        assert!(t.eligible(ServerIdx(1), &ServerSet::new(), &old));
        assert!(!t.has_untried(&set(&[1]), &old));
    }

    #[test]
    fn first_articles_then_file_order() {
        let t = table(&[0]);
        let mut job = job_with_files(&[3, 2, 2]);
        job.order = vec![2, 0, 1];
        let mut out = Vec::new();
        collect(&mut job, ServerIdx(0), &t, 4, &mut out);
        let keys: Vec<(u32, u32)> = out.iter().map(|r| (r.key.file, r.key.index)).collect();
        assert_eq!(keys, vec![(0, 0), (1, 0), (2, 0), (2, 1)]);
        assert!(out[0].first_of_file && out[2].first_of_file && !out[3].first_of_file);
        let mut out = Vec::new();
        collect(&mut job, ServerIdx(0), &t, 10, &mut out);
        let keys: Vec<(u32, u32)> = out.iter().map(|r| (r.key.file, r.key.index)).collect();
        assert_eq!(keys, vec![(0, 1), (0, 2), (1, 1)]);
        assert_eq!(job.in_flight, 7);
        // Everything in flight: exhausted for this server, next call is cheap and empty.
        let mut out = Vec::new();
        collect(&mut job, ServerIdx(0), &t, 10, &mut out);
        assert!(out.is_empty());
        assert!(job.exhausted.contains(ServerIdx(0)));
    }

    #[test]
    fn postponed_files_only_first_article() {
        let t = table(&[0]);
        let mut job = job_with_files(&[2, 3]);
        job.files[1].postponed = true;
        job.order = vec![0];
        let mut out = Vec::new();
        collect(&mut job, ServerIdx(0), &t, 10, &mut out);
        let keys: Vec<(u32, u32)> = out.iter().map(|r| (r.key.file, r.key.index)).collect();
        assert_eq!(keys, vec![(0, 0), (1, 0), (0, 1)]);
    }

    #[test]
    fn backup_server_waits_and_cache_invalidates() {
        let t = table(&[0, 1]);
        let mut job = job_with_files(&[2]);
        let mut out = Vec::new();
        collect(&mut job, ServerIdx(1), &t, 10, &mut out);
        assert!(out.is_empty());
        assert!(job.exhausted.contains(ServerIdx(1)));
        // Server 0 fails article 0.
        job.files[0].articles[0].tried.insert(ServerIdx(0));
        job.invalidate(Some((0, 0)), Some(ServerIdx(0)));
        collect(&mut job, ServerIdx(1), &t, 10, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].key.index, 0);
    }

    #[test]
    fn stalled_detection() {
        let t = table(&[0, 1]);
        let mut job = job_with_files(&[2]);
        job.files[0].articles[0].tried = set(&[0, 1]);
        assert_eq!(stalled_articles(&job, &t), vec![(0, 0)]);
    }
}
