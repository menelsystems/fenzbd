//! `fenzbd` binary: parse flags, optionally daemonize, then build the runtime, start the app
//! and wait for a signal or an API request.

use std::io::Write;
use std::process::ExitCode;

use clap::Parser;
use fenzbd::{App, ExitReason, Options};

fn main() -> ExitCode {
    // `fenzbd healthcheck [HOST:PORT]`: container probe, handled before flag parsing so it
    // never conflicts with the positional NZB arguments.
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("healthcheck") {
        return match fenzbd::healthcheck::run(args.next()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "healthcheck failed: {e}");
                ExitCode::FAILURE
            }
        };
    }
    #[allow(unused_mut)] // only mutated on Unix (daemonize makes paths absolute)
    let mut opts = match Options::try_parse() {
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
    // Fork before any runtime thread exists.
    #[cfg(unix)]
    if opts.daemon
        && let Err(e) = fenzbd::daemon::daemonize(&mut opts)
    {
        let _ = writeln!(std::io::stderr(), "fenzbd: {e:#}");
        return ExitCode::from(2);
    }
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "fenzbd: cannot start the runtime: {e}");
            return ExitCode::from(2);
        }
    };
    runtime.block_on(run(opts))
}

async fn run(opts: Options) -> ExitCode {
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
