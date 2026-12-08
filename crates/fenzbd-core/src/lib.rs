//! Shared vocabulary for fenzbd's engine, downloader, post-processor, store and API.
//!
//! This crate contains **no IO**. It defines:
//! - identifiers ([`NzoId`], [`JobKey`], [`ArticleKey`], [`ServerIdx`]),
//! - the externally visible domain enums ([`Priority`], [`PostProcessing`], [`JobStatus`]) with
//!   the exact numeric/string encodings sabnzbd's API uses,
//! - the messages exchanged between the engine and the downloader ([`work`]),
//! - the post-processing contract ([`post`]),
//! - the event bus payload ([`Event`]).
//!
//! See `docs/design/core.md` for the architecture these types serve.

pub mod event;
pub mod ids;
pub mod model;
pub mod post;
pub mod secret;
pub mod servers;
pub mod work;

pub use event::Event;
pub use ids::{ArticleKey, JobKey, NzoId, ServerIdx};
pub use model::{JobStatus, ParseEnumError, PostProcessing, Priority};
pub use secret::Secret;
pub use servers::ServerSet;
