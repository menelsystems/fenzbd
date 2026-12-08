//! ConfigStore: file creation, recovery, atomic saves, locking and the API-facing helpers.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::fs;

use fenzbd_config::{Config, ConfigStore, Error};
use serde_json::json;

fn params(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn creates_default_file_with_generated_keys() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub").join("sabnzbd.ini");
    let store = ConfigStore::open(&path).unwrap();
    let cfg = store.get();
    assert_eq!(cfg.misc.api_key.expose().len(), 32);
    assert_eq!(cfg.misc.nzb_key.expose().len(), 32);
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("__version__ = 19\n__encoding__ = utf-8\n[misc]\n"));
    assert!(text.contains(&format!("api_key = {}\n", cfg.misc.api_key.expose())));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // reopening keeps the keys
    let again = ConfigStore::open(&path).unwrap();
    assert_eq!(again.get().misc.api_key, cfg.misc.api_key);
    assert_eq!(*again.get(), *cfg);
    // and does not rewrite the file
    assert_eq!(fs::read_to_string(&path).unwrap(), text);
}

#[test]
fn update_persists_and_keeps_backup() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    let store = ConfigStore::open(&path).unwrap();
    let before = fs::read_to_string(&path).unwrap();
    store
        .update(|c| {
            c.misc.port = 9090;
            Ok(())
        })
        .unwrap();
    assert_eq!(store.get().misc.port, 9090);
    let after = fs::read_to_string(&path).unwrap();
    assert_ne!(before, after);
    assert!(after.contains("port = 9090\n"));
    let bak = fs::read_to_string(dir.path().join("sabnzbd.ini.bak")).unwrap();
    assert_eq!(bak, before);
    // no temp files left behind
    let names: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(names.iter().all(|n| !n.ends_with(".tmp")), "{names:?}");
    // a no-op update does not touch the file or the backup
    store.update(|_| Ok(())).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), after);
    // survives reopen
    assert_eq!(ConfigStore::open(&path).unwrap().get().misc.port, 9090);
}

#[test]
fn readers_keep_old_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let store = ConfigStore::open(dir.path().join("sabnzbd.ini")).unwrap();
    let old = store.get();
    store
        .update(|c| {
            c.misc.port = 1234;
            Ok(())
        })
        .unwrap();
    assert_eq!(old.misc.port, 8080);
    assert_eq!(store.get().misc.port, 1234);
}

#[test]
fn update_normalizes_and_validates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    let store = ConfigStore::open(&path).unwrap();
    store
        .update(|c| {
            c.misc.bandwidth_perc = 500;
            Ok(())
        })
        .unwrap();
    assert_eq!(store.get().misc.bandwidth_perc, 100);
    store
        .update(|c| {
            c.misc.url_base = "sab/".into();
            Ok(())
        })
        .unwrap();
    assert_eq!(store.get().misc.url_base, "/sab");

    let before = fs::read_to_string(&path).unwrap();
    let err = store
        .update(|c| {
            let mut dup = c.categories[0].clone();
            dup.order = 5;
            c.categories.push(dup);
            Ok(())
        })
        .unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "{err:?}");
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        before,
        "failed update must not write"
    );
    assert_eq!(store.get().categories.len(), 5);

    // deleting `*` is repaired
    store
        .update(|c| {
            c.categories.retain(|x| x.name != "*");
            Ok(())
        })
        .unwrap();
    assert!(store.get().categories.iter().any(|c| c.name == "*"));
}

#[test]
fn config_lock_blocks_updates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    let store = ConfigStore::open(&path).unwrap();
    store
        .update(|c| {
            c.misc.config_lock = true;
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        store.update(|c| {
            c.misc.port = 1;
            Ok(())
        }),
        Err(Error::Locked)
    ));
    assert_eq!(store.get().misc.port, 8080);
    store
        .update_unlocked(|c| {
            c.misc.config_lock = false;
            Ok(())
        })
        .unwrap();
    store
        .update(|c| {
            c.misc.port = 1;
            Ok(())
        })
        .unwrap();
}

#[test]
fn unknown_content_survives_store_updates() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    fs::write(&path, include_str!("data/handwritten.ini")).unwrap();
    let store = ConfigStore::open(&path).unwrap();
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        include_str!("data/handwritten.ini")
    );
    store
        .update(|c| {
            c.misc.port = 7777;
            Ok(())
        })
        .unwrap();
    let text = fs::read_to_string(&path).unwrap();
    assert!(text.contains("unknown_future_key = keep me   # and my comment"));
    assert!(text.contains("[[nested_unknown]]"));
    assert!(text.contains("mystery = surprise"));
    assert!(text.contains("port = 7777"));
    assert!(text.starts_with("# Hand edited"));
}

#[test]
fn restores_from_backup_when_missing_or_corrupt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    let store = ConfigStore::open(&path).unwrap();
    store
        .update(|c| {
            c.misc.port = 4321;
            Ok(())
        })
        .unwrap();
    store
        .update(|c| {
            c.misc.port = 4322;
            Ok(())
        })
        .unwrap(); // .bak now holds port 4321
    drop(store);

    fs::remove_file(&path).unwrap();
    let s = ConfigStore::open(&path).unwrap();
    assert_eq!(s.get().misc.port, 4321);
    assert!(path.exists());
    drop(s);

    fs::write(&path, "this is [[not valid\n").unwrap();
    let s = ConfigStore::open(&path).unwrap();
    assert_eq!(s.get().misc.port, 4321);

    // corrupt file and no backup: hard error
    let lone = dir.path().join("lone.ini");
    fs::write(&lone, "garbage line\n").unwrap();
    assert!(matches!(
        ConfigStore::open(&lone),
        Err(Error::InvalidFile { .. })
    ));
}

#[test]
fn newer_version_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    fs::write(&path, "__version__ = 20\n[misc]\n").unwrap();
    assert!(matches!(
        ConfigStore::open(&path),
        Err(Error::UnsupportedVersion {
            found: 20,
            supported: 19
        })
    ));
}

#[test]
fn migration_saves_on_open() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    fs::write(
        &path,
        "__version__ = 19\n[misc]\nconfig_conversion_version = 5\npar_option = -t4 -T 2 -N\napi_key = k1\nnzb_key = k2\n",
    )
    .unwrap();
    let store = ConfigStore::open(&path).unwrap();
    let cfg = store.get();
    assert_eq!((cfg.misc.par2_threads, cfg.misc.par2_file_threads), (4, 2));
    assert_eq!(cfg.misc.config_conversion_version, 6);
    let text = fs::read_to_string(&path).unwrap();
    assert!(!text.contains("par_option"), "{text}");
    assert!(text.contains("config_conversion_version = 6"));
    assert!(text.contains("par2_threads = 4"));
}

#[test]
fn api_get_set_del() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    let store = ConfigStore::open(&path).unwrap();

    // plain option
    let out = store
        .set_config("misc", Some("language"), &params(&[("value", "nl")]))
        .unwrap();
    assert_eq!(out, json!({"misc": {"language": "nl"}}));
    assert_eq!(store.get().misc.language, "nl");
    assert!(
        fs::read_to_string(&path)
            .unwrap()
            .contains("language = nl\n")
    );

    // unknown
    assert!(matches!(
        store.set_config("misc", Some("nope"), &params(&[("value", "x")])),
        Err(Error::UnknownItem)
    ));
    assert_eq!(store.get_config(Some("misc"), Some("nope")), json!({}));
    assert_eq!(store.get_config(Some("nosuch"), None), json!({}));

    // protected is ignored, masked password ignored
    store
        .set_config("misc", Some("inet_exposure"), &params(&[("value", "5")]))
        .unwrap();
    assert_eq!(store.get().misc.inet_exposure, 0);
    store
        .set_config("misc", Some("password"), &params(&[("value", "hunter2")]))
        .unwrap();
    store
        .set_config(
            "misc",
            Some("password"),
            &params(&[("value", "**********")]),
        )
        .unwrap();
    assert_eq!(store.get().misc.password, "hunter2");
    assert_eq!(
        store.get_config(Some("misc"), Some("password")),
        json!({"misc": {"password": "**********"}})
    );

    // item: category names are lowercased
    let out = store
        .set_config(
            "categories",
            Some("Movies2"),
            &params(&[("pp", "2"), ("dir", "m2"), ("priority", "1")]),
        )
        .unwrap();
    assert_eq!(
        out,
        json!({"categories": [{"name": "movies2", "order": 0, "pp": "2", "script": "Default", "dir": "m2", "newzbin": "", "priority": 1}]})
    );

    // server create and masked output
    store
        .set_config(
            "servers",
            None,
            &params(&[
                ("name", "srv1"),
                ("host", "News.Host.Com"),
                ("password", "pw"),
                ("port", "563"),
                ("ssl", "1"),
            ]),
        )
        .unwrap();
    let all = store.get_config(Some("servers"), None);
    let srv = &all["servers"][0];
    assert_eq!(srv["host"], "news.host.com");
    assert_eq!(srv["password"], "**********");
    assert_eq!(srv["displayname"], "srv1");
    assert_eq!(srv["port"], 563);
    assert_eq!(srv["ssl"], 1);
    assert_eq!(srv["pipelining_requests"], 2);

    // delete
    store.del_config("servers", "srv1").unwrap();
    store.del_config("servers", "never-existed").unwrap();
    assert!(store.get().servers.is_empty());
    assert!(matches!(
        store.del_config("misc", "x"),
        Err(Error::NotImplemented)
    ));

    // reset defaults
    store.set_config_default(["language"]).unwrap();
    assert_eq!(store.get().misc.language, "en");
    assert!(matches!(
        store.set_config_default(["nope"]),
        Err(Error::UnknownItem)
    ));
}

#[test]
fn full_get_config_shape() {
    let cfg = Config::default();
    let all = cfg.get_config_json(None, None, true);
    let top: Vec<&str> = all
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    for s in [
        "misc",
        "logging",
        "ncenter",
        "servers",
        "categories",
        "rss",
        "sorters",
        "indexers",
        "nscript",
    ] {
        assert!(top.contains(&s), "{s}");
    }
    // non-public options hidden for the public API, shown otherwise
    assert!(all["misc"].get("fixed_ports").is_none());
    assert!(all["misc"].get("movie_sort_extra").is_none());
    let internal = cfg.get_config_json(Some("misc"), None, false);
    assert!(internal["misc"].get("fixed_ports").is_some());
    // sabnzbd default categories
    let names: Vec<_> = all["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["*", "movies", "tv", "audio", "software"]);
    assert_eq!(all["categories"][0]["priority"], 0);
    assert_eq!(all["categories"][0]["pp"], "3");
    assert_eq!(all["categories"][1]["priority"], -100);
}

#[test]
fn failed_closure_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    let store = ConfigStore::open(&path).unwrap();
    let before_file = fs::read_to_string(&path).unwrap();
    let before = store.get();
    let r: Result<(), Error> = store.update(|c| {
        c.misc.port = 1111;
        Err(Error::UnknownItem)
    });
    assert!(matches!(r, Err(Error::UnknownItem)));
    assert_eq!(*store.get(), *before);
    assert_eq!(fs::read_to_string(&path).unwrap(), before_file);
    assert!(!dir.path().join("sabnzbd.ini.bak").exists());
}

#[test]
fn set_config_default_and_del_config_are_all_or_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sabnzbd.ini");
    let store = ConfigStore::open(&path).unwrap();
    store
        .update(|c| {
            c.misc.language = "nl".into();
            c.misc.port = 9999;
            Ok(())
        })
        .unwrap();
    let file = fs::read_to_string(&path).unwrap();
    // second keyword unknown: the first reset must not stick
    assert!(matches!(
        store.set_config_default(["language", "bogus"]),
        Err(Error::UnknownItem)
    ));
    assert_eq!(store.get().misc.language, "nl");
    assert_eq!(fs::read_to_string(&path).unwrap(), file);
    // del_config in an unsupported section fails and leaves everything as is
    assert!(matches!(
        store.del_config("misc", "port"),
        Err(Error::NotImplemented)
    ));
    assert_eq!(store.get().misc.port, 9999);
    assert_eq!(fs::read_to_string(&path).unwrap(), file);
    // category deletion lowercases the name like set_config does
    store
        .set_config("categories", Some("Movies2"), &params(&[("dir", "m")]))
        .unwrap();
    assert!(store.get().categories.iter().any(|c| c.name == "movies2"));
    store.del_config("categories", "Movies2").unwrap();
    assert!(!store.get().categories.iter().any(|c| c.name == "movies2"));
}

#[cfg(unix)]
#[test]
fn write_atomic_follows_symlinks() {
    let dir = tempfile::tempdir().unwrap();
    let real_dir = dir.path().join("real");
    fs::create_dir(&real_dir).unwrap();
    let target = real_dir.join("sabnzbd.ini");
    fs::write(&target, "old").unwrap();
    let link = dir.path().join("link.ini");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    fenzbd_config::write_atomic(&link, b"new").unwrap();
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(fs::read_to_string(&target).unwrap(), "new");
    assert_eq!(
        fs::read_to_string(real_dir.join("sabnzbd.ini.bak")).unwrap(),
        "old"
    );
    // relative link
    let rel = dir.path().join("rel.ini");
    std::os::unix::fs::symlink("real/sabnzbd.ini", &rel).unwrap();
    fenzbd_config::write_atomic(&rel, b"newer").unwrap();
    assert_eq!(fs::read_to_string(&target).unwrap(), "newer");
    assert!(fs::symlink_metadata(&rel).unwrap().file_type().is_symlink());
    // dangling link: the target gets created
    let dangling = dir.path().join("dangling.ini");
    std::os::unix::fs::symlink(real_dir.join("created.ini"), &dangling).unwrap();
    fenzbd_config::write_atomic(&dangling, b"x").unwrap();
    assert_eq!(
        fs::read_to_string(real_dir.join("created.ini")).unwrap(),
        "x"
    );
}

#[test]
fn write_atomic_cleans_up_temp_file_on_failure() {
    let dir = tempfile::tempdir().unwrap();
    // The destination is a directory, so the final rename fails after the temp file was written.
    let dest = dir.path().join("dest.ini");
    fs::create_dir(&dest).unwrap();
    let err = fenzbd_config::write_atomic(&dest, b"data").unwrap_err();
    assert!(matches!(err, Error::Io { .. }), "{err:?}");
    let leftovers: Vec<_> = fs::read_dir(dir.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(leftovers, ["dest.ini"], "temp file left behind");
    assert!(dest.is_dir());
}

#[cfg(unix)]
#[test]
fn write_atomic_refuses_read_only_file_and_keeps_it() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("ro.ini");
    fs::write(&f, "orig").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(fenzbd_config::write_atomic(&f, b"x").is_err());
    assert_eq!(fs::read_to_string(&f).unwrap(), "orig");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
