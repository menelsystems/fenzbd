//! Command line flags (sabnzbd-compatible subset, see `docs/spec/ancillary.md` §8.1).
//!
//! Flags people put in service files are accepted with sabnzbd's spelling. Flags that only
//! make sense for sabnzbd's GUI/tray (`-b`, `-t`, `-w`, Windows service options) are
//! accepted and ignored (with a log line) so existing unit files keep working.

use std::path::PathBuf;

use clap::Parser;

/// Parsed command line.
#[derive(Debug, Clone, Default, Parser)]
#[command(
    name = "fenzbd",
    version,
    about = "fenzbd: a sabnzbd-compatible Usenet downloader",
    disable_version_flag = true
)]
pub struct Options {
    /// Location of sabnzbd.ini (file or folder).
    #[arg(short = 'f', long = "config-file", value_name = "INI")]
    pub config_file: Option<PathBuf>,

    /// Listen on `host[:port]` (IPv6 as `[::]:8080`); overrides the ini.
    #[arg(short = 's', long = "server", value_name = "HOST:PORT")]
    pub server: Option<String>,

    /// Logging level: -1 off, 0 least, 1 default, 2 most (stored in the ini).
    #[arg(
        short = 'l',
        long = "logging",
        value_name = "-1..2",
        allow_hyphen_values = true
    )]
    pub logging: Option<i64>,

    /// Launch a browser (ignored: fenzbd never opens one).
    #[arg(short = 'b', long = "browser", value_name = "0|1")]
    pub browser: Option<u8>,

    /// Don't launch a browser (always true for fenzbd).
    #[arg(short = 'n', long = "nobrowser")]
    pub nobrowser: bool,

    /// Fork into the background (Unix; ignored with a warning elsewhere). Output goes to
    /// `logs/sabnzbd.error.log`. Recommended under systemd: `Type=simple` without `-d`; with
    /// `-d` use `Type=forking` and `PIDFile=` matching `--pidfile`.
    #[arg(short = 'd', long = "daemon")]
    pub daemon: bool,

    /// Write the pid file `<dir>/sabnzbd-<port>.pid`.
    #[arg(long = "pid", value_name = "DIR")]
    pub pid_dir: Option<PathBuf>,

    /// Write the pid to this file.
    #[arg(long = "pidfile", value_name = "FILE")]
    pub pidfile: Option<PathBuf>,

    /// Web access log (accepted; requests are logged at debug level).
    #[arg(short = 'w', long = "weblogging")]
    pub weblogging: bool,

    /// Print version and exit.
    #[arg(short = 'v', long = "version")]
    pub version: bool,

    /// Remove log files before starting.
    #[arg(short = 'c', long = "clean")]
    pub clean: bool,

    /// Start with downloading paused.
    #[arg(short = 'p', long = "pause")]
    pub pause: bool,

    /// Re-add orphaned job folders found in the incomplete folder (implies --pause).
    #[arg(long = "repair")]
    pub repair: bool,

    /// Like --repair; the queue itself lives in SQLite and needs no reconstruction.
    #[arg(long = "repair-all")]
    pub repair_all: bool,

    /// Enable HTTPS on this port.
    #[arg(long = "https", value_name = "PORT")]
    pub https: Option<u16>,

    /// Listen on IPv6 localhost too (stored in the ini).
    #[arg(long = "ipv6_hosting", value_name = "0|1")]
    pub ipv6_hosting: Option<u8>,

    /// Internet exposure level 0..5 (stored in the ini).
    #[arg(long = "inet_exposure", value_name = "0..5")]
    pub inet_exposure: Option<i64>,

    /// Clear the web UI username and password.
    #[arg(long = "no-login")]
    pub no_login: bool,

    /// Log all (accepted for compatibility).
    #[arg(long = "log-all")]
    pub log_all: bool,

    /// Don't write a log file.
    #[arg(long = "disable-file-log")]
    pub disable_file_log: bool,

    /// Log to the console as well (default unless --daemon).
    #[arg(long = "console")]
    pub console: bool,

    /// Skip "already running" detection (accepted; fenzbd never hands over to a running
    /// instance).
    #[arg(long = "new")]
    pub new: bool,

    /// Set by fenzbd itself when restarting.
    #[arg(long = "autorestarted", hide = true)]
    pub autorestarted: bool,

    /// Template folder (ignored: fenzbd has one built-in UI).
    #[arg(short = 't', long = "templates", value_name = "DIR")]
    pub templates: Option<PathBuf>,

    /// Second web template (ignored).
    #[arg(short = '2', long = "template2", value_name = "DIR", hide = true)]
    pub template2: Option<PathBuf>,

    /// NZB files to add after start.
    #[arg(value_name = "NZB")]
    pub nzbs: Vec<PathBuf>,

    /// Not a flag: skip installing a global tracing subscriber (in-process tests).
    #[arg(skip)]
    pub no_logging_setup: bool,
}

impl Options {
    /// Arguments to pass when re-executing for a restart (sabnzbd keeps `-d -f --console
    /// --https --pid --pidfile`, plus `-p` when paused).
    #[must_use]
    pub fn restart_args(&self, paused: bool) -> Vec<String> {
        let mut out = Vec::new();
        if self.daemon {
            out.push("-d".to_owned());
        }
        if let Some(f) = &self.config_file {
            out.push("-f".to_owned());
            out.push(f.to_string_lossy().into_owned());
        }
        if self.console {
            out.push("--console".to_owned());
        }
        if let Some(p) = self.https {
            out.push("--https".to_owned());
            out.push(p.to_string());
        }
        if let Some(d) = &self.pid_dir {
            out.push("--pid".to_owned());
            out.push(d.to_string_lossy().into_owned());
        }
        if let Some(f) = &self.pidfile {
            out.push("--pidfile".to_owned());
            out.push(f.to_string_lossy().into_owned());
        }
        if let Some(s) = &self.server {
            out.push("-s".to_owned());
            out.push(s.clone());
        }
        if self.disable_file_log {
            out.push("--disable-file-log".to_owned());
        }
        if self.log_all {
            out.push("--log-all".to_owned());
        }
        if self.weblogging {
            out.push("-w".to_owned());
        }
        if paused {
            out.push("-p".to_owned());
        }
        out.push("--autorestarted".to_owned());
        out
    }
}

/// Splits `host[:port]` (`[v6]:port` allowed). Returns `(host, port)`.
#[must_use]
pub fn split_host(s: &str) -> (String, Option<u16>) {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[')
        && let Some(end) = rest.find(']')
    {
        let host = rest[..end].to_owned();
        let port = rest[end + 1..]
            .strip_prefix(':')
            .and_then(|p| p.parse().ok());
        return (host, port);
    }
    if s.matches(':').count() == 1
        && let Some((h, p)) = s.split_once(':')
    {
        return (h.to_owned(), p.parse().ok());
    }
    if let Ok(port) = s.parse::<u16>() {
        return (String::new(), Some(port));
    }
    (s.to_owned(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_split() {
        assert_eq!(split_host("0.0.0.0:9090"), ("0.0.0.0".into(), Some(9090)));
        assert_eq!(split_host("[::]:8080"), ("::".into(), Some(8080)));
        assert_eq!(split_host("localhost"), ("localhost".into(), None));
        assert_eq!(split_host("::1"), ("::1".into(), None));
    }

    #[test]
    fn parses_service_file_flags() {
        let o = Options::try_parse_from([
            "fenzbd",
            "-f",
            "/config/sabnzbd.ini",
            "-s",
            "0.0.0.0:8080",
            "-l",
            "-1",
            "--pidfile",
            "/run/x.pid",
            "-d",
            "--https",
            "9090",
            "--repair-all",
            "-b",
            "0",
            "--ipv6_hosting",
            "1",
        ])
        .unwrap_or_default();
        assert_eq!(o.logging, Some(-1));
        assert!(o.daemon && o.repair_all);
        assert_eq!(o.https, Some(9090));
        assert_eq!(o.ipv6_hosting, Some(1));
        let args = o.restart_args(true);
        assert!(args.contains(&"-p".to_owned()));
        assert!(args.contains(&"--autorestarted".to_owned()));
    }
}
