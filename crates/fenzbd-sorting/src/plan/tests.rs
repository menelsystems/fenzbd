use std::collections::HashMap;

use super::*;
use crate::sorter::{JobMeta, SortOptions, Sorter, select_forced};

const WORK: &str = "/complete/job";

fn layout(sort_string: &str, label: &str, min_size: u64, job: &str) -> SortLayout {
    let s = Sorter {
        name: "t".to_owned(),
        order: 0,
        min_size,
        multipart_label: label.to_owned(),
        sort_string: sort_string.to_owned(),
        sort_cats: vec!["*".to_owned()],
        sort_type: vec![],
        is_active: true,
    };
    select_forced(&s, job, &SortOptions::default())
        .expect("selection")
        .layout(&JobMeta::default())
}

fn entries(files: &[(&str, u64)]) -> Vec<FileEntry> {
    files
        .iter()
        .map(|(n, s)| FileEntry::new(Path::new(WORK).join(n), *s))
        .collect()
}

/// Final names (relative to the target dir) keyed by original relative name.
fn outcome(plan: &SortPlan, files: &[FileEntry]) -> HashMap<String, String> {
    files
        .iter()
        .map(|f| {
            let orig = f
                .path
                .strip_prefix(WORK)
                .expect("inside work dir")
                .to_string_lossy()
                .into_owned();
            let dest = plan.destination_of(&f.path);
            let rel = dest
                .strip_prefix(&plan.target_dir)
                .unwrap_or(dest)
                .to_string_lossy()
                .into_owned();
            (orig, rel)
        })
        .collect()
}

#[test]
fn files_move_up_when_the_layout_does_not_rename() {
    let l = layout("%sn/Season %s", "", 0, "Show.S01E02.720p");
    let files = entries(&[("a.mkv", 100), ("sub/b.srt", 10)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    assert_eq!(plan.target_dir, PathBuf::from("/complete"));
    assert_eq!(plan.cleanup_dir, Some(PathBuf::from(WORK)));
    assert_eq!(
        plan.renames,
        vec![
            (
                PathBuf::from("/complete/job/a.mkv"),
                PathBuf::from("/complete/a.mkv")
            ),
            (
                PathBuf::from("/complete/job/sub/b.srt"),
                PathBuf::from("/complete/sub/b.srt")
            ),
        ]
    );
}

#[test]
fn dvd_structures_are_left_alone() {
    for dvd in ["VIDEO_TS", "audio_ts", "BDMV"] {
        let l = layout("%sn.%ext", "", 0, "Some.Movie.2020.1080p");
        let files = entries(&[(&format!("{dvd}/x.ifo"), 100), ("movie.mkv", 5000)]);
        let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
        assert_eq!(plan.target_dir, PathBuf::from(WORK), "{dvd}");
        assert_eq!(plan.cleanup_dir, None);
        // the rename itself still happens, but nothing moves up
        assert_eq!(
            plan.renames,
            vec![(
                PathBuf::from("/complete/job/movie.mkv"),
                PathBuf::from("/complete/job/Some Movie.mkv")
            )]
        );
    }
}

#[test]
fn single_file_is_renamed_and_moved_up() {
    let l = layout("%sn (%y)/%sn (%y).%ext", "", 0, "Some.Movie.2020.1080p");
    assert_eq!(l.dir, PathBuf::from("Some Movie (2020)"));
    let files = entries(&[("abc123.mkv", 5000)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    assert_eq!(
        plan.renames,
        vec![(
            PathBuf::from("/complete/job/abc123.mkv"),
            PathBuf::from("/complete/Some Movie (2020).mkv")
        )]
    );
}

#[test]
fn extension_case_is_preserved_and_fn_expands() {
    let l = layout("%sn - %fn.%ext", "", 0, "Some.Movie.2020.1080p");
    let files = entries(&[("Original.MKV", 5000)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    assert_eq!(
        outcome(&plan, &files)["Original.MKV"],
        "Some Movie - Original.MKV"
    );
}

#[test]
fn lowercase_braces_apply_to_the_new_name() {
    let l = layout("{%sn}.%ext", "", 0, "Some.Movie.2020.1080p");
    let files = entries(&[("x.mkv", 5000)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    assert_eq!(outcome(&plan, &files)["x.mkv"], "some movie.mkv");
}

#[test]
fn companions_follow_the_main_file() {
    let l = layout("%sn.%ext", "", 0, "Some.Movie.2020.1080p");
    let files = entries(&[
        ("abc.mkv", 5000),
        ("abc.srt", 10),
        ("abc.nfo", 1),
        ("other.mkv", 100),
    ]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["abc.mkv"], "Some Movie.mkv");
    assert_eq!(o["abc.srt"], "Some Movie.srt");
    assert_eq!(o["abc.nfo"], "Some Movie.nfo");
    // same extension as the main file: moved but not renamed
    assert_eq!(o["other.mkv"], "other.mkv");
}

#[test]
fn companions_in_subfolders_are_flattened() {
    let l = layout("%sn.%ext", "", 0, "Some.Movie.2020.1080p");
    let files = entries(&[("abc.mkv", 5000), ("Subs/abc.srt", 10)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    assert_eq!(outcome(&plan, &files)["Subs/abc.srt"], "Some Movie.srt");
}

#[test]
fn largest_wins_and_ties_keep_the_first() {
    let l = layout("%sn.%ext", "", 0, "Some.Movie.2020.1080p");
    let files = entries(&[("small.mkv", 10), ("big.mkv", 5000), ("big2.mkv", 5000)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["big.mkv"], "Some Movie.mkv");
    assert_eq!(o["big2.mkv"], "big2.mkv");
    assert_eq!(o["small.mkv"], "small.mkv");
}

#[test]
fn size_limit_samples_and_excluded_extensions_are_filtered() {
    let l = layout("%sn.%ext", "", 1000, "Some.Movie.2020.1080p");
    // too small
    let files = entries(&[("a.mkv", 999)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    assert_eq!(outcome(&plan, &files)["a.mkv"], "a.mkv");
    // exactly the limit passes
    let files = entries(&[("a.mkv", 1000)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    assert_eq!(outcome(&plan, &files)["a.mkv"], "Some Movie.mkv");
    // samples and .vob/.bin are never renamed, even when they are the biggest
    let files = entries(&[
        ("movie.sample.mkv", 9000),
        ("x.vob", 9000),
        ("y.BIN", 9000),
        ("real.mkv", 2000),
    ]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["real.mkv"], "Some Movie.mkv");
    assert_eq!(o["movie.sample.mkv"], "movie.sample.mkv");
    // they are not candidates themselves, but like any companion they follow the main file
    assert_eq!(o["x.vob"], "Some Movie.vob");
    assert_eq!(o["y.BIN"], "Some Movie.BIN");
}

#[test]
fn sample_confirmation_hook_can_rescue_false_positives() {
    let l = layout("%sn.%ext", "", 0, "Some.Movie.2020.1080p");
    let files = entries(&[("The.Moment.of.Proof.mkv", 9000)]);
    let opts = PlanOptions {
        confirm_sample: Some(|_| false),
    };
    let plan = plan_sort(&l, Path::new(WORK), &files, &opts);
    assert_eq!(
        outcome(&plan, &files)["The.Moment.of.Proof.mkv"],
        "Some Movie.mkv"
    );
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    assert_eq!(
        outcome(&plan, &files)["The.Moment.of.Proof.mkv"],
        "The.Moment.of.Proof.mkv"
    );
}

#[test]
fn no_rename_when_target_name_equals_current_name() {
    let l = layout("%sn.%ext", "", 0, "Some.Movie.2020.1080p");
    let files = entries(&[("Some Movie.mkv", 5000)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    // only the move up remains
    assert_eq!(
        plan.renames,
        vec![(
            PathBuf::from("/complete/job/Some Movie.mkv"),
            PathBuf::from("/complete/Some Movie.mkv")
        )]
    );
}

#[test]
fn rename_is_skipped_when_the_target_name_is_taken_by_a_job_file() {
    let l = layout("%sn.%ext", "", 0, "Some.Movie.2020.1080p");
    let files = entries(&[("big.mkv", 5000), ("Some Movie.mkv", 10)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["big.mkv"], "big.mkv");
    assert_eq!(o["Some Movie.mkv"], "Some Movie.mkv");
}

#[test]
fn illegal_characters_in_new_names_are_sanitised() {
    let l = layout("%dn.%ext", "", 0, "a/b");
    let files = entries(&[("x.mkv", 5000)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let (_, to) = &plan.renames[0];
    assert_eq!(to.parent(), Some(Path::new("/complete")));
}

#[test]
fn empty_file_list_yields_empty_plan() {
    let l = layout("%sn.%ext", "", 0, "Some.Movie.2020.1080p");
    let plan = plan_sort(&l, Path::new(WORK), &[], &PlanOptions::default());
    assert!(plan.renames.is_empty());
    assert_eq!(plan.target_dir, PathBuf::from("/complete"));
}

// ---- sequential files (functional test: Movie_DVD_N.iso) --------------------------------------

#[test]
fn sequential_files_get_the_multipart_label() {
    let l = layout("Movie_DVD%.1", "", 0, "x"); // not a file layout; ignored
    assert!(!l.renames_files());

    let l = layout(
        "Movie_DVD.%ext",
        " CD%1",
        0,
        "Long_live_CDs_2023_576i_mono-SABnzbd",
    );
    let files = entries(&[
        ("abcdefgh.CD1.iso", 500),
        ("abcdefgh.CD2.iso", 600),
        ("abcdefgh.CD3.iso", 700),
        ("abcdefgh.srt", 5),
    ]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["abcdefgh.CD1.iso"], "Movie_DVD CD1.iso");
    assert_eq!(o["abcdefgh.CD2.iso"], "Movie_DVD CD2.iso");
    assert_eq!(o["abcdefgh.CD3.iso"], "Movie_DVD CD3.iso");
    assert_eq!(o["abcdefgh.srt"], "Movie_DVD.srt");
}

#[test]
fn sequential_label_without_label_falls_back_to_largest() {
    let l = layout(
        "Movie_DVD.%ext",
        "",
        0,
        "Long_live_CDs_2023_576i_mono-SABnzbd",
    );
    let files = entries(&[("abcdefgh.CD1.iso", 500), ("abcdefgh.CD2.iso", 600)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["abcdefgh.CD2.iso"], "Movie_DVD.iso");
    assert_eq!(o["abcdefgh.CD1.iso"], "abcdefgh.CD1.iso");
}

#[test]
fn non_sequential_parts_fall_back_to_largest() {
    let l = layout("Movie_DVD.%ext", " CD%1", 0, "Movie.2023.576i");
    let files = entries(&[("abcdefgh.CD1.iso", 500), ("abcdefgh.CD3.iso", 600)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["abcdefgh.CD3.iso"], "Movie_DVD.iso");
}

#[test]
fn parts_with_part_indicator() {
    let l = layout(
        "Movie_DVD.%ext",
        " Part %1",
        0,
        "Its_all_about_parts_2023_576i_mono-SABnzbd",
    );
    let files = entries(&[
        ("zz-part6.iso", 500),
        ("zz-part7.iso", 600),
        ("zz-part8.iso", 700),
    ]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["zz-part6.iso"], "Movie_DVD Part 6.iso");
    assert_eq!(o["zz-part8.iso"], "Movie_DVD Part 8.iso");
}

// ---- season packs (functional tests: Sea.Sort.S01E0N.iso) -------------------------------------

#[test]
fn season_pack_files_are_renamed_by_episode() {
    let l = layout(
        "%sn/Season %s/%sn - S%0sE%0e.%ext",
        "",
        0,
        "Sea_Sort_S01_4k_UHD-SABnzbd",
    );
    assert!(l.is_season_pack());
    let files = entries(&[
        ("data-E1.iso", 1000),
        ("data-E2.iso", 1000),
        ("data-E3.iso", 1000),
        ("data-E5.iso", 1000),
        ("data-E2.srt", 5),
    ]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    // (the guess for `data-E1` is season 1 episode 1)
    assert_eq!(o["data-E1.iso"], "Sea Sort - S01E01.iso");
    assert_eq!(o["data-E2.iso"], "Sea Sort - S01E02.iso");
    assert_eq!(o["data-E3.iso"], "Sea Sort - S01E03.iso");
    assert_eq!(o["data-E5.iso"], "Sea Sort - S01E05.iso");
    // companion with the same stem follows its episode
    assert_eq!(o["data-E2.srt"], "Sea Sort - S01E02.srt");
}

#[test]
fn season_pack_without_episode_info_falls_back_to_largest() {
    let l = layout("%sn s%0se%0e.%ext", "", 0, "Pack.Renamer.S23.2160p-SABnzbd");
    assert!(l.is_season_pack());
    let files = entries(&[
        ("No-pack.abcdefg.2160p-SABnzbdTeam.mkv", 1024),
        ("No-pack.xyzxyz.2160p-SABnzbdTeam.mkv", 1025),
    ]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    // no episode numbers anywhere: the largest file gets the plain name (episode marker empty)
    assert_eq!(
        o["No-pack.abcdefg.2160p-SABnzbdTeam.mkv"],
        "No-pack.abcdefg.2160p-SABnzbdTeam.mkv"
    );
    assert_ne!(
        o["No-pack.xyzxyz.2160p-SABnzbdTeam.mkv"],
        "No-pack.xyzxyz.2160p-SABnzbdTeam.mkv"
    );
}

/// Port of `test_sorter_rename_season_pack`.
#[test]
fn season_pack_matrix() {
    let sort_strings: [(&str, bool); 10] = [
        ("%sn s%0se%0e.%ext", true),
        ("%sn s%se%e.%ext", true),
        ("{%sn }s%se%e.%ext", true),
        ("%sn.%ext", false),
        ("%sn_%0se%0e", false),
        ("%r/%sn s%0se%0e.%ext", true),
        ("%r/%sn s%se%e.%ext", true),
        ("%r/{%sn} s%se%e.%ext", true),
        ("%r/%sn.%ext", false),
        ("%r/%sn_%0se%0e", false),
    ];
    let re_upper = Regex::new(r"^Pack Renamer s23e0?\d.*").expect("regex");
    let re_lower = Regex::new(r"^pack renamer s23e0?\d.*").expect("regex");
    for (sort_string, should_rename) in sort_strings {
        for generate_pack in [true, false] {
            for pack_files_have_season in [true, false] {
                for n in [0usize, 1, 2, 4] {
                    for sp in [".", "_", " "] {
                        for ext in [".mkv", ""] {
                            let job = format!("Pack{sp}Renamer{sp}S23{sp}2160p-SABnzbd");
                            let l = layout(sort_string, "", 512, &job);
                            let names: Vec<String> = (1..=n)
                                .map(|i| {
                                    if generate_pack {
                                        format!(
                                            "Yes-pack{sp}abc{sp}{}E{i:02}{sp}2160p-SABnzbdTeam{ext}",
                                            if pack_files_have_season { "S23" } else { "" }
                                        )
                                    } else {
                                        format!("No-pack{sp}abc{}{sp}2160p-SABnzbdTeam{ext}", "qwerty".repeat(i))
                                    }
                                })
                                .collect();
                            let files: Vec<FileEntry> = names
                                .iter()
                                .map(|nm| FileEntry::new(Path::new(WORK).join(nm), 1024))
                                .collect();
                            let plan =
                                plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
                            let o = outcome(&plan, &files);
                            let ctx = format!(
                                "{sort_string} pack={generate_pack} season={pack_files_have_season} n={n} sp={sp:?} ext={ext:?}"
                            );
                            if generate_pack && l.is_season_pack() && should_rename && n >= 2 {
                                for nm in &names {
                                    let dest = &o[nm];
                                    assert_ne!(dest, nm, "{ctx}");
                                    let re = if sort_string.contains('{') {
                                        &re_lower
                                    } else {
                                        &re_upper
                                    };
                                    // the extension is kept exactly
                                    assert!(re.is_match(dest), "{ctx}: {dest}");
                                    assert!(dest.ends_with(ext), "{ctx}: {dest}");
                                }
                            } else if n >= 2 {
                                // no season pack renaming: only the (possibly) largest file may change
                                let changed = names.iter().filter(|nm| &o[*nm] != *nm).count();
                                assert!(changed <= 1, "{ctx}: {changed} files changed");
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---- port of test_sorter_rename ----------------------------------------------------------------

#[test]
fn rename_matrix() {
    // (class, tag, sort string, expected file name without extension)
    let cases: [(&str, &str, &str, &str); 6] = [
        (
            "tv",
            "S01E02",
            "%r/%sn s%0se%0e.%ext",
            "Simulated Job s01e02",
        ),
        ("tv", "S01E02", "%r/%sn s%0se%0e", ""),
        (
            "movie",
            "2021",
            "%y_%.title.%r.%ext",
            "2021_Simulated.Job.2160p",
        ),
        ("movie", "2021", "%y_%.title.%r", ""),
        (
            "date",
            "2020-02-29",
            "%y/%0m/%0d/%.t-%GI<release_group>.%ext",
            "Simulated.Job-SAB",
        ),
        (
            "date",
            "2020-02-29",
            "%y/%0m/%0d/%.t-%GI<release_group>",
            "",
        ),
    ];
    for (class, tag, sort_string, expected) in cases {
        for (size_limit, start_size) in [(512u64, 1024u64), (1024, 512)] {
            for ext in [".mkv", ".data", ".vob"] {
                for n in [0usize, 1, 2, 4] {
                    for sequential in [true, false] {
                        let job = format!("Simulated.Job.{tag}.2160p.Web.x264-SAB");
                        let label = if class == "movie" { " CD%1" } else { "" };
                        let l = layout(sort_string, label, size_limit, &job);
                        let mut size = start_size;
                        let mut names = Vec::new();
                        let mut files = Vec::new();
                        for number in 1..=n {
                            let name = if sequential {
                                format!("fixedrandom.CD{number}{ext}")
                            } else {
                                format!(
                                    "{}{ext}",
                                    "abcdefghij".chars().take(3 + number).collect::<String>()
                                )
                            };
                            files.push(FileEntry::new(Path::new(WORK).join(&name), size));
                            size += 1;
                            names.push(name);
                        }
                        let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
                        let o = outcome(&plan, &files);
                        let ctx = format!(
                            "{class} {sort_string} limit={size_limit} ext={ext} n={n} seq={sequential}"
                        );
                        if n > 0 && !expected.is_empty() && size > size_limit && ext != ".vob" {
                            if n > 1 && sequential && !label.is_empty() {
                                for (i, nm) in names.iter().enumerate() {
                                    assert_eq!(
                                        o[nm],
                                        format!("{expected} CD{}{ext}", i + 1),
                                        "{ctx}"
                                    );
                                }
                            } else {
                                for (i, nm) in names.iter().enumerate() {
                                    if i == names.len() - 1 {
                                        assert_eq!(o[nm], format!("{expected}{ext}"), "{ctx}");
                                    } else {
                                        assert_eq!(&o[nm], nm, "{ctx}");
                                    }
                                }
                            }
                        } else {
                            for nm in &names {
                                assert_eq!(&o[nm], nm, "{ctx}");
                            }
                        }
                    }
                }
            }
        }
    }
}

// ---- check_for_multiple (port of test_check_for_multiple) --------------------------------------

type Expected = Option<Vec<(u32, &'static str)>>;

#[test]
fn check_for_multiple_table() {
    let table: Vec<(Vec<&str>, Expected)> = vec![
        (vec![], None),
        (vec!["foo.bar"], None),
        (vec!["foo", "bar"], None),
        (vec!["foo.txt", "bar.txt"], None),
        (vec!["foobar.txt", "foobar.ini"], None),
        (vec!["INDICATOR1.txt", "INDICATOR1.ini"], None),
        (vec!["INDICATOR.txt1", "INDICATOR.txt2"], None),
        (
            vec!["INDICATOR1.txt", "INDICATOR2.txt", "INDICATOR3.txt"],
            Some(vec![
                (1, "INDICATOR1.txt"),
                (2, "INDICATOR2.txt"),
                (3, "INDICATOR3.txt"),
            ]),
        ),
        (
            vec!["INDICATOR1.txt1", "INDICATOR2.txt2", "INDICATOR3.txt3"],
            Some(vec![
                (1, "INDICATOR1.txt1"),
                (2, "INDICATOR2.txt2"),
                (3, "INDICATOR3.txt3"),
            ]),
        ),
        (
            vec!["INDICATOR1.foo", "INDICATOR2.bar", "INDICATOR3.!!!"],
            Some(vec![
                (1, "INDICATOR1.foo"),
                (2, "INDICATOR2.bar"),
                (3, "INDICATOR3.!!!"),
            ]),
        ),
        (
            vec!["foo-INDICATOR1.txt", "foo-INDICATOR2.txt"],
            Some(vec![(1, "foo-INDICATOR1.txt"), (2, "foo-INDICATOR2.txt")]),
        ),
        (
            vec!["foo-INDICATOR1.txt1", "foo-INDICATOR2.txt2"],
            Some(vec![(1, "foo-INDICATOR1.txt1"), (2, "foo-INDICATOR2.txt2")]),
        ),
        (
            vec!["foo-INDICATOR1.foo", "foo-INDICATOR2.bar"],
            Some(vec![(1, "foo-INDICATOR1.foo"), (2, "foo-INDICATOR2.bar")]),
        ),
        (
            vec!["INDICATOR1-bar.txt", "INDICATOR2-bar.txt"],
            Some(vec![(1, "INDICATOR1-bar.txt"), (2, "INDICATOR2-bar.txt")]),
        ),
        (
            vec!["INDICATOR1-bar.txt1", "INDICATOR2-bar.txt2"],
            Some(vec![(1, "INDICATOR1-bar.txt1"), (2, "INDICATOR2-bar.txt2")]),
        ),
        (
            vec!["INDICATOR1-bar.foo", "INDICATOR2-bar.bar"],
            Some(vec![(1, "INDICATOR1-bar.foo"), (2, "INDICATOR2-bar.bar")]),
        ),
        (vec!["foo-INDICATOR1.txt", "foo-INDICATOR1.txt"], None),
        (vec!["foo-INDICATOR1.txt1", "foo-INDICATOR1.txt2"], None),
        (vec!["foo-INDICATOR1.foo", "foo-INDICATOR1.bar"], None),
        (vec!["INDICATOR1-bar.txt", "INDICATOR1-bar.txt"], None),
        (vec!["INDICATOR1-bar.txt1", "INDICATOR1-bar.txt2"], None),
        (vec!["INDICATOR1-bar.foo", "INDICATOR1-bar.bar"], None),
        (vec!["foo-INDICATOR1.txt", "foo-INDICATOR3.txt"], None),
        (vec!["foo-INDICATOR4.txt1", "foo-INDICATOR1.txt2"], None),
        (vec!["foo-INDICATOR5.foo", "foo-INDICATOR8.bar"], None),
        (vec!["INDICATOR4-bar.txt", "INDICATOR1-bar.txt"], None),
        (vec!["INDICATOR7-bar.txt1", "INDICATOR1-bar.txt2"], None),
        (vec!["INDICATOR9-bar.foo", "INDICATOR1-bar.bar"], None),
    ];
    for extra in [None, Some("Setup.exe"), Some("cd1cd2cd3.cda")] {
        for indicator in [
            "", "cd", "cd ", " cd", " cd ", "CD", "part", "diskette", "floppy ",
        ] {
            for (files, expected) in &table {
                let mut input: Vec<String> = files
                    .iter()
                    .map(|f| f.replace("INDICATOR", indicator))
                    .collect();
                if let Some(extra) = extra {
                    // never at the start: that can have decisive influence on the result
                    let at = if input.is_empty() {
                        0
                    } else {
                        1.min(input.len())
                    };
                    input.insert(at, extra.to_owned());
                }
                let expected: Option<Vec<(u32, String)>> =
                    if matches!(indicator.trim().to_lowercase().as_str(), "cd" | "part") {
                        expected.as_ref().map(|v| {
                            v.iter()
                                .map(|(n, s)| (*n, s.replace("INDICATOR", indicator)))
                                .collect()
                        })
                    } else {
                        None
                    };
                assert_eq!(
                    check_for_multiple(&input),
                    expected,
                    "indicator={indicator:?} extra={extra:?} files={files:?}"
                );
            }
        }
    }
}

#[test]
fn sample_name_detection() {
    for (name, expected) in [
        ("movie-sample.mkv", true),
        ("Sample.mkv", true),
        ("movie.proof.avi", true),
        ("movie_sample.mkv", true),
        ("sampler.mkv", true),
        ("movie.mkv", false),
        ("resample.mkv", false),
        ("PROOFreading.mkv", true),
    ] {
        assert_eq!(is_sample_name(name), expected, "{name}");
    }
}
