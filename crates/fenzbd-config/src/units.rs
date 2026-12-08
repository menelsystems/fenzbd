//! Size strings with K/M/G/T/P suffixes (`from_units` in sabnzbd's `misc.py`).
//!
//! Options such as `bandwidth_max`, `cache_limit`, `quota_size` or sorter
//! `min_size` hold text like `100M` or `1.5G` (1024 based).

/// Convert `K/M/G/T/P` notation to a number of bytes.
///
/// Mirrors sabnzbd: `"-1"` gives `-1`, the first number in the text is used,
/// and text without a number gives `0`. Negative sizes are not supported.
#[must_use]
pub fn from_units(text: &str) -> f64 {
    let t = text.trim().to_uppercase();
    if t == "-1" {
        return -1.0;
    }
    let b = t.as_bytes();
    let Some(start) = b.iter().position(u8::is_ascii_digit) else {
        return 0.0;
    };
    let mut end = start;
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
    }
    while end < b.len() && b[end] == b'.' {
        end += 1;
    }
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
    }
    let number = &t[start..end];
    let mut after = end;
    while after < b.len() && (b[after] as char).is_whitespace() {
        after += 1;
    }
    let unit = b.get(after).copied().and_then(|c| match c {
        b'K' => Some(1),
        b'M' => Some(2),
        b'G' => Some(3),
        b'T' => Some(4),
        b'P' => Some(5),
        _ => None,
    });
    let Ok(n) = number.parse::<f64>() else {
        return 0.0;
    };
    n * 1024f64.powi(unit.unwrap_or(0))
}

/// [`from_units`] truncated to an integer byte count.
#[must_use]
pub fn from_units_int(text: &str) -> i64 {
    from_units(text) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units() {
        assert!((from_units("100M") - 104_857_600.0).abs() < f64::EPSILON);
        assert!((from_units("1.5 g") - 1_610_612_736.0).abs() < f64::EPSILON);
        assert!((from_units("512") - 512.0).abs() < f64::EPSILON);
        assert!((from_units("-1") + 1.0).abs() < f64::EPSILON);
        assert!(from_units("").abs() < f64::EPSILON);
        assert!(from_units("abc").abs() < f64::EPSILON);
        assert!(from_units("1..2").abs() < f64::EPSILON);
        assert_eq!(from_units_int("2K"), 2048);
        assert_eq!(from_units_int("20M"), 20 * 1024 * 1024);
    }
}
