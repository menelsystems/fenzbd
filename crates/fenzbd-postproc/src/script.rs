//! User post-processing scripts.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::state::Reporter;

/// Result of running a script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ScriptRun {
    /// Output lines (stdout and stderr merged, trimmed), joined with `\n`.
    pub(crate) output: String,
    /// Exit code; `-1` when the script could not be started or was killed.
    pub(crate) code: i32,
}

/// Locate `name` inside `script_dir`. `None`, `Default` and empty names, missing files, dotfiles
/// and non-executable files (except `.py`) do not resolve.
pub(crate) fn resolve_script(script_dir: Option<&Path>, name: &str) -> Option<PathBuf> {
    let name = name.trim();
    if name.is_empty() || name.eq_ignore_ascii_case("none") || name.eq_ignore_ascii_case("default")
    {
        return None;
    }
    let rel = Path::new(name);
    if rel.is_absolute()
        || rel
            .components()
            .any(|c| !matches!(c, std::path::Component::Normal(_)))
    {
        return None;
    }
    if name.starts_with('.') {
        return None;
    }
    let dir = script_dir?;
    let path = dir.join(rel);
    if !path.is_file() {
        return None;
    }
    // Symlinks must not lead out of the script folder.
    let real = path.canonicalize().ok()?;
    if !real.starts_with(dir.canonicalize().ok()?) {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exec = path
            .metadata()
            .is_ok_and(|m| m.permissions().mode() & 0o100 != 0);
        if !exec && !name.ends_with(".py") {
            return None;
        }
    }
    Some(path)
}

/// Run `script` with `env` added to the inherited environment, no arguments, stdin closed and
/// stdout/stderr merged. Each output line is passed to `on_line`. Stops (and kills the script)
/// when `reporter` reports cancellation.
pub(crate) fn run_script(
    script: &Path,
    prefix: &[String],
    env: &BTreeMap<String, String>,
    reporter: &Reporter,
    mut on_line: impl FnMut(&str),
) -> ScriptRun {
    let spawn_failed = || ScriptRun {
        output: format!("Cannot run script {}\r\n", script.display()),
        code: -1,
    };
    let Ok((reader, writer)) = std::io::pipe() else {
        return spawn_failed();
    };
    let Ok(writer2) = writer.try_clone() else {
        return spawn_failed();
    };
    // `nice`/`ionice` wrappers: `prefix` is the program followed by its arguments.
    let mut cmd = match prefix.split_first() {
        Some((program, args)) => {
            let mut c = Command::new(program);
            c.args(args).arg(script);
            c
        }
        None => Command::new(script),
    };
    cmd.envs(env)
        .stdin(Stdio::null())
        .stdout(writer)
        .stderr(writer2);
    #[cfg(target_os = "macos")]
    {
        cmd.env_remove("PYTHONPATH").env_remove("PYTHONHOME");
    }
    // Own process group, so cancellation can take down everything the script started.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    if script.extension().is_some_and(|e| e == "py") {
        cmd.env("SAB_PYTHONUNBUFFERED", "True");
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            tracing::debug!(script = %script.display(), error = %e, "script failed to start");
            return spawn_failed();
        }
    };
    // `cmd` still owns copies of the write ends; drop them so the reader sees EOF.
    drop(cmd);

    let (tx, rx) = mpsc::channel::<String>();
    let reader_thread = std::thread::spawn(move || {
        let mut lines = BufReader::new(reader);
        let mut buf = Vec::new();
        while let Ok(n) = lines.read_until(b'\n', &mut buf) {
            if n == 0 {
                break;
            }
            let line = String::from_utf8_lossy(&buf).trim().to_owned();
            buf.clear();
            if tx.send(line).is_err() {
                break;
            }
        }
    });

    let mut lines = Vec::new();
    let mut captured = 0usize;
    let mut killed = false;
    loop {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(line) => {
                on_line(&line);
                // Keep the head of the output; drop the rest once the cap is hit.
                if captured < MAX_OUTPUT {
                    captured += line.len() + 1;
                    lines.push(line);
                    if captured >= MAX_OUTPUT {
                        lines.push("[output truncated]".to_owned());
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if reporter.is_cancelled() {
                    // Grandchildren may keep the pipe open, so do not wait for EOF.
                    killed = true;
                    kill_group(&mut child);
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if !killed {
        let _ = reader_thread.join();
    }
    let code = match child.wait() {
        Ok(status) if !killed => status.code().unwrap_or(-1),
        _ => -1,
    };
    ScriptRun {
        output: lines.join("\n"),
        code,
    }
}

/// Captured script output is capped at this many bytes.
const MAX_OUTPUT: usize = 1024 * 1024;

/// Kill the script and (on Unix) every process in its group.
fn kill_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-KILL", &format!("-{}", child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Build the `nice`/`ionice` wrapper command line, skipping programs that are not installed.
pub(crate) fn wrapper_prefix(nice: &str, ionice: &str) -> Vec<String> {
    fn on_path(program: &str) -> bool {
        std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
    }
    let mut out = Vec::new();
    for (program, args) in [("nice", nice), ("ionice", ionice)] {
        let args = args.trim();
        if !args.is_empty() && on_path(program) {
            out.push(program.to_owned());
            out.extend(args.split_whitespace().map(str::to_owned));
        }
    }
    out
}

/// The last non-empty line of script output, HTML tags stripped, cut to 150 characters
/// (`get_last_line`).
pub(crate) fn last_line(output: &str) -> String {
    let mut stripped = String::new();
    let mut in_tag = false;
    for c in output.chars() {
        match c {
            '<' => {
                in_tag = true;
                stripped.push(' ');
            }
            '>' if in_tag => in_tag = false,
            '\n' => {
                in_tag = false;
                stripped.push('\n');
            }
            _ if in_tag => {}
            _ => stripped.push(c),
        }
    }
    let line = stripped
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .unwrap_or("");
    if line.chars().count() >= 150 {
        let cut: String = line.chars().take(147).collect();
        format!("{cut}...")
    } else {
        line.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn last_line_rules() {
        assert_eq!(last_line("a\nb\n\n"), "b");
        assert_eq!(last_line(""), "");
        assert_eq!(last_line("x\n<b>bold</b> done"), "bold  done");
        let long = "y".repeat(200);
        let l = last_line(&long);
        assert_eq!(l.chars().count(), 150);
        assert!(l.ends_with("..."));
    }

    #[test]
    fn prefix_building() {
        assert!(wrapper_prefix("", "").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_out_of_script_dir_is_refused() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let d = tempfile::tempdir().unwrap();
        let scripts = d.path().join("scripts");
        std::fs::create_dir(&scripts).unwrap();
        let outside = d.path().join("outside.sh");
        std::fs::write(&outside, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&outside, std::fs::Permissions::from_mode(0o755)).unwrap();
        symlink(&outside, scripts.join("link.sh")).unwrap();
        assert_eq!(resolve_script(Some(&scripts), "link.sh"), None);
    }

    #[test]
    fn script_resolution() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(resolve_script(Some(d.path()), "None"), None);
        assert_eq!(resolve_script(Some(d.path()), ""), None);
        assert_eq!(resolve_script(Some(d.path()), "../x"), None);
        assert_eq!(resolve_script(Some(d.path()), "missing.sh"), None);
        assert_eq!(resolve_script(None, "a.sh"), None);
    }
}
