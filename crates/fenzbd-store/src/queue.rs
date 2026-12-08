//! Queue repository: jobs, files, articles.
//!
//! Layout: `jobs` (one row per queued job, ordered by `position`), `job_files` (ordered by
//! `position`) and `articles` (clustered by `(file, number)`). A finished file keeps its row
//! but drops its articles ([`Store::finish_file`]), so the table only holds outstanding work
//! and a restart loads just the pending articles.
//!
//! Hot-path updates go through [`ProgressBatch`] / [`Store::mark_articles_done`] so the engine
//! can flush many article completions in one transaction.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;

use fenzbd_core::{JobStatus, NzoId, PostProcessing, Priority, ServerIdx, ServerSet};
use rusqlite::{Connection, OptionalExtension, Row, params};

use crate::db::{Store, conv_err, to_i64, to_u64};
use crate::error::Result;
use crate::model::{
    ArticleRecord, ArticleRef, ArticleState, FileId, FileRecord, FileState, JobRecord,
};

/// Where to put a newly inserted job in the queue order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertAt {
    /// First.
    Top,
    /// Last.
    Bottom,
    /// At this index (clamped to the queue length).
    Index(usize),
}

/// Progress of one job, flushed periodically by the engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobProgress {
    /// Job.
    pub nzo_id: NzoId,
    /// Bytes downloaded.
    pub bytes_downloaded: u64,
    /// Bytes tried.
    pub bytes_tried: u64,
    /// Bytes missing.
    pub bytes_missing: u64,
}

/// A batch of incremental queue updates applied in a single transaction.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProgressBatch {
    /// Article state changes.
    pub articles: Vec<(ArticleRef, ArticleState)>,
    /// `(file, bytes_left)` updates.
    pub files: Vec<(FileId, u64)>,
    /// Job counters.
    pub jobs: Vec<JobProgress>,
}

const JOB_COLS: &str = "nzo_id, name, filename, password, category, script, priority, pp, status, \
    time_added, bytes, bytes_downloaded, bytes_tried, bytes_missing, bytes_par2, avg_age, url, \
    duplicate_key, md5sum, fail_message, download_path, meta, extra";

fn job_from_row(row: &Row<'_>) -> rusqlite::Result<JobRecord> {
    let nzo_id = NzoId::new(row.get::<_, String>(0)?);
    // One bad row must not block startup: fall back and log.
    let prio: i64 = row.get(6)?;
    let priority = i8::try_from(prio)
        .ok()
        .and_then(Priority::from_i8)
        .unwrap_or_else(|| {
            tracing::warn!(%nzo_id, prio, "unknown job priority in store, using Normal");
            Priority::Normal
        });
    let status: String = row.get(8)?;
    let status = status.parse::<JobStatus>().unwrap_or_else(|_| {
        tracing::warn!(%nzo_id, status, "unknown job status in store, using Paused");
        JobStatus::Paused
    });
    let meta: String = row.get(21)?;
    let extra: String = row.get(22)?;
    Ok(JobRecord {
        nzo_id,
        name: row.get(1)?,
        filename: row.get(2)?,
        password: row.get(3)?,
        category: row.get(4)?,
        script: row.get(5)?,
        priority,
        pp: PostProcessing::from_level(row.get(7)?),
        status,
        time_added: row.get(9)?,
        bytes: to_u64(row.get(10)?),
        bytes_downloaded: to_u64(row.get(11)?),
        bytes_tried: to_u64(row.get(12)?),
        bytes_missing: to_u64(row.get(13)?),
        bytes_par2: to_u64(row.get(14)?),
        avg_age: row.get(15)?,
        url: row.get(16)?,
        duplicate_key: row.get(17)?,
        md5sum: row.get(18)?,
        fail_message: row.get(19)?,
        download_path: row.get::<_, Option<String>>(20)?.map(PathBuf::from),
        meta: serde_json::from_str(&meta).map_err(|e| conv_err(21, e))?,
        extra: serde_json::from_str(&extra).map_err(|e| conv_err(22, e))?,
        nzb: None,
        files: Vec::new(),
    })
}

const FILE_COLS: &str = "id, filename, subject, date, bytes, bytes_left, is_par2, par2_set, \
    par2_vol, par2_blocks, state, crc32, md5_16k, obfuscated_name, filename_checked";

/// Map a `FILE_COLS` row whose first file column is at index `o`.
fn file_from_row(row: &Row<'_>, o: usize) -> rusqlite::Result<FileRecord> {
    let state = FileState::from_code(row.get(o + 10)?).map_err(|e| conv_err(o + 10, e))?;
    Ok(FileRecord {
        id: FileId(row.get(o)?),
        filename: row.get(o + 1)?,
        subject: row.get(o + 2)?,
        date: row.get(o + 3)?,
        bytes: to_u64(row.get(o + 4)?),
        bytes_left: to_u64(row.get(o + 5)?),
        is_par2: row.get(o + 6)?,
        par2_set: row.get(o + 7)?,
        par2_vol: row.get(o + 8)?,
        par2_blocks: row.get(o + 9)?,
        state,
        crc32: row.get::<_, Option<i64>>(o + 11)?.map(|v| v as u32),
        md5_16k: row.get(o + 12)?,
        obfuscated_name: row.get(o + 13)?,
        filename_checked: row.get(o + 14)?,
        articles: Vec::new(),
    })
}

fn update_job_sql(conn: &Connection, job: &JobRecord) -> Result<usize> {
    let meta = serde_json::to_string(&job.meta)?;
    let extra = serde_json::to_string(&job.extra)?;
    let n = conn
        .prepare_cached(
            "UPDATE jobs SET name=?2, filename=?3, password=?4, category=?5, script=?6, \
             priority=?7, pp=?8, status=?9, time_added=?10, bytes=?11, bytes_downloaded=?12, \
             bytes_tried=?13, bytes_missing=?14, bytes_par2=?15, avg_age=?16, url=?17, \
             duplicate_key=?18, md5sum=?19, fail_message=?20, download_path=?21, meta=?22, \
             extra=?23 WHERE nzo_id=?1",
        )?
        .execute(params![
            job.nzo_id.as_str(),
            job.name,
            job.filename,
            job.password,
            job.category,
            job.script,
            job.priority.as_i8(),
            job.pp.as_u8(),
            job.status.as_str(),
            job.time_added,
            to_i64(job.bytes),
            to_i64(job.bytes_downloaded),
            to_i64(job.bytes_tried),
            to_i64(job.bytes_missing),
            to_i64(job.bytes_par2),
            job.avg_age,
            job.url,
            job.duplicate_key,
            job.md5sum,
            job.fail_message,
            job.download_path
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned()),
            meta,
            extra,
        ])?;
    Ok(n)
}

impl Store {
    /// Insert a job with all its files and articles in one transaction (all or nothing).
    ///
    /// Returns the ids assigned to `job.files`, in order. Bulk-inserting a job of ~100k
    /// articles takes well under a second (prepared statements, single transaction).
    pub fn insert_job(&self, job: &JobRecord, at: InsertAt) -> Result<Vec<FileId>> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            // Always append first; non-bottom placements renumber densely below.
            let position: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position)+1, 0) FROM jobs",
                [],
                |r| r.get(0),
            )?;
            let meta = serde_json::to_string(&job.meta)?;
            let extra = serde_json::to_string(&job.extra)?;
            tx.execute(
                &format!(
                    "INSERT INTO jobs ({JOB_COLS}, position, nzb) VALUES \
                     (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25)"
                ),
                params![
                    job.nzo_id.as_str(),
                    job.name,
                    job.filename,
                    job.password,
                    job.category,
                    job.script,
                    job.priority.as_i8(),
                    job.pp.as_u8(),
                    job.status.as_str(),
                    job.time_added,
                    to_i64(job.bytes),
                    to_i64(job.bytes_downloaded),
                    to_i64(job.bytes_tried),
                    to_i64(job.bytes_missing),
                    to_i64(job.bytes_par2),
                    job.avg_age,
                    job.url,
                    job.duplicate_key,
                    job.md5sum,
                    job.fail_message,
                    job.download_path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    meta,
                    extra,
                    position,
                    job.nzb,
                ],
            )?;
            let ids = insert_files(&tx, &job.nzo_id, &job.files, 0)?;
            let target = match at {
                InsertAt::Bottom => None,
                InsertAt::Top => Some(0),
                InsertAt::Index(i) => Some(i),
            };
            if let Some(target) = target {
                let mut order = ordered_ids(&tx)?;
                if let Some(new) = order.pop() {
                    order.insert(target.min(order.len()), new);
                    write_order(&tx, &order)?;
                }
            }
            tx.commit()?;
            Ok(ids)
        })
    }

    /// Append files (with articles) to an existing job; returns their ids.
    pub fn add_files(&self, nzo_id: &NzoId, files: &[FileRecord]) -> Result<Vec<FileId>> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let next: i64 = tx.query_row(
                "SELECT COALESCE(MAX(position)+1, 0) FROM job_files WHERE job = ?",
                [nzo_id.as_str()],
                |r| r.get(0),
            )?;
            let ids = insert_files(&tx, nzo_id, files, next)?;
            tx.commit()?;
            Ok(ids)
        })
    }

    /// Load the whole queue in order, with files and **pending** articles of unfinished files
    /// (finished files come back with an empty article list; failed articles are not loaded).
    /// The NZB blob is not loaded; see [`Store::job_nzb`].
    pub fn load_queue(&self) -> Result<Vec<JobRecord>> {
        self.read(|conn| load_jobs(conn, None))
    }

    /// Load a single job like [`Store::load_queue`] does.
    pub fn get_job(&self, nzo_id: &NzoId) -> Result<Option<JobRecord>> {
        self.read(|conn| Ok(load_jobs(conn, Some(nzo_id))?.pop()))
    }

    /// The stored NZB bytes of a job, if any were saved.
    pub fn job_nzb(&self, nzo_id: &NzoId) -> Result<Option<Vec<u8>>> {
        self.read(|conn| {
            Ok(conn
                .query_row(
                    "SELECT nzb FROM jobs WHERE nzo_id=?",
                    [nzo_id.as_str()],
                    |r| r.get::<_, Option<Vec<u8>>>(0),
                )
                .optional()?
                .flatten())
        })
    }

    /// Overwrite the scalar fields of a job (not files/articles/position/nzb).
    /// Returns whether the job exists.
    pub fn update_job(&self, job: &JobRecord) -> Result<bool> {
        self.write(|conn| Ok(update_job_sql(conn, job)? > 0))
    }

    /// Change only the status of a job.
    pub fn set_job_status(&self, nzo_id: &NzoId, status: JobStatus) -> Result<bool> {
        self.write(|conn| {
            Ok(conn.execute(
                "UPDATE jobs SET status=? WHERE nzo_id=?",
                params![status.as_str(), nzo_id.as_str()],
            )? > 0)
        })
    }

    /// Delete a job and (by cascade) its files and articles. Returns whether it existed.
    pub fn remove_job(&self, nzo_id: &NzoId) -> Result<bool> {
        self.write(|conn| {
            Ok(conn.execute("DELETE FROM jobs WHERE nzo_id=?", [nzo_id.as_str()])? > 0)
        })
    }

    /// Update scalar fields of a file (name, par2 info, crc, ...). Articles are untouched.
    pub fn update_file(&self, file: &FileRecord) -> Result<bool> {
        self.write(|conn| {
            Ok(conn
                .prepare_cached(
                    "UPDATE job_files SET filename=?2, subject=?3, date=?4, bytes=?5, bytes_left=?6, \
                     is_par2=?7, par2_set=?8, par2_vol=?9, par2_blocks=?10, state=?11, crc32=?12, \
                     md5_16k=?13, obfuscated_name=?14, filename_checked=?15 WHERE id=?1",
                )?
                .execute(params![
                    file.id.0,
                    file.filename,
                    file.subject,
                    file.date,
                    to_i64(file.bytes),
                    to_i64(file.bytes_left),
                    file.is_par2,
                    file.par2_set,
                    file.par2_vol,
                    file.par2_blocks,
                    file.state as u8,
                    file.crc32.map(i64::from),
                    file.md5_16k,
                    file.obfuscated_name,
                    file.filename_checked,
                ])?
                > 0)
        })
    }

    /// Mark a file fully assembled: records its CRC32 / first-16K MD5, zeroes `bytes_left`
    /// and drops its article rows.
    pub fn finish_file(
        &self,
        file: FileId,
        crc32: Option<u32>,
        md5_16k: Option<&[u8]>,
    ) -> Result<()> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "UPDATE job_files SET state=1, bytes_left=0, crc32=COALESCE(?2, crc32), \
                 md5_16k=COALESCE(?3, md5_16k) WHERE id=?1",
                params![file.0, crc32.map(i64::from), md5_16k],
            )?;
            tx.execute("DELETE FROM articles WHERE file=?", [file.0])?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Mark many articles done in one transaction.
    pub fn mark_articles_done(&self, keys: &[ArticleRef]) -> Result<()> {
        self.mark_articles_state(keys, ArticleState::Done)
    }

    /// Set the state of many articles in one transaction.
    pub fn mark_articles_state(&self, keys: &[ArticleRef], state: ArticleState) -> Result<()> {
        let batch = ProgressBatch {
            articles: keys.iter().map(|k| (*k, state)).collect(),
            ..ProgressBatch::default()
        };
        self.apply_progress(&batch)
    }

    /// Overwrite the set of servers each listed article was tried on. Indexes >= 128 are
    /// dropped with a warning (see [`ArticleRecord::tried_servers`]).
    pub fn record_tried_servers(&self, tried: &[(ArticleRef, ServerSet)]) -> Result<()> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            {
                let mut st = tx.prepare_cached(
                    "UPDATE articles SET tried_lo=?3, tried_hi=?4 WHERE file=?1 AND number=?2",
                )?;
                for (key, set) in tried {
                    let (lo, hi) = tried_to_cols(set);
                    st.execute(params![key.file.0, key.number, lo, hi])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Reset the tried-server bitsets of a job's articles (after a server config change).
    pub fn reset_tried_servers(&self, nzo_id: &NzoId) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "UPDATE articles SET tried_lo=0, tried_hi=0 WHERE file IN (SELECT id FROM job_files WHERE job=?)",
                [nzo_id.as_str()],
            )?;
            Ok(())
        })
    }

    /// Apply a [`ProgressBatch`] atomically.
    pub fn apply_progress(&self, batch: &ProgressBatch) -> Result<()> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            {
                let mut art = tx
                    .prepare_cached("UPDATE articles SET state=?3 WHERE file=?1 AND number=?2")?;
                for (k, st) in &batch.articles {
                    art.execute(params![k.file.0, k.number, *st as u8])?;
                }
                let mut file =
                    tx.prepare_cached("UPDATE job_files SET bytes_left=?2 WHERE id=?1")?;
                for (id, left) in &batch.files {
                    file.execute(params![id.0, to_i64(*left)])?;
                }
                let mut job = tx.prepare_cached(
                    "UPDATE jobs SET bytes_downloaded=?2, bytes_tried=?3, bytes_missing=?4 WHERE nzo_id=?1",
                )?;
                for j in &batch.jobs {
                    job.execute(params![
                        j.nzo_id.as_str(),
                        to_i64(j.bytes_downloaded),
                        to_i64(j.bytes_tried),
                        to_i64(j.bytes_missing)
                    ])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Persist a new file order for a job: `order` lists file ids first-to-last. Files not
    /// listed keep their relative order after the listed ones.
    pub fn set_file_order(&self, nzo_id: &NzoId, order: &[FileId]) -> Result<()> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let all: Vec<i64> = {
                let mut st =
                    tx.prepare("SELECT id FROM job_files WHERE job=? ORDER BY position")?;
                st.query_map([nzo_id.as_str()], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            let known: HashSet<i64> = all.iter().copied().collect();
            let mut seen: HashSet<i64> = HashSet::new();
            let mut ordered: Vec<i64> = order
                .iter()
                .map(|f| f.0)
                .filter(|id| known.contains(id) && seen.insert(*id))
                .collect();
            ordered.extend(all.into_iter().filter(|id| !seen.contains(id)));
            {
                let mut st = tx.prepare_cached("UPDATE job_files SET position=? WHERE id=?")?;
                for (pos, id) in ordered.iter().enumerate() {
                    st.execute(params![to_i64(pos as u64), id])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Job ids in queue order.
    pub fn job_order(&self) -> Result<Vec<NzoId>> {
        self.read(ordered_ids)
    }

    /// Move a job to `new_index` (clamped). Returns its final index, or `None` if unknown.
    pub fn move_job(&self, nzo_id: &NzoId, new_index: usize) -> Result<Option<usize>> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let mut order = ordered_ids(&tx)?;
            let Some(cur) = order.iter().position(|i| i == nzo_id) else {
                return Ok(None);
            };
            let id = order.remove(cur);
            let to = new_index.min(order.len());
            order.insert(to, id);
            write_order(&tx, &order)?;
            tx.commit()?;
            Ok(Some(to))
        })
    }

    /// Swap two jobs' positions. Returns `false` if either is unknown.
    pub fn swap_jobs(&self, a: &NzoId, b: &NzoId) -> Result<bool> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let mut order = ordered_ids(&tx)?;
            let (Some(i), Some(j)) = (
                order.iter().position(|x| x == a),
                order.iter().position(|x| x == b),
            ) else {
                return Ok(false);
            };
            order.swap(i, j);
            write_order(&tx, &order)?;
            tx.commit()?;
            Ok(true)
        })
    }

    /// Stable sort of the queue: highest priority first, ties keep their current order.
    /// Returns the new order.
    pub fn sort_jobs_by_priority(&self) -> Result<Vec<NzoId>> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let mut rows: Vec<(NzoId, i64)> = {
                let mut st = tx.prepare("SELECT nzo_id, priority FROM jobs ORDER BY position")?;
                st.query_map([], |r| Ok((NzoId::new(r.get::<_, String>(0)?), r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            rows.sort_by_key(|(_, p)| std::cmp::Reverse(*p));
            let order: Vec<NzoId> = rows.into_iter().map(|(id, _)| id).collect();
            write_order(&tx, &order)?;
            tx.commit()?;
            Ok(order)
        })
    }

    /// Number of queued jobs.
    pub fn job_count(&self) -> Result<usize> {
        self.read(|conn| {
            let n: i64 = conn.query_row("SELECT COUNT(*) FROM jobs", [], |r| r.get(0))?;
            Ok(usize::try_from(n).unwrap_or(0))
        })
    }
}

fn ordered_ids(conn: &Connection) -> Result<Vec<NzoId>> {
    let mut st = conn.prepare_cached("SELECT nzo_id FROM jobs ORDER BY position, rowid")?;
    let ids = st
        .query_map([], |r| Ok(NzoId::new(r.get::<_, String>(0)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(ids)
}

fn write_order(conn: &Connection, order: &[NzoId]) -> Result<()> {
    let mut st = conn.prepare_cached("UPDATE jobs SET position=? WHERE nzo_id=?")?;
    for (pos, id) in order.iter().enumerate() {
        st.execute(params![to_i64(pos as u64), id.as_str()])?;
    }
    Ok(())
}

fn insert_files(
    conn: &Connection,
    job: &NzoId,
    files: &[FileRecord],
    first_position: i64,
) -> Result<Vec<FileId>> {
    let mut ids = Vec::with_capacity(files.len());
    let mut file_st = conn.prepare_cached(
        "INSERT INTO job_files (job, position, filename, subject, date, bytes, bytes_left, is_par2, \
         par2_set, par2_vol, par2_blocks, state, crc32, md5_16k, obfuscated_name, filename_checked) \
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
    )?;
    let mut art_st = conn.prepare_cached(
        "INSERT INTO articles (file, number, message_id, bytes, state, tried_lo, tried_hi) \
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
    )?;
    for (i, f) in files.iter().enumerate() {
        file_st.execute(params![
            job.as_str(),
            first_position + to_i64(i as u64),
            f.filename,
            f.subject,
            f.date,
            to_i64(f.bytes),
            to_i64(f.bytes_left),
            f.is_par2,
            f.par2_set,
            f.par2_vol,
            f.par2_blocks,
            f.state as u8,
            f.crc32.map(i64::from),
            f.md5_16k,
            f.obfuscated_name,
            f.filename_checked,
        ])?;
        let fid = conn.last_insert_rowid();
        ids.push(FileId(fid));
        for a in &f.articles {
            let (lo, hi) = tried_to_cols(&a.tried_servers);
            art_st.execute(params![
                fid,
                a.number,
                a.message_id,
                a.bytes,
                a.state as u8,
                lo,
                hi
            ])?;
        }
    }
    Ok(ids)
}

fn load_jobs(conn: &Connection, only: Option<&NzoId>) -> Result<Vec<JobRecord>> {
    let filter = if only.is_some() {
        "WHERE nzo_id = ?1"
    } else {
        ""
    };
    let mut jobs: Vec<JobRecord> = {
        let mut st = conn.prepare(&format!(
            "SELECT {JOB_COLS} FROM jobs {filter} ORDER BY position, rowid"
        ))?;
        let rows = match only {
            Some(id) => st.query_map([id.as_str()], job_from_row)?,
            None => st.query_map([], job_from_row)?,
        };
        rows.collect::<rusqlite::Result<_>>()?
    };
    if jobs.is_empty() {
        return Ok(jobs);
    }
    let index: HashMap<NzoId, usize> = jobs
        .iter()
        .enumerate()
        .map(|(i, j)| (j.nzo_id.clone(), i))
        .collect();

    // Files, ordered; remember (job idx, file idx) per file id for article distribution.
    let mut file_loc: HashMap<i64, (usize, usize)> = HashMap::new();
    {
        let mut st = conn.prepare(&format!(
            "SELECT job, {FILE_COLS} FROM job_files {} ORDER BY job, position, id",
            if only.is_some() { "WHERE job = ?1" } else { "" }
        ))?;
        let mut rows = match only {
            Some(id) => st.query([id.as_str()])?,
            None => st.query([])?,
        };
        while let Some(row) = rows.next()? {
            let job_id: String = row.get(0)?;
            let Some(&ji) = index.get(&NzoId::new(job_id)) else {
                continue;
            };
            let file = file_from_row(row, 1)?;
            let id = file.id.0;
            jobs[ji].files.push(file);
            file_loc.insert(id, (ji, jobs[ji].files.len() - 1));
        }
    }

    let sql = format!(
        "SELECT file, number, message_id, bytes, state, tried_lo, tried_hi FROM articles \
         WHERE state != 1 {} ORDER BY file, number",
        if only.is_some() {
            "AND file IN (SELECT id FROM job_files WHERE job = ?1)"
        } else {
            ""
        }
    );
    let mut st = conn.prepare(&sql)?;
    let mut rows = match only {
        Some(id) => st.query([id.as_str()])?,
        None => st.query([])?,
    };
    while let Some(row) = rows.next()? {
        let fid: i64 = row.get(0)?;
        let Some(&(ji, fi)) = file_loc.get(&fid) else {
            continue;
        };
        let state = match row.get::<_, i64>(4)? {
            2 => ArticleState::Failed,
            _ => ArticleState::Pending,
        };
        jobs[ji].files[fi].articles.push(ArticleRecord {
            number: row.get(1)?,
            message_id: row.get(2)?,
            bytes: row.get(3)?,
            state,
            tried_servers: tried_from_cols(row.get(5)?, row.get(6)?),
        });
    }
    Ok(jobs)
}

/// Split a server set into the two stored 64-bit halves. Indexes >= 128 are dropped
/// (and logged); the set type itself supports more.
fn tried_to_cols(set: &ServerSet) -> (i64, i64) {
    let (mut lo, mut hi) = (0u64, 0u64);
    for ServerIdx(i) in set.iter() {
        match i {
            0..=63 => lo |= 1 << i,
            64..=127 => hi |= 1 << (i - 64),
            _ => tracing::warn!(server_index = i, "server index >= 128 is not persisted"),
        }
    }
    (lo as i64, hi as i64)
}

fn tried_from_cols(lo: i64, hi: i64) -> ServerSet {
    let (lo, hi) = (lo as u64, hi as u64);
    (0u16..128)
        .filter(|&i| {
            let word = if i < 64 { lo } else { hi };
            word & (1 << (i % 64)) != 0
        })
        .map(ServerIdx)
        .collect()
}

/// Convenience: per-job pending article counts, used by status displays and tests.
impl Store {
    /// `(pending, done, failed)` article counts of a job.
    pub fn article_counts(&self, nzo_id: &NzoId) -> Result<(u64, u64, u64)> {
        self.read(|conn| {
            let mut counts: BTreeMap<i64, i64> = BTreeMap::new();
            let mut st = conn.prepare(
                "SELECT a.state, COUNT(*) FROM articles a JOIN job_files f ON f.id=a.file \
                 WHERE f.job=? GROUP BY a.state",
            )?;
            for r in st.query_map([nzo_id.as_str()], |r| Ok((r.get(0)?, r.get(1)?)))? {
                let (s, c) = r?;
                counts.insert(s, c);
            }
            let g = |s| to_u64(counts.get(&s).copied().unwrap_or(0));
            Ok((g(0), g(1), g(2)))
        })
    }
}
