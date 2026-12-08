//! Shared helpers for the integration tests.
#![allow(dead_code, clippy::print_stdout, clippy::unwrap_used)]

use std::path::PathBuf;

use fenzbd_archive::find_unrar;

/// Deterministic, poorly compressible-looking test data.
pub(crate) fn blob(len: usize, seed: u32) -> Vec<u8> {
    let mut x = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
        .collect()
}

/// The `unrar` binary for tests that need the real thing.
///
/// Panics with instructions when it is missing, unless `FENZBD_SKIP_UNRAR_TESTS=1`, in which
/// case the caller should return early (`None`).
pub(crate) fn require_unrar() -> Option<PathBuf> {
    if let Some(p) = find_unrar() {
        return Some(p);
    }
    if std::env::var("FENZBD_SKIP_UNRAR_TESTS").as_deref() == Ok("1") {
        assert!(
            std::env::var_os("CI").is_none(),
            "FENZBD_SKIP_UNRAR_TESTS=1 is not allowed when CI is set: the unrar tests must run in CI"
        );
        println!(
            "NOTICE: SKIPPED, unrar not found (FENZBD_SKIP_UNRAR_TESTS=1); run with --nocapture to see this"
        );
        return None;
    }
    panic!(
        "unrar is required for this test but was not found. Install it (apt install unrar / \
         brew install rar), point FENZBD_UNRAR at it, or set FENZBD_SKIP_UNRAR_TESTS=1 to skip \
         the tests that need it."
    );
}
