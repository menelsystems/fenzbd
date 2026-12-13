//! `sabnzbd.ini` compatible configuration: a lossless ini layer plus a typed [`Config`].
//!
//! # Layers
//! * [`ini`]: a parser/writer for the `configobj` dialect that keeps comments,
//!   key order, unknown keys and sections, so an unmodified file is written back
//!   byte for byte and edits touch only the changed lines.
//! * [`Config`]: every option of sabnzbd's `cfg.py` as a typed field (generated
//!   from one declarative table in `schema.rs`), plus [`ServerConfig`],
//!   [`Category`], [`RssFeed`], [`Sorter`] and [`Indexer`] items.
//! * [`ConfigStore`]: owns the file; `get()` returns an `Arc<Config>`,
//!   `update(|cfg| ..)` validates, writes atomically (keeping a `.bak`) and swaps.
//!
//! # Example
//! ```
//! # fn main() -> Result<(), fenzbd_config::Error> {
//! let dir = tempfile::tempdir().unwrap();
//! let store = fenzbd_config::ConfigStore::open(dir.path().join("sabnzbd.ini"))?;
//! assert_eq!(store.get().misc.port, 8080);
//! store.update(|cfg| {
//!     cfg.misc.port = 9090;
//!     Ok(())
//! })?;
//! assert_eq!(store.get().misc.port, 9090);
//! # Ok(()) }
//! ```
//!
//! # Semantics kept from sabnzbd
//! Booleans parse only as integers (`"true"` is false), numbers are clamped to
//! their range, lists are comma lists (a plain string splits on whitespace),
//! passwords may be stored as `!!!encoded!!!` and are written in plain text, and
//! the `*` category always exists. See `docs/spec/config.md`.
//!
//! Validators that need the running system (script folder contents, DNS
//! resolution of `host`, colour scheme files, program-dir checks) are not
//! enforced here; consumers apply them where the information exists.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

#[macro_use]
mod macros;

mod config;
mod consts;
mod error;
pub mod ini;
mod items;
#[doc(hidden)]
pub mod kind;
mod password;
mod paths;
mod schema;
pub mod settings;
mod store;
mod types;
pub mod units;

pub use config::{Config, ITEM_SECTIONS, LoadReport};
pub use consts::{CONFIG_CONVERSION_VERSION, CONFIG_VERSION, DEF_INI_FILE};
pub use error::{Error, Result};
pub use fenzbd_core::Secret;
pub use items::{
    Category, Indexer, RssFeed, ServerConfig, Sorter, clean_section_name, unique_name,
};
pub use kind::SetOutcome;
pub use password::{decode_password, encode_password};
pub use paths::{
    Os, PathRoots, ResolvedPaths, default_config_path, default_roots, evaluate_ini_path,
    normalize as normalize_path, profile_roots, real_path,
};
pub use schema::{
    AcenterConfig, AppriseConfig, LoggingConfig, MiscConfig, NcenterConfig, NscriptConfig,
    NtfosdConfig, ProwlConfig, PushbulletConfig, PushoverConfig,
};
pub use store::{ConfigStore, SETTINGS_FILE, write_atomic};
pub use types::{FilterType, PostProc, Priority, RssFilter, SortType, SslVerify};
