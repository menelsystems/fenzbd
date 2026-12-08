//! Positional writes into sparse `.part` files with a bounded handle cache and a byte budget.

use std::collections::HashMap;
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

#[derive(Debug, Default)]
struct HandleCache {
    map: HashMap<PathBuf, (Arc<File>, u64)>,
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

    /// Wait until every outstanding write has finished (all permits are free).
    pub(crate) async fn drain(&self) {
        let _ = self.budget.acquire_many(self.budget_bytes).await;
    }

    fn handle(&self, path: &Path) -> io::Result<Arc<File>> {
        let mut c = self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        c.tick += 1;
        let tick = c.tick;
        if let Some((f, t)) = c.map.get_mut(path) {
            *t = tick;
            return Ok(Arc::clone(f));
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let f = Arc::new(
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(false)
                .open(path)?,
        );
        if c.map.len() >= self.max_open
            && let Some(oldest) = c
                .map
                .iter()
                .min_by_key(|(_, (_, t))| *t)
                .map(|(p, _)| p.clone())
        {
            c.map.remove(&oldest);
        }
        c.map.insert(path.to_path_buf(), (Arc::clone(&f), tick));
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

    /// Flush, fsync and forget the handle for `path`.
    pub(crate) async fn close(self: &Arc<Self>, path: PathBuf) -> io::Result<()> {
        let this = Arc::clone(self);
        tokio::task::spawn_blocking(move || {
            let cached = this
                .cache
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .map
                .remove(&path)
                .map(|(f, _)| f);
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
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .map
            .len()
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
