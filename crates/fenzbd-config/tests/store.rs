//! `ConfigStore`: `fenzbd.toml`, `FENZBD_*` variables, and the SABnzbd import.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use fenzbd_config::settings::{DuplicateAction, Server, Size};
use fenzbd_config::{ConfigStore, Error, SETTINGS_FILE};

fn none() -> Vec<(String, String)> {
    Vec::new()
}

fn env(vars: &[(&str, &str)]) -> Vec<(String, String)> {
    vars.iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn creates_a_file_with_generated_keys() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::open_with_env(dir.path().join(SETTINGS_FILE), none()).unwrap();
    let key = store.settings().web.api_key.clone();
    assert_eq!(key.len(), 32);
    assert_eq!(store.get().misc.api_key.expose(), key);
    let text = std::fs::read_to_string(store.path()).unwrap();
    assert!(text.starts_with("# fenzbd settings"));
    assert!(text.contains(&key));
    // Only non-defaults are written.
    assert!(!text.contains("[downloads]"), "{text}");

    let again = ConfigStore::open_with_env(store.path(), none()).unwrap();
    assert_eq!(again.settings().web.api_key, key);
}

#[test]
fn updates_are_saved_and_reloaded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(SETTINGS_FILE);
    let store = ConfigStore::open_with_env(&path, none()).unwrap();
    store
        .update_settings(|s| {
            s.web.port = 9090;
            s.downloads.line_speed_bps = Size(50 << 20);
            s.servers.insert(
                "eweka".to_owned(),
                Server {
                    host: "news.eweka.nl".to_owned(),
                    connections: 20,
                    ..Server::default()
                },
            );
            Ok(())
        })
        .unwrap();
    // The SABnzbd view follows.
    assert_eq!(store.get().misc.port, 9090);
    assert_eq!(store.get().servers[0].host, "news.eweka.nl");

    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("[servers.eweka]"), "{text}");
    assert!(text.contains("port = 9090"), "{text}");
    let again = ConfigStore::open_with_env(&path, none()).unwrap();
    let s = again.settings();
    assert_eq!(s.web.port, 9090);
    assert_eq!(s.downloads.line_speed_bps, Size(50 << 20));
    assert_eq!(s.servers["eweka"].connections, 20);
    assert_eq!(s.servers["eweka"].port, 119, "item defaults fill the rest");
}

#[test]
fn a_failed_change_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::open_with_env(dir.path().join(SETTINGS_FILE), none()).unwrap();
    let before = std::fs::read_to_string(store.path()).unwrap();
    let r: Result<(), Error> = store.update_settings(|s| {
        s.web.port = 1;
        Err(Error::UnknownItem)
    });
    assert!(r.is_err());
    assert_eq!(store.settings().web.port, 8080);
    assert_eq!(std::fs::read_to_string(store.path()).unwrap(), before);
}

#[test]
fn the_environment_wins_and_is_locked() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(SETTINGS_FILE);
    std::fs::write(
        &path,
        "[web]\nport = 7000\napi_key = \"k1\"\nnzb_key = \"k2\"\n\n\
         [servers.eweka]\nhost = \"file.example\"\nconnections = 8\n",
    )
    .unwrap();
    let store = ConfigStore::open_with_env(
        &path,
        env(&[
            ("FENZBD_WEB__PORT", "8081"),
            ("FENZBD_SERVERS__EWEKA__HOST", "env.example"),
            ("FENZBD_SERVERS__BACKUP__HOST", "backup.example"),
        ]),
    )
    .unwrap();
    let s = store.settings();
    assert_eq!(s.web.port, 8081);
    assert_eq!(s.servers["eweka"].host, "env.example");
    assert_eq!(
        s.servers["eweka"].connections, 8,
        "file values under env values stay"
    );
    assert_eq!(s.servers["backup"].port, 119);
    assert_eq!(store.env_vars().len(), 3);

    let e = store.update_settings(|s| {
        s.web.port = 1;
        Ok(())
    });
    assert!(matches!(e, Err(Error::SetByEnvironment(v)) if v == "FENZBD_WEB__PORT"));
    // Removing a server the environment defines is changing it too.
    let e = store.update_settings(|s| {
        s.servers.remove("backup");
        Ok(())
    });
    assert!(matches!(e, Err(Error::SetByEnvironment(_))));

    // Other settings change, and environment values never reach the file.
    store
        .update_settings(|s| {
            s.web.url_base = "/fz".to_owned();
            Ok(())
        })
        .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("port = 7000"), "{text}");
    assert!(!text.contains("8081"), "{text}");
    assert!(!text.contains("env.example"), "{text}");
    assert!(!text.contains("backup.example"), "{text}");
    assert!(text.contains("url_base = \"/fz\""), "{text}");
}

#[test]
fn bad_variables_stop_startup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(SETTINGS_FILE);
    let e = ConfigStore::open_with_env(&path, env(&[("FENZBD_WEB__PROT", "1")])).unwrap_err();
    assert!(e.to_string().contains("FENZBD_WEB__PROT"), "{e}");
    let e = ConfigStore::open_with_env(&path, env(&[("FENZBD_WEB__PORT", "high")])).unwrap_err();
    assert!(matches!(e, Error::Settings(_)), "{e}");
}

#[test]
fn imports_sabnzbd_ini_once() {
    let dir = tempfile::tempdir().unwrap();
    let ini = dir.path().join("sabnzbd.ini");
    let original = "__version__ = 19\n[misc]\nport = 9999\napi_key = abcdefabcdefabcdefabcdefabcdef12\n\
        no_dupes = 2\nbandwidth_perc = 0\nbandwidth_max = 10M\n\
        schedlines = 1 30 1 1234567 pause, 1 0 7 1234567 resume\n\
        [servers]\n[[news.example.com]]\nname = news.example.com\n\
        host = news.example.com\nconnections = 12\nssl = 1\n[categories]\n[[tv-4k]]\nname = tv-4k\ndir = Shows\n\
        [prowl]\nprowl_prio_complete = -3\n";
    std::fs::write(&ini, original).unwrap();

    let store = ConfigStore::open_with_env(&ini, none()).unwrap();
    assert_eq!(store.path(), dir.path().join(SETTINGS_FILE));
    let s = store.settings();
    assert_eq!(s.web.port, 9999);
    assert_eq!(s.web.api_key, "abcdefabcdefabcdefabcdefabcdef12");
    // Names are kept: Sonarr and Radarr send category names, schedules name servers.
    let server = &s.servers["news.example.com"];
    assert_eq!((server.connections, server.tls), (12, true));
    assert_eq!(s.categories["tv-4k"].dir, "Shows");
    assert_eq!(store.get().category("tv-4k").name, "tv-4k");
    // 0 is SABnzbd's "no limit".
    assert_eq!(s.downloads.speed_limit_percent, 100);
    assert_eq!(s.schedules.len(), 2);
    // An event turned off stays off after a restart.
    assert!(
        !s.notifications
            .prowl
            .events
            .contains_key(&fenzbd_config::settings::NotifyEvent::Complete)
    );
    let restarted = ConfigStore::open_with_env(&ini, none()).unwrap();
    assert_eq!(restarted.settings().notifications, s.notifications);
    assert_eq!(restarted.settings().servers, s.servers);
    assert_eq!(s.downloads.duplicates.nzb, DuplicateAction::Pause);
    assert_eq!(
        std::fs::read_to_string(&ini).unwrap(),
        original,
        "the ini is untouched"
    );

    // The toml wins from now on.
    store
        .update_settings(|s| {
            s.web.port = 1234;
            Ok(())
        })
        .unwrap();
    let again = ConfigStore::open_with_env(&ini, none()).unwrap();
    assert_eq!(again.settings().web.port, 1234);
}

#[test]
fn sabnzbd_api_edits_are_saved() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::open_with_env(dir.path().join(SETTINGS_FILE), none()).unwrap();
    let mut params = BTreeMap::new();
    params.insert("value".to_owned(), "1".to_owned());
    store
        .set_config("misc", Some("pre_check"), &params)
        .unwrap();
    assert!(store.settings().downloads.pre_check);
    let again = ConfigStore::open_with_env(store.path(), none()).unwrap();
    assert!(again.settings().downloads.pre_check);
}

#[test]
fn sabnzbd_api_edits_touch_only_what_they_change() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(SETTINGS_FILE);
    std::fs::write(
        &path,
        "[web]\napi_key = \"k1\"\nnzb_key = \"k2\"\n\n\
         [schedules.nightly]\ntime = \"01:30\"\naction = \"pause\"\n\n\
         [schedules.morning]\ntime = \"07:00\"\naction = \"resume\"\n",
    )
    .unwrap();
    // A schedule from the environment: SABnzbd-API edits elsewhere must still work.
    let store = ConfigStore::open_with_env(
        &path,
        env(&[("FENZBD_SCHEDULES__WEEKEND__ACTION", "pause")]),
    )
    .unwrap();
    let mut params = BTreeMap::new();
    params.insert("value".to_owned(), "1".to_owned());
    store
        .set_config("misc", Some("pre_check"), &params)
        .unwrap();
    let s = store.settings();
    assert!(s.downloads.pre_check);
    assert_eq!(
        s.schedules.keys().collect::<Vec<_>>(),
        ["morning", "nightly", "weekend"],
        "names survive"
    );
    // Editing schedules through the SABnzbd view keeps the names it can.
    store
        .update(|c| {
            c.misc.schedlines[0] = "1 0 8 1234567 resume".to_owned();
            Ok(())
        })
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(store.settings().schedules["morning"].time, "08:00");
}
