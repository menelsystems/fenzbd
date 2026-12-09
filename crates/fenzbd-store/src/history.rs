//! History repository.
//!
//! Matches sabnzbd's `history` table semantics: `archive` is `NULL` (visible) or `1`
//! (archived); listing is newest-first; search uses SQL `LIKE` via [`convert_search`];
//! purges only ever touch statuses exactly `Failed` / `Completed`.

use std::io::{Read, Write};

use fenzbd_core::{JobStatus, NzoId, PostProcessing};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};

use crate::db::{Store, conv_err, to_i64, to_u64};
use crate::error::Result;
use crate::model::{HistoryRecord, StageLog};

/// Translate sabnzbd's search syntax into a SQL `LIKE` pattern.
///
/// `*` and spaces become `%`; a leading `^` anchors at the start (all `^` are removed and `%`
/// appended), else a trailing `$` anchors at the end (all `$` removed, `%` prepended); otherwise
/// the pattern is wrapped in `%...%`. Like sabnzbd, `_` and `%` typed by the user are not escaped.
pub fn convert_search(search: Option<&str>) -> String {
    let s = search.unwrap_or("").replace(['*', ' '], "%");
    if s.starts_with('^') {
        format!("{}%", s.replace('^', ""))
    } else if s.ends_with('$') {
        format!("%{}", s.replace('$', ""))
    } else {
        format!("%{s}%")
    }
}

/// Parameters of a history listing (the `mode=history` query).
#[derive(Debug, Clone, Default)]
pub struct HistoryQuery {
    /// Offset into the result.
    pub start: usize,
    /// Maximum rows; `None` or `Some(0)` = unlimited.
    pub limit: Option<usize>,
    /// Search text in sabnzbd syntax (see [`convert_search`]).
    pub search: Option<String>,
    /// Categories (`"Default"` is mapped to `"*"`). Empty = any.
    pub categories: Vec<String>,
    /// Statuses to include. Empty = any. Ignored when `failed_only`.
    pub statuses: Vec<JobStatus>,
    /// Only `Failed` rows (overrides `statuses`).
    pub failed_only: bool,
    /// Restrict to these job ids. Empty = any.
    pub nzo_ids: Vec<NzoId>,
    /// Show archived rows instead of visible ones.
    pub archive: bool,
}

/// Which finished jobs a bulk delete/archive touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PurgeScope {
    /// Both `Failed` and `Completed` rows.
    All,
    /// `Failed` rows.
    Failed,
    /// `Completed` rows.
    Completed,
}

impl PurgeScope {
    fn statuses(self) -> &'static [&'static str] {
        match self {
            Self::All => &["Failed", "Completed"],
            Self::Failed => &["Failed"],
            Self::Completed => &["Completed"],
        }
    }
}

/// Automatic history retention (`history_retention_option`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retention {
    /// Keep everything.
    KeepAll,
    /// Keep the newest `n` completed jobs; the rest are archived or deleted.
    Number {
        /// How many to keep (min 1 enforced by the caller).
        keep: u32,
        /// Archive (true) or delete (false) the excess.
        archive: bool,
    },
    /// Remove completed jobs older than `days`.
    Days {
        /// Age threshold.
        days: u32,
        /// Archive or delete.
        archive: bool,
    },
    /// Remove all completed jobs.
    AllCompleted {
        /// Archive or delete.
        archive: bool,
    },
}

/// Jobs that finished at or after a point in time (see [`Store::history_done_since`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DoneCounts {
    /// `Completed` rows.
    pub completed: u64,
    /// `Failed` rows.
    pub failed: u64,
    /// `Completed` rows whose stage log records a repair.
    pub repaired: u64,
}

/// Summed history sizes (`SUM(bytes)`), as in sabnzbd's `get_history_size`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HistorySizes {
    /// All rows.
    pub total: u64,
    /// Completed since `month_start`.
    pub month: u64,
    /// Completed since `week_start`.
    pub week: u64,
}

const COLS: &str = "completed, name, nzb_name, category, pp, script, report, url, status, nzo_id, \
    storage, path, script_line, download_time, postproc_time, stage_log, downloaded, completeness, \
    fail_message, url_info, bytes, meta, series, md5sum, password, duplicate_key, archive, time_added";

fn from_row(row: &Row<'_>) -> rusqlite::Result<HistoryRecord> {
    let status: String = row.get(8)?;
    let stage_log: String = row.get(15)?;
    Ok(HistoryRecord {
        completed: row.get(0)?,
        name: row.get(1)?,
        nzb_name: row.get(2)?,
        category: row.get(3)?,
        pp: PostProcessing::from_level(row.get(4)?),
        script: row.get(5)?,
        report: row.get(6)?,
        url: row.get(7)?,
        status: status.parse().map_err(|e| conv_err(8, e))?,
        nzo_id: NzoId::new(row.get::<_, String>(9)?),
        storage: row.get(10)?,
        path: row.get(11)?,
        script_line: row.get(12)?,
        download_time: row.get(13)?,
        postproc_time: row.get(14)?,
        stage_log: serde_json::from_str(&stage_log).map_err(|e| conv_err(15, e))?,
        downloaded: to_u64(row.get(16)?),
        completeness: row.get(17)?,
        fail_message: row.get(18)?,
        url_info: row.get(19)?,
        bytes: to_u64(row.get(20)?),
        meta: row.get(21)?,
        series: row.get(22)?,
        md5sum: row.get(23)?,
        password: row.get(24)?,
        duplicate_key: row.get(25)?,
        archive: row.get::<_, Option<i64>>(26)?.is_some(),
        time_added: row.get(27)?,
    })
}

fn insert(conn: &Connection, r: &HistoryRecord) -> Result<()> {
    let stage = serde_json::to_string(&r.stage_log)?;
    conn.prepare_cached(&format!(
        "INSERT OR REPLACE INTO history ({COLS}) VALUES \
         (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28)"
    ))?
    .execute(params![
        r.completed,
        r.name,
        r.nzb_name,
        r.category,
        r.pp.as_u8(),
        r.script,
        r.report,
        r.url,
        r.status.as_str(),
        r.nzo_id.as_str(),
        r.storage,
        r.path,
        r.script_line,
        r.download_time,
        r.postproc_time,
        stage,
        to_i64(r.downloaded),
        r.completeness,
        r.fail_message,
        r.url_info,
        to_i64(r.bytes),
        r.meta,
        r.series,
        r.md5sum,
        r.password,
        r.duplicate_key,
        r.archive.then_some(1i64),
        r.time_added,
    ])?;
    Ok(())
}

/// Build the shared WHERE clause (after `name LIKE ?`) and its parameters.
fn where_clause(q: &HistoryQuery) -> (String, Vec<Value>) {
    let mut sql = String::from("WHERE name LIKE ?");
    let mut args = vec![Value::Text(convert_search(q.search.as_deref()))];
    sql.push_str(if q.archive {
        " AND archive = 1"
    } else {
        " AND archive IS NULL"
    });
    // One JSON-array parameter per list (`IN (SELECT value FROM json_each(?))`) keeps the
    // statement under SQLite's bound-variable limit however many ids a client sends.
    let mut any_of = |col: &str, vals: Vec<String>| {
        if !vals.is_empty() {
            sql.push_str(&format!(" AND {col} IN (SELECT value FROM json_each(?))"));
            args.push(Value::Text(
                serde_json::to_string(&vals).unwrap_or_else(|_| "[]".to_owned()),
            ));
        }
    };
    any_of(
        "category",
        q.categories
            .iter()
            .map(|c| {
                if c == "Default" {
                    "*".to_owned()
                } else {
                    c.clone()
                }
            })
            .collect(),
    );
    if q.failed_only {
        any_of("status", vec!["Failed".to_owned()]);
    } else {
        any_of(
            "status",
            q.statuses.iter().map(|s| s.as_str().to_owned()).collect(),
        );
    }
    any_of(
        "nzo_id",
        q.nzo_ids.iter().map(|i| i.as_str().to_owned()).collect(),
    );
    (sql, args)
}

impl Store {
    /// Insert (or replace, keyed by `nzo_id`) a history row.
    pub fn history_add(&self, record: &HistoryRecord) -> Result<()> {
        self.write(|conn| insert(conn, record))
    }

    /// Move a job from the queue to history atomically: the history row is inserted and the
    /// job (with files/articles) removed in one transaction, so a crash never loses or
    /// duplicates it.
    pub fn finish_job(&self, nzo_id: &NzoId, record: &HistoryRecord) -> Result<()> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            insert(&tx, record)?;
            tx.execute("DELETE FROM jobs WHERE nzo_id=?", [nzo_id.as_str()])?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Fetch one history row.
    pub fn history_get(&self, nzo_id: &NzoId) -> Result<Option<HistoryRecord>> {
        self.read(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {COLS} FROM history WHERE nzo_id=?"),
                    [nzo_id.as_str()],
                    from_row,
                )
                .optional()?)
        })
    }

    /// List history, newest first. Returns the page and the total number of matching rows
    /// (ignoring `start`/`limit`).
    pub fn history(&self, q: &HistoryQuery) -> Result<(Vec<HistoryRecord>, usize)> {
        self.read(|conn| {
            // One snapshot, so `total` always matches the page.
            let conn = conn.unchecked_transaction()?;
            let (wh, args) = where_clause(q);
            let total: i64 = conn.query_row(
                &format!("SELECT COUNT(*) FROM history {wh}"),
                params_from_iter(args.iter()),
                |r| r.get(0),
            )?;
            let limit = match q.limit {
                Some(l) if l > 0 => i64::try_from(l).unwrap_or(i64::MAX),
                _ => -1,
            };
            let mut args = args;
            args.push(Value::Integer(limit));
            args.push(Value::Integer(i64::try_from(q.start).unwrap_or(i64::MAX)));
            let mut st = conn.prepare(&format!(
                "SELECT {COLS} FROM history {wh} ORDER BY completed DESC, id DESC LIMIT ? OFFSET ?"
            ))?;
            let rows = st
                .query_map(params_from_iter(args.iter()), from_row)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            Ok((rows, usize::try_from(total).unwrap_or(0)))
        })
    }

    /// Permanently delete the given jobs. Returns the number removed.
    pub fn history_delete(&self, ids: &[NzoId]) -> Result<usize> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let mut n = 0;
            {
                let mut st = tx.prepare_cached("DELETE FROM history WHERE nzo_id=?")?;
                for id in ids {
                    n += st.execute([id.as_str()])?;
                }
            }
            tx.commit()?;
            Ok(n)
        })
    }

    /// Archive the given jobs (hide them from the default view). Returns rows changed.
    pub fn history_archive(&self, ids: &[NzoId]) -> Result<usize> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let mut n = 0;
            {
                let mut st = tx.prepare_cached("UPDATE history SET archive=1 WHERE nzo_id=?")?;
                for id in ids {
                    n += st.execute([id.as_str()])?;
                }
            }
            tx.commit()?;
            Ok(n)
        })
    }

    /// Bulk delete (`archive == false`) or archive (`true`) rows within `scope` whose name
    /// matches `search` (sabnzbd search syntax). Returns rows affected.
    ///
    /// Semantics, as in sabnzbd: only rows whose status is exactly `Failed` or `Completed`
    /// are touched (other statuses are never purged). **Archiving** affects only rows that
    /// are not yet archived; **deleting** also removes already-archived rows that match.
    pub fn history_purge(
        &self,
        scope: PurgeScope,
        search: Option<&str>,
        archive: bool,
    ) -> Result<usize> {
        let pattern = convert_search(search);
        self.write(|conn| {
            let tx = conn.transaction()?;
            let mut n = 0;
            for status in scope.statuses() {
                n += if archive {
                    tx.execute(
                        "UPDATE history SET archive=1 WHERE archive IS NULL AND name LIKE ?1 AND status=?2",
                        params![pattern, status],
                    )?
                } else {
                    tx.execute(
                        "DELETE FROM history WHERE name LIKE ?1 AND status=?2",
                        params![pattern, status],
                    )?
                };
            }
            tx.commit()?;
            Ok(n)
        })
    }

    /// Incomplete-folder paths of `Failed` rows matching `search` (to delete their files
    /// before a purge). Empty paths are skipped.
    pub fn history_failed_paths(&self, search: Option<&str>) -> Result<Vec<String>> {
        let pattern = convert_search(search);
        self.read(|conn| {
            let mut st = conn.prepare(
                "SELECT path FROM history WHERE name LIKE ? AND status='Failed' AND path != ''",
            )?;
            Ok(st
                .query_map([pattern], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Atomically purge `Failed` rows matching `search` and return their incomplete-folder
    /// paths (non-empty ones) so the caller can delete the files. Archiving (`archive ==
    /// true`) only considers visible rows and only returns their paths; deleting also
    /// covers archived rows. Paths are read in the same transaction as the purge, so no
    /// row can be purged without its path being reported.
    pub fn history_purge_failed(&self, search: Option<&str>, archive: bool) -> Result<Vec<String>> {
        let pattern = convert_search(search);
        self.write(|conn| {
            let tx = conn.transaction()?;
            let scope = if archive { "AND archive IS NULL" } else { "" };
            let paths: Vec<String> = {
                let mut st = tx.prepare(&format!(
                    "SELECT path FROM history WHERE name LIKE ? AND status='Failed' AND path != '' {scope}"
                ))?;
                st.query_map([&pattern], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            if archive {
                tx.execute(
                    "UPDATE history SET archive=1 WHERE archive IS NULL AND name LIKE ? AND status='Failed'",
                    [&pattern],
                )?;
            } else {
                tx.execute(
                    "DELETE FROM history WHERE name LIKE ? AND status='Failed'",
                    [&pattern],
                )?;
            }
            tx.commit()?;
            Ok(paths)
        })
    }

    /// Set a row's status to `Completed` (`mark_as_completed`).
    pub fn history_mark_completed(&self, nzo_id: &NzoId) -> Result<bool> {
        self.write(|conn| {
            Ok(conn.execute(
                "UPDATE history SET status='Completed' WHERE nzo_id=?",
                [nzo_id.as_str()],
            )? > 0)
        })
    }

    /// Visible rows that `retry_all` may retry: Failed rows with a path, or `report=future`.
    /// The caller filters on whether the path still exists on disk.
    pub fn history_retryable(&self) -> Result<Vec<HistoryRecord>> {
        self.read(|conn| {
            let mut st = conn.prepare(&format!(
                "SELECT {COLS} FROM history WHERE archive IS NULL AND (status='Failed' OR report='future') \
                 ORDER BY completed DESC"
            ))?;
            Ok(st.query_map([], from_row)?.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Does a non-failed row with this smart-duplicate key exist?
    pub fn history_has_duplicate_key(&self, key: &str) -> Result<bool> {
        self.read(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM history WHERE duplicate_key=? AND status != 'Failed')",
                [key],
                |r| r.get(0),
            )?)
        })
    }

    /// Does a non-failed row with this name (case-insensitive) or NZB md5 exist?
    pub fn history_has_name_or_md5(&self, name: &str, md5sum: Option<&str>) -> Result<bool> {
        self.read(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM history WHERE (name = ?1 COLLATE NOCASE OR \
                 (?2 IS NOT NULL AND md5sum = ?2)) AND status != 'Failed')",
                params![name, md5sum],
                |r| r.get(0),
            )?)
        })
    }

    /// Store the (zlib-compressed) script output of a job.
    pub fn history_set_script_log(&self, nzo_id: &NzoId, log: &str) -> Result<()> {
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(log.as_bytes())?;
        let blob = enc.finish()?;
        self.write(|conn| {
            conn.execute(
                "UPDATE history SET script_log=? WHERE nzo_id=?",
                params![blob, nzo_id.as_str()],
            )?;
            Ok(())
        })
    }

    /// The script output of a job; empty if absent or undecodable (like sabnzbd).
    pub fn history_script_log(&self, nzo_id: &NzoId) -> Result<String> {
        let blob: Option<Vec<u8>> = self.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT script_log FROM history WHERE nzo_id=?",
                    [nzo_id.as_str()],
                    |r| r.get(0),
                )
                .optional()?
                .flatten())
        })?;
        let mut out = String::new();
        if let Some(b) = blob
            && flate2::read::ZlibDecoder::new(b.as_slice())
                .read_to_string(&mut out)
                .is_err()
        {
            out.clear();
        }
        Ok(out)
    }

    /// Apply the automatic retention rule. `now` is unix seconds. Failed jobs are never
    /// purged. Returns rows affected.
    pub fn history_apply_retention(&self, rule: Retention, now: i64) -> Result<usize> {
        self.write(|conn| {
            let n = match rule {
                Retention::KeepAll => 0,
                Retention::Number { keep, archive: true } => conn.execute(
                    "UPDATE history SET archive=1 WHERE status='Completed' AND archive IS NULL AND id NOT IN \
                     (SELECT id FROM history WHERE status='Completed' AND archive IS NULL \
                      ORDER BY completed DESC, id DESC LIMIT ?)",
                    [keep],
                )?,
                Retention::Number { keep, archive: false } => conn.execute(
                    "DELETE FROM history WHERE status='Completed' AND id NOT IN \
                     (SELECT id FROM history WHERE status='Completed' ORDER BY completed DESC, id DESC LIMIT ?)",
                    [keep],
                )?,
                Retention::Days { days, archive: true } => conn.execute(
                    "UPDATE history SET archive=1 WHERE status='Completed' AND archive IS NULL AND completed < ?",
                    [now - i64::from(days) * 86_400],
                )?,
                Retention::Days { days, archive: false } => conn.execute(
                    "DELETE FROM history WHERE status='Completed' AND completed < ?",
                    [now - i64::from(days) * 86_400],
                )?,
                Retention::AllCompleted { archive: true } => conn.execute(
                    "UPDATE history SET archive=1 WHERE status='Completed' AND archive IS NULL",
                    [],
                )?,
                Retention::AllCompleted { archive: false } => {
                    conn.execute("DELETE FROM history WHERE status='Completed'", [])?
                }
            };
            Ok(n)
        })
    }

    /// Counts finished jobs with `completed >= since` (archived rows included), and how many
    /// of the completed ones were repaired (their stage log has a `Repaired in` line).
    pub fn history_done_since(&self, since: i64) -> Result<DoneCounts> {
        self.read(|conn| {
            let mut st = conn.prepare_cached(
                "SELECT status, COUNT(*), COALESCE(SUM(stage_log LIKE '%Repaired in %'), 0) \
                 FROM history WHERE completed >= ?1 AND status IN ('Completed', 'Failed') \
                 GROUP BY status",
            )?;
            let mut rows = st.query([since])?;
            let mut out = DoneCounts::default();
            while let Some(r) = rows.next()? {
                let status: String = r.get(0)?;
                let (n, repaired): (i64, i64) = (r.get(1)?, r.get(2)?);
                if status == "Completed" {
                    out.completed = to_u64(n);
                    out.repaired = to_u64(repaired);
                } else {
                    out.failed = to_u64(n);
                }
            }
            Ok(out)
        })
    }

    /// `SUM(bytes)` over history: all rows, and rows completed after the given thresholds.
    pub fn history_sizes(&self, week_start: i64, month_start: i64) -> Result<HistorySizes> {
        self.read(|conn| {
            let sum = |where_: &str, arg: Option<i64>| -> Result<u64> {
                let sql = format!("SELECT COALESCE(SUM(bytes),0) FROM history {where_}");
                let v: i64 = match arg {
                    Some(a) => conn.query_row(&sql, [a], |r| r.get(0))?,
                    None => conn.query_row(&sql, [], |r| r.get(0))?,
                };
                Ok(to_u64(v))
            };
            Ok(HistorySizes {
                total: sum("", None)?,
                month: sum("WHERE completed > ?", Some(month_start))?,
                week: sum("WHERE completed > ?", Some(week_start))?,
            })
        })
    }
}

impl HistoryRecord {
    /// The stage log in API display order.
    pub fn sorted_stage_log(&self) -> Vec<StageLog> {
        let mut v = self.stage_log.clone();
        StageLog::sort(&mut v);
        v
    }

    /// Serialise stages in sabnzbd's `name:::a;b\r\nname2:::c` text form.
    pub fn stage_log_text(&self) -> String {
        self.stage_log
            .iter()
            .map(|s| format!("{}:::{}", s.name, s.actions.join(";")))
            .collect::<Vec<_>>()
            .join("\r\n")
    }

    /// Parse sabnzbd's text stage-log form; malformed entries are skipped.
    pub fn parse_stage_log_text(text: &str) -> Vec<StageLog> {
        text.split("\r\n")
            .filter_map(|line| {
                let mut parts = line.split(":::");
                let (name, logs) = (parts.next()?, parts.next()?);
                parts.next().is_none().then(|| StageLog {
                    name: name.to_owned(),
                    actions: logs.split(';').map(str::to_owned).collect(),
                })
            })
            .collect()
    }
}
