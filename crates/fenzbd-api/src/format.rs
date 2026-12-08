//! Value formatting helpers with sabnzbd's exact output (`docs/spec/api.md` section 3).

const UNITS: [&str; 6] = ["", "K", "M", "G", "T", "P"];

/// One GiB, for the `diskspace*` conversions.
pub const GIB: f64 = 1_073_741_824.0;

/// `to_units`: `1536` -> `"2 K"`, `1.2 GiB` with postfix `"B"` -> `"1.2 GB"`.
///
/// Base 1024; no decimals below M, one decimal from M up; a value that rounds up to 1024
/// moves to the next unit; no unit at all when the value is under 1024 and `postfix` is empty.
pub fn to_units(val: f64, postfix: &str) -> String {
    if val.is_nan() {
        return String::new();
    }
    let (sign, val) = if val < 0.0 { ("-", -val) } else { ("", val) };
    let mut n: usize = if val < 1024.0 {
        0
    } else {
        // log2(val) / 10, truncated, capped at the last unit.
        usize::try_from((val.log2() / 10.0).trunc() as i64)
            .unwrap_or(0)
            .min(5)
    };
    let mut decimals: usize = usize::from(n > 1);
    let scale = |n: usize| 2f64.powi(10 * i32::try_from(n).unwrap_or(0));
    let mut v = round_to(val / scale(n), decimals);
    if n < 5 && v >= 1024.0 {
        n += 1;
        if n > 1 {
            decimals = 1;
        }
        v = round_to(v / 1024.0, decimals);
    }
    let units = if n == 0 && postfix.is_empty() {
        String::new()
    } else {
        format!(" {}{postfix}", UNITS[n])
    };
    format!("{sign}{v:.decimals$}{units}")
}

fn round_to(v: f64, decimals: usize) -> f64 {
    format!("{v:.decimals$}").parse().unwrap_or(v)
}

/// `to_units` for integer byte counts.
pub fn units_u64(val: u64, postfix: &str) -> String {
    to_units(val as f64, postfix)
}

/// `"%.2f" % (bytes / 1048576)`.
pub fn mb_str(bytes: u64) -> String {
    format!("{:.2}", bytes as f64 / 1_048_576.0)
}

/// `format_time_left`: `H:MM:SS` or `D:HH:MM:SS`; non-positive -> `0:00:00`.
pub fn format_time_left(total_seconds: i64) -> String {
    if total_seconds <= 0 {
        return "0:00:00".to_owned();
    }
    let (minutes, seconds) = (total_seconds / 60, total_seconds % 60);
    let (hours, minutes) = (minutes / 60, minutes % 60);
    let (days, hours) = (hours / 24, hours % 24);
    if days > 0 {
        format!("{days}:{hours:02}:{minutes:02}:{seconds:02}")
    } else {
        format!("{hours}:{minutes:02}:{seconds:02}")
    }
}

/// `calc_timeleft(bytes_left, bps)`.
pub fn calc_timeleft(bytes_left: f64, bps: f64) -> String {
    if bytes_left <= 0.0 || bps <= 0.0 {
        return "0:00:00".to_owned();
    }
    format_time_left((bytes_left / bps) as i64)
}

/// `calc_age`: `"3d"`, `"5h"`, `"10m"` (truncating), given the age in seconds.
pub fn calc_age(age_secs: i64) -> String {
    let age_secs = age_secs.max(0);
    if age_secs >= 86_400 {
        format!("{}d", age_secs / 86_400)
    } else if age_secs >= 3600 {
        format!("{}h", age_secs / 3600)
    } else {
        format!("{}m", age_secs / 60)
    }
}

/// The queue `avg_age` field: `"-"` when the date is before year 2000.
pub fn avg_age(avg_date: i64, now: i64) -> String {
    // 2000-01-01T00:00:00Z
    if avg_date < 946_684_800 {
        "-".to_owned()
    } else {
        calc_age(now - avg_date)
    }
}

/// `str(int(((mb - mbleft) / mb) * 100))`, or `"0"` when `mb == mbleft`.
pub fn percentage(bytes: u64, bytes_left: u64) -> String {
    let mb = bytes as f64 / 1_048_576.0;
    let mbleft = bytes_left as f64 / 1_048_576.0;
    #[allow(clippy::float_cmp)]
    if mb == mbleft || mb == 0.0 {
        "0".to_owned()
    } else {
        format!("{}", (((mb - mbleft) / mb) * 100.0) as i64)
    }
}

/// `pause_int`: `"0"` or `M:SS` remaining (with a `-` prefix when overdue).
pub fn pause_int(remaining_secs: Option<i64>) -> String {
    match remaining_secs {
        None => "0".to_owned(),
        Some(v) => {
            let sign = if v < 0 { "-" } else { "" };
            let v = v.abs();
            format!("{sign}{}:{:02}", v / 60, v % 60)
        }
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
        assert_eq!(to_units(1.2 * GIB, "B"), "1.2 GB");
        assert_eq!(to_units(512.0 * 1024.0, ""), "512 K");
        assert_eq!(to_units(1.5 * 1048576.0, ""), "1.5 M");
        assert_eq!(to_units(1_048_575.0, ""), "1.0 M");
        assert_eq!(to_units(-2048.0, "B"), "-2 KB");
        assert_eq!(to_units(1000.0, ""), "1000");
        assert_eq!(to_units(1099511627776.0 * 1.2, ""), "1.2 T");
    }

    #[test]
    fn time_left() {
        assert_eq!(format_time_left(312), "0:05:12");
        assert_eq!(format_time_left(93_784), "1:02:03:04");
        assert_eq!(format_time_left(0), "0:00:00");
        assert_eq!(calc_timeleft(0.0, 10.0), "0:00:00");
        assert_eq!(calc_timeleft(100.0, 10.0), "0:00:10");
    }

    #[test]
    fn ages() {
        assert_eq!(calc_age(3 * 86_400 + 5), "3d");
        assert_eq!(calc_age(5 * 3600), "5h");
        assert_eq!(calc_age(600), "10m");
        assert_eq!(avg_age(0, 1_700_000_000), "-");
    }

    #[test]
    fn pct_and_pause() {
        assert_eq!(percentage(100 << 20, 100 << 20), "0");
        assert_eq!(percentage(100 << 20, 50 << 20), "50");
        assert_eq!(percentage(3 << 20, 1 << 20), "66");
        assert_eq!(pause_int(None), "0");
        assert_eq!(pause_int(Some(125)), "2:05");
        assert_eq!(pause_int(Some(-5)), "-0:05");
        assert_eq!(mb_str(1_572_864), "1.50");
    }
}
