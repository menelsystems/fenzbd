//! The parser and the sort-string machinery run on untrusted names: they must never panic.

#![allow(clippy::expect_used)]

use fenzbd_sorting::{
    FsRules, JobMeta, ParseOptions, SortOptions, Sorter, eval_sort, guess_release, parse_release,
    sanitize_filename_with, sanitize_foldername_with, scan_password, select_forced,
};

fn nasty_names() -> Vec<String> {
    let mut v: Vec<String> = [
        "",
        " ",
        ".",
        "..",
        "...",
        "-",
        "[",
        "]",
        "[]",
        "[x",
        "x]",
        "S",
        "S1",
        "S01E",
        "S01E01E",
        "S01E01-",
        "S01E01-E",
        "E",
        "E0",
        "1x",
        "x1",
        "{{",
        "}}",
        "{{}}",
        "a{{b",
        "/",
        "//",
        "a/",
        "/a",
        " / ",
        "password=",
        "a password=",
        "20240231",
        "99.99.99",
        "00.00.00",
        "2024.13.45",
        "1080p",
        "p1080",
        "x264",
        "0",
        "00000000",
        "[00000000]",
        "www.",
        "www.a.com",
        "%",
        "%%",
        "%e%e%e",
        "%GI<>",
        "%GI<a",
        "{}",
        "{",
        "}",
        "é",
        "\u{0}",
        "\u{301}",
        "가요무대",
        "😀.S01E01.😀",
        "ß.2020.ß",
        "İ.S01E01.720p",
    ]
    .iter()
    .map(|s| (*s).to_owned())
    .collect();
    v.push("a".repeat(10_000));
    v.push("S01E01".repeat(2_000));
    v.push("-".repeat(5_000));
    v.push(format!("Show.S01E01-E{}", "9".repeat(50)));
    v.push(format!("{{{{{}", "x".repeat(1_000)));
    v.push(".".repeat(3_000));
    v
}

#[test]
fn parser_never_panics() {
    for name in nasty_names() {
        let _ = parse_release(&name, ParseOptions::default());
        let _ = parse_release(&name, ParseOptions { parts: true });
        let _ = guess_release(&name);
        let _ = scan_password(&name);
        let _ = sanitize_filename_with(&name, &FsRules::default());
        let _ = sanitize_foldername_with(&name, &FsRules::default());
    }
}

#[test]
fn sort_strings_never_panic() {
    let sort_strings = [
        "%sn",
        "%sn.%ext",
        "%",
        "%%",
        "{%sn",
        "%sn}",
        "{{{{",
        "}}}}",
        "%GI<",
        "%GI<title>/%G.I<other>/%G_I<year>.%ext",
        "/%sn/../..//%sn.%ext",
        "%fn",
        ".%ext",
        "é%ext",
        "%0decade%decade",
    ];
    for name in nasty_names() {
        for ss in sort_strings {
            let _ = eval_sort(ss, &name, "cd%1");
            let sorter = Sorter {
                name: "n".into(),
                order: 0,
                min_size: 0,
                multipart_label: "%1".into(),
                sort_string: ss.into(),
                sort_cats: vec![],
                sort_type: vec![],
                is_active: true,
            };
            if let Some(sel) = select_forced(&sorter, &name, &SortOptions::default()) {
                let _ = sel.layout(&JobMeta::default());
            }
        }
    }
}
