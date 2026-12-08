//! Generic string-keyed access used by the HTTP API's config modes.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use fenzbd_config::{
    Config, Error, FilterType, PostProc, Priority, SetOutcome, clean_section_name, unique_name,
};
use serde_json::json;

fn p(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

#[test]
fn section_names() {
    assert_eq!(clean_section_name("[x]").as_deref(), Some("x"));
    assert_eq!(clean_section_name("[[]]"), None);
    assert_eq!(clean_section_name("a b").as_deref(), Some("a b"));
    assert_eq!(unique_name("a", ["b"]), "a");
    assert_eq!(unique_name("a", ["a", "a@1", "b"]), "a@2");
}

#[test]
fn plain_option_types_and_errors() {
    let mut c = Config::default();
    assert_eq!(
        c.set_option("misc", "port", "9000").unwrap(),
        SetOutcome::Applied
    );
    assert_eq!(c.misc.port, 9000);
    // numbers: out of range clamps, garbage resets to the default
    c.set_option("misc", "port", "99999").unwrap();
    assert_eq!(c.misc.port, 65535);
    c.set_option("misc", "port", "abc").unwrap();
    assert_eq!(c.misc.port, 8080);
    // booleans only parse integers
    c.set_option("misc", "enable_https", "true").unwrap();
    assert!(!c.misc.enable_https);
    c.set_option("misc", "enable_https", "1").unwrap();
    assert!(c.misc.enable_https);
    // list from a plain string splits on whitespace, commas keep items
    c.set_option("misc", "cleanup_list", ".EXE  nfo").unwrap();
    assert_eq!(c.misc.cleanup_list, ["exe", "nfo"]);
    c.set_option("misc", "host_whitelist", "A.example, B.example")
        .unwrap();
    assert_eq!(c.misc.host_whitelist, ["a.example", "b.example"]);
    // validator rejection keeps the value and reports it
    c.misc.permissions = "755".into();
    assert!(matches!(
        c.set_option("misc", "permissions", "0"),
        Err(Error::InvalidValue { .. })
    ));
    assert_eq!(c.misc.permissions, "755");
    // strings are stripped, except movie_sort_extra
    c.set_option("misc", "language", "  nl ").unwrap();
    assert_eq!(c.misc.language, "nl");
    c.set_option("misc", "movie_sort_extra", " -cd%1 ").unwrap();
    assert_eq!(c.misc.movie_sort_extra, " -cd%1 ");
    // unknown
    assert!(matches!(
        c.set_option("misc", "zzz", "1"),
        Err(Error::UnknownItem)
    ));
    assert!(matches!(
        c.set_option("servers", "host", "1"),
        Err(Error::UnknownItem)
    ));
    // notifier sections are plain sections too
    c.set_option("prowl", "prowl_apikey", "abc").unwrap();
    assert_eq!(c.prowl.prowl_apikey, "abc");
    c.set_option("pushover", "pushover_prio_failed", "-2")
        .unwrap();
    assert_eq!(c.pushover.pushover_prio_failed, -2);
}

#[test]
fn log_level_and_other_clamps() {
    let mut c = Config::default();
    c.set_option("logging", "log_level", "7").unwrap();
    assert_eq!(c.logging.log_level, 2);
    c.set_option("logging", "log_level", "-9").unwrap();
    assert_eq!(c.logging.log_level, -1);
    c.set_option("misc", "rss_rate", "1").unwrap();
    assert_eq!(c.misc.rss_rate, 15);
    c.set_option("misc", "rss_rate", "99999").unwrap();
    assert_eq!(c.misc.rss_rate, 1440);
    c.set_option("misc", "req_completion_rate", "50").unwrap();
    assert!((c.misc.req_completion_rate - 100.0).abs() < 1e-9);
    c.set_option("misc", "max_foldername_length", "5").unwrap();
    assert_eq!(c.misc.max_foldername_length, 20);
}

#[test]
fn server_params_and_clamps() {
    let mut c = Config::default();
    c.set_item(
        "servers",
        "s1",
        &p(&[
            ("host", " Host.EXAMPLE "),
            ("port", "70000"),
            ("timeout", "5"),
            ("connections", "900"),
            ("ssl_verify", "0"),
            ("priority", "100"),
        ]),
    )
    .unwrap();
    let s = c.server("s1").unwrap();
    assert_eq!(s.host, "host.example");
    assert_eq!(
        (s.port, s.timeout, s.connections, s.priority),
        (65535, 20, 500, 99)
    );
    assert_eq!(s.ssl_verify, fenzbd_config::SslVerify::No);
    assert_eq!(s.display_name(), "s1");
    // update keeps untouched fields
    c.set_item("servers", "s1", &p(&[("connections", "3")]))
        .unwrap();
    assert_eq!(c.server("s1").unwrap().host, "host.example");
    assert_eq!(c.server("s1").unwrap().connections, 3);
}

#[test]
fn rss_feed_requires_uri_and_parses_filters() {
    let mut c = Config::default();
    let err = c.set_item("rss", "feed", &p(&[("cat", "tv")])).unwrap_err();
    assert!(matches!(err, Error::Invalid(_)));
    assert!(c.rss.is_empty());
    c.set_item(
        "rss",
        "feed",
        &p(&[
            ("uri", "http://a/rss"),
            ("priority", "9"),
            ("enable", "1"),
            ("filter0", "tv, 3, \"\", R, \"x, y\", 1, 1"),
            ("filter1", "\"\", \"\", \"\", A, *, -100, 0"),
        ]),
    )
    .unwrap();
    let f = &c.rss[0];
    assert_eq!(f.priority, Priority::Force, "clamped to 2");
    assert_eq!(f.filters.len(), 2);
    assert_eq!(f.filters[0].filter_type, FilterType::Reject);
    assert_eq!(f.filters[0].pp, PostProc::Delete);
    assert_eq!(f.filters[0].value, "x, y");
    assert!(!f.filters[1].enabled);
    let j = c.get_config_json(Some("rss"), Some("feed"), true);
    assert_eq!(
        j["rss"][0]["filter0"],
        json!(["tv", "3", "", "R", "x, y", "1", "1"])
    );
    assert_eq!(j["rss"][0]["uri"], json!(["http://a/rss"]));
}

#[test]
fn sorter_order_defaults_to_count() {
    let mut c = Config::default();
    c.set_item(
        "sorters",
        "one",
        &p(&[("sort_type", "1, 2"), ("sort_cats", "tv")]),
    )
    .unwrap();
    c.set_item("sorters", "two", &p(&[])).unwrap();
    assert_eq!(c.sorters[0].order, 0);
    assert_eq!(c.sorters[1].order, 1);
    let j = c.get_config_json(Some("sorters"), Some("one"), true);
    assert_eq!(j["sorters"][0]["sort_type"], json!([1, 2]));
    assert_eq!(j["sorters"][0]["min_size"], "50M");
}

#[test]
fn create_item_picks_unique_names() {
    let mut c = Config::default();
    assert_eq!(
        c.create_item("indexers", "x", &p(&[("host", "h")]))
            .unwrap(),
        "x"
    );
    assert_eq!(
        c.create_item("indexers", "x", &p(&[("host", "h2")]))
            .unwrap(),
        "x@1"
    );
    assert_eq!(c.indexers.len(), 2);
    let j = c.get_config_json(Some("indexers"), None, true);
    assert_eq!(j["indexers"][0]["api_path"], "/api");
}

#[test]
fn category_tag_validation() {
    let mut c = Config::default();
    c.set_item("categories", "tvhd", &p(&[("newzbin", "TV > HD")]))
        .unwrap();
    assert_eq!(c.category("tvhd").newzbin, ["TV > HD"]);
    c.set_item("categories", "tvhd", &p(&[("newzbin", "alt.bin, alt.tv")]))
        .unwrap();
    assert_eq!(c.category("tvhd").newzbin, ["alt.bin", "alt.tv"]);
    let j = c.get_config_json(Some("categories"), Some("tvhd"), true);
    assert_eq!(j["categories"][0]["newzbin"], "alt.bin, alt.tv");
}

#[test]
fn effective_category_settings() {
    let mut c = Config::default();
    c.set_item("categories", "plain", &p(&[])).unwrap();
    assert_eq!(c.effective_pp("plain"), PostProc::Delete);
    assert_eq!(c.effective_priority("plain"), Priority::Normal);
    c.set_item("categories", "plain", &p(&[("pp", "1"), ("priority", "1")]))
        .unwrap();
    assert_eq!(c.effective_pp("plain"), PostProc::Repair);
    assert_eq!(c.effective_priority("plain"), Priority::High);
}

#[test]
fn regenerated_keys_are_fresh_hex() {
    let mut c = Config::default();
    let a = c.regenerate_api_key();
    let n = c.regenerate_nzb_key();
    assert_eq!(a.len(), 32);
    assert_eq!(n.len(), 32);
    assert_eq!(c.misc.api_key.expose(), a);
    assert_ne!(a, n);
}
