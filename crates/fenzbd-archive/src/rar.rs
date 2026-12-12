//! RAR extraction through the external `unrar` binary.
//!
//! RAR decompression has no mature pure-Rust implementation, so we run
//! `unrar x -idp -scf -o+ -ai -p<pw>|-p- -- <first volume> <staging>/` and turn its console
//! output into typed [`RarEvent`]s. The messages recognised are those unrar prints (3.x to
//! 7.x, in the C locale) for progress, damage, passwords and disk trouble. The first failure
//! event stops the process; if the process ends without one, the exit code decides.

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

/// Locate `unrar`: `FENZBD_UNRAR` first, then next to the running executable (the release
/// archives ship it there), then `PATH`.
///
/// A set but non-existent `FENZBD_UNRAR` yields `None` rather than falling back, so a
/// misconfiguration is visible.
pub fn find_unrar() -> Option<PathBuf> {
    if let Some(v) = std::env::var_os(UNRAR_ENV).filter(|v| !v.is_empty()) {
        let p = PathBuf::from(v);
        return p.is_file().then_some(p);
    }
    let exe = format!("unrar{}", std::env::consts::EXE_SUFFIX);
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|e| Some(e.parent()?.join(&exe)))
        .filter(|p| p.is_file());
    sibling.or_else(|| {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|d| d.join(&exe))
            .find(|c| c.is_file())
    })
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
    /// Internal: a rule looked at the line but it was not one of its messages.
    Unrecognised,
}

/// File name part of a path as printed by unrar (either separator).
fn base_name(s: &str) -> &str {
    s.rsplit(['/', '\\']).next().unwrap_or(s)
}

/// How a rule recognises a line.
#[derive(Debug, Clone, Copy)]
enum Shape {
    /// The line starts with the text; the rest is the payload.
    Starts(&'static str),
    /// The line ends with the text; what comes before is the payload.
    Ends(&'static str),
    /// The line contains the text; the whole line is the payload.
    Has(&'static str),
}

impl Shape {
    fn payload(self, line: &str) -> Option<&str> {
        match self {
            Self::Starts(t) => line.strip_prefix(t),
            Self::Ends(t) => line.strip_suffix(t),
            Self::Has(t) => line.contains(t).then_some(line),
        }
    }
}

/// Recognised unrar messages, tried top to bottom. Where messages overlap the more specific
/// rule comes first (a volume header before the generic `Extracting` line, a per-file
/// `- checksum error` before the archive-level one).
/// Builds the event from a rule's payload.
type MakeEvent = fn(&str) -> RarEvent;

const RULES: &[(Shape, MakeEvent)] = &[
    (Shape::Starts("Extracting from "), |p| {
        RarEvent::Volume(p.trim().to_owned())
    }),
    (Shape::Has("recovery volumes found"), |_| {
        RarEvent::RecoveryStart
    }),
    (Shape::Starts("Reconstruct"), |_| RarEvent::RecoveryEnd),
    (Shape::Starts("Cannot find volume"), |p| {
        RarEvent::MissingVolume(base_name(p.trim()).to_owned())
    }),
    (Shape::Ends("- CRC failed"), |p| {
        RarEvent::CrcFailed(entry_name(p))
    }),
    (Shape::Starts("File too large"), |_| RarEvent::FileTooLarge),
    (Shape::Starts("Write error"), |p| {
        RarEvent::WriteError(p.trim().to_owned())
    }),
    (
        Shape::Starts("There is not enough space on the disk"),
        |_| RarEvent::DiskFull,
    ),
    (Shape::Starts("Cannot create"), |p| {
        RarEvent::CannotCreate(p.trim().to_owned())
    }),
    (Shape::Starts("ERROR: "), |p| RarEvent::Error(p.to_owned())),
    // Wrong password, as worded by successive unrar versions.
    (Shape::Has("The specified password is incorrect"), |_| {
        RarEvent::WrongPassword
    }),
    (Shape::Starts("Incorrect password"), |_| {
        RarEvent::WrongPassword
    }),
    (Shape::Has("ncrypted file"), |p| {
        if p.contains("CRC failed") || p.contains("Checksum error") {
            RarEvent::WrongPassword
        } else {
            RarEvent::Unrecognised
        }
    }),
    (Shape::Has("is not RAR archive"), |_| RarEvent::NotRar),
    (Shape::Has("packed data checksum error"), |p| {
        RarEvent::Corrupt(p.trim().to_owned())
    }),
    (Shape::Has("Unexpected end of archive"), |p| {
        RarEvent::Corrupt(p.trim().to_owned())
    }),
    (Shape::Ends("- checksum error"), |p| {
        RarEvent::CrcFailed(entry_name(p))
    }),
    (Shape::Has("checksum error"), |p| {
        RarEvent::Corrupt(p.trim().to_owned())
    }),
];

/// Classify one output line.
pub(crate) fn parse_line(line: &str) -> Option<RarEvent> {
    let line = line.trim_end_matches(['\r', '\n']);
    RULES
        .iter()
        .find_map(|(shape, make)| match shape.payload(line).map(make) {
            Some(RarEvent::Unrecognised) | None => None,
            event => event,
        })
        .or_else(|| extracted_name(line).map(RarEvent::Extracted))
}

/// The file named in an extraction line: the text after its `Extracting`/`Creating`/`...`
/// lead word, trimmed.
fn entry_name(head: &str) -> String {
    let h = head.trim();
    let rest = LEAD_WORDS
        .iter()
        .find_map(|w| h.strip_prefix(w))
        .unwrap_or(h);
    rest.trim().to_owned()
}

/// Words that begin a per-file progress line.
const LEAD_WORDS: [&str; 3] = ["Extracting", "Creating", "..."];

/// `<lead word> <spaces> <name> <spaces> OK`: the name, or `None` for other lines.
fn extracted_name(line: &str) -> Option<String> {
    let after_lead = LEAD_WORDS.iter().find_map(|w| line.strip_prefix(w))?;
    let before_ok = after_lead.trim_end().strip_suffix("OK")?;
    let spaced =
        after_lead.starts_with(char::is_whitespace) && before_ok.ends_with(char::is_whitespace);
    spaced.then(|| before_ok.trim().to_owned())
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

/// Where the interpreter is in unrar's output.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum Phase {
    /// Ordinary output.
    #[default]
    Normal,
    /// Recovery volumes are rebuilding missing ones: missing-volume reports are expected.
    Rebuilding,
    /// After `Cannot create <what>`: up to `explanations` system messages may follow before
    /// unrar announces it will correct the name; anything else means the file was lost.
    CreateFailed { what: String, explanations: u8 },
}

/// Interprets the line stream; first failure wins.
#[derive(Debug, Default)]
struct Interpreter {
    phase: Phase,
    volumes: Vec<String>,
    last_file: String,
    failure: Option<ExtractError>,
    /// Output mentioned encryption or passwords.
    saw_encryption: bool,
}

/// System messages unrar prints after `Cannot create` for a name the filesystem refuses
/// (Linux and Windows wording).
fn is_bad_name_explanation(line: &str) -> bool {
    line.starts_with("Invalid argument") || line.starts_with("The filename, directory name")
}

impl Interpreter {
    fn feed(&mut self, line: &str, opts: &ExtractOptions, total: usize) {
        if self.failure.is_some() || line.trim().is_empty() {
            return;
        }
        if matches!(self.phase, Phase::CreateFailed { .. })
            && let Phase::CreateFailed { what, explanations } =
                std::mem::replace(&mut self.phase, Phase::Normal)
        {
            if line.starts_with("WARNING: Attempting to correct") {
                return; // unrar renames the file itself
            }
            if explanations > 1 && is_bad_name_explanation(line) {
                self.phase = Phase::CreateFailed {
                    what,
                    explanations: explanations - 1,
                };
                return;
            }
            self.fail(ExtractError::Io(std::io::Error::other(format!(
                "cannot create {what}: {}",
                line.trim()
            ))));
            return;
        }
        if !self.saw_encryption {
            let lower = line.to_ascii_lowercase();
            self.saw_encryption = lower.contains("encrypted") || lower.contains("password");
        }
        if let Some(event) = parse_line(line) {
            self.handle(event, opts, total);
        }
    }

    fn fail(&mut self, e: ExtractError) {
        self.failure = Some(e);
    }

    fn handle(&mut self, event: RarEvent, opts: &ExtractOptions, total: usize) {
        let io = |m: String| ExtractError::Io(std::io::Error::other(m));
        match event {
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
            RarEvent::RecoveryStart => self.phase = Phase::Rebuilding,
            RarEvent::RecoveryEnd => self.phase = Phase::Normal,
            RarEvent::MissingVolume(name) if self.phase != Phase::Rebuilding => {
                self.fail(ExtractError::MissingVolume { name });
            }
            RarEvent::MissingVolume(_) | RarEvent::Unrecognised => {}
            RarEvent::CrcFailed(file) => self.fail(ExtractError::CrcError { file }),
            RarEvent::WrongPassword => self.fail(ExtractError::WrongPassword),
            RarEvent::FileTooLarge => self.fail(ExtractError::Unsupported(
                "file too large for the destination filesystem".into(),
            )),
            RarEvent::WriteError(m) => self.fail(io(format!("write error {m}"))),
            RarEvent::DiskFull => self.fail(ExtractError::DiskFull),
            RarEvent::CannotCreate(what) => {
                self.phase = Phase::CreateFailed {
                    what,
                    explanations: 2,
                };
            }
            RarEvent::Error(m) => self.fail(ExtractError::Tool {
                exit_code: None,
                stderr: m,
            }),
            RarEvent::NotRar => self.fail(ExtractError::Corrupt("not a RAR archive".into())),
            RarEvent::Corrupt(m) => self.fail(ExtractError::Corrupt(m)),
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
    fn parses_progress_and_error_lines() {
        assert_eq!(
            parse_line("Extracting from /srv/job/disc.part01.rar"),
            Some(RarEvent::Volume("/srv/job/disc.part01.rar".into()))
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
            parse_line("Cannot find volume /srv/job/disc.part02.rar"),
            Some(RarEvent::MissingVolume("disc.part02.rar".into()))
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
            "Encrypted file: CRC failed in bundle.part1.rar (password incorrect ?)",
            "CRC failed in the encrypted file bundle.part1.rar. Corrupt file or wrong password.",
            "Checksum error in the encrypted file bundle.part1.rar. Corrupt file or wrong password.",
            "The specified password is incorrect.",
            "Incorrect password for bundle.part1.rar",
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
