//! Connection management and versioned migrations.
//!
//! # Connection strategy
//!
//! A [`Store`] holds a **writer** connection behind a `std::sync::Mutex` and, for file-backed
//! databases, one extra **reader** connection behind its own mutex. SQLite allows only one
//! writer at a time anyway, so a pool of writers buys nothing; the dedicated reader (WAL mode)
//! lets API queries (history listings, stats) run while the engine commits a large batch,
//! instead of queueing behind it. All calls are synchronous and short; the async core wraps
//! them in `spawn_blocking`. In-memory databases are private to a connection, so they use the
//! writer for reads too.

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use crate::error::{Error, Result};

/// Embedded migrations, applied in order. `PRAGMA user_version` == number applied.
const MIGRATIONS: &[&str] = &[include_str!("migrations/001_init.sql")];

/// Highest schema version this build understands.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

#[derive(Debug)]
struct Inner {
    writer: Mutex<Connection>,
    reader: Option<Mutex<Connection>>,
}

/// Handle to the persistence layer. Cheap to clone; all clones share the same connections.
#[derive(Debug, Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

fn configure(conn: &Connection) -> Result<()> {
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    conn.pragma_update(None, "temp_store", "MEMORY")?;
    Ok(())
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let found: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
    if found > SCHEMA_VERSION {
        return Err(Error::UnsupportedSchema {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    for (idx, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let version = idx as i64 + 1;
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", version)?;
        tx.commit()?;
        tracing::info!(version, "applied store migration");
    }
    Ok(())
}

impl Store {
    /// Open (creating if needed) the database at `path`, enabling WAL and applying migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let mut writer = Connection::open(path)?;
        // `journal_mode` returns a row, so it cannot go through `pragma_update`.
        writer.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
        configure(&writer)?;
        migrate(&mut writer)?;
        let reader = Connection::open(path)?;
        configure(&reader)?;
        Ok(Self {
            inner: Arc::new(Inner {
                writer: Mutex::new(writer),
                reader: Some(Mutex::new(reader)),
            }),
        })
    }

    /// A private in-memory database (for tests).
    pub fn open_in_memory() -> Result<Self> {
        let mut writer = Connection::open_in_memory()?;
        configure(&writer)?;
        migrate(&mut writer)?;
        Ok(Self {
            inner: Arc::new(Inner {
                writer: Mutex::new(writer),
                reader: None,
            }),
        })
    }

    /// The schema version of the open database.
    pub fn schema_version(&self) -> Result<i64> {
        self.read(|c| Ok(c.pragma_query_value(None, "user_version", |r| r.get(0))?))
    }

    /// Run `f` with the writer connection. Use `conn.transaction()` inside for atomicity;
    /// an error return drops the transaction, rolling it back.
    pub(crate) fn write<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        let mut guard = self.inner.writer.lock().map_err(|_| Error::Poisoned)?;
        f(&mut guard)
    }

    /// Run `f` with the reader connection (or the writer for in-memory stores).
    pub(crate) fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        match &self.inner.reader {
            Some(r) => {
                let guard = r.lock().map_err(|_| Error::Poisoned)?;
                f(&guard)
            }
            None => {
                let guard = self.inner.writer.lock().map_err(|_| Error::Poisoned)?;
                f(&guard)
            }
        }
    }
}

/// `u64` -> SQLite integer (saturating at `i64::MAX`).
pub(crate) fn to_i64(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

/// SQLite integer -> `u64` (negative values clamp to 0).
pub(crate) fn to_u64(v: i64) -> u64 {
    u64::try_from(v).unwrap_or(0)
}

/// Wrap a domain decoding failure so it can be returned from a row mapper.
pub(crate) fn conv_err(
    idx: usize,
    e: impl Into<Box<dyn std::error::Error + Send + Sync>>,
) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(idx, rusqlite::types::Type::Text, e.into())
}
