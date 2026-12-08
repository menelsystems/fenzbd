//! The lossless round-trip guarantees: load -> save is byte identical, edits touch
//! only their lines, and every option survives being changed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};

use fenzbd_config::ini::Document;
use fenzbd_config::{Config, ITEM_SECTIONS};
use serde_json::Value as Json;

const HANDWRITTEN: &str = include_str!("data/handwritten.ini");

/// Section/key pairs from the option table of `docs/spec/config.md` (section 5).
fn spec_options() -> Vec<(String, String)> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/spec/config.md");
    let text = std::fs::read_to_string(path).expect("spec file");
    let mut out = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split('|').map(str::trim).collect();
        // | section | `key` | type | ... |
        if cols.len() > 7 && cols[0].is_empty() && cols[2].starts_with('`') && cols[3] != "type" {
            let known = Config::FLAT_SECTIONS.contains(&cols[1]);
            if known {
                out.push((cols[1].to_owned(), cols[2].trim_matches('`').to_owned()));
            }
        }
    }
    out
}

fn quote_like_configobj(s: &str) -> String {
    if s.is_empty() {
        "\"\"".to_owned()
    } else if s.contains(',') || s.contains('#') || s.starts_with(' ') || s.ends_with(' ') {
        format!("\"{s}\"")
    } else {
        s.to_owned()
    }
}

/// Render a JSON default the way sabnzbd's configobj writes it.
fn render(v: &Json) -> String {
    match v {
        Json::Number(n) => n.to_string(),
        Json::String(s) => quote_like_configobj(s),
        Json::Array(a) => match a.len() {
            0 => ",".to_owned(),
            1 => format!("{},", quote_like_configobj(a[0].as_str().unwrap())),
            _ => a
                .iter()
                .map(|x| quote_like_configobj(x.as_str().unwrap()))
                .collect::<Vec<_>>()
                .join(", "),
        },
        other => panic!("unexpected json {other}"),
    }
}

/// An ini containing every flat option, written independently of the library's writer.
fn every_option_ini(overrides: &[(&str, &str)]) -> String {
    let defaults = Config::default();
    let mut out = String::from("__version__ = 19\n__encoding__ = utf-8\n");
    for sec in Config::FLAT_SECTIONS {
        out.push_str(&format!("[{sec}]\n"));
        let json = defaults.get_config_json(Some(sec), None, false);
        let map = json[*sec].as_object().unwrap();
        for key in Config::option_keys(sec).unwrap() {
            let value = overrides
                .iter()
                .find(|(k, _)| k == key)
                .map_or_else(|| render(&map[*key]), |(_, v)| (*v).to_owned());
            out.push_str(&format!("{key} = {value}\n"));
        }
    }
    out.push_str("[servers]\n[categories]\n[[*]]\nname = *\norder = 0\npp = 3\nscript = None\ndir = \"\"\nnewzbin = \"\"\npriority = 0\n[rss]\n[sorters]\n[indexers]\n");
    out
}

fn base_overrides() -> Vec<(&'static str, &'static str)> {
    vec![
        ("config_conversion_version", "6"),
        ("api_key", "0123456789abcdef0123456789abcdef"),
        ("nzb_key", "fedcba9876543210fedcba9876543210"),
        ("sorters_converted", "1"),
    ]
}

fn resave(text: &str) -> String {
    let mut doc = Document::parse(text).unwrap();
    let (cfg, report) = Config::load(&mut doc).unwrap();
    assert!(!report.needs_save(), "{report:?}");
    cfg.write_to(&mut doc, false).unwrap();
    doc.render()
}

#[test]
fn every_spec_option_is_modelled() {
    let spec = spec_options();
    assert_eq!(spec.len(), 322, "spec table rows");
    let mut modelled = BTreeSet::new();
    for sec in Config::FLAT_SECTIONS {
        for key in Config::option_keys(sec).unwrap() {
            modelled.insert(((*sec).to_owned(), (*key).to_owned()));
        }
    }
    let spec_set: BTreeSet<_> = spec.into_iter().collect();
    assert_eq!(modelled, spec_set);
}

#[test]
fn every_option_file_roundtrips_byte_identical() {
    let text = every_option_ini(&base_overrides());
    assert_eq!(Document::parse(&text).unwrap().render(), text);
    assert_eq!(resave(&text), text);
}

#[test]
fn every_option_file_loads_the_values_it_says() {
    let text = every_option_ini(&base_overrides());
    let cfg = Config::parse(&text).unwrap();
    assert_eq!(cfg, {
        let mut d = Config::default();
        d.misc.config_conversion_version = 6;
        d.misc.api_key = "0123456789abcdef0123456789abcdef".into();
        d.misc.nzb_key = "fedcba9876543210fedcba9876543210".into();
        d.misc.sorters_converted = true;
        d.categories = vec![fenzbd_config::Category::default_star()];
        d.normalize();
        d
    });
}

/// Values that differ from the default for any option kind, tried in order.
const CANDIDATES: &[&str] = &[
    "5", "1", "0", "3", "17", "755", "zz", "/zz/dir", "x, y z", "e", "42.5", "150",
];

#[test]
fn set_every_option_to_non_default_save_reload_equal() {
    let text = every_option_ini(&base_overrides());
    let mut doc = Document::parse(&text).unwrap();
    let (mut cfg, _) = Config::load(&mut doc).unwrap();
    let before_cfg = cfg.clone();
    let defaults = Config::default();
    let mut changed = 0;
    for sec in Config::FLAT_SECTIONS {
        for key in Config::option_keys(sec).unwrap() {
            // api/nzb keys and the version marker are fixed by the fixture.
            if matches!(*key, "api_key" | "nzb_key" | "config_conversion_version") {
                continue;
            }
            let default_json = defaults.get_config_json(Some(sec), Some(key), false);
            let mut picked = false;
            for cand in CANDIDATES {
                let mut trial = cfg.clone();
                if trial.set_option(sec, key, cand).is_err() {
                    continue;
                }
                if trial.get_config_json(Some(sec), Some(key), false) != default_json {
                    cfg = trial;
                    picked = true;
                    break;
                }
            }
            // The only options that cannot leave their default through the API are protected ones.
            let protected = [
                "inet_exposure",
                "api_warnings",
                "verify_xff_header",
                "local_ranges",
                "xff_trusted_hosts",
                "email_dir",
            ];
            if protected.contains(key) {
                assert!(!picked, "{key} is protected");
                continue;
            }
            assert!(picked, "no non-default value accepted for {sec}.{key}");
            changed += 1;
        }
    }
    assert!(changed > 300, "changed {changed}");
    // protected options: set them directly (API ignores them)
    cfg.misc.inet_exposure = 3;
    cfg.misc.api_warnings = false;
    cfg.misc.verify_xff_header = false;
    cfg.misc.local_ranges = vec!["10.0.0.0/8".into()];
    cfg.misc.xff_trusted_hosts = vec!["proxy".into()];
    cfg.misc.email_dir = "/tmp/templates".into();

    cfg.write_to(&mut doc, false).unwrap();
    let saved = doc.render();
    assert_ne!(saved, text);

    let mut doc2 = Document::parse(&saved).unwrap();
    let (reloaded, report) = Config::load(&mut doc2).unwrap();
    assert!(!report.needs_save());
    assert_eq!(reloaded, cfg);
    // and saving the reloaded config again is stable
    reloaded.write_to(&mut doc2, false).unwrap();
    assert_eq!(doc2.render(), saved);

    // Per-key before/after: a key's line changes exactly when its value changed.
    let old_map = line_map(&text);
    let new_map = line_map(&saved);
    assert_eq!(
        old_map.keys().collect::<Vec<_>>(),
        new_map.keys().collect::<Vec<_>>(),
        "no key dropped, added or reordered"
    );
    let mut changed_lines = 0;
    for sec in Config::FLAT_SECTIONS {
        for key in Config::option_keys(sec).unwrap() {
            let id = format!("{sec}/{key}");
            let was = before_cfg.get_config_json(Some(sec), Some(key), false);
            let now = cfg.get_config_json(Some(sec), Some(key), false);
            if was == now {
                assert_eq!(old_map[&id], new_map[&id], "{id} must be untouched");
            } else {
                assert_ne!(old_map[&id], new_map[&id], "{id} must be rewritten");
                changed_lines += 1;
            }
        }
    }
    assert!(changed_lines > 300, "{changed_lines}");
    for (k, v) in &old_map {
        if !k.starts_with("misc/")
            && !Config::FLAT_SECTIONS
                .iter()
                .any(|s| k.starts_with(&format!("{s}/")))
        {
            assert_eq!(Some(v), new_map.get(k), "{k}");
        }
    }
}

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

#[test]
fn every_option_missing_from_file_still_loads_defaults_and_stays_minimal() {
    // A tiny file: untouched defaults are not materialised on save.
    let text = "__version__ = 19\n[misc]\nconfig_conversion_version = 6\napi_key = aa\nnzb_key = bb\nsorters_converted = 1\n[categories]\n[[*]]\nname = *\norder = 0\npp = 3\nscript = None\ndir = \"\"\nnewzbin = \"\"\npriority = 0\n";
    assert_eq!(resave(text), text);
    let cfg = Config::parse(text).unwrap();
    assert_eq!(cfg.misc.port, 8080);
    assert_eq!(cfg.misc.host, "127.0.0.1");
}

#[test]
fn handwritten_fixture_roundtrips_byte_identical() {
    assert_eq!(Document::parse(HANDWRITTEN).unwrap().render(), HANDWRITTEN);
    assert_eq!(resave(HANDWRITTEN), HANDWRITTEN);
}

#[test]
fn handwritten_fixture_quirks_are_interpreted_like_sabnzbd() {
    let cfg = Config::parse(HANDWRITTEN).unwrap();
    let m = &cfg.misc;
    assert_eq!(m.host, "0.0.0.0");
    assert_eq!(m.port, 8085);
    assert_eq!(m.password, "pass#"); // decoded
    assert!(!m.enable_https, "\"true\" is not an integer");
    assert!(m.auto_browser, "2 is truthy");
    assert!(!m.helpful_warnings);
    assert_eq!(m.bandwidth_perc, 100, "clamped to max");
    assert_eq!(m.cleanup_list, ["exe", "nfo", "thumbs.db"]);
    assert!(
        m.unwanted_extensions.is_empty(),
        "lone comma is the empty list"
    );
    assert_eq!(m.host_whitelist, ["box.local", "other"]);
    assert_eq!(m.rss_odd_titles, ["nzbindex.nl/", "nzbindex.com/"]);
    assert_eq!(m.tv_categories, ["*"]);
    assert_eq!(m.movie_sort_extra, "_DVD_%1");
    assert_eq!(m.download_dir, std::path::Path::new("~/dl/incomplete"));
    assert_eq!(m.email_to, ["a@example.com", "b, c@example.com"]);
    assert!((m.req_completion_rate - 100.2).abs() < 1e-9);

    assert_eq!(cfg.servers.len(), 2);
    let s = &cfg.servers[0];
    assert_eq!(s.name, "news.example.com");
    assert_eq!(s.host, "news.example.com");
    assert_eq!(s.password, "p#ss, word");
    assert!(s.ssl);
    assert_eq!(cfg.servers[1].display_name(), "backup.example.net");

    let names: Vec<_> = cfg.categories.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["*", "movies", "tv"]);
    assert_eq!(cfg.categories[1].newzbin, ["Movies > HD"]);
    assert!(cfg.categories[2].no_job_folder());

    let feed = &cfg.rss[0];
    assert_eq!(
        feed.uri,
        ["http://a.example/rss?x=1,2", "http://b.example/rss"]
    );
    assert_eq!(feed.filters.len(), 3);
    assert_eq!(feed.filters[0].value, "^Show, The .*");
    assert!(!feed.filters[2].enabled);

    assert_eq!(cfg.sorters[0].sort_cats, ["tv"]);
    assert_eq!(cfg.sorters[0].sort_type.len(), 1);
    assert!(cfg.sorters[1].sort_cats.is_empty());
    assert_eq!(cfg.indexers[0].api_key, "secretkey");
}

#[test]
fn editing_one_option_changes_exactly_one_line() {
    let mut doc = Document::parse(HANDWRITTEN).unwrap();
    let (mut cfg, _) = Config::load(&mut doc).unwrap();
    cfg.misc.port = 9999;
    cfg.write_to(&mut doc, false).unwrap();
    let new = doc.render();
    let diff: Vec<(&str, &str)> = HANDWRITTEN
        .lines()
        .zip(new.lines())
        .filter(|(a, b)| a != b)
        .collect();
    assert_eq!(diff, [("port = 8085", "port = 9999")]);
    assert_eq!(HANDWRITTEN.lines().count(), new.lines().count());
}

#[test]
fn editing_keeps_inline_comment_and_unknowns() {
    let mut doc = Document::parse(HANDWRITTEN).unwrap();
    let (mut cfg, _) = Config::load(&mut doc).unwrap();
    cfg.misc.host = "127.0.0.1".into();
    cfg.servers[0].connections = 8;
    cfg.write_to(&mut doc, false).unwrap();
    let new = doc.render();
    assert!(new.contains("host = 127.0.0.1 # listen everywhere\n"));
    assert!(new.contains("unknown_future_key = keep me   # and my comment\n"));
    assert!(new.contains("mystery = surprise\n"));
    assert!(new.contains("[some_future_section]\nalpha = 1\n[[nested_unknown]]\nbeta = 2\n"));
    assert!(new.contains("connections = 8\n"));
    assert!(new.starts_with("# Hand edited sabnzbd.ini"));
}

#[test]
fn encoded_password_untouched_until_changed_then_plain() {
    let mut doc = Document::parse(HANDWRITTEN).unwrap();
    let (mut cfg, _) = Config::load(&mut doc).unwrap();
    cfg.write_to(&mut doc, false).unwrap();
    assert!(
        doc.render()
            .contains("password = !!!encoded!!!7061737323\n")
    );
    cfg.misc.password = "new#pw".into();
    cfg.write_to(&mut doc, false).unwrap();
    let out = doc.render();
    assert!(out.contains("password = \"new#pw\"\n"), "{out}");
    assert!(!out.contains("!!!encoded!!!7061737323"));
}

#[test]
fn items_added_and_removed() {
    let mut doc = Document::parse(HANDWRITTEN).unwrap();
    let (mut cfg, _) = Config::load(&mut doc).unwrap();
    cfg.servers.remove(1);
    let extra = fenzbd_config::ServerConfig {
        name: "third.example.org".into(),
        host: "third.example.org".into(),
        port: 443,
        ..Default::default()
    };
    cfg.servers.push(extra);
    cfg.categories.retain(|c| c.name != "movies");
    cfg.write_to(&mut doc, false).unwrap();
    let out = doc.render();
    assert!(!out.contains("backup.example.net"));
    assert!(out.contains("[[third.example.org]]\nname = third.example.org\ndisplayname = \"\"\nhost = third.example.org\nport = 443\n"));
    assert!(!out.contains("[[movies]]"));
    // unknown key of the retained server survived
    assert!(out.contains("mystery = surprise"));
    let (again, _) = Config::load(&mut Document::parse(&out).unwrap()).unwrap();
    assert_eq!(again, cfg);
}

#[test]
fn rss_filters_resized() {
    let mut doc = Document::parse(HANDWRITTEN).unwrap();
    let (mut cfg, _) = Config::load(&mut doc).unwrap();
    cfg.rss[0].filters.truncate(1);
    cfg.rss[0].filters[0].value = "new".into();
    cfg.write_to(&mut doc, false).unwrap();
    let out = doc.render();
    assert!(out.contains("filter0 = tv, 3, \"\", A, new, -100, 1\n"));
    assert!(!out.contains("filter1"));
    assert!(!out.contains("filter2"));
    let (again, _) = Config::load(&mut Document::parse(&out).unwrap()).unwrap();
    assert_eq!(again.rss[0].filters.len(), 1);
}

#[test]
fn new_default_document_is_complete_and_stable() {
    let mut empty = Document::new();
    let (cfg, report) = Config::load(&mut empty).unwrap();
    assert!(report.migrated && report.generated_keys);
    assert_eq!(cfg.misc.api_key.expose().len(), 32);
    assert!(
        cfg.misc
            .api_key
            .expose()
            .chars()
            .all(|c| c.is_ascii_hexdigit())
    );
    assert_ne!(cfg.misc.api_key, cfg.misc.nzb_key);
    assert_eq!(cfg.misc.config_conversion_version, 6);
    let doc = cfg.to_new_document().unwrap();
    let text = doc.render();
    assert!(text.starts_with("__version__ = 19\n__encoding__ = utf-8\n[misc]\n"));
    for sec in Config::FLAT_SECTIONS {
        assert!(text.contains(&format!("\n[{sec}]\n")), "{sec}");
    }
    for sec in ITEM_SECTIONS {
        assert!(text.contains(&format!("\n[{sec}]\n")), "{sec}");
    }
    assert!(text.contains("[[*]]\nname = *\norder = 0\npp = 3\nscript = None\ndir = \"\"\nnewzbin = \"\"\npriority = 0\n"));
    // loads back identical and re-saves byte-identical
    assert_eq!(resave(&text), text);
    let (back, _) = Config::load(&mut Document::parse(&text).unwrap()).unwrap();
    assert_eq!(back, cfg);
}
