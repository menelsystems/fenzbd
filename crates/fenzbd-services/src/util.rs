//! Small helpers shared by the services.

use std::time::Duration;

use chrono::{DateTime, Utc};

/// Program version used in `User-Agent` headers (`SABnzbd/<version>` keeps indexers that
/// whitelist the string working).
pub const SAB_VERSION: &str = "5.2.0";

/// The `User-Agent` sent with every outgoing request.
pub fn user_agent() -> String {
    format!("SABnzbd/{SAB_VERSION}")
}

/// A `reqwest` client configured like sabnzbd's urllib usage: our user agent, redirects
/// followed, no automatic decompression (callers decode `Content-Encoding` themselves so a
/// broken gzip body can fall back to being used as-is), certificate verification optional.
pub(crate) fn http_client(verify_certs: bool) -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(user_agent())
        .timeout(Duration::from_secs(60))
        .danger_accept_invalid_certs(!verify_certs)
        .build()
        .unwrap_or_default()
}

/// Format a byte count like sabnzbd's `to_units`: `1.5 G`, `12 K`, `100`.
pub fn to_units(value: u64) -> String {
    const TAB: [&str; 6] = ["", "K", "M", "G", "T", "P"];
    #[allow(clippy::cast_precision_loss)]
    let v = value as f64;
    let mut n = if v < 1024.0 {
        0
    } else {
        ((v.log2() / 10.0).trunc() as usize).min(5)
    };
    let mut decimals = usize::from(n > 1);
    let round = |x: f64, d: usize| {
        let p = 10f64.powi(i32::try_from(d).unwrap_or(0));
        (x * p).round() / p
    };
    let mut scaled = round(v / 2f64.powi(10 * i32::try_from(n).unwrap_or(0)), decimals);
    if n < 5 && scaled >= 1024.0 {
        n += 1;
        decimals = usize::from(n > 1);
        scaled = round(scaled / 1024.0, decimals);
    }
    if n == 0 {
        format!("{scaled:.decimals$}")
    } else {
        format!("{scaled:.decimals$} {}", TAB[n])
    }
}

/// Short human age (`3d`, `5h`, `12m`) between `then` and `now` (unix seconds).
pub fn calc_age(then: i64, now: i64) -> String {
    let diff = (now - then).max(0);
    let (days, secs) = (diff / 86_400, diff % 86_400);
    if days > 0 {
        format!("{days}d")
    } else if secs >= 3600 {
        format!("{}h", secs / 3600)
    } else {
        format!("{}m", secs / 60)
    }
}

/// The registrable-ish host of a URL (`api.example.co.uk` gives `example.co.uk`), as shown in
/// the RSS UI. Never fails: unparseable input gives an empty string.
pub fn base_url(url: &str) -> String {
    let host = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .or_else(|| {
            (!url.contains("://") && !url.starts_with("//"))
                .then(|| url::Url::parse(&format!("http://{url}")).ok())
                .flatten()
                .and_then(|u| u.host_str().map(str::to_owned))
        });
    let Some(host) = host else {
        return String::new();
    };
    let parts: Vec<&str> = host.split('.').collect();
    if parts.len() < 3 {
        return host;
    }
    let n = parts.len();
    if parts[n - 2].len() < 4 {
        parts[n - 3..].join(".")
    } else {
        parts[n - 2..].join(".")
    }
}

/// Case-insensitive "does `text` contain any of `needles`" (sabnzbd `match_str`).
pub(crate) fn contains_any(text: &str, needles: &[String]) -> bool {
    let t = text.to_lowercase();
    needles
        .iter()
        .any(|n| !n.is_empty() && t.contains(&n.to_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units() {
        assert_eq!(to_units(0), "0");
        assert_eq!(to_units(1023), "1023");
        assert_eq!(to_units(1024), "1 K");
        assert_eq!(to_units(1_209_464_000), "1.1 G");
        assert_eq!(to_units(1_048_575), "1.0 M");
        assert_eq!(to_units(5 * 1024 * 1024), "5.0 M");
    }

    #[test]
    fn age() {
        assert_eq!(calc_age(0, 3 * 86_400 + 5), "3d");
        assert_eq!(calc_age(0, 5 * 3600 + 5), "5h");
        assert_eq!(calc_age(0, 12 * 60 + 5), "12m");
    }

    #[test]
    fn base() {
        assert_eq!(base_url("https://api.example.com/x"), "example.com");
        assert_eq!(base_url("https://api.example.co.uk/x"), "example.co.uk");
        assert_eq!(base_url("http://localhost:8080/x"), "localhost");
        assert_eq!(base_url("example.org"), "example.org");
        assert_eq!(base_url(""), "");
    }
}
