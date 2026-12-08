//! Statistics (bpsmeter replacement): per-server per-day bytes and article counters, plus
//! the persisted quota state.
//!
//! sabnzbd keeps separate day/week/month/grand dictionaries that reset at period boundaries.
//! Here only one row per `(server, local day)` is stored; periods are *derived* by summing days
//! since a boundary the caller computes in local time ([`Periods`]). Resets therefore cannot
//! drift or be lost, and the `daily` timeline for `server_stats` is the raw data. Live speed
//! smoothing stays in memory in the engine.

use std::collections::BTreeMap;

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::db::{Store, to_i64, to_u64};
use crate::error::Result;
use crate::kv::keys;

/// Counters to add to a `(server, day)` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatDelta {
    /// Server name.
    pub server: String,
    /// Local date `YYYY-MM-DD`.
    pub day: String,
    /// Bytes downloaded.
    pub bytes: u64,
    /// Articles tried.
    pub tried: u64,
    /// Articles that failed (not found on this server).
    pub failed: u64,
}

/// Period boundaries in local time, as `YYYY-MM-DD` strings (inclusive lower bounds).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Periods {
    /// Today.
    pub today: String,
    /// Monday of this week.
    pub week_start: String,
    /// First day of this month.
    pub month_start: String,
}

/// Per-server numbers for the `server_stats` API.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerStats {
    /// All-time bytes.
    pub total: u64,
    /// Bytes since the month start.
    pub month: u64,
    /// Bytes since the week start.
    pub week: u64,
    /// Bytes today.
    pub day: u64,
    /// Bytes per day.
    pub daily: BTreeMap<String, u64>,
    /// Articles tried per day.
    pub articles_tried: BTreeMap<String, u64>,
    /// Articles failed per day.
    pub articles_failed: BTreeMap<String, u64>,
}

/// Result of [`Store::server_stats`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatsSummary {
    /// Overall all-time bytes.
    pub total: u64,
    /// Overall since month start.
    pub month: u64,
    /// Overall since week start.
    pub week: u64,
    /// Overall today.
    pub day: u64,
    /// Per server, keyed by server name.
    pub servers: BTreeMap<String, ServerStats>,
}

/// Persisted quota state (see engine spec section 8.4).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaState {
    /// Configured quota in bytes (0 = none).
    pub quota: u64,
    /// Bytes left in the current period (may go negative).
    pub left: i64,
    /// Unix time of the next reset.
    pub reset_at: i64,
    /// Highest usage notification already sent (0, 75, 90 or 100).
    pub notified: u8,
}

impl Store {
    /// Add counters to `(server, day)` rows in one transaction.
    pub fn stats_add(&self, deltas: &[StatDelta]) -> Result<()> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            {
                let mut st = tx.prepare_cached(
                    "INSERT INTO server_daily (server, day, bytes, tried, failed) VALUES (?1,?2,?3,?4,?5) \
                     ON CONFLICT(server, day) DO UPDATE SET bytes=bytes+excluded.bytes, \
                     tried=tried+excluded.tried, failed=failed+excluded.failed",
                )?;
                for d in deltas {
                    st.execute(params![d.server, d.day, to_i64(d.bytes), to_i64(d.tried), to_i64(d.failed)])?;
                }
            }
            tx.commit()?;
            Ok(())
        })
    }

    /// Per-server and overall totals for `server_stats`.
    pub fn server_stats(&self, p: &Periods) -> Result<StatsSummary> {
        self.read(|conn| {
            let mut st = conn.prepare(
                "SELECT server, day, bytes, tried, failed FROM server_daily ORDER BY server, day",
            )?;
            let mut rows = st.query([])?;
            let mut out = StatsSummary::default();
            while let Some(r) = rows.next()? {
                let server: String = r.get(0)?;
                let day: String = r.get(1)?;
                let (bytes, tried, failed) =
                    (to_u64(r.get(2)?), to_u64(r.get(3)?), to_u64(r.get(4)?));
                let s = out.servers.entry(server).or_default();
                s.total += bytes;
                out.total += bytes;
                if day >= p.month_start {
                    s.month += bytes;
                    out.month += bytes;
                }
                if day >= p.week_start {
                    s.week += bytes;
                    out.week += bytes;
                }
                if day == p.today {
                    s.day += bytes;
                    out.day += bytes;
                }
                s.daily.insert(day.clone(), bytes);
                s.articles_tried.insert(day.clone(), tried);
                s.articles_failed.insert(day, failed);
            }
            Ok(out)
        })
    }

    /// All-time bytes downloaded from one server (used by the server quota check).
    pub fn server_total_bytes(&self, server: &str) -> Result<u64> {
        self.read(|conn| {
            let v: i64 = conn.query_row(
                "SELECT COALESCE(SUM(bytes),0) FROM server_daily WHERE server=?",
                [server],
                |r| r.get(0),
            )?;
            Ok(to_u64(v))
        })
    }

    /// Forget a server's statistics.
    pub fn stats_clear_server(&self, server: &str) -> Result<usize> {
        self.write(|conn| Ok(conn.execute("DELETE FROM server_daily WHERE server=?", [server])?))
    }

    /// Rename a server's statistics (rows of the new name are merged).
    pub fn stats_rename_server(&self, old: &str, new: &str) -> Result<()> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            tx.execute(
                "INSERT INTO server_daily (server, day, bytes, tried, failed) \
                 SELECT ?2, day, bytes, tried, failed FROM server_daily WHERE server=?1 \
                 ON CONFLICT(server, day) DO UPDATE SET bytes=bytes+excluded.bytes, \
                 tried=tried+excluded.tried, failed=failed+excluded.failed",
                [old, new],
            )?;
            tx.execute("DELETE FROM server_daily WHERE server=?", [old])?;
            tx.commit()?;
            Ok(())
        })
    }

    /// Current quota state, if ever saved.
    pub fn quota_state(&self) -> Result<Option<QuotaState>> {
        self.kv_get_json(keys::QUOTA)
    }

    /// Save the quota state.
    pub fn set_quota_state(&self, q: &QuotaState) -> Result<()> {
        self.kv_set_json(keys::QUOTA, q)
    }
}
