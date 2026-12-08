//! Small text formatters shared with sabnzbd's output (used in stage-log lines).

/// sabnzbd's `to_units`: base-1024 units, 0 decimals below MiB, 1 decimal above.
/// `to_units(1536.0, "B") == "2 KB"`, `to_units(0.0, "") == "0"`.
pub fn to_units(value: f64, postfix: &str) -> String {
    const TAGS: [&str; 6] = ["", "K", "M", "G", "T", "P"];
    if !value.is_finite() {
        return String::new();
    }
    let sign = if value < 0.0 { "-" } else { "" };
    let mut val = value.abs();
    let mut n = 0usize;
    while val >= 1024.0 && n < TAGS.len() - 1 {
        val /= 1024.0;
        n += 1;
    }
    let decimals = if n >= 2 { 1 } else { 0 };
    let factor = 10f64.powi(decimals);
    let mut rounded = round_half_even(val * factor) / factor;
    if rounded >= 1024.0 && n < TAGS.len() - 1 {
        rounded /= 1024.0;
        n += 1;
    }
    let decimals = if n >= 2 { 1 } else { 0 };
    if n == 0 && postfix.is_empty() {
        return format!("{sign}{rounded:.0}");
    }
    format!(
        "{sign}{rounded:.prec$} {}{postfix}",
        TAGS[n],
        prec = decimals as usize
    )
}

fn round_half_even(x: f64) -> f64 {
    let r = x.round();
    if (x - x.trunc()).abs() == 0.5 {
        // Python's round(): ties go to the even neighbour.
        let t = x.trunc();
        if (t as i64) % 2 == 0 { t } else { r }
    } else {
        r
    }
}

/// sabnzbd's `format_time_string`: `"1 day 2 hours 3 min 4 seconds"`.
pub fn format_time_string(seconds: u64) -> String {
    let mut parts = Vec::new();
    let mut s = seconds;
    let unit = |single: &str, n: u64| -> String {
        let single = if single == "minute" || (single == "second" && n == 1) {
            &single[..3]
        } else {
            single
        };
        if n == 1 {
            single.to_owned()
        } else {
            format!("{single}s")
        }
    };
    let days = s / 86_400;
    if days >= 1 {
        parts.push(format!("{days} {}", unit("day", days)));
        s -= days * 86_400;
    }
    let hours = s / 3600;
    if hours >= 1 {
        parts.push(format!("{hours} {}", unit("hour", hours)));
        s -= hours * 3600;
    }
    let minutes = s / 60;
    if minutes >= 1 {
        parts.push(format!("{minutes} {}", unit("minute", minutes)));
        s -= minutes * 60;
    }
    if s > 0 || parts.is_empty() {
        parts.push(format!("{s} {}", unit("second", s)));
    }
    parts.join(" ")
}

/// sabnzbd's `calc_age`: `"3d"`, `"5h"` or `"10m"` between `then` and `now` (unix seconds).
pub fn calc_age(then: i64, now: i64) -> String {
    let diff = now.saturating_sub(then).max(0);
    if diff >= 86_400 {
        format!("{}d", diff / 86_400)
    } else if diff >= 3600 {
        format!("{}h", diff / 3600)
    } else {
        format!("{}m", diff / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units() {
        assert_eq!(to_units(0.0, "B"), "0 B");
        assert_eq!(to_units(0.0, ""), "0");
        assert_eq!(to_units(1536.0, "B"), "2 KB");
        assert_eq!(to_units(1.2 * 1024.0 * 1024.0 * 1024.0, "B"), "1.2 GB");
        assert_eq!(to_units(1.5 * 1024.0 * 1024.0, ""), "1.5 M");
        assert_eq!(to_units(512.0 * 1024.0, ""), "512 K");
        assert_eq!(to_units(-2048.0, "B"), "-2 KB");
    }

    #[test]
    fn time_strings() {
        assert_eq!(format_time_string(0), "0 seconds");
        assert_eq!(format_time_string(1), "1 sec");
        assert_eq!(format_time_string(61), "1 min 1 sec");
        assert_eq!(format_time_string(3600 * 25 + 120), "1 day 1 hour 2 mins");
        assert_eq!(calc_age(0, 90_000), "1d");
        assert_eq!(calc_age(0, 7200), "2h");
        assert_eq!(calc_age(0, 600), "10m");
    }
}
