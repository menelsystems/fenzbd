//! Config conversions (`cfg.config_conversions`), ported from sabnzbd's tests.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use fenzbd_config::ini::Document;
use fenzbd_config::{Config, SortType, SslVerify};

fn load(text: &str) -> (Config, Document) {
    let mut doc = Document::parse(text).unwrap();
    let (cfg, _) = Config::load(&mut doc).unwrap();
    (cfg, doc)
}

#[test]
fn par_option_conversion() {
    for (line, threads, file_threads) in [
        ("par_option = -t4 -T 2 -N", 4, 2),
        ("par_option = -T8", 0, 8),
        ("par_option = -N -v", 0, 0),
        ("par_option = -t4, -T2", 4, 2),
        ("par_option = -t3,", 3, 0),
        ("par_option = ", 0, 0),
        ("", 0, 0),
    ] {
        let (cfg, mut doc) = load(&format!("[misc]\nconfig_conversion_version = 5\n{line}\n"));
        assert_eq!(cfg.misc.par2_threads, threads, "{line}");
        assert_eq!(cfg.misc.par2_file_threads, file_threads, "{line}");
        assert_eq!(cfg.misc.config_conversion_version, 6);
        cfg.write_to(&mut doc, false).unwrap();
        assert!(doc.section("misc").unwrap().get("par_option").is_none());
    }
}

#[test]
fn par_option_without_misc_section() {
    let (cfg, _) = load("[logging]\n");
    assert_eq!(cfg.misc.config_conversion_version, 6);
    assert_eq!(cfg.misc.par2_threads, 0);
}

#[test]
fn conversion_1_auto_sort_dupes_history() {
    let (cfg, _) = load("[misc]\nauto_sort = 1\nno_series_dupes = 3\nhistory_retention = 7d\n");
    assert_eq!(cfg.misc.auto_sort, "avg_age asc");
    assert_eq!(cfg.misc.no_smart_dupes, 3);
    assert_eq!(cfg.misc.no_series_dupes, 0);
    assert_eq!(cfg.misc.history_retention_option, "days-delete");
    assert_eq!(cfg.misc.history_retention_number, 7);
    assert_eq!(cfg.misc.history_retention, "");

    let (cfg, _) = load("[misc]\nauto_sort = 0\nhistory_retention = 50\n");
    assert_eq!(cfg.misc.auto_sort, "");
    assert_eq!(cfg.misc.history_retention_option, "number-delete");
    assert_eq!(cfg.misc.history_retention_number, 50);

    let (cfg, _) = load("[misc]\nhistory_retention = -1\n");
    assert_eq!(cfg.misc.history_retention_option, "all-delete");

    // default "0" means nothing to convert
    let (cfg, _) = load("[misc]\nhistory_retention = 0\n");
    assert_eq!(cfg.misc.history_retention_option, "all");
}

#[test]
fn conversion_1_legacy_sorters() {
    let (cfg, _) = load(
        "[misc]\nenable_tv_sorting = 1\ntv_sort_string = %dn/%s.n\ntv_categories = *,\nepisode_rename_limit = 42\n\
         enable_movie_sorting = 1\nmovie_sort_string = %dn/Movie.%ext\nmovie_categories = movies, hd\nmovie_rename_limit = 77M\nmovie_sort_extra = \"_DVD_%1\"\n\
         enable_date_sorting = 0\ndate_sort_string = x\n",
    );
    assert!(cfg.misc.sorters_converted);
    assert_eq!(cfg.sorters.len(), 2);
    let tv = &cfg.sorters[0];
    assert_eq!(tv.name, "Series Sorting");
    assert_eq!(
        (tv.order, tv.min_size.as_str(), tv.sort_string.as_str()),
        (0, "42", "%dn/%s.n")
    );
    assert_eq!(tv.sort_cats, ["*"]);
    assert_eq!(tv.sort_type, [SortType::Tv]);
    assert!(tv.is_active);
    let movie = &cfg.sorters[1];
    assert_eq!(movie.name, "Movie Sorting");
    assert_eq!(movie.order, 1);
    assert_eq!(movie.min_size, "77M");
    assert_eq!(movie.multipart_label, "_DVD_%1");
    assert_eq!(movie.sort_cats, ["movies", "hd"]);
    assert_eq!(movie.sort_type, [SortType::Movie]);

    // already converted: untouched
    let (cfg, _) = load(
        "[misc]\nsorters_converted = 1\nenable_tv_sorting = 1\ntv_sort_string = x\ntv_categories = tv\n",
    );
    assert!(cfg.sorters.is_empty());
}

#[test]
fn conversions_4_and_5_touch_existing_servers() {
    let text = "[misc]\nconfig_conversion_version = 3\n[servers]\n[[a]]\nssl_verify = 2\npipelining_requests = 5\n[[b]]\nssl_verify = 1\n";
    let (cfg, _) = load(text);
    assert_eq!(cfg.servers[0].ssl_verify, SslVerify::Strict);
    assert_eq!(cfg.servers[1].ssl_verify, SslVerify::Minimal);
    assert_eq!(cfg.servers[0].pipelining_requests, 1);
    assert_eq!(cfg.servers[1].pipelining_requests, 1);

    // from version 5 on, servers keep their pipelining
    let (cfg, _) =
        load("[misc]\nconfig_conversion_version = 5\n[servers]\n[[a]]\npipelining_requests = 5\n");
    assert_eq!(cfg.servers[0].pipelining_requests, 5);
}

#[test]
fn missing_star_category_is_created_with_suggestions() {
    let (cfg, _) = load(
        "[misc]\nconfig_conversion_version = 6\n[categories]\n[[tv]]\norder = 7\ndir = shows\n",
    );
    let names: Vec<_> = cfg.categories.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["*", "movies", "audio", "software", "tv"]);
    assert_eq!(cfg.categories[0].pp.as_str(), "3");
    assert_eq!(cfg.category("tv").order, 7);
    assert_eq!(cfg.category("unknown").name, "*");
    let sorted: Vec<_> = cfg
        .categories_sorted()
        .iter()
        .map(|c| c.name.clone())
        .collect();
    assert_eq!(sorted[0], "*");
}
