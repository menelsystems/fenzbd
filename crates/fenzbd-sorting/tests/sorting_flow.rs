//! End-to-end flows through the public API on a real temporary directory, modelled on
//! sabnzbd's functional sorting tests.

#![allow(clippy::expect_used)]

use std::fs;
use std::path::{Path, PathBuf};

use fenzbd_sorting::{
    ApplyOptions, FileEntry, JobMeta, PlanOptions, SortOptions, SortType, Sorter, apply, plan_sort,
    select,
};
use tempfile::TempDir;

fn sorter(name: &str, order: u32, sort_string: &str, label: &str, types: &[SortType]) -> Sorter {
    Sorter {
        name: name.to_owned(),
        order,
        min_size: 0,
        multipart_label: label.to_owned(),
        sort_string: sort_string.to_owned(),
        sort_cats: vec!["*".to_owned()],
        sort_type: types.to_vec(),
        is_active: true,
    }
}

fn sorters() -> Vec<Sorter> {
    vec![
        sorter(
            "Series",
            0,
            "%sn/Season %s/%s.n.S%0sE%0e.%ext",
            "",
            &[SortType::Tv],
        ),
        sorter(
            "Movies",
            1,
            "%s.n/Movie_DVD.%ext",
            " CD%1",
            &[SortType::Movie],
        ),
    ]
}

/// Simulate one job: create files in the job folder, sort, return final names in the target dir.
fn run_job(complete: &Path, job: &str, files: &[(&str, usize)]) -> (PathBuf, Vec<String>) {
    let sorters = sorters();
    let sel = select(&sorters, Some("*"), job, &SortOptions::default()).expect("a sorter matches");
    let layout = sel.layout(&JobMeta::default());
    let final_dir = layout.final_dir(complete);
    let workdir = final_dir.join(job);
    let mut entries = Vec::new();
    for (name, size) in files {
        let path = workdir.join(name);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(&path, vec![0u8; *size]).expect("write");
        entries.push(FileEntry::new(path, *size as u64));
    }
    let plan = plan_sort(&layout, &workdir, &entries, &PlanOptions::default());
    apply(&plan, &ApplyOptions::default()).expect("apply");
    let mut names: Vec<String> = fs::read_dir(&final_dir)
        .expect("read_dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    (final_dir, names)
}

#[test]
fn season_pack_with_missing_episode() {
    let tmp = TempDir::new().expect("tmp");
    let (dir, names) = run_job(
        tmp.path(),
        "sea_sort_s01_4k_uhd-SABnzbd",
        &[
            ("sea.sort.s01e01.iso", 2000),
            ("sea.sort.s01e02.iso", 2000),
            ("sea.sort.s01e03.iso", 2000),
            ("sea.sort.s01e05.iso", 2000),
        ],
    );
    assert!(dir.ends_with("Sea Sort/Season 1"));
    assert_eq!(
        names,
        [
            "Sea.Sort.S01E01.iso",
            "Sea.Sort.S01E02.iso",
            "Sea.Sort.S01E03.iso",
            "Sea.Sort.S01E05.iso"
        ]
    );
}

#[test]
fn season_pack_with_episode_markers_only() {
    let tmp = TempDir::new().expect("tmp");
    let (_, names) = run_job(
        tmp.path(),
        "sea_sort_s02_4k_uhd-SABnzbd",
        &[
            ("sea.sort.e04.iso", 2000),
            ("sea.sort.e06.iso", 2000),
            ("sea.sort.e07.iso", 2000),
            ("sea.sort.e09.iso", 2000),
        ],
    );
    assert_eq!(
        names,
        [
            "Sea.Sort.S02E04.iso",
            "Sea.Sort.S02E06.iso",
            "Sea.Sort.S02E07.iso",
            "Sea.Sort.S02E09.iso"
        ]
    );
}

#[test]
fn sequential_cd_files() {
    let tmp = TempDir::new().expect("tmp");
    let (_, names) = run_job(
        tmp.path(),
        "Long_live_CDs_2023_576i_mono-SABnzbd",
        &[
            ("data.CD1.iso", 3000),
            ("data.CD2.iso", 3000),
            ("data.CD3.iso", 3000),
        ],
    );
    assert_eq!(
        names,
        [
            "Movie_DVD CD1.iso",
            "Movie_DVD CD2.iso",
            "Movie_DVD CD3.iso"
        ]
    );
}

#[test]
fn sequential_part_files() {
    let tmp = TempDir::new().expect("tmp");
    let (_, names) = run_job(
        tmp.path(),
        "Its_all_about_parts_2023_576i_mono-SABnzbd",
        &[
            ("data-part6.iso", 3000),
            ("data-part7.iso", 3000),
            ("data-part8.iso", 3000),
        ],
    );
    assert_eq!(
        names,
        [
            "Movie_DVD CD6.iso",
            "Movie_DVD CD7.iso",
            "Movie_DVD CD8.iso"
        ]
    );
}

#[test]
fn single_episode_twice_gets_unique_names() {
    let tmp = TempDir::new().expect("tmp");
    let job = "SINGLE_sort_s23e06_480i-SABnzbd";
    let (_, names) = run_job(tmp.path(), job, &[("a.mov", 2000)]);
    assert_eq!(names, ["Single.Sort.S23E06.mov"]);
    let (_, names) = run_job(tmp.path(), job, &[("b.mov", 2000)]);
    assert_eq!(
        names,
        ["Single.Sort.S23E06.1.mov", "Single.Sort.S23E06.mov"]
    );
}

#[test]
fn single_episode_with_associated_smaller_file() {
    let tmp = TempDir::new().expect("tmp");
    let job = "single-ep_sort_s06e66_4k_uhd-SABnzbd";
    let (_, names) = run_job(tmp.path(), job, &[("data.avi", 4000), ("data.srt", 100)]);
    assert_eq!(
        names,
        ["Single-Ep.Sort.S06E66.avi", "Single-Ep.Sort.S06E66.srt"]
    );
    let (_, names) = run_job(tmp.path(), job, &[("data.avi", 4000), ("data.srt", 100)]);
    assert_eq!(
        names,
        [
            "Single-Ep.Sort.S06E66.1.avi",
            "Single-Ep.Sort.S06E66.1.srt",
            "Single-Ep.Sort.S06E66.avi",
            "Single-Ep.Sort.S06E66.srt"
        ]
    );
}

#[test]
fn job_folder_is_gone_and_nothing_leaks_outside_complete() {
    let tmp = TempDir::new().expect("tmp");
    let complete = tmp.path().join("complete");
    let (dir, _) = run_job(
        &complete,
        "Some.Show.S01E01.720p.HDTV.x264-GRP",
        &[("x.mkv", 2000)],
    );
    assert!(dir.starts_with(&complete));
    assert!(!dir.join("Some.Show.S01E01.720p.HDTV.x264-GRP").exists());
    let all: Vec<_> = walk(tmp.path());
    assert!(all.iter().all(|p| p.starts_with(&complete)), "{all:?}");
}

fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in fs::read_dir(dir).expect("read_dir") {
        let p = e.expect("entry").path();
        if p.is_dir() {
            out.extend(walk(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[test]
fn hostile_job_names_cannot_escape_the_complete_folder() {
    let sorters = vec![sorter("All", 0, "%dn/%dn.%ext", "", &[])];
    for job in ["../../../etc/passwd.mkv", "..", "a/../../b", "/etc"] {
        let Some(sel) = select(&sorters, Some("*"), job, &SortOptions::default()) else {
            continue;
        };
        let layout = sel.layout(&JobMeta::default());
        let dir = layout.final_dir(Path::new("/complete"));
        assert!(dir.starts_with("/complete"), "{job}: {dir:?}");
        assert!(
            !dir.components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
            "{job}: {dir:?}"
        );
    }
}
