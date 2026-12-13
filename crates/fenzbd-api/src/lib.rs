//! sabnzbd-compatible HTTP API and embedded web UI for fenzbd.
//!
//! # Layout
//! - [`backend::Backend`]: the async seam to the engine. The binary implements it; tests and UI
//!   development use `testing::FakeBackend` (feature `testing`).
//! - [`value`]: an ordered value tree rendering to JSON and to sabnzbd's XML dialect.
//! - [`mod@format`]: exact formatting helpers (`to_units`, time left, ages, ...).
//! - [`auth`]: access levels, local networks, proxies, host check, sessions, CSRF, throttling.
//! - [`modes`]: the call table ([`modes::CALLS`]) and handlers for every `mode`/`name`.
//! - [`router`] / [`serve`]: the axum application (`/api`, UI, `/login`, `/logout`).
//!
//! # Usage
//! ```no_run
//! # async fn run(backend: std::sync::Arc<dyn fenzbd_api::Backend>) -> std::io::Result<()> {
//! let listener = tokio::net::TcpListener::bind("127.0.0.1:8080").await?;
//! fenzbd_api::serve(listener, backend, std::future::pending()).await
//! # }
//! ```
//!
//! # Notes for the binary
//! - Config changes made through `set_config` go to the shared `ConfigStore`; the engine must
//!   watch it (`ConfigStore::get()` snapshots) to apply them.
//! - TLS termination and `url_base` listening sockets are the binary's job; the router honours
//!   `url_base` by also serving everything under it.
//! - The UI gets the api key injected into `index.html` (`{{APIKEY}}`) for authenticated
//!   sessions and calls `api?mode=...&apikey=...` relative to the page.

pub mod auth;
pub mod backend;
mod browse;
pub mod format;
pub mod modes;
pub mod params;
mod server;
#[cfg(feature = "testing")]
pub mod testing;
pub mod v1;
pub mod value;
mod views;

pub use backend::{ApiError, Backend, COMPAT_VERSION};
pub use server::{ErrorBody, ErrorDetail, new_api_key, openapi, router, router_with_stop, serve};
