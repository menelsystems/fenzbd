//! Key/value table for miscellaneous persisted state, with typed helpers.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::db::Store;
use crate::error::Result;

/// Well-known keys, so callers do not scatter string literals.
pub mod keys {
    /// `"1"` when the downloader was paused at shutdown (preserve paused state).
    pub const PAUSED: &str = "downloader.paused";
    /// Speed limit override in bytes/s (`0` = unlimited).
    pub const SPEED_LIMIT: &str = "downloader.speed_limit";
    /// Unix time of the last version check.
    pub const LAST_VERSION_CHECK: &str = "version.last_check";
    /// Latest release version string seen.
    pub const LATEST_VERSION: &str = "version.latest";
    /// Quota state (JSON, see [`crate::QuotaState`]).
    pub const QUOTA: &str = "quota.state";
    /// Monotonic counter bumped whenever history changes (`last_history_update`).
    pub const HISTORY_UPDATED: &str = "history.last_update";
}

impl Store {
    /// Raw string value.
    pub fn kv_get(&self, key: &str) -> Result<Option<String>> {
        self.read(|conn| {
            Ok(conn
                .query_row("SELECT value FROM kv WHERE key=?", [key], |r| r.get(0))
                .optional()?)
        })
    }

    /// Set a raw string value.
    pub fn kv_set(&self, key: &str, value: &str) -> Result<()> {
        self.write(|conn| {
            conn.execute(
                "INSERT INTO kv (key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, value],
            )?;
            Ok(())
        })
    }

    /// Remove a key; returns whether it existed.
    pub fn kv_delete(&self, key: &str) -> Result<bool> {
        self.write(|conn| Ok(conn.execute("DELETE FROM kv WHERE key=?", [key])? > 0))
    }

    /// Integer value; non-numeric content reads as `None`.
    pub fn kv_get_i64(&self, key: &str) -> Result<Option<i64>> {
        Ok(self.kv_get(key)?.and_then(|v| v.parse().ok()))
    }

    /// Store an integer.
    pub fn kv_set_i64(&self, key: &str, value: i64) -> Result<()> {
        self.kv_set(key, &value.to_string())
    }

    /// Boolean value (`"1"`/`"true"` are true).
    pub fn kv_get_bool(&self, key: &str) -> Result<Option<bool>> {
        Ok(self
            .kv_get(key)?
            .map(|v| matches!(v.as_str(), "1" | "true")))
    }

    /// Store a boolean as `"1"`/`"0"`.
    pub fn kv_set_bool(&self, key: &str, value: bool) -> Result<()> {
        self.kv_set(key, if value { "1" } else { "0" })
    }

    /// Decode a JSON value.
    pub fn kv_get_json<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        match self.kv_get(key)? {
            Some(s) => Ok(Some(serde_json::from_str(&s)?)),
            None => Ok(None),
        }
    }

    /// Store a value as JSON.
    pub fn kv_set_json<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        self.kv_set(key, &serde_json::to_string(value)?)
    }

    /// Atomically increment an integer counter (starting from 0) and return the new value.
    pub fn kv_incr(&self, key: &str) -> Result<i64> {
        self.write(|conn| {
            let tx = conn.transaction()?;
            let cur: i64 = tx
                .query_row("SELECT value FROM kv WHERE key=?", [key], |r| {
                    r.get::<_, String>(0)
                })
                .optional()?
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            let next = cur + 1;
            tx.execute(
                "INSERT INTO kv (key, value) VALUES (?1, ?2) \
                 ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                params![key, next.to_string()],
            )?;
            tx.commit()?;
            Ok(next)
        })
    }
}
