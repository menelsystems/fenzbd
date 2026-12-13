//! Shared helpers for the integration tests.
#![allow(dead_code, clippy::print_stdout, clippy::unwrap_used)]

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
