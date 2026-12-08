//! Test fixtures for fenzbd's end-to-end tests.
//!
//! * [`Release`]: builds a synthetic release: deterministic payload files, optionally packed
//!   (RAR stored / 7z / zip), par2 recovery data, yEnc articles and an NZB; then loads the
//!   articles into [`fenzbd_nntp::mock::MockServer`]s with chosen articles missing.
//! * [`TestApp`]: the full `fenzbd` application in-process on an ephemeral port with a temp
//!   home directory and a generated `sabnzbd.ini`.
//! * [`ApiClient`]: a small `/api` client (JSON, multipart `addfile`, polling helpers).
//!
//! ```no_run
//! # async fn demo() -> anyhow::Result<()> {
//! use std::collections::HashSet;
//! use fenzbd_testkit::{Packing, Release, TestApp};
//!
//! let release = Release::builder("Some.Release")
//!     .file("data.bin", 2 << 20)
//!     .packing(Packing::Zip)
//!     .par2(10)
//!     .build()?;
//! let server = release.mock_server(&HashSet::new()).await;
//! let app = TestApp::builder().server("main", server.addr(), 0).start().await?;
//! let r = app.client().addfile(&release.nzb_filename(), release.nzb().into_bytes(), &[]).await?;
//! # let _ = r; Ok(()) }
//! ```

mod app;
mod client;
mod release;
mod rng;

pub use app::{API_KEY, NZB_KEY, TestApp, TestAppBuilder};
pub use client::{ApiClient, poll};
pub use release::{Article, POST_DATE, Packing, PostedFile, Release, ReleaseBuilder, par2_ids};

/// Whether tests that need the `unrar` binary should be skipped
/// (`FENZBD_SKIP_UNRAR_TESTS` set to anything but `0`/empty).
#[must_use]
pub fn skip_unrar_tests() -> bool {
    std::env::var("FENZBD_SKIP_UNRAR_TESTS").is_ok_and(|v| !v.is_empty() && v != "0")
}
