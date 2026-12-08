//! Every field of one item of each kind is changed; the file must save and reload equal
//! and only the touched items' lines may change. Also: secrets never appear in `Debug`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use fenzbd_config::ini::Document;
use fenzbd_config::{Config, FilterType, PostProc, Priority, RssFilter, SortType, SslVerify};

const HANDWRITTEN: &str = include_str!("data/handwritten.ini");

/// `section-path/key` -> full line, for every key line of an ini text.
fn line_map(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut path: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if t.starts_with('[') {
            let depth = t.chars().take_while(|c| *c == '[').count();
            let name = t.trim_matches(|c| c == '[' || c == ']').to_owned();
            path.truncate(depth - 1);
            path.push(name);
        } else if let Some((k, _)) = t.split_once(" = ") {
            out.insert(
                format!("{}/{}", path.join("/"), k.trim_matches('"')),
                line.to_owned(),
            );
        }
    }
    out
}

fn change_every_field(cfg: &mut Config) {
    {
        let s = cfg
            .servers
            .iter_mut()
            .find(|s| s.name == "news.example.com")
            .unwrap();
        s.displayname = "Renamed".into();
        s.host = "other.example.org".into();
        s.port = 1119;
        s.timeout = 120;
        s.username = "bob".into();
        s.password = "s3cr#t, x".into();
        s.connections = 7;
        s.ssl = false;
        s.ssl_verify = SslVerify::Minimal;
        s.ssl_ciphers = "HIGH:!aNULL".into();
        s.enable = false;
        s.required = true;
        s.optional = true;
        s.pipelining_requests = 5;
        s.retention = 1500;
        s.expire_date = "2030-01-01".into();
        s.quota = "50G".into();
        s.usage_at_start = 12345;
        s.priority = 3;
        s.notes = "n, #1".into();
    }
    {
        let c = cfg
            .categories
            .iter_mut()
            .find(|c| c.name == "movies")
            .unwrap();
        c.order = 9;
        c.pp = PostProc::Repair;
        c.script = "post.sh".into();
        c.dir = "films*".into();
        c.newzbin = vec!["a".into(), "b c".into()];
        c.priority = Priority::High;
    }
    {
        let f = &mut cfg.rss[0];
        f.uri = vec!["http://x.example/1".into(), "http://y.example/2,3".into()];
        f.cat = "movies".into();
        f.pp = PostProc::Unpack;
        f.script = "s.py".into();
        f.enable = false;
        f.priority = Priority::Low;
        f.fetch_duplicates = true;
        f.filters = (0..4)
            .map(|n| RssFilter {
                category: format!("c{n}"),
                pp: PostProc::Repair,
                script: format!("x{n}.py"),
                filter_type: FilterType::MustMatch,
                value: format!("v{n}, \"quoted\""),
                priority: Priority::Force,
                enabled: n % 2 == 0,
            })
            .collect();
    }
    {
        let s = cfg
            .sorters
            .iter_mut()
            .find(|s| s.name == "Series Sorting")
            .unwrap();
        s.order = 5;
        s.min_size = "1G".into();
        s.multipart_label = "-cd%1".into();
        s.sort_string = "%t/%y".into();
        s.sort_cats = vec!["movies".into(), "tv".into()];
        s.sort_type = vec![SortType::Movie, SortType::Date];
        s.is_active = false;
    }
    {
        let i = &mut cfg.indexers[0];
        i.host = "idx.example.net".into();
        i.api_key = "k#ey, 1".into();
        i.api_path = "/newznab/api".into();
        i.enable = false;
        i.notes = "nn".into();
    }
}

#[test]
fn every_item_field_changed_save_reload_equal() {
    let mut doc = Document::parse(HANDWRITTEN).unwrap();
    let (mut cfg, _) = Config::load(&mut doc).unwrap();
    let before_cfg = cfg.clone();
    let before_text = doc.render();

    change_every_field(&mut cfg);

    cfg.write_to(&mut doc, false).unwrap();
    let saved = doc.render();
    let (reloaded, report) = Config::load(&mut Document::parse(&saved).unwrap()).unwrap();
    assert!(!report.needs_save());
    assert_eq!(reloaded, cfg);

    // Every field of every touched item differs from before. The API view lists all
    // keywords of an item (name + every `KEYS` entry + rss filters).
    for (section, name) in [
        ("servers", "news.example.com"),
        ("categories", "movies"),
        ("rss", "nyaa"),
        ("sorters", "Series Sorting"),
        ("indexers", "NZBgeek"),
    ] {
        let was = &before_cfg.get_config_json(Some(section), Some(name), false)[section][0];
        let now = &cfg.get_config_json(Some(section), Some(name), false)[section][0];
        let was = was.as_object().unwrap();
        let now = now.as_object().unwrap();
        assert!(now.len() >= 6, "{section}: {now:?}");
        for (k, v) in now {
            if k == "name" {
                continue;
            }
            assert_ne!(was.get(k), Some(v), "{section}/{name}.{k} was not changed");
        }
        for k in was.keys() {
            assert!(now.contains_key(k), "{section}/{name}.{k} vanished");
        }
    }
    // The key counts match the spec tables (name + keywords).
    let count = |section: &str, name: &str| {
        cfg.get_config_json(Some(section), Some(name), false)[section][0]
            .as_object()
            .unwrap()
            .len()
    };
    assert_eq!(count("servers", "news.example.com"), 1 + 20);
    assert_eq!(count("categories", "movies"), 1 + 6);
    assert_eq!(count("rss", "nyaa"), 1 + 7 + 4);
    assert_eq!(count("sorters", "Series Sorting"), 1 + 7);
    assert_eq!(count("indexers", "NZBgeek"), 1 + 5);

    // Per-key line check: untouched lines are identical, every touched key is rewritten.
    let old_map = line_map(&before_text);
    let new_map = line_map(&saved);
    let touched = [
        "servers/news.example.com/",
        "categories/movies/",
        "rss/nyaa/",
        "sorters/Series Sorting/",
        "indexers/NZBgeek/",
    ];
    for (k, v) in &old_map {
        let is_touched = touched.iter().any(|t| k.starts_with(t));
        let keep = !is_touched || k.ends_with("/name") || k.ends_with("/mystery");
        if keep {
            assert_eq!(Some(v), new_map.get(k), "{k} must be untouched");
        } else {
            assert_ne!(Some(v), new_map.get(k), "{k} must be rewritten");
        }
    }
    assert!(
        new_map.contains_key("rss/nyaa/filter3"),
        "added filter written"
    );
    assert!(saved.contains("mystery = surprise"));
    assert_eq!(new_map.len(), old_map.len() + 1);

    // Stable on a second save.
    let mut doc2 = Document::parse(&saved).unwrap();
    reloaded.write_to(&mut doc2, false).unwrap();
    assert_eq!(doc2.render(), saved);
}

#[test]
fn debug_output_never_contains_secrets() {
    let mut doc = Document::parse(HANDWRITTEN).unwrap();
    let (mut cfg, _) = Config::load(&mut doc).unwrap();
    let dump = format!("{cfg:?}");
    for secret in [
        "pass#",
        "p#ss, word",
        "secretkey",
        "0123456789abcdef0123456789abcdef",
        "fedcba9876543210fedcba9876543210",
    ] {
        assert!(!dump.contains(secret), "{secret} leaked in Debug output");
    }
    assert!(dump.contains("Secret(***)"));
    cfg.prowl.prowl_apikey = "prowl-secret".into();
    cfg.pushover.pushover_token = "po-token".into();
    cfg.misc.email_pwd = "mailpw".into();
    let dump = format!("{cfg:?}");
    for secret in ["prowl-secret", "po-token", "mailpw"] {
        assert!(!dump.contains(secret), "{secret}");
    }
}
