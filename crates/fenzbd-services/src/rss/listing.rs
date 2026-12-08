//! Feed fetching (with sabnzbd's error wording) and the per-feed job lists the API shows.

use chrono::TimeZone;
use fenzbd_config::Config;
use fenzbd_store::model::{RssItem, RssState};
use fenzbd_store::{RssQuery, Store};
use serde::Serialize;

use super::feed::{FeedEntry, parse_feed_counted};
use super::special_site;
use crate::error::Result;
use crate::util;

/// Largest feed document accepted (compressed or decompressed).
const MAX_FEED_BYTES: usize = 10 * 1024 * 1024;

/// Fetch and parse one feed URI. `Err` carries the user facing message sabnzbd would report.
pub(super) async fn fetch_uri(
    client: &reqwest::Client,
    uri: &str,
) -> std::result::Result<Vec<FeedEntry>, String> {
    let uri = uri.replace(' ', "%20");
    let uri = match uri.strip_prefix("feed://") {
        Some(rest) => format!("http://{rest}"),
        None => uri,
    };
    let auth = || format!("Do not have valid authentication for feed {uri}");
    let failed = |why: &str| format!("Failed to retrieve RSS from {uri}: {why}");

    let mut resp = match client
        .get(&uri)
        .header(reqwest::header::ACCEPT_ENCODING, "gzip")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            let mut text = e.to_string();
            let mut src = std::error::Error::source(&e);
            while let Some(s) = src {
                text.push_str(": ");
                text.push_str(&s.to_string());
                src = s.source();
            }
            return Err(if text.to_lowercase().contains("certificate") {
                format!(
                    "Server {} uses an untrusted HTTPS certificate - https://sabnzbd.org/certificate-errors",
                    util::base_url(&uri)
                )
            } else {
                failed(&text)
            });
        }
    };
    let status = resp.status().as_u16();
    if matches!(status, 401..=403) {
        return Err(auth());
    }
    if (500..=599).contains(&status) {
        return Err(format!(
            "Server side error (server code {status}); could not get {uri}"
        ));
    }
    let final_url = resp.url().to_string();
    if status >= 400 {
        return Err(failed(&format!("HTTP status {status}")));
    }
    let gzip = resp
        .headers()
        .get(reqwest::header::CONTENT_ENCODING)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("gzip"));
    let body = util::read_body(&mut resp, gzip, MAX_FEED_BYTES)
        .await
        .map_err(|e| match e {
            util::BodyError::TooLarge => failed("feed is too large"),
            _ => failed("could not read the response"),
        })?;
    match parse_feed_counted(&body) {
        Ok((entries, raw)) => {
            if raw == 0 {
                tracing::info!("RSS Feed {uri} was empty");
                Err(format!("RSS Feed {uri} was empty"))
            } else {
                Ok(entries)
            }
        }
        Err(e) => {
            if final_url != uri && final_url.contains("login") {
                Err(auth())
            } else {
                Err(failed(&e.to_string()))
            }
        }
    }
}

/// One row of the RSS page (field names are the keys sabnzbd's UI/API expose).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RssListItem {
    /// NZB link.
    pub url: String,
    /// Index of the matching filter.
    pub rule: Option<i64>,
    /// Title.
    pub title: String,
    /// `*` when starred (found on the first scan, never auto-downloaded).
    pub skip: String,
    /// Category, `Default` when unset.
    pub cat: String,
    /// Size in bytes.
    pub size: u64,
    /// Info page.
    pub infourl: Option<String>,
    /// Host shown next to the item.
    pub baselink: String,
    /// Job name that will be used (empty for sites with odd titles).
    pub nzbname: String,
    /// Human readable size, `-` when unknown.
    pub size_units: String,
    /// Posting time (unix seconds), empty string in the API when unknown.
    pub age_ms: Option<i64>,
    /// Short age (`3d`).
    pub age: String,
    /// Download time (unix seconds).
    pub time_downloaded_ms: Option<i64>,
    /// Download time as `HH:MM Dow DD Mon` (local time).
    pub time_downloaded: String,
}

/// The three lists of the RSS page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FeedListing {
    /// Items sent to the downloader.
    pub downloaded: Vec<RssListItem>,
    /// Items that matched but were not downloaded.
    pub matched: Vec<RssListItem>,
    /// Items no rule accepted.
    pub unmatched: Vec<RssListItem>,
}

fn make_item(cfg: &Config, it: &RssItem, now: i64) -> RssListItem {
    let special = special_site(cfg, &it.url);
    let time_downloaded = it.downloaded_at.map_or_else(String::new, |t| {
        chrono::Local
            .timestamp_opt(t, 0)
            .single()
            .map_or_else(String::new, |d| d.format("%H:%M %a %d %b").to_string())
    });
    RssListItem {
        url: it.url.clone(),
        rule: it.rule,
        title: it.title.clone(),
        skip: if it.initial_scan && it.state == RssState::Good {
            "*".into()
        } else {
            String::new()
        },
        cat: it.cat.clone().unwrap_or_else(|| "Default".into()),
        size: it.size,
        infourl: it.infourl.clone(),
        baselink: util::base_url(&it.url),
        nzbname: if special {
            String::new()
        } else {
            it.title.clone()
        },
        size_units: if it.size > 0 {
            util::to_units(it.size)
        } else {
            "-".into()
        },
        age_ms: Some(it.age),
        age: util::calc_age(it.age, now),
        time_downloaded_ms: it.downloaded_at,
        time_downloaded,
    }
}

pub(super) fn build(store: &Store, cfg: &Config, feed: &str, now: i64) -> Result<FeedListing> {
    let rows = store.rss_items(&RssQuery {
        feed: Some(feed.to_owned()),
        states: vec![RssState::Good, RssState::Bad, RssState::Downloaded],
        ..RssQuery::default()
    })?;
    let mut out = FeedListing::default();
    for row in &rows {
        let item = make_item(cfg, row, now);
        match row.state {
            RssState::Good => out.matched.push(item),
            RssState::Bad => out.unmatched.push(item),
            RssState::Downloaded => out.downloaded.push(item),
            RssState::Expired => {}
        }
    }
    Ok(out)
}
