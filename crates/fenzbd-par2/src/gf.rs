//! Arithmetic in GF(2^16) as PAR 2.0 defines it.
//!
//! The field is built over the generator polynomial `x^16 + x^12 + x^3 + x + 1`
//! (`0x1100B`); `2` is a primitive element. Slice data is read as little-endian
//! 16-bit words. Scalar operations go through log/antilog tables; the bulk
//! multiply-accumulate over slice data uses per-constant split tables (two
//! 256-entry tables, one per byte of the word) processed eight bytes at a time.

use std::sync::OnceLock;

/// The PAR 2.0 field polynomial.
pub(crate) const POLY: u32 = 0x1100B;
/// Order of the multiplicative group, `2^16 - 1`.
pub(crate) const ORDER: u32 = 65535;

struct Tables {
    log: Box<[u16]>,
    alog: Box<[u16]>,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut log = vec![0u16; 65536].into_boxed_slice();
        let mut alog = vec![0u16; 65536].into_boxed_slice();
        let mut value: u32 = 1;
        for exponent in 0..ORDER {
            alog[exponent as usize] = value as u16;
            log[value as usize] = exponent as u16;
            value <<= 1;
            if value & 0x10000 != 0 {
                value ^= POLY;
            }
        }
        // alog[65535] wraps to alog[0] so `alog[(a + b) % ORDER]` never needs it,
        // but keep it consistent for callers indexing with `ORDER`.
        alog[ORDER as usize] = alog[0];
        Tables { log, alog }
    })
}

/// `2^exponent` in the field (exponent taken modulo 65535).
pub(crate) fn alog(exponent: u32) -> u16 {
    tables().alog[(exponent % ORDER) as usize]
}

#[cfg(test)]
/// Discrete logarithm base 2. `log(0)` is undefined and returns 0.
pub(crate) fn log(value: u16) -> u32 {
    u32::from(tables().log[value as usize])
}

/// Field multiplication.
pub(crate) fn mul(a: u16, b: u16) -> u16 {
    if a == 0 || b == 0 {
        return 0;
    }
    let t = tables();
    let sum = u32::from(t.log[a as usize]) + u32::from(t.log[b as usize]);
    t.alog[(sum % ORDER) as usize]
}

/// Multiplicative inverse; `inv(0)` is undefined and returns 0.
pub(crate) fn inv(a: u16) -> u16 {
    if a == 0 {
        return 0;
    }
    let t = tables();
    t.alog[((ORDER - u32::from(t.log[a as usize])) % ORDER) as usize]
}

#[cfg(test)]
/// Field division `a / b`; `b` must be non-zero (returns 0 otherwise).
pub(crate) fn div(a: u16, b: u16) -> u16 {
    if a == 0 || b == 0 {
        return 0;
    }
    let t = tables();
    let diff = ORDER + u32::from(t.log[a as usize]) - u32::from(t.log[b as usize]);
    t.alog[(diff % ORDER) as usize]
}

#[cfg(test)]
/// `base^exponent` in the field.
pub(crate) fn pow(base: u16, exponent: u32) -> u16 {
    if exponent == 0 {
        return 1;
    }
    if base == 0 {
        return 0;
    }
    let l = u64::from(log(base)) * u64::from(exponent) % u64::from(ORDER);
    alog(l as u32)
}

/// Maximum number of input slices a recovery set can have: the number of
/// exponents coprime to 65535 (φ(65535) = 32768).
pub(crate) const MAX_INPUT_SLICES: usize = 32768;

/// The logarithms of the PAR 2.0 input-slice constants, in slice order.
///
/// Input slice `i` gets the constant `2^l_i` where `l_i` is the `i`-th positive
/// integer not divisible by 3, 5, 17 or 257 (i.e. coprime to 65535).
/// Returns `None` when more than [`MAX_INPUT_SLICES`] are requested.
pub(crate) fn input_logs(count: usize) -> Option<Vec<u32>> {
    if count > MAX_INPUT_SLICES {
        return None;
    }
    let mut out = Vec::with_capacity(count);
    let mut l: u32 = 0;
    while out.len() < count {
        l += 1;
        if l % 3 != 0 && l % 5 != 0 && l % 17 != 0 && l % 257 != 0 {
            out.push(l);
        }
    }
    Some(out)
}

/// Coefficient of an input slice (given by the log of its constant) in the
/// recovery slice with `exponent`: `(2^input_log)^exponent`.
pub(crate) fn coefficient(input_log: u32, exponent: u32) -> u16 {
    let l = u64::from(input_log) * u64::from(exponent) % u64::from(ORDER);
    alog(l as u32)
}

/// Split multiplication tables for one constant `c`:
/// `c * w == lo[w & 0xff] ^ hi[w >> 8]`.
#[derive(Clone)]
pub(crate) struct MulTable {
    lo: [u16; 256],
    hi: [u16; 256],
}

impl std::fmt::Debug for MulTable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MulTable").field("c", &self.lo[1]).finish()
    }
}

impl MulTable {
    /// Build the tables for `c` by doubling (no log-table lookups).
    pub(crate) fn new(c: u16) -> Self {
        let mut basis = [0u16; 16];
        let mut v = c;
        for slot in &mut basis {
            *slot = v;
            v = if v & 0x8000 != 0 {
                (v << 1) ^ ((POLY & 0xFFFF) as u16)
            } else {
                v << 1
            };
        }
        let mut lo = [0u16; 256];
        let mut hi = [0u16; 256];
        for b in 1..256usize {
            let low = b.trailing_zeros() as usize;
            lo[b] = lo[b & (b - 1)] ^ basis[low];
            hi[b] = hi[b & (b - 1)] ^ basis[8 + low];
        }
        Self { lo, hi }
    }

    #[inline(always)]
    fn word(&self, w: u64) -> u64 {
        u64::from(self.lo[(w as u8) as usize] ^ self.hi[((w >> 8) as u8) as usize])
    }

    #[inline(always)]
    fn quad(&self, s: u64) -> u64 {
        self.word(s)
            | (self.word(s >> 16) << 16)
            | (self.word(s >> 32) << 32)
            | (self.word(s >> 48) << 48)
    }

    /// `dst ^= c * src`, both interpreted as little-endian u16 words.
    /// Lengths must be equal and even.
    pub(crate) fn mul_acc(&self, dst: &mut [u8], src: &[u8]) {
        debug_assert_eq!(dst.len(), src.len());
        debug_assert_eq!(dst.len() % 2, 0);
        let mut d8 = dst.chunks_exact_mut(8);
        let mut s8 = src.chunks_exact(8);
        for (d, s) in (&mut d8).zip(&mut s8) {
            let sv = u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]);
            let dv = u64::from_le_bytes([d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]]);
            d.copy_from_slice(&(dv ^ self.quad(sv)).to_le_bytes());
        }
        for (d, s) in d8
            .into_remainder()
            .chunks_exact_mut(2)
            .zip(s8.remainder().chunks_exact(2))
        {
            let w = u64::from(u16::from_le_bytes([s[0], s[1]]));
            let r = self.word(w) as u16 ^ u16::from_le_bytes([d[0], d[1]]);
            d.copy_from_slice(&r.to_le_bytes());
        }
    }
}

#[cfg(test)]
/// `dst ^= c * src` for a single constant (convenience; builds a table).
pub(crate) fn mul_acc(dst: &mut [u8], src: &[u8], c: u16) {
    match c {
        0 => {}
        1 => {
            for (d, s) in dst.iter_mut().zip(src) {
                *d ^= *s;
            }
        }
        _ => MulTable::new(c).mul_acc(dst, src),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reference carry-less multiply with reduction.
    fn slow_mul(a: u16, b: u16) -> u16 {
        let mut r: u32 = 0;
        for i in 0..16 {
            if b & (1 << i) != 0 {
                r ^= u32::from(a) << i;
            }
        }
        for bit in (16..32).rev() {
            if r & (1 << bit) != 0 {
                r ^= POLY << (bit - 16);
            }
        }
        r as u16
    }

    fn sample() -> Vec<u16> {
        let mut x: u32 = 0x1234_5678;
        let mut v = vec![0, 1, 2, 3, 0x8000, 0xFFFF, 0x100B];
        for _ in 0..200 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            v.push(x as u16);
        }
        v
    }

    #[test]
    fn generator_is_primitive() {
        // All 65535 powers of 2 are distinct and non-zero.
        let mut seen = vec![false; 65536];
        for e in 0..ORDER {
            let v = alog(e);
            assert_ne!(v, 0);
            assert!(!seen[v as usize], "repeat at {e}");
            seen[v as usize] = true;
        }
        assert_eq!(alog(ORDER), 1);
    }

    #[test]
    fn mul_matches_reference() {
        let s = sample();
        for &a in &s {
            for &b in &s {
                assert_eq!(mul(a, b), slow_mul(a, b), "{a} * {b}");
            }
        }
    }

    #[test]
    fn field_laws() {
        let s = sample();
        for &a in &s {
            assert_eq!(mul(a, 1), a);
            assert_eq!(mul(a, 0), 0);
            if a != 0 {
                assert_eq!(mul(a, inv(a)), 1);
                assert_eq!(div(a, a), 1);
            }
            for &b in s.iter().take(40) {
                assert_eq!(mul(a, b), mul(b, a));
                if b != 0 {
                    assert_eq!(mul(div(a, b), b), a);
                }
                for &c in s.iter().take(15) {
                    assert_eq!(mul(mul(a, b), c), mul(a, mul(b, c)));
                    assert_eq!(mul(a, b ^ c), mul(a, b) ^ mul(a, c));
                }
            }
        }
    }

    #[test]
    fn pow_matches_repeated_mul() {
        for &a in sample().iter().take(20) {
            let mut acc = 1u16;
            for e in 0..50 {
                assert_eq!(pow(a, e), acc);
                acc = mul(acc, a);
            }
        }
    }

    #[test]
    fn input_constants_follow_the_spec() {
        let logs = input_logs(20).unwrap_or_default();
        assert_eq!(
            logs,
            vec![
                1, 2, 4, 7, 8, 11, 13, 14, 16, 19, 22, 23, 26, 28, 29, 31, 32, 37, 38, 41
            ]
        );
        let all = input_logs(MAX_INPUT_SLICES).unwrap_or_default();
        assert_eq!(all.len(), MAX_INPUT_SLICES);
        assert!(all.iter().all(|&l| l < ORDER));
        assert!(input_logs(MAX_INPUT_SLICES + 1).is_none());
    }

    #[test]
    fn split_table_matches_scalar() {
        let mut src = vec![0u8; 1030];
        let mut x: u32 = 99;
        for b in &mut src {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            *b = (x >> 16) as u8;
        }
        for &c in &sample()[..30] {
            let mut dst = vec![0x5Au8; src.len()];
            let mut expect = dst.clone();
            for (d, s) in expect.chunks_exact_mut(2).zip(src.chunks_exact(2)) {
                let w = u16::from_le_bytes([s[0], s[1]]);
                let r = u16::from_le_bytes([d[0], d[1]]) ^ mul(c, w);
                d.copy_from_slice(&r.to_le_bytes());
            }
            mul_acc(&mut dst, &src, c);
            assert_eq!(dst, expect, "c={c}");
        }
    }
}
