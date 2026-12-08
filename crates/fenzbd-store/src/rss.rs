//! RSS dedupe store: per-feed seen items keyed by `(feed, url)`.
//!
//! The filter engine lives in `fenzbd-services`; this repository only persists the state
//! machine results (`G`ood / `B`ad / `D`ownloaded / e`X`pired) and implements the queries and
//! maintenance the reader needs.

use std::collections::HashSet;

use rusqlite::types::Value;
use rusqlite::{OptionalExtension, Row, params, params_from_iter};

use crate::db::{Store, conv_err, to_i64, to_u64};
use crate::error::Result;
use crate::model::{RssItem, RssState};

/// Seconds after which expired/downloaded items that left the feed are purged (7 days).
pub const RSS_RETENTION_SECS: i64 = 7 * 86_400;

/// Filter for [`Store::rss_items`].
#[derive(Debug, Clone, Default)]
pub struct RssQuery {
    /// Only this feed.
    pub feed: Option<String>,
    /// Title search in sabnzbd syntax.
    pub search: Option<String>,
    /// Only these states (empty = any).
    pub states: Vec<RssState>,
    /// List archived (hidden) items instead of visible ones.
    pub archived: bool,
}

const COLS: &str = "feed, state, title, url, infourl, category, cat, pp, script, priority, season, \
    episode, size, rule, age, initial_scan, seen_at, downloaded_at, archived_at";

fn from_row(row: &Row<'_>) -> rusqlite::Result<RssItem> {
    let state: String = row.get(1)?;
    Ok(RssItem {
        feed: row.get(0)?,
        state: RssState::from_code(&state)
            .ok_or_else(|| conv_err(1, crate::Error::Corrupt(format!("rss state {state:?}"))))?,
        title: row.get(2)?,
        url: row.get(3)?,
        infourl: row.get(4)?,
        category: row.get(5)?,
        cat: row.get(6)?,
        pp: row.get(7)?,
        script: row.get(8)?,
        priority: row.get(9)?,
        season: row.get(10)?,
        episode: row.get(11)?,
        size: to_u64(row.get(12)?),
        rule: row.get(13)?,
        age: row.get(14)?,
        initial_scan: row.get(15)?,
        seen_at: row.get(16)?,
        downloaded_at: row.get(17)?,
        archived_at: row.get(18)?,
    })
}

impl Store {
    /// Insert or update an item by `(feed, url)`. `downloaded_at` / `archived_at` are
    /// preserved when the new value is `None`.
    pub fn rss_upsert(&self, item: &RssItem) -> Result<()> {
        self.write(|conn| {
            conn.prepare_cached(&format!(
                "INSERT INTO rss ({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19) \
                 ON CONFLICT(feed, url) DO UPDATE SET state=excluded.state, title=excluded.title, \
                 infourl=excluded.infourl, category=excluded.category, cat=excluded.cat, pp=excluded.pp, \
                 script=excluded.script, priority=excluded.priority, season=excluded.season, \
                 episode=excluded.episode, size=excluded.size, rule=excluded.rule, age=excluded.age, \
                 initial_scan=excluded.initial_scan, seen_at=excluded.seen_at, \
                 downloaded_at=COALESCE(excluded.downloaded_at, rss.downloaded_at), \
                 archived_at=COALESCE(excluded.archived_at, rss.archived_at)"
            ))?
            .execute(params![
                item.feed,
                item.state.code(),
                item.title,
                item.url,
                item.infourl,
                item.category,
                item.cat,
                item.pp,
                item.script,
                item.priority,
                item.season,
                item.episode,
                to_i64(item.size),
                item.rule,
                item.age,
                item.initial_scan,
                item.seen_at,
                item.downloaded_at,
                item.archived_at,
            ])?;
            Ok(())
        })
    }

    /// Fetch one item.
    pub fn rss_get(&self, feed: &str, url: &str) -> Result<Option<RssItem>> {
        self.read(|conn| {
            Ok(conn
                .query_row(
                    &format!("SELECT {COLS} FROM rss WHERE feed=? AND url=?"),
                    [feed, url],
                    from_row,
                )
                .optional()?)
        })
    }

    /// Whether any row exists for the feed (false on the very first scan).
    pub fn rss_has_feed(&self, feed: &str) -> Result<bool> {
        self.read(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM rss WHERE feed=?)",
                [feed],
                |r| r.get(0),
            )?)
        })
    }

    /// List items, ordered like the UI: `downloaded_at DESC, age DESC`.
    pub fn rss_items(&self, q: &RssQuery) -> Result<Vec<RssItem>> {
        self.read(|conn| {
            let mut sql = format!(
                "SELECT {COLS} FROM rss WHERE archived_at IS {}NULL",
                if q.archived { "NOT " } else { "" }
            );
            let mut args: Vec<Value> = Vec::new();
            if let Some(s) = &q.search {
                sql.push_str(" AND title LIKE ?");
                args.push(Value::Text(crate::history::convert_search(Some(s))));
            }
            if let Some(f) = &q.feed {
                sql.push_str(" AND feed = ?");
                args.push(Value::Text(f.clone()));
            }
            if !q.states.is_empty() {
                let conds = vec!["state = ?"; q.states.len()].join(" OR ");
                sql.push_str(&format!(" AND ({conds})"));
                args.extend(q.states.iter().map(|s| Value::Text(s.code().to_owned())));
            }
            sql.push_str(" ORDER BY downloaded_at DESC, age DESC, id DESC");
            let mut st = conn.prepare(&sql)?;
            Ok(st
                .query_map(params_from_iter(args.iter()), from_row)?
                .collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Mark an item downloaded (`state = D`, `downloaded_at = now`).
    pub fn rss_flag_downloaded(&self, feed: &str, url: &str, now: i64) -> Result<bool> {
        self.write(|conn| {
            Ok(conn.execute(
                "UPDATE rss SET state='D', downloaded_at=? WHERE feed=? AND url=?",
                params![now, feed, url],
            )? > 0)
        })
    }

    /// Hide a feed's downloaded items from the UI (`archived_at = now`).
    pub fn rss_clear_downloaded(&self, feed: &str, now: i64) -> Result<usize> {
        self.write(|conn| {
            Ok(conn.execute(
                "UPDATE rss SET archived_at=? WHERE feed=? AND state='D'",
                params![now, feed],
            )?)
        })
    }

    /// Duplicate check across a feed set: same title, different URL, size within +/-5%
    /// (sizes of 0 only match 0) in any feed row.
    pub fn rss_is_duplicate(&self, title: &str, url: &str, size: u64) -> Result<bool> {
        self.read(|conn| {
            let lo = to_i64(size) - to_i64(size) / 20;
            let hi = to_i64(size) + to_i64(size) / 20;
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM rss WHERE title=?1 AND url != ?2 AND size BETWEEN ?3 AND ?4)",
                params![title, url, lo, hi],
                |r| r.get(0),
            )?)
        })
    }

    /// End-of-scan maintenance (`remove_obsolete`): refresh `seen_at` for URLs still in the
    /// feed, mark other `G`/`B` rows `X`, and purge `X`/`D` rows not seen for
    /// [`RSS_RETENTION_SECS`]. Returns the number of purged rows.
    pub fn rss_remove_obsolete(
        &self,
        feed: &str,
        current_urls: &[String],
        now: i64,
    ) -> Result<usize> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let current: HashSet<&str> = current_urls.iter().map(String::as_str).collect();
            let rows: Vec<(i64, String)> = {
                let mut st = tx.prepare("SELECT id, url FROM rss WHERE feed=?")?;
                st.query_map([feed], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<_>>()?
            };
            {
                let mut seen = tx.prepare_cached("UPDATE rss SET seen_at=? WHERE id=?")?;
                let mut exp = tx
                    .prepare_cached("UPDATE rss SET state='X' WHERE id=? AND state IN ('G','B')")?;
                for (id, url) in &rows {
                    if current.contains(url.as_str()) {
                        seen.execute(params![now, id])?;
                    } else {
                        exp.execute([id])?;
                    }
                }
            }
            let purged = tx.execute(
                "DELETE FROM rss WHERE feed=? AND state IN ('X','D') AND seen_at < ?",
                params![feed, now - RSS_RETENTION_SECS],
            )?;
            tx.commit()?;
            Ok(purged)
        })
    }

    /// Rename a feed, replacing any rows that already exist under the new name.
    pub fn rss_rename_feed(&self, old: &str, new: &str) -> Result<()> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM rss WHERE feed=?", [new])?;
            tx.execute("UPDATE rss SET feed=? WHERE feed=?", [new, old])?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Delete all rows of a feed.
    pub fn rss_clear_feed(&self, feed: &str) -> Result<usize> {
        self.write(|conn| Ok(conn.execute("DELETE FROM rss WHERE feed=?", [feed])?))
    }

    /// Delete rows of every feed not in `keep` (startup cleanup of removed feeds).
    pub fn rss_purge_removed_feeds(&self, keep: &[String]) -> Result<usize> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let feeds: Vec<String> = {
                let mut st = tx.prepare("SELECT DISTINCT feed FROM rss")?;
                st.query_map([], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            let mut n = 0;
            for f in feeds.iter().filter(|f| !keep.contains(f)) {
                n += tx.execute("DELETE FROM rss WHERE feed=?", [f])?;
            }
            tx.commit()?;
            Ok(n)
        })
    }
}
