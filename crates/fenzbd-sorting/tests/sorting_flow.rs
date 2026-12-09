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
            "%s.n/Film_Disc.%ext",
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
        "bay_tide_s01_4k_uhd-crew",
        &[
            ("bay.tide.s01e01.iso", 2000),
            ("bay.tide.s01e02.iso", 2000),
            ("bay.tide.s01e03.iso", 2000),
            ("bay.tide.s01e05.iso", 2000),
        ],
    );
    assert!(dir.ends_with("Bay Tide/Season 1"));
    assert_eq!(
        names,
        [
            "Bay.Tide.S01E01.iso",
            "Bay.Tide.S01E02.iso",
            "Bay.Tide.S01E03.iso",
            "Bay.Tide.S01E05.iso"
        ]
    );
}

#[test]
fn season_pack_with_episode_markers_only() {
    let tmp = TempDir::new().expect("tmp");
    let (_, names) = run_job(
        tmp.path(),
        "bay_tide_s02_4k_uhd-crew",
        &[
            ("bay.tide.e04.iso", 2000),
            ("bay.tide.e06.iso", 2000),
            ("bay.tide.e07.iso", 2000),
            ("bay.tide.e09.iso", 2000),
        ],
    );
    assert_eq!(
        names,
        [
            "Bay.Tide.S02E04.iso",
            "Bay.Tide.S02E06.iso",
            "Bay.Tide.S02E07.iso",
            "Bay.Tide.S02E09.iso"
        ]
    );
}

#[test]
fn sequential_cd_files() {
    let tmp = TempDir::new().expect("tmp");
    let (_, names) = run_job(
        tmp.path(),
        "Many_Discs_2022_576i_mono-Crew",
        &[
            ("data.CD1.iso", 3000),
            ("data.CD2.iso", 3000),
            ("data.CD3.iso", 3000),
        ],
    );
    assert_eq!(
        names,
        [
            "Film_Disc CD1.iso",
            "Film_Disc CD2.iso",
            "Film_Disc CD3.iso"
        ]
    );
}

#[test]
fn sequential_part_files() {
    let tmp = TempDir::new().expect("tmp");
    let (_, names) = run_job(
        tmp.path(),
        "Split_In_Parts_2022_576i_mono-Crew",
        &[
            ("data-part6.iso", 3000),
            ("data-part7.iso", 3000),
            ("data-part8.iso", 3000),
        ],
    );
    assert_eq!(
        names,
        [
            "Film_Disc CD6.iso",
            "Film_Disc CD7.iso",
            "Film_Disc CD8.iso"
        ]
    );
}

#[test]
fn single_episode_twice_gets_unique_names() {
    let tmp = TempDir::new().expect("tmp");
    let job = "LONE_tide_s27e04_480i-Crew";
    let (_, names) = run_job(tmp.path(), job, &[("a.mov", 2000)]);
    assert_eq!(names, ["Lone.Tide.S27E04.mov"]);
    let (_, names) = run_job(tmp.path(), job, &[("b.mov", 2000)]);
    assert_eq!(names, ["Lone.Tide.S27E04.1.mov", "Lone.Tide.S27E04.mov"]);
}

#[test]
fn single_episode_with_associated_smaller_file() {
    let tmp = TempDir::new().expect("tmp");
    let job = "one-off_tide_s05e55_4k_uhd-crew";
    let (_, names) = run_job(tmp.path(), job, &[("data.avi", 4000), ("data.srt", 100)]);
    assert_eq!(
        names,
        ["One-Off.Tide.S05E55.avi", "One-Off.Tide.S05E55.srt"]
    );
    let (_, names) = run_job(tmp.path(), job, &[("data.avi", 4000), ("data.srt", 100)]);
    assert_eq!(
        names,
        [
            "One-Off.Tide.S05E55.1.avi",
            "One-Off.Tide.S05E55.1.srt",
            "One-Off.Tide.S05E55.avi",
            "One-Off.Tide.S05E55.srt"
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
