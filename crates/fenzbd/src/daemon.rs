//! `-d/--daemon` on Unix: detach from the terminal the way sabnzbd's `daemonize` does (double
//! fork, `setsid`, umask 077, stdin from `/dev/null`, stdout/stderr to
//! `<log_dir>/sabnzbd.error.log`).
//!
//! This must run **before** the tokio runtime is built: forking a process that already has
//! runtime threads is unsound. The fork itself is done by the `daemonize` crate (safe API).
//!
//! The original process waits until the daemon has written its pid file (which happens after
//! the web server is listening), then exits 0, so systemd `Type=forking` with `PIDFile=` sees a
//! ready service. Without `--pid`/`--pidfile` it exits right after the fork.

use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result};
use fenzbd_config::{ConfigStore, PathRoots};

use crate::cli::Options;

/// What the waiting parent watches for.
enum PidTarget {
    File(PathBuf),
    /// `--pid <dir>`: the name depends on the port the daemon ends up on.
    Dir(PathBuf),
}

fn absolute(p: &Path) -> PathBuf {
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Makes every path argument absolute (the daemon changes its working directory).
fn absolutize(opts: &mut Options) {
    if let Some(f) = &opts.config_file {
        opts.config_file = Some(fenzbd_config::evaluate_ini_path(f));
    }
    for p in [&mut opts.pidfile, &mut opts.pid_dir] {
        if let Some(v) = p.as_ref() {
            *p = Some(absolute(v));
        }
    }
    for n in &mut opts.nzbs {
        *n = absolute(n);
    }
}

fn error_log(log_dir: &Path, max_size: u64) -> Result<File> {
    fs::create_dir_all(log_dir)
        .with_context(|| format!("cannot create log folder {}", log_dir.display()))?;
    let path = log_dir.join("sabnzbd.error.log");
    let truncate = fs::metadata(&path).is_ok_and(|m| m.len() > max_size);
    let mut o = OpenOptions::new();
    o.create(true);
    if truncate {
        o.write(true).truncate(true);
    } else {
        o.append(true);
    }
    o.open(&path)
        .with_context(|| format!("cannot open {}", path.display()))
}

fn pid_written(target: &PidTarget, since: SystemTime) -> bool {
    let fresh = |p: &Path| {
        fs::metadata(p)
            .and_then(|m| m.modified())
            .is_ok_and(|t| t >= since)
            && fs::read_to_string(p).is_ok_and(|s| s.trim().parse::<u32>().is_ok())
    };
    match target {
        PidTarget::File(p) => fresh(p),
        PidTarget::Dir(d) => fs::read_dir(d).is_ok_and(|rd| {
            rd.flatten().any(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.starts_with("sabnzbd-") && n.ends_with(".pid") && fresh(&e.path())
            })
        }),
    }
}

/// Detaches. Returns in the daemon; the original process exits here.
///
/// # Errors
/// When the configuration or log folder cannot be prepared or the fork fails (reported by the
/// original process before it exits).
pub fn daemonize(opts: &mut Options) -> Result<()> {
    absolutize(opts);
    let roots = match &opts.config_file {
        Some(ini) => PathRoots::for_ini(ini),
        None => fenzbd_config::default_roots().context("cannot determine the home directory")?,
    };
    if let Some(dir) = roots.ini.parent() {
        fs::create_dir_all(dir)?;
    }
    let cfg = ConfigStore::open(roots.ini.clone())
        .with_context(|| format!("cannot load {}", roots.ini.display()))?
        .get();
    let paths = cfg.resolved_paths(&roots);
    let max = u64::try_from(cfg.logging.max_log_size).unwrap_or(5 << 20);
    let out = error_log(&paths.log_dir, max)?;
    let err = out.try_clone()?;

    let target = match (&opts.pidfile, &opts.pid_dir) {
        (Some(f), _) => Some(PidTarget::File(f.clone())),
        (None, Some(d)) => Some(PidTarget::Dir(d.clone())),
        (None, None) => None,
    };
    if let Some(PidTarget::File(f)) = &target {
        // A stale file must not be mistaken for the new daemon's.
        let _ = fs::remove_file(f);
    }
    let started = SystemTime::now();
    let workdir = roots
        .ini
        .parent()
        .map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
    match daemonize::Daemonize::new()
        .working_directory(&workdir)
        .umask(0o077)
        .stdout(out)
        .stderr(err)
        .execute()
    {
        daemonize::Outcome::Child(Ok(_)) => Ok(()),
        daemonize::Outcome::Child(Err(e)) => {
            // stderr already points at the error log.
            Err(anyhow::anyhow!("daemonize failed: {e}"))
        }
        daemonize::Outcome::Parent(Err(e)) => Err(anyhow::anyhow!("cannot fork: {e}")),
        daemonize::Outcome::Parent(Ok(_)) => {
            let code = match &target {
                None => 0,
                Some(t) => {
                    let deadline = Instant::now() + Duration::from_secs(60);
                    loop {
                        if pid_written(t, started) {
                            break 0;
                        }
                        if Instant::now() >= deadline {
                            break 1;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            };
            if code != 0 {
                use std::io::Write;
                let _ = writeln!(
                    std::io::stderr(),
                    "fenzbd: the daemon did not start; see {}",
                    paths.log_dir.join("sabnzbd.error.log").display()
                );
            }
            std::process::exit(code);
        }
    }
}
