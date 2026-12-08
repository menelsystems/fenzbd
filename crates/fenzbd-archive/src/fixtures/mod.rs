//! Writers for test archives (feature `fixtures`).
//!
//! * [`rar::write_stored`]: valid RAR5 archives using method STORE, optionally split into
//!   volumes, so RAR handling can be tested without the (non-free) RAR compressor.
//! * [`zip::write`] and [`sevenz::write`]: zip / 7z archives, optionally AES-encrypted.

pub mod rar;
pub mod sevenz;
pub mod zip;
