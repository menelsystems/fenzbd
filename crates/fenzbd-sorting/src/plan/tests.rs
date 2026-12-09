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

// ---- sequential files (functional test: Film_Disc_N.iso) --------------------------------------

#[test]
fn sequential_files_get_the_multipart_label() {
    let l = layout("Film_Disc%.1", "", 0, "x"); // not a file layout; ignored
    assert!(!l.renames_files());

    let l = layout(
        "Film_Disc.%ext",
        " CD%1",
        0,
        "Many_Discs_2022_576i_mono-Crew",
    );
    let files = entries(&[
        ("qrstuvwx.CD1.iso", 500),
        ("qrstuvwx.CD2.iso", 600),
        ("qrstuvwx.CD3.iso", 700),
        ("qrstuvwx.srt", 5),
    ]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["qrstuvwx.CD1.iso"], "Film_Disc CD1.iso");
    assert_eq!(o["qrstuvwx.CD2.iso"], "Film_Disc CD2.iso");
    assert_eq!(o["qrstuvwx.CD3.iso"], "Film_Disc CD3.iso");
    assert_eq!(o["qrstuvwx.srt"], "Film_Disc.srt");
}

#[test]
fn sequential_label_without_label_falls_back_to_largest() {
    let l = layout("Film_Disc.%ext", "", 0, "Many_Discs_2022_576i_mono-Crew");
    let files = entries(&[("qrstuvwx.CD1.iso", 500), ("qrstuvwx.CD2.iso", 600)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["qrstuvwx.CD2.iso"], "Film_Disc.iso");
    assert_eq!(o["qrstuvwx.CD1.iso"], "qrstuvwx.CD1.iso");
}

#[test]
fn non_sequential_parts_fall_back_to_largest() {
    let l = layout("Film_Disc.%ext", " CD%1", 0, "Movie.2023.576i");
    let files = entries(&[("qrstuvwx.CD1.iso", 500), ("qrstuvwx.CD3.iso", 600)]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["qrstuvwx.CD3.iso"], "Film_Disc.iso");
}

#[test]
fn parts_with_part_indicator() {
    let l = layout(
        "Film_Disc.%ext",
        " Part %1",
        0,
        "Split_In_Parts_2022_576i_mono-Crew",
    );
    let files = entries(&[
        ("zz-part6.iso", 500),
        ("zz-part7.iso", 600),
        ("zz-part8.iso", 700),
    ]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    assert_eq!(o["zz-part6.iso"], "Film_Disc Part 6.iso");
    assert_eq!(o["zz-part8.iso"], "Film_Disc Part 8.iso");
}

// ---- season packs (functional tests: Bay.Tide.S01E0N.iso) -------------------------------------

#[test]
fn season_pack_files_are_renamed_by_episode() {
    let l = layout(
        "%sn/Season %s/%sn - S%0sE%0e.%ext",
        "",
        0,
        "Bay_Tide_S01_4k_UHD-Crew",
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
    assert_eq!(o["data-E1.iso"], "Bay Tide - S01E01.iso");
    assert_eq!(o["data-E2.iso"], "Bay Tide - S01E02.iso");
    assert_eq!(o["data-E3.iso"], "Bay Tide - S01E03.iso");
    assert_eq!(o["data-E5.iso"], "Bay Tide - S01E05.iso");
    // companion with the same stem follows its episode
    assert_eq!(o["data-E2.srt"], "Bay Tide - S01E02.srt");
}

#[test]
fn season_pack_without_episode_info_falls_back_to_largest() {
    let l = layout("%sn.S%0sE%0e.%ext", "", 0, "Box.Set.S31.2160p-Crew");
    assert!(l.is_season_pack());
    let files = entries(&[
        ("misc.qwe.2160p-CrewX.mkv", 1024),
        ("misc.rtyrty.2160p-CrewX.mkv", 1025),
    ]);
    let plan = plan_sort(&l, Path::new(WORK), &files, &PlanOptions::default());
    let o = outcome(&plan, &files);
    // no episode numbers anywhere: the largest file gets the plain name (episode marker empty)
    assert_eq!(o["misc.qwe.2160p-CrewX.mkv"], "misc.qwe.2160p-CrewX.mkv");
    assert_ne!(
        o["misc.rtyrty.2160p-CrewX.mkv"],
        "misc.rtyrty.2160p-CrewX.mkv"
    );
}

/// Season packs across sort strings, separators, extensions and file counts.
#[test]
fn season_pack_matrix() {
    let sort_strings: [(&str, bool); 10] = [
        ("%sn.S%0sE%0e.%ext", true),
        ("%sn.S%sE%e.%ext", true),
        ("{%sn.}S%sE%e.%ext", true),
        ("%sn.%ext", false),
        ("%sn_S%0sE%0e", false),
        ("%r/%sn.S%0sE%0e.%ext", true),
        ("%r/%sn.S%sE%e.%ext", true),
        ("%r/{%sn}.S%sE%e.%ext", true),
        ("%r/%sn.%ext", false),
        ("%r/%sn_S%0sE%0e", false),
    ];
    let re_upper = Regex::new(r"^Box Set\.S31E0?\d.*").expect("regex");
    let re_lower = Regex::new(r"^box set\.S31E0?\d.*").expect("regex");
    for (sort_string, should_rename) in sort_strings {
        for generate_pack in [true, false] {
            for pack_files_have_season in [true, false] {
                for n in [0usize, 1, 3, 5] {
                    for sp in [".", "_", " "] {
                        for ext in [".mp4", ""] {
                            let job = format!("Box{sp}Set{sp}S31{sp}2160p-Crew");
                            let l = layout(sort_string, "", 512, &job);
                            let names: Vec<String> = (1..=n)
                                .map(|i| {
                                    if generate_pack {
                                        format!(
                                            "ep-file{sp}xyz{sp}{}E{i:02}{sp}2160p-CrewX{ext}",
                                            if pack_files_have_season { "S31" } else { "" }
                                        )
                                    } else {
                                        format!(
                                            "misc{sp}item{}{sp}2160p-CrewX{ext}",
                                            "zx".repeat(i)
                                        )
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

// ---- renaming the main file, multi-part sets and size limits -----------------------------------

#[test]
fn rename_matrix() {
    // (class, tag, sort string, expected file name without extension)
    let cases: [(&str, &str, &str, &str); 6] = [
        (
            "tv",
            "S03E07",
            "%r/%sn.S%0sE%0e.%ext",
            "Mock Release.S03E07",
        ),
        ("tv", "S03E07", "%r/%sn.S%0sE%0e", ""),
        (
            "movie",
            "2019",
            "%r_%.title.%y.%ext",
            "2160p_Mock.Release.2019",
        ),
        ("movie", "2019", "%r_%.title.%y", ""),
        (
            "date",
            "2016-02-29",
            "%0d/%0m/%y/%.t+%GI<release_group>.%ext",
            "Mock.Release+GRP",
        ),
        (
            "date",
            "2016-02-29",
            "%0d/%0m/%y/%.t+%GI<release_group>",
            "",
        ),
    ];
    for (class, tag, sort_string, expected) in cases {
        for (size_limit, start_size) in [(700u64, 1400u64), (1400, 700)] {
            for ext in [".mp4", ".blob", ".vob"] {
                for n in [0usize, 1, 3, 5] {
                    for sequential in [true, false] {
                        let job = format!("Mock.Release.{tag}.2160p.Web.x264-GRP");
                        let label = if class == "movie" { " CD%1" } else { "" };
                        let l = layout(sort_string, label, size_limit, &job);
                        let mut size = start_size;
                        let mut names = Vec::new();
                        let mut files = Vec::new();
                        for number in 1..=n {
                            let name = if sequential {
                                format!("disc_take.CD{number}{ext}")
                            } else {
                                format!(
                                    "{}{ext}",
                                    "klmnopqrst".chars().take(2 + number).collect::<String>()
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

// ---- check_for_multiple -----------------------------------------------------------------------

type Expected = Option<Vec<(u32, &'static str)>>;

#[test]
fn check_for_multiple_table() {
    let table: Vec<(Vec<&str>, Expected)> = vec![
        (vec![], None),
        (vec!["foo.xyz"], None),
        (vec!["alpha", "omega"], None),
        (vec!["foo.log", "bar.log"], None),
        (vec!["alphaomega.log", "alphaomega.cfg"], None),
        (vec!["MARKER1.log", "MARKER1.cfg"], None),
        (vec!["MARKER.log1", "MARKER.log2"], None),
        (
            vec!["MARKER1.log", "MARKER2.log", "MARKER3.log"],
            Some(vec![
                (1, "MARKER1.log"),
                (2, "MARKER2.log"),
                (3, "MARKER3.log"),
            ]),
        ),
        (
            vec!["MARKER1.log1", "MARKER2.log2", "MARKER3.log3"],
            Some(vec![
                (1, "MARKER1.log1"),
                (2, "MARKER2.log2"),
                (3, "MARKER3.log3"),
            ]),
        ),
        (
            vec!["MARKER1.abc", "MARKER2.xyz", "MARKER3.!!!"],
            Some(vec![
                (1, "MARKER1.abc"),
                (2, "MARKER2.xyz"),
                (3, "MARKER3.!!!"),
            ]),
        ),
        (
            vec!["alpha-MARKER1.log", "alpha-MARKER2.log"],
            Some(vec![(1, "alpha-MARKER1.log"), (2, "alpha-MARKER2.log")]),
        ),
        (
            vec!["alpha-MARKER1.log1", "alpha-MARKER2.log2"],
            Some(vec![(1, "alpha-MARKER1.log1"), (2, "alpha-MARKER2.log2")]),
        ),
        (
            vec!["alpha-MARKER1.abc", "alpha-MARKER2.xyz"],
            Some(vec![(1, "alpha-MARKER1.abc"), (2, "alpha-MARKER2.xyz")]),
        ),
        (
            vec!["MARKER1-omega.log", "MARKER2-omega.log"],
            Some(vec![(1, "MARKER1-omega.log"), (2, "MARKER2-omega.log")]),
        ),
        (
            vec!["MARKER1-omega.log1", "MARKER2-omega.log2"],
            Some(vec![(1, "MARKER1-omega.log1"), (2, "MARKER2-omega.log2")]),
        ),
        (
            vec!["MARKER1-omega.abc", "MARKER2-omega.xyz"],
            Some(vec![(1, "MARKER1-omega.abc"), (2, "MARKER2-omega.xyz")]),
        ),
        (vec!["alpha-MARKER1.log", "alpha-MARKER1.log"], None),
        (vec!["alpha-MARKER1.log1", "alpha-MARKER1.log2"], None),
        (vec!["alpha-MARKER1.abc", "alpha-MARKER1.xyz"], None),
        (vec!["MARKER1-omega.log", "MARKER1-omega.log"], None),
        (vec!["MARKER1-omega.log1", "MARKER1-omega.log2"], None),
        (vec!["MARKER1-omega.abc", "MARKER1-omega.xyz"], None),
        (vec!["alpha-MARKER1.log", "alpha-MARKER3.log"], None),
        (vec!["alpha-MARKER4.log1", "alpha-MARKER1.log2"], None),
        (vec!["alpha-MARKER5.abc", "alpha-MARKER8.xyz"], None),
        (vec!["MARKER4-omega.log", "MARKER1-omega.log"], None),
        (vec!["MARKER7-omega.log1", "MARKER1-omega.log2"], None),
        (vec!["MARKER9-omega.abc", "MARKER1-omega.xyz"], None),
    ];
    for extra in [None, Some("Install.msi"), Some("cd4cd5cd6.cda")] {
        for indicator in [
            "", "cd", "cd ", " cd", " cd ", "CD", "part", "tape", "drive ",
        ] {
            for (files, expected) in &table {
                let mut input: Vec<String> = files
                    .iter()
                    .map(|f| f.replace("MARKER", indicator))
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
                                .map(|(n, s)| (*n, s.replace("MARKER", indicator)))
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
