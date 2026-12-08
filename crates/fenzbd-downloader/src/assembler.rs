//! Positional writes into sparse `.part` files with a bounded handle cache and a byte budget.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{AcquireError, OwnedSemaphorePermit, Semaphore};

/// Why a write failed.
#[derive(Debug)]
pub(crate) struct WriteError {
    pub(crate) reason: String,
    pub(crate) disk_full: bool,
}

impl WriteError {
    fn from_io(path: &Path, e: &io::Error) -> Self {
        Self {
            reason: format!("{}: {e}", path.display()),
            disk_full: is_disk_full(e),
        }
    }
}

pub(crate) fn is_disk_full(e: &io::Error) -> bool {
    if e.kind() == io::ErrorKind::StorageFull {
        return true;
    }
    // ENOSPC on unix, ERROR_DISK_FULL / ERROR_HANDLE_DISK_FULL on windows.
    #[cfg(unix)]
    {
        e.raw_os_error() == Some(28)
    }
    #[cfg(windows)]
    {
        matches!(e.raw_os_error(), Some(112 | 39))
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// How many closed paths are remembered (to refuse late writes).
const MAX_TOMBSTONES: usize = 8192;

#[derive(Debug, Default)]
struct HandleCache {
    open: HashMap<PathBuf, (Arc<File>, u64)>,
    /// Files this assembler has created (and not closed): reopening after an LRU eviction
    /// must not create them again.
    created: HashSet<PathBuf>,
    /// Recently closed files: late writes fail instead of resurrecting them.
    closed: HashSet<PathBuf>,
    closed_order: VecDeque<PathBuf>,
    tick: u64,
}

#[derive(Debug)]
pub(crate) struct Assembler {
    cache: Mutex<HandleCache>,
    max_open: usize,
    budget: Arc<Semaphore>,
    budget_bytes: u32,
}

#[cfg(unix)]
fn write_all_at(f: &File, buf: &[u8], offset: u64) -> io::Result<()> {
    use std::os::unix::fs::FileExt;
    f.write_all_at(buf, offset)
}

#[cfg(windows)]
fn write_all_at(f: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !buf.is_empty() {
        let n = f.seek_write(buf, offset)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

impl Assembler {
    /// `write_budget_bytes` is clamped to `1..=u32::MAX`.
    pub(crate) fn new(write_budget_bytes: usize, max_open_files: usize) -> Self {
        let budget_bytes = u32::try_from(write_budget_bytes).unwrap_or(u32::MAX).max(1);
        Self {
            cache: Mutex::default(),
            max_open: max_open_files.max(1),
            budget: Arc::new(Semaphore::new(budget_bytes as usize)),
            budget_bytes,
        }
    }

    /// Reserve `len` bytes of the in-flight budget, waiting while the disk is behind.
    pub(crate) async fn acquire(&self, len: usize) -> Result<OwnedSemaphorePermit, AcquireError> {
        let n = u32::try_from(len)
            .unwrap_or(u32::MAX)
            .clamp(1, self.budget_bytes);
        Arc::clone(&self.budget).acquire_many_owned(n).await
    }

    /// Wait until every outstanding write has finished (all permits are free). Only call
    /// this once nothing acquires permits any more (producers stopped); it would otherwise
    /// race with them for the budget.
    pub(crate) async fn drain(&self) {
        let _ = self.budget.acquire_many(self.budget_bytes).await;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HandleCache> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Cached handle for `path`. The file is created (with parents) only by the first write
    /// to a path; later reopenings and writes after `close` never create anything.
    /// Blocking IO happens outside the cache lock.
    fn handle(&self, path: &Path) -> io::Result<Arc<File>> {
        let create = {
            let mut c = self.lock();
            c.tick += 1;
            let tick = c.tick;
            if let Some((f, t)) = c.open.get_mut(path) {
                *t = tick;
                return Ok(Arc::clone(f));
            }
            !c.created.contains(path) && !c.closed.contains(path)
        };
        if create && let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let f = Arc::new(
            OpenOptions::new()
                .create(create)
                .write(true)
                .truncate(false)
                .open(path)?,
        );
        let mut c = self.lock();
        let tick = c.tick;
        if let Some((existing, t)) = c.open.get_mut(path) {
            // Lost a race with another writer of the same file; share its handle.
            *t = tick;
            return Ok(Arc::clone(existing));
        }
        if create {
            c.created.insert(path.to_path_buf());
        }
        if c.open.len() >= self.max_open
            && let Some(oldest) = c
                .open
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(p, _)| p.clone())
        {
            c.open.remove(&oldest);
        }
        c.open.insert(path.to_path_buf(), (Arc::clone(&f), tick));
        Ok(f)
    }

    /// Write `data` at `offset` of `path` on the blocking pool.
    pub(crate) async fn write(
        self: &Arc<Self>,
        path: PathBuf,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<(), WriteError> {
        let this = Arc::clone(self);
        let joined = tokio::task::spawn_blocking(move || {
            let f = this
                .handle(&path)
                .map_err(|e| WriteError::from_io(&path, &e))?;
            write_all_at(&f, &data, offset).map_err(|e| WriteError::from_io(&path, &e))
        })
        .await;
        joined.unwrap_or_else(|e| {
            Err(WriteError {
                reason: format!("write task failed: {e}"),
                disk_full: false,
            })
        })
    }

    /// Flush, fsync and forget the handle for `path`. Afterwards writes to `path` fail with
    /// `NotFound` rather than recreating it.
    pub(crate) async fn close(self: &Arc<Self>, path: PathBuf) -> io::Result<()> {
        let this = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let cached = {
                let mut c = this.lock();
                c.created.remove(&path);
                if c.closed.insert(path.clone()) {
                    c.closed_order.push_back(path.clone());
                    if c.closed_order.len() > MAX_TOMBSTONES
                        && let Some(old) = c.closed_order.pop_front()
                    {
                        c.closed.remove(&old);
                    }
                }
                c.open.remove(&path).map(|(f, _)| f)
            };
            let f = match cached {
                Some(f) => f,
                None => match OpenOptions::new().write(true).open(&path) {
                    Ok(f) => Arc::new(f),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
                    Err(e) => return Err(e),
                },
            };
            f.sync_all()
        })
        .await
        .map_err(io::Error::other)?
    }

    #[cfg(test)]
    fn open_handles(&self) -> usize {
        self.lock().open.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn positional_writes_and_lru() {
        let dir = tempfile::tempdir().unwrap();
        let asm = Arc::new(Assembler::new(1 << 20, 2));
        let p = |n: &str| dir.path().join("sub").join(n);
        asm.write(p("a"), 5, b"world".to_vec()).await.unwrap();
        asm.write(p("a"), 0, b"hello".to_vec()).await.unwrap();
        asm.write(p("b"), 0, b"x".to_vec()).await.unwrap();
        asm.write(p("c"), 0, b"y".to_vec()).await.unwrap();
        assert_eq!(asm.open_handles(), 2);
        // Evicted handle reopens without truncating.
        asm.write(p("a"), 10, b"!".to_vec()).await.unwrap();
        asm.close(p("a")).await.unwrap();
        assert_eq!(std::fs::read(p("a")).unwrap(), b"helloworld!");
        asm.close(p("missing")).await.unwrap();
    }

    #[tokio::test]
    async fn no_resurrection_after_close_or_eviction() {
        let dir = tempfile::tempdir().unwrap();
        let asm = Arc::new(Assembler::new(1 << 20, 1));
        let a = dir.path().join("d").join("a");
        let b = dir.path().join("d").join("b");
        asm.write(a.clone(), 0, b"1".to_vec()).await.unwrap();
        asm.write(b.clone(), 0, b"2".to_vec()).await.unwrap(); // evicts `a`
        std::fs::remove_file(&a).unwrap();
        // Reopening an evicted file must not recreate it.
        assert!(asm.write(a.clone(), 0, b"x".to_vec()).await.is_err());
        // Nor after close.
        asm.close(b.clone()).await.unwrap();
        std::fs::remove_dir_all(dir.path().join("d")).unwrap();
        let err = asm.write(b.clone(), 0, b"x".to_vec()).await.unwrap_err();
        assert!(!err.disk_full);
        assert!(!dir.path().join("d").exists());
    }

    #[test]
    fn disk_full_detection() {
        assert!(is_disk_full(&io::Error::from(io::ErrorKind::StorageFull)));
        assert!(!is_disk_full(&io::Error::from(io::ErrorKind::NotFound)));
        #[cfg(unix)]
        assert!(is_disk_full(&io::Error::from_raw_os_error(28)));
    }

    #[tokio::test]
    async fn budget_backpressure() {
        let asm = Arc::new(Assembler::new(100, 1));
        let p1 = asm.acquire(80).await.unwrap();
        let a2 = Arc::clone(&asm);
        let t = tokio::spawn(async move { a2.acquire(80).await });
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(!t.is_finished());
        drop(p1);
        drop(t.await.unwrap().unwrap());
        asm.drain().await;
    }
}
