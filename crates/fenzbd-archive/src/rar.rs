//! RAR extraction through the external `unrar` binary.
//!
//! RAR decompression has no mature pure-Rust implementation, so we run
//! `unrar x -idp -scf -o+ -ai -p<pw>|-p- -- <first volume> <staging>/` and turn its console
//! output into typed [`RarEvent`]s (the same lines sabnzbd looks for, across unrar 3.x to
//! 7.x). The first failure event stops the process; if the process ends without one, the
//! exit code decides.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use crate::detect::ArchiveSet;
use crate::error::ExtractError;
use crate::options::{ExtractOptions, Progress};

/// Environment variable naming the `unrar` binary.
pub const UNRAR_ENV: &str = "FENZBD_UNRAR";

/// Locate `unrar`: `FENZBD_UNRAR` first, then `PATH`.
///
/// A set but non-existent `FENZBD_UNRAR` yields `None` rather than falling back, so a
/// misconfiguration is visible.
pub fn find_unrar() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os(UNRAR_ENV).filter(|v| !v.is_empty()) {
        let p = PathBuf::from(v);
        return p.is_file().then_some(p);
    }
    let exe = format!("unrar{}", std::env::consts::EXE_SUFFIX);
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|d| d.join(&exe))
        .find(|c| c.is_file())
}

/// One interesting line of `unrar` output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RarEvent {
    /// `Extracting from <volume>`
    Volume(String),
    /// `Extracting  <file>  OK` (also `Creating`, and `...` for continued files)
    Extracted(String),
    /// `N recovery volumes found`: ignore missing-volume complaints until reconstruction ends.
    RecoveryStart,
    /// `Reconstructing...` / `Reconstruction impossible`
    RecoveryEnd,
    /// `Cannot find volume <name>`
    MissingVolume(String),
    /// `<file> - CRC failed` / `<file> - checksum error`
    CrcFailed(String),
    /// Wrong or missing password for an encrypted archive.
    WrongPassword,
    /// `File too large` (FAT)
    FileTooLarge,
    /// `Write error ...`
    WriteError(String),
    /// `There is not enough space on the disk`
    DiskFull,
    /// `Cannot create <path>`: may be followed by explanatory lines.
    CannotCreate(String),
    /// `ERROR: ...`
    Error(String),
    /// `... is not RAR archive`
    NotRar,
    /// Truncated or damaged archive.
    Corrupt(String),
}

/// File name part of a path as printed by unrar (either separator).
fn base_name(s: &str) -> &str {
    s.rsplit(['/', '\\']).next().unwrap_or(s)
}

/// Classify one output line. Order matters and mirrors sabnzbd's loop.
pub(crate) fn parse_line(line: &str) -> Option<RarEvent> {
    let line = line.trim_end_matches(['\r', '\n']);
    if let Some(rest) = line.strip_prefix("Extracting from ") {
        return Some(RarEvent::Volume(rest.trim().to_owned()));
    }
    if line.contains("recovery volumes found") {
        return Some(RarEvent::RecoveryStart);
    }
    if line.starts_with("Reconstruct") {
        return Some(RarEvent::RecoveryEnd);
    }
    if let Some(rest) = line.strip_prefix("Cannot find volume") {
        return Some(RarEvent::MissingVolume(base_name(rest.trim()).to_owned()));
    }
    if let Some(head) = line.strip_suffix("- CRC failed") {
        return Some(RarEvent::CrcFailed(entry_name(head)));
    }
    if line.starts_with("File too large") {
        return Some(RarEvent::FileTooLarge);
    }
    if let Some(rest) = line.strip_prefix("Write error") {
        return Some(RarEvent::WriteError(rest.trim().to_owned()));
    }
    if line.starts_with("There is not enough space on the disk") {
        return Some(RarEvent::DiskFull);
    }
    if let Some(rest) = line.strip_prefix("Cannot create") {
        return Some(RarEvent::CannotCreate(rest.trim().to_owned()));
    }
    if let Some(rest) = line.strip_prefix("ERROR: ") {
        return Some(RarEvent::Error(rest.to_owned()));
    }
    // unrar 3.x:  Encrypted file: CRC failed in X (password incorrect ?)
    // unrar 4.x:  CRC failed in the encrypted file X. Corrupt file or wrong password.
    // unrar 5.x:  Checksum error in the encrypted file X. Corrupt file or wrong password.
    // unrar 5.01: The specified password is incorrect.
    // unrar 5.80: Incorrect password for X
    if line.contains("The specified password is incorrect")
        || line.starts_with("Incorrect password")
        || (line.contains("ncrypted file")
            && (line.contains("CRC failed") || line.contains("Checksum error")))
    {
        return Some(RarEvent::WrongPassword);
    }
    if line.contains("is not RAR archive") {
        return Some(RarEvent::NotRar);
    }
    if line.contains("packed data checksum error") || line.contains("Unexpected end of archive") {
        return Some(RarEvent::Corrupt(line.trim().to_owned()));
    }
    // unrar 5+: "<file> - checksum error" after the extraction line.
    if let Some(head) = line.strip_suffix("- checksum error") {
        return Some(RarEvent::CrcFailed(entry_name(head)));
    }
    if line.contains("checksum error") {
        return Some(RarEvent::Corrupt(line.trim().to_owned()));
    }
    if let Some(name) = extracted_name(line) {
        return Some(RarEvent::Extracted(name));
    }
    None
}

/// `Extracting  dir/file.bin        ` -> `dir/file.bin`
fn entry_name(head: &str) -> String {
    let h = head.trim();
    for prefix in ["Extracting", "Creating", "..."] {
        if let Some(rest) = h.strip_prefix(prefix) {
            return rest.trim().to_owned();
        }
    }
    h.to_owned()
}

/// Match `^(Extracting|Creating|...)\s+(.*?)\s+OK\s*$`.
fn extracted_name(line: &str) -> Option<String> {
    let rest = ["Extracting", "Creating", "..."]
        .iter()
        .find_map(|p| line.strip_prefix(p))?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let body = rest.trim_end().strip_suffix("OK")?;
    if !body.ends_with(char::is_whitespace) {
        return None;
    }
    Some(body.trim().to_owned())
}

/// Map a bare exit code (no recognised output) to an error.
fn exit_code_error(code: Option<i32>, last_file: &str, output: &str) -> ExtractError {
    match code {
        Some(3) => ExtractError::CrcError {
            file: last_file.to_owned(),
        },
        Some(11) => ExtractError::WrongPassword,
        Some(5) => ExtractError::Io(std::io::Error::other(format!("write error: {output}"))),
        _ => ExtractError::Tool {
            exit_code: code,
            stderr: output.to_owned(),
        },
    }
}

/// Interprets the line stream; first failure wins.
#[derive(Debug, Default)]
struct Interpreter {
    in_recovery: bool,
    /// After `Cannot create`: lines still to inspect, and what was said.
    create_pending: Option<(u8, String)>,
    volumes: Vec<String>,
    last_file: String,
    failure: Option<ExtractError>,
    /// Output mentioned encryption or passwords.
    saw_encryption: bool,
}

impl Interpreter {
    fn feed(&mut self, line: &str, opts: &ExtractOptions, total: usize) {
        if self.failure.is_some() || line.trim().is_empty() {
            return;
        }
        if let Some((left, what)) = self.create_pending.take() {
            // Linux says "Invalid argument", Windows "The filename, directory name...".
            // unrar then tries to correct the name, which is fine; anything else is fatal.
            if line.starts_with("WARNING: Attempting to correct") {
                return;
            }
            if left > 1
                && (line.starts_with("Invalid argument")
                    || line.starts_with("The filename, directory name"))
            {
                self.create_pending = Some((left - 1, what));
                return;
            }
            self.failure = Some(ExtractError::Io(std::io::Error::other(format!(
                "cannot create {what}: {}",
                line.trim()
            ))));
            return;
        }
        if !self.saw_encryption {
            let l = line.to_ascii_lowercase();
            self.saw_encryption = l.contains("encrypted") || l.contains("password");
        }
        let Some(ev) = parse_line(line) else { return };
        match ev {
            RarEvent::Volume(name) => {
                if !self.volumes.contains(&name) {
                    self.volumes.push(name.clone());
                }
                opts.emit(&Progress::Volume {
                    index: self.volumes.len(),
                    total,
                    name: base_name(&name).to_owned(),
                });
            }
            RarEvent::Extracted(name) => {
                self.last_file.clone_from(&name);
                opts.emit(&Progress::File {
                    path: PathBuf::from(name),
                });
            }
            RarEvent::RecoveryStart => self.in_recovery = true,
            RarEvent::RecoveryEnd => self.in_recovery = false,
            RarEvent::MissingVolume(name) => {
                if !self.in_recovery {
                    self.failure = Some(ExtractError::MissingVolume { name });
                }
            }
            RarEvent::CrcFailed(file) => self.failure = Some(ExtractError::CrcError { file }),
            RarEvent::WrongPassword => self.failure = Some(ExtractError::WrongPassword),
            RarEvent::FileTooLarge => {
                self.failure = Some(ExtractError::Unsupported(
                    "file too large for the destination filesystem".into(),
                ));
            }
            RarEvent::WriteError(m) => {
                self.failure = Some(ExtractError::Io(std::io::Error::other(format!(
                    "write error {m}"
                ))));
            }
            RarEvent::DiskFull => self.failure = Some(ExtractError::DiskFull),
            RarEvent::CannotCreate(what) => self.create_pending = Some((2, what)),
            RarEvent::Error(m) => {
                self.failure = Some(ExtractError::Tool {
                    exit_code: None,
                    stderr: m,
                });
            }
            RarEvent::NotRar => {
                self.failure = Some(ExtractError::Corrupt("not a RAR archive".into()));
            }
            RarEvent::Corrupt(m) => self.failure = Some(ExtractError::Corrupt(m)),
        }
    }
}

fn spawn_reader(
    stream: impl Read + Send + 'static,
    tx: mpsc::Sender<String>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut r = BufReader::new(stream);
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match r.read_until(b'\n', &mut buf) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    let text = String::from_utf8_lossy(&buf);
                    // Progress meters use bare carriage returns.
                    for part in text.split(['\r', '\n']).filter(|p| !p.trim().is_empty()) {
                        if tx.send(part.to_owned()).is_err() {
                            return;
                        }
                    }
                }
            }
        }
    })
}

fn kill(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// Result of one `unrar` run.
#[derive(Debug)]
pub(crate) struct RarRun {
    /// Volumes unrar said it read, matched back to the set's paths when possible.
    pub volumes: Vec<PathBuf>,
}

/// Run one extraction attempt into `stage`.
pub(crate) fn extract_rar(
    set: &ArchiveSet,
    stage: &Path,
    password: Option<&str>,
    unrar: &Path,
    opts: &ExtractOptions,
    encrypted: &mut bool,
) -> Result<RarRun, ExtractError> {
    let Some(first) = set.first_volume() else {
        return Err(ExtractError::Corrupt("empty RAR set".into()));
    };

    let mut dest_arg = OsString::from(stage);
    dest_arg.push(std::path::MAIN_SEPARATOR_STR);

    let mut cmd = Command::new(unrar);
    cmd.args(["x", "-idp", "-scf", "-o+", "-ai"])
        .arg(match password {
            Some(p) => format!("-p{p}"),
            None => "-p-".to_owned(),
        })
        .arg("--")
        .arg(first)
        .arg(dest_arg)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        // Closed stdin: unrar must never wait for an answer. Its only prompt we could hit
        // is "[R]etry, [A]bort" after a write error, and EOF aborts it. We deliberately do
        // not pass -y, which would answer "Retry" forever on a full disk.
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            ExtractError::NotInstalled
        } else {
            e.into()
        }
    })?;

    let (tx, rx) = mpsc::channel();
    let readers = [
        child.stdout.take().map(|s| spawn_reader(s, tx.clone())),
        child.stderr.take().map(|s| spawn_reader(s, tx.clone())),
    ];
    drop(tx);

    let total = set.volumes.len().max(1);
    let mut interp = Interpreter::default();
    let mut output: VecDeque<String> = VecDeque::new();
    let mut cancelled = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                interp.feed(&line, opts, total);
                if output.len() >= 50 {
                    output.pop_front();
                }
                output.push_back(line);
                if interp.failure.is_some() {
                    break;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        if opts.is_cancelled() {
            cancelled = true;
            break;
        }
    }

    if cancelled || interp.failure.is_some() {
        *encrypted = interp.saw_encryption;
        kill(&mut child);
        // The reader threads end on their own once the pipes close; not joining them keeps
        // us from hanging on a grandchild that inherited the pipe.
        drop(rx);
        drop(readers);
        return Err(if cancelled {
            ExtractError::Cancelled
        } else {
            interp.failure.take().unwrap_or(ExtractError::Cancelled)
        });
    }

    let status = child.wait()?;
    for r in readers.into_iter().flatten() {
        let _ = r.join();
    }
    // Lines that arrived between the last recv and EOF are already in the channel.
    while let Ok(line) = rx.try_recv() {
        interp.feed(&line, opts, total);
        output.push_back(line);
    }
    *encrypted = interp.saw_encryption;
    if let Some(f) = interp.failure.take() {
        return Err(f);
    }
    let code = status.code();
    if !matches!(code, Some(0 | 1)) {
        let text = output.iter().cloned().collect::<Vec<_>>().join("\n");
        return Err(exit_code_error(code, &interp.last_file, &text));
    }

    let mut volumes: Vec<PathBuf> = Vec::new();
    for name in &interp.volumes {
        let want = base_name(name);
        let found = set
            .volumes
            .iter()
            .find(|v| v.file_name().is_some_and(|n| n.to_string_lossy() == want));
        let path = found.cloned().unwrap_or_else(|| PathBuf::from(name));
        if !volumes.contains(&path) {
            volumes.push(path);
        }
    }
    if volumes.is_empty() {
        volumes.clone_from(&set.volumes);
    }
    Ok(RarRun { volumes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sabnzbd_lines() {
        assert_eq!(
            parse_line("Extracting from /tmp/x/a.part01.rar"),
            Some(RarEvent::Volume("/tmp/x/a.part01.rar".into()))
        );
        assert_eq!(
            parse_line("Extracting  dir/file one.bin                       OK "),
            Some(RarEvent::Extracted("dir/file one.bin".into()))
        );
        assert_eq!(
            parse_line("Creating    somedir                                OK"),
            Some(RarEvent::Extracted("somedir".into()))
        );
        assert_eq!(
            parse_line("...         file.bin                               OK"),
            Some(RarEvent::Extracted("file.bin".into()))
        );
        assert_eq!(parse_line("Extracting  file.bin  "), None);
        assert_eq!(
            parse_line("Cannot find volume /data/job/a.part02.rar"),
            Some(RarEvent::MissingVolume("a.part02.rar".into()))
        );
        assert_eq!(
            parse_line("Extracting  file.bin                  - CRC failed"),
            Some(RarEvent::CrcFailed("file.bin".into()))
        );
        assert_eq!(
            parse_line("file.bin - checksum error"),
            Some(RarEvent::CrcFailed("file.bin".into()))
        );
        assert_eq!(
            parse_line("There is not enough space on the disk"),
            Some(RarEvent::DiskFull)
        );
        assert_eq!(
            parse_line("1 recovery volumes found"),
            Some(RarEvent::RecoveryStart)
        );
        assert_eq!(
            parse_line("Reconstructing... 100%"),
            Some(RarEvent::RecoveryEnd)
        );
        assert_eq!(
            parse_line("a.rar is not RAR archive"),
            Some(RarEvent::NotRar)
        );
        assert_eq!(parse_line("File too large"), Some(RarEvent::FileTooLarge));
        assert!(matches!(
            parse_line("Write error in the file x"),
            Some(RarEvent::WriteError(_))
        ));
        assert!(matches!(
            parse_line("ERROR: Bad archive"),
            Some(RarEvent::Error(_))
        ));
        assert!(matches!(
            parse_line("packed data checksum error in volume a.rar"),
            Some(RarEvent::Corrupt(_))
        ));
        assert!(matches!(
            parse_line("Unexpected end of archive"),
            Some(RarEvent::Corrupt(_))
        ));
    }

    #[test]
    fn password_lines_from_every_unrar_generation() {
        for l in [
            "Encrypted file: CRC failed in oLKQ.part1.rar (password incorrect ?)",
            "CRC failed in the encrypted file oLKQ.part1.rar. Corrupt file or wrong password.",
            "Checksum error in the encrypted file oLKQ.part1.rar. Corrupt file or wrong password.",
            "The specified password is incorrect.",
            "Incorrect password for oLKQ.part1.rar",
        ] {
            assert_eq!(parse_line(l), Some(RarEvent::WrongPassword), "{l}");
        }
    }

    #[test]
    fn exit_codes() {
        assert!(matches!(
            exit_code_error(Some(11), "", ""),
            ExtractError::WrongPassword
        ));
        assert!(matches!(
            exit_code_error(Some(3), "f", ""),
            ExtractError::CrcError { file } if file == "f"
        ));
        assert!(matches!(
            exit_code_error(Some(2), "", "boom"),
            ExtractError::Tool {
                exit_code: Some(2),
                ..
            }
        ));
    }

    #[test]
    fn missing_volume_ignored_during_recovery() {
        let opts = ExtractOptions::default();
        let mut i = Interpreter::default();
        i.feed("2 recovery volumes found", &opts, 3);
        i.feed("Cannot find volume a.part02.rar", &opts, 3);
        assert!(i.failure.is_none());
        i.feed("Reconstructing... 100%", &opts, 3);
        i.feed("Cannot find volume a.part03.rar", &opts, 3);
        assert!(matches!(
            i.failure,
            Some(ExtractError::MissingVolume { ref name }) if name == "a.part03.rar"
        ));
    }

    #[test]
    fn cannot_create_with_correction_is_tolerated() {
        let opts = ExtractOptions::default();
        let mut i = Interpreter::default();
        i.feed("Cannot create bad:name.txt", &opts, 1);
        i.feed("Invalid argument", &opts, 1);
        i.feed(
            "WARNING: Attempting to correct the invalid file or directory name",
            &opts,
            1,
        );
        assert!(i.failure.is_none());
        i.feed("Cannot create other.txt", &opts, 1);
        i.feed("Permission denied", &opts, 1);
        assert!(matches!(i.failure, Some(ExtractError::Io(_))));
    }
}
