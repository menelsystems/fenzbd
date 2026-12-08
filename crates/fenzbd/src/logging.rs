//! Logging: `<log_dir>/sabnzbd.log` with size-based rotation (`max_log_size`, `log_backups`)
//! in sabnzbd's line format, plus optional console output.
//!
//! sabnzbd rotates by size (Python's `RotatingFileHandler`), so we do too; `tracing-appender`
//! only rotates by time. The writer is a small mutex-guarded file that renames
//! `sabnzbd.log` → `.1` → `.2` … when the next line would exceed the limit.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tracing::{Event, Level, Subscriber};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::format::Writer;
use tracing_subscriber::fmt::{FmtContext, FormatEvent, FormatFields, MakeWriter};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;

/// Name of the main log file.
pub const LOG_FILE: &str = "sabnzbd.log";

/// Logging settings derived from the ini and the command line.
#[derive(Debug, Clone)]
pub struct LogSettings {
    /// `log_level`: -1 off (errors only), 0 warnings, 1 info, 2 debug.
    pub level: i64,
    /// Folder for `sabnzbd.log`; `None` disables the file log.
    pub dir: Option<PathBuf>,
    /// Rotate when the file exceeds this many bytes.
    pub max_size: u64,
    /// Rotated files to keep.
    pub backups: u32,
    /// Also log to stderr.
    pub console: bool,
}

/// The `EnvFilter` directive for a sabnzbd log level. `RUST_LOG` wins when set.
#[must_use]
pub fn filter_for(level: i64) -> String {
    let base = match level {
        i64::MIN..=-1 => "error",
        0 => "warn",
        1 => "info",
        _ => "debug",
    };
    // Dependencies are noisy at debug; keep them at info.
    if base == "debug" {
        "info,fenzbd=debug,fenzbd_engine=debug,fenzbd_downloader=debug,fenzbd_postproc=debug,\
         fenzbd_services=debug,fenzbd_api=debug"
            .to_owned()
    } else {
        base.to_owned()
    }
}

/// Installs the global subscriber. Returns `false` if one was already installed (the
/// in-process test harness starts several apps).
pub fn init(settings: &LogSettings) -> io::Result<bool> {
    let filter = std::env::var("RUST_LOG")
        .ok()
        .and_then(|v| EnvFilter::try_new(v).ok())
        .unwrap_or_else(|| EnvFilter::new(filter_for(settings.level)));
    let file_layer = match &settings.dir {
        Some(dir) => {
            fs::create_dir_all(dir)?;
            let writer =
                RotatingFile::open(&dir.join(LOG_FILE), settings.max_size, settings.backups)?;
            Some(
                tracing_subscriber::fmt::layer()
                    .event_format(SabFormat)
                    .with_ansi(false)
                    .with_writer(writer),
            )
        }
        None => None,
    };
    let console_layer = settings.console.then(|| {
        tracing_subscriber::fmt::layer()
            .event_format(SabFormat)
            .with_writer(io::stderr)
    });
    Ok(tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(console_layer)
        .try_init()
        .is_ok())
}

/// sabnzbd's line format: `2024-01-31 12:00:00,123::INFO::[module:line] message`.
#[derive(Debug, Clone, Copy)]
pub struct SabFormat;

impl<S, N> FormatEvent<S, N> for SabFormat
where
    S: Subscriber + for<'a> LookupSpan<'a>,
    N: for<'a> FormatFields<'a> + 'static,
{
    fn format_event(
        &self,
        ctx: &FmtContext<'_, S, N>,
        mut writer: Writer<'_>,
        event: &Event<'_>,
    ) -> std::fmt::Result {
        let now = chrono::Local::now();
        let meta = event.metadata();
        let level = match *meta.level() {
            Level::ERROR => "ERROR",
            Level::WARN => "WARNING",
            Level::INFO => "INFO",
            Level::DEBUG | Level::TRACE => "DEBUG",
        };
        let module = meta
            .module_path()
            .and_then(|m| m.rsplit("::").next())
            .unwrap_or_else(|| meta.target());
        write!(
            writer,
            "{}::{level}::[{module}:{}] ",
            now.format("%Y-%m-%d %H:%M:%S,%3f"),
            meta.line().unwrap_or(0)
        )?;
        ctx.field_format().format_fields(writer.by_ref(), event)?;
        writeln!(writer)
    }
}

struct RotState {
    file: File,
    size: u64,
}

/// Size-rotating log file; cheap to clone.
#[derive(Clone)]
pub struct RotatingFile {
    path: PathBuf,
    max_size: u64,
    backups: u32,
    state: Arc<Mutex<RotState>>,
}

impl std::fmt::Debug for RotatingFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RotatingFile")
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

impl RotatingFile {
    /// Opens (appending) `path`.
    pub fn open(path: &Path, max_size: u64, backups: u32) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let size = file.metadata()?.len();
        Ok(Self {
            path: path.to_path_buf(),
            max_size: max_size.max(4096),
            backups: backups.max(1),
            state: Arc::new(Mutex::new(RotState { file, size })),
        })
    }

    fn backup_name(&self, n: u32) -> PathBuf {
        let mut s = self.path.as_os_str().to_owned();
        s.push(format!(".{n}"));
        PathBuf::from(s)
    }

    fn rotate(&self, st: &mut RotState) -> io::Result<()> {
        st.file.flush()?;
        let _ = fs::remove_file(self.backup_name(self.backups));
        for n in (1..self.backups).rev() {
            let from = self.backup_name(n);
            if from.exists() {
                fs::rename(&from, self.backup_name(n + 1))?;
            }
        }
        fs::rename(&self.path, self.backup_name(1))?;
        st.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)?;
        st.size = 0;
        Ok(())
    }

    fn write_line(&self, buf: &[u8]) -> io::Result<usize> {
        let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if st.size > 0 && st.size + buf.len() as u64 > self.max_size {
            // A failed rotation must not lose the line: keep writing to the old file.
            let _ = self.rotate(&mut st);
        }
        st.file.write_all(buf)?;
        st.size += buf.len() as u64;
        Ok(buf.len())
    }
}

impl Write for RotatingFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.write_line(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .file
            .flush()
    }
}

impl<'a> MakeWriter<'a> for RotatingFile {
    type Writer = RotatingFile;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
    }
}

/// Removes log files (`-c/--clean`).
pub fn clean(dir: &Path) {
    if let Ok(entries) = fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with("sabnzbd") && e.path().is_file() {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_by_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(LOG_FILE);
        let mut f = RotatingFile::open(&path, 4096, 2).unwrap();
        let line = vec![b'x'; 1000];
        for _ in 0..13 {
            f.write_all(&line).unwrap();
        }
        assert!(path.exists());
        assert!(dir.path().join("sabnzbd.log.1").exists());
        assert!(dir.path().join("sabnzbd.log.2").exists());
        assert!(!dir.path().join("sabnzbd.log.3").exists());
        assert!(fs::metadata(&path).unwrap().len() <= 4096);
    }

    #[test]
    fn levels() {
        assert_eq!(filter_for(-1), "error");
        assert_eq!(filter_for(0), "warn");
        assert_eq!(filter_for(1), "info");
        assert!(filter_for(2).contains("fenzbd=debug"));
    }
}
