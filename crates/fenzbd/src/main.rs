//! `fenzbd` binary: parse flags, start the app, wait for a signal or an API request.

use std::io::Write;
use std::process::ExitCode;

use clap::Parser;
use fenzbd::{App, ExitReason, Options};

#[tokio::main]
async fn main() -> ExitCode {
    let opts = match Options::try_parse() {
        Ok(o) => o,
        Err(e) => {
            let code = if e.use_stderr() { 2 } else { 0 };
            let _ = e.print();
            return ExitCode::from(code);
        }
    };
    if opts.version {
        let _ = writeln!(std::io::stdout(), "fenzbd {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if opts.logging.is_some_and(|l| !(-1..=2).contains(&l)) {
        let _ = writeln!(std::io::stderr(), "Invalid --logging level");
        return ExitCode::from(1);
    }
    let mut app = match App::start(opts).await {
        Ok(a) => a,
        Err(e) => {
            tracing::error!("{e:#}");
            let _ = writeln!(std::io::stderr(), "fenzbd: {e:#}");
            return ExitCode::from(2);
        }
    };
    let reason = tokio::select! {
        r = app.wait() => r,
        s = shutdown_signal() => {
            tracing::info!("Signal {s} caught, saving and exiting...");
            ExitReason::Shutdown
        }
    };
    let restart_args = app.options().restart_args(app.paused());
    if let Err(e) = app.stop().await {
        tracing::error!("{e:#}");
    }
    if let ExitReason::Restart { .. } = reason {
        restart(&restart_args);
    }
    ExitCode::SUCCESS
}

#[cfg(unix)]
async fn shutdown_signal() -> &'static str {
    use tokio::signal::unix::{SignalKind, signal};
    match (
        signal(SignalKind::interrupt()),
        signal(SignalKind::terminate()),
    ) {
        (Ok(mut i), Ok(mut t)) => tokio::select! {
            _ = i.recv() => "SIGINT",
            _ = t.recv() => "SIGTERM",
        },
        _ => {
            let _ = tokio::signal::ctrl_c().await;
            "SIGINT"
        }
    }
}

#[cfg(not(unix))]
async fn shutdown_signal() -> &'static str {
    let _ = tokio::signal::ctrl_c().await;
    "CTRL-C"
}

/// Re-executes the current binary with the preserved arguments (sabnzbd `os.execv`).
fn restart(args: &[String]) {
    let Ok(exe) = std::env::current_exe() else {
        tracing::error!("Cannot restart: executable path unknown");
        return;
    };
    tracing::info!("Restarting {} {:?}", exe.display(), args);
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = cmd.exec();
        tracing::error!("Restart failed: {err}");
    }
    #[cfg(not(unix))]
    if let Err(e) = cmd.spawn() {
        tracing::error!("Restart failed: {e}");
    }
}
