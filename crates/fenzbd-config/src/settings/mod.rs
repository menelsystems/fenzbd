//! fenzbd's settings: the schema ([`model`]), layering of defaults, `fenzbd.toml` and
//! `FENZBD_*` environment variables ([`layers`]), and the bridge to the SABnzbd-shaped
//! [`crate::Config`] the rest of fenzbd still reads ([`legacy`]).
//!
//! See `docs/design/settings.md`.

pub mod fields;
pub mod layers;
pub mod legacy;
pub mod model;
mod size;

use std::sync::LazyLock;

pub use legacy::{DEFAULT_CATEGORY, from_legacy, key, to_legacy};
pub use model::*;
pub use size::Size;

use crate::config::Config;

/// SABnzbd's defaults, as settings.
static DEFAULTS: LazyLock<Settings> = LazyLock::new(|| from_legacy(&Config::default()));

impl Default for Settings {
    fn default() -> Self {
        DEFAULTS.clone()
    }
}

macro_rules! defaults_from {
    ($($ty:ty => $($field:ident).+;)*) => {
        $(impl Default for $ty {
            fn default() -> Self {
                DEFAULTS.$($field).+.clone()
            }
        })*
    };
}

defaults_from! {
    Web => web;
    Tls => web.tls;
    Paths => paths;
    Downloads => downloads;
    Duplicates => downloads.duplicates;
    Unwanted => downloads.unwanted;
    Quota => quota;
    PostProcessing => post_processing;
    History => history;
    Rss => rss;
    Logging => logging;
    Email => email;
    Prowl => notifications.prowl;
    Pushover => notifications.pushover;
    Pushbullet => notifications.pushbullet;
    Webhook => notifications.webhook;
    NotifyScript => notifications.script;
}

/// Defaults of an item in a named collection: a default SABnzbd item, converted.
static ITEMS: LazyLock<Settings> = LazyLock::new(|| {
    let item = |name: &str| name.to_owned();
    let cfg = Config {
        servers: vec![crate::ServerConfig {
            name: item("x"),
            ..crate::ServerConfig::default()
        }],
        categories: vec![crate::Category {
            name: item("x"),
            ..crate::Category::default()
        }],
        rss: vec![crate::RssFeed {
            name: item("x"),
            ..crate::RssFeed::default()
        }],
        sorters: vec![crate::Sorter {
            name: item("x"),
            ..crate::Sorter::default()
        }],
        indexers: vec![crate::Indexer {
            name: item("x"),
            ..crate::Indexer::default()
        }],
        misc: crate::MiscConfig {
            schedlines: vec!["1 0 0 1234567 resume".to_owned()],
            ..crate::MiscConfig::default()
        },
        ..Config::default()
    };
    from_legacy(&cfg)
});

macro_rules! item_defaults {
    ($($ty:ty => $field:ident;)*) => {
        $(impl Default for $ty {
            fn default() -> Self {
                ITEMS.$field.values().next().cloned().expect("item default")
            }
        })*
    };
}

item_defaults! {
    Server => servers;
    Category => categories;
    Feed => feeds;
    Sorter => sorters;
    Indexer => indexers;
    Schedule => schedules;
}

impl Default for FeedFilter {
    fn default() -> Self {
        legacy::default_filter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings → SABnzbd config → settings loses nothing.
    #[test]
    fn round_trips_through_legacy() {
        let mut s = Settings::default();
        s.web.port = 9090;
        s.web.external_access = ExternalAccess::Api;
        s.downloads.line_speed_bps = Size(100 << 20);
        s.downloads.duplicates.smart = DuplicateAction::Tag;
        s.history.keep = HistoryKeep::Days;
        s.history.archive = true;
        s.history.keep_count = 30;
        s.servers.insert(
            "eweka".to_owned(),
            Server {
                host: "news.eweka.nl".to_owned(),
                connections: 50,
                password: "pw".to_owned(),
                ..Server::default()
            },
        );
        s.categories.insert(
            "tv".to_owned(),
            Category {
                dir: "tv".to_owned(),
                priority: Priority::High,
                ..Category::default()
            },
        );
        s.schedules.insert(
            "schedule_01".to_owned(),
            Schedule {
                days: vec![1, 3],
                time: "07:30".to_owned(),
                action: "speedlimit".to_owned(),
                argument: "50".to_owned(),
                ..Schedule::default()
            },
        );
        s.notifications.prowl.events.insert(NotifyEvent::Failed, 2);
        s.notifications.webhook.events = vec![NotifyEvent::Complete];
        s.notifications
            .webhook
            .event_urls
            .insert(NotifyEvent::Failed, vec!["json://h/p".to_owned()]);
        let back = from_legacy(&to_legacy(&s, &Config::default()));
        assert_eq!(back, s);
    }

    #[test]
    fn defaults_match_sabnzbd() {
        let s = Settings::default();
        assert_eq!(s.web.port, 8080);
        assert!(s.categories.contains_key(DEFAULT_CATEGORY));
        assert_eq!(s.downloads.speed_limit_percent, 100);
        assert_eq!(Server::default().port, 119);
    }
}
