//! CRC32 (IEEE, as used by PAR 2.0 IFSC packets and yEnc) algebra.
//!
//! Besides plain hashing (done by `crc32fast`) PAR 2.0 work needs:
//! - [`crc32_combine`]: CRC of `A || B` from the CRCs of `A` and `B`;
//! - [`crc32_zero_unpad`]: CRC of `A` from the CRC of `A || 0^n` (IFSC stores the
//!   CRC of the zero-padded final slice);
//! - a rolling CRC over a fixed-size window for the sliding slice search.
//!
//! All of these are linear maps over GF(2) on the 32-bit CRC register, so they
//! are expressed with 32×32 bit matrices raised to powers by squaring.

use std::sync::OnceLock;

const POLY_REFLECTED: u32 = 0xEDB8_8320;

fn table() -> &'static [u32; 256] {
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [0u32; 256];
        for (i, slot) in t.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    (c >> 1) ^ POLY_REFLECTED
                } else {
                    c >> 1
                };
            }
            *slot = c;
        }
        t
    })
}

/// CRC32 of `data` (IEEE).
pub fn crc32(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

/// A linear map on 32-bit values, stored by columns: `col[i] = M(1 << i)`.
#[derive(Clone, Copy)]
struct Gf2Matrix([u32; 32]);

impl Gf2Matrix {
    fn apply(&self, v: u32) -> u32 {
        let mut out = 0;
        let mut v = v;
        let mut i = 0;
        while v != 0 {
            if v & 1 != 0 {
                out ^= self.0[i];
            }
            v >>= 1;
            i += 1;
        }
        out
    }

    /// `self ∘ other`.
    fn compose(&self, other: &Self) -> Self {
        let mut col = [0u32; 32];
        for (c, o) in col.iter_mut().zip(other.0.iter()) {
            *c = self.apply(*o);
        }
        Self(col)
    }

    fn identity() -> Self {
        let mut col = [0u32; 32];
        for (i, c) in col.iter_mut().enumerate() {
            *c = 1 << i;
        }
        Self(col)
    }

    fn pow(&self, mut n: u64) -> Self {
        let mut result = Self::identity();
        let mut base = *self;
        while n != 0 {
            if n & 1 != 0 {
                result = result.compose(&base);
            }
            base = base.compose(&base);
            n >>= 1;
        }
        result
    }
}

/// One zero byte through the (unconditioned) CRC register.
fn zero_step(s: u32) -> u32 {
    (s >> 8) ^ table()[(s & 0xFF) as usize]
}

/// Inverse of [`zero_step`]: the top byte of `T[x]` is unique per `x`.
fn zero_step_inverse(r: u32) -> u32 {
    static INV: OnceLock<[u8; 256]> = OnceLock::new();
    let inv = INV.get_or_init(|| {
        let mut inv = [0u8; 256];
        for (x, t) in table().iter().enumerate() {
            inv[(t >> 24) as usize] = x as u8;
        }
        inv
    });
    let x = inv[(r >> 24) as usize];
    let high = r ^ table()[x as usize];
    (high << 8) | u32::from(x)
}

fn matrix_of(f: impl Fn(u32) -> u32) -> Gf2Matrix {
    let mut col = [0u32; 32];
    for (i, c) in col.iter_mut().enumerate() {
        *c = f(1 << i);
    }
    Gf2Matrix(col)
}

fn zeros_matrix(n: u64) -> Gf2Matrix {
    static ONE: OnceLock<Gf2Matrix> = OnceLock::new();
    ONE.get_or_init(|| matrix_of(zero_step)).pow(n)
}

fn unzeros_matrix(n: u64) -> Gf2Matrix {
    static ONE: OnceLock<Gf2Matrix> = OnceLock::new();
    ONE.get_or_init(|| matrix_of(zero_step_inverse)).pow(n)
}

/// CRC32 of `A || B` given `crc_a = crc32(A)`, `crc_b = crc32(B)` and `len_b = |B|`.
pub fn crc32_combine(crc_a: u32, crc_b: u32, len_b: u64) -> u32 {
    zeros_matrix(len_b).apply(crc_a) ^ crc_b
}

/// CRC32 of `A || 0^n` given `crc32(A)`.
pub fn crc32_zero_pad(crc: u32, n: u64) -> u32 {
    // crc32(A || 0^n) = combine(crc(A), crc(0^n), n); crc(0^n) = Z^n(F) ^ F.
    let f = 0xFFFF_FFFF;
    let m = zeros_matrix(n);
    m.apply(crc ^ f) ^ f
}

/// CRC32 of `A` given `crc32(A || 0^n)`; the inverse of [`crc32_zero_pad`].
pub fn crc32_zero_unpad(crc: u32, n: u64) -> u32 {
    let f = 0xFFFF_FFFF;
    unzeros_matrix(n).apply(crc ^ f) ^ f
}

/// Rolling CRC32 over a fixed window length.
#[derive(Clone)]
pub(crate) struct RollingCrc {
    /// Contribution of the byte leaving the window: `Z^len(T[b])`.
    out: Box<[u32; 256]>,
    /// Constant correction for the register conditioning.
    k: u32,
}

impl std::fmt::Debug for RollingCrc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RollingCrc").finish_non_exhaustive()
    }
}

impl RollingCrc {
    pub(crate) fn new(window: u64) -> Self {
        let z = zeros_matrix(window);
        let t = table();
        let mut out = Box::new([0u32; 256]);
        for (b, o) in out.iter_mut().enumerate() {
            *o = z.apply(t[b]);
        }
        let init = 0xFFFF_FFFFu32;
        let k = z.apply(zero_step(init) ^ init);
        Self { out, k }
    }

    /// Given `crc` = CRC32 of `window[p..p+len]`, return the CRC32 of
    /// `window[p+1..p+len+1]` where `leaving = data[p]`, `entering = data[p+len]`.
    #[inline(always)]
    pub(crate) fn roll(&self, crc: u32, leaving: u8, entering: u8) -> u32 {
        let s = crc ^ 0xFFFF_FFFF;
        let stepped = (s >> 8) ^ table()[((s ^ u32::from(entering)) & 0xFF) as usize];
        (stepped ^ self.out[leaving as usize] ^ self.k) ^ 0xFFFF_FFFF
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data(n: usize) -> Vec<u8> {
        let mut x: u32 = 7;
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn table_matches_crc32fast() {
        let d = data(1000);
        let mut s = 0xFFFF_FFFFu32;
        for b in &d {
            s = (s >> 8) ^ table()[((s ^ u32::from(*b)) & 0xFF) as usize];
        }
        assert_eq!(s ^ 0xFFFF_FFFF, crc32(&d));
    }

    #[test]
    fn combine() {
        let d = data(5000);
        for split in [0, 1, 7, 100, 4999, 5000] {
            let (a, b) = d.split_at(split);
            assert_eq!(
                crc32_combine(crc32(a), crc32(b), b.len() as u64),
                crc32(&d)
            );
        }
    }

    #[test]
    fn pad_and_unpad() {
        let d = data(333);
        for n in [0u64, 1, 3, 64, 1000, 384_000] {
            let mut padded = d.clone();
            padded.resize(d.len() + n as usize, 0);
            let crc_padded = crc32(&padded);
            assert_eq!(crc32_zero_pad(crc32(&d), n), crc_padded);
            assert_eq!(crc32_zero_unpad(crc_padded, n), crc32(&d));
        }
        assert_eq!(crc32_zero_unpad(crc32(&[0; 10]), 10), 0);
    }

    #[test]
    fn rolling_matches_direct_everywhere() {
        let d = data(3000);
        for window in [1usize, 4, 64, 1000] {
            let r = RollingCrc::new(window as u64);
            let mut crc = crc32(&d[..window]);
            for p in 0..d.len() - window {
                assert_eq!(crc, crc32(&d[p..p + window]), "window {window} at {p}");
                crc = r.roll(crc, d[p], d[p + window]);
            }
        }
    }
}
