//! The fenzbd daemon: command line, startup, logging, HTTP(S) and the glue between the
//! engine, downloader, post-processor, services and API.
//!
//! `main` only parses [`cli::Options`], calls [`app::App::start`] and waits for a signal or an
//! API shutdown/restart. Everything else lives here so tests can run the full application
//! in-process (see `fenzbd-testkit`'s `TestApp`).
//!
//! ```no_run
//! # async fn demo() -> anyhow::Result<()> {
//! use fenzbd::app::App;
//! use fenzbd::cli::Options;
//! let app = App::start(Options::default()).await?;
//! println!("listening on {:?}", app.http_addr());
//! app.stop().await
//! # }
//! ```

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

pub mod app;
mod backend;
pub mod cli;
mod control;
pub mod convert;
#[cfg(unix)]
pub mod daemon;
mod dashboard;
pub mod glue;
pub mod healthcheck;
mod live;
pub mod logging;
pub mod tls;

pub use app::{App, AppHandle, ExitReason};
pub use cli::Options;
