use super::*;
use tempfile::TempDir;

const BIG: u64 = 15 * 1024 * 1024;
const SMALL: u64 = 1024;

fn f(path: &str, size: u64) -> (PathBuf, u64) {
    (PathBuf::from(path), size)
}

fn targets(r: &[Rename]) -> Vec<(String, String)> {
    r.iter()
        .map(|r| {
            (
                r.from.to_string_lossy().into_owned(),
                r.to.to_string_lossy().into_owned(),
            )
        })
        .collect()
}

// ---- ported from test_is_probably_obfuscated ----------------------------------------------------

#[test]
fn obfuscated_names() {
    for name in [
        "599c1c9e2bdfb5114044bf25152b7eaa.mkv",
        "/my/blabla/directory/stuff/599c1c9e2bdfb5114044bf25152b7eaa.mkv",
        "/my/blabla/directory/A Directory Should Not Count 2020/599c1c9e2bdfb5114044bf25152b7eaa.mkv",
        "/my/blabla/directory/stuff/afgm.avi",
        "/my/blabla/directory/stuff/afgm2020.avi",
        "MUGNjK3zi65TtN.mkv",
        "T306077.avi",
        "bar10nmbkkjjdfr.mkv",
        "4rFF-fdtd480p.bin",
        "e0nFmxBNTprpbQiVQ44WeEwSrBkLlJ7IgaSj3uzFu455FVYG3q.bin",
        "e0nFmxBNTprpbQiVQ44WeEwSrBkLlJ7IgaSj3uzFu455FVYG3q",
        "greatdistro.iso",
        "my.download.2020",
        "abc.xyz.a4c567edbcbf27.BLA",
        "abc.xyz.iso",
        "0675e29e9abfd2.f7d069dab0b853283cc1b069a25f82.6547",
        "[BlaBla] something [More] something b2.bef89a622e4a23f07b0d3757ad5e8a.a0 [Brrr]",
    ] {
        assert!(is_probably_obfuscated(name), "{name} should be obfuscated");
    }
}

#[test]
fn readable_names() {
    for name in [
        "/my/blabla/directory/stuff/My Favorite Distro S03E04.iso",
        "/my/blabla/directory/stuff/Great Distro (2020).iso",
        "ubuntu.2004.iso",
        "/my/blabla/directory/stuff/GreatDistro2020.iso",
        "Catullus.avi",
        "Der.Mechaniker.HDRip.XviD-SG.avi",
        "Bonjour.1969.FRENCH.BRRiP.XviD.AC3-HuSh.avi",
        "Bonjour.1969.avi",
        "This That S01E11",
        "This_That_S01E11",
        "this_that_S01E11",
        "My.Download.2020",
        "this_that_there_here.avi",
        "Lorem Ipsum.avi",
        "Lorem Ipsum",
    ] {
        assert!(
            !is_probably_obfuscated(name),
            "{name} should not be obfuscated"
        );
    }
}

#[test]
fn obfuscation_edge_cases() {
    assert!(is_probably_obfuscated(""));
    assert!(is_probably_obfuscated(".mkv"));
    // unicode letters count as letters
    assert!(!is_probably_obfuscated("Écoute Ça.mkv"));
}

// ---- biggest file --------------------------------------------------------------------------------

#[test]
fn biggest_file_cases() {
    assert!(biggest_file(&[]).is_none());
    let one = [f("/d/small1.bin", SMALL)];
    assert_eq!(biggest_file(&one).map(|b| &b.0), Some(&one[0].0));
    // same size: no clear winner
    assert!(biggest_file(&[f("/d/a.bin", SMALL), f("/d/b.bin", SMALL)]).is_none());
    // exactly 3x is not enough, more is
    assert!(biggest_file(&[f("/d/a.bin", 3000), f("/d/b.bin", 1000)]).is_none());
    let files = [
        f("/d/a.bin", SMALL),
        f("/d/big.bin", BIG),
        f("/d/b.bin", SMALL),
    ];
    assert_eq!(
        biggest_file(&files).map(|b| b.0.as_path()),
        Some(Path::new("/d/big.bin"))
    );
    // second biggest of size zero: division by zero in sabnzbd, so no winner
    assert!(biggest_file(&[f("/d/a.bin", BIG), f("/d/b.bin", 0)]).is_none());
}

// ---- plan_deobfuscation (ported scenarios) ------------------------------------------------------

#[test]
fn single_big_obfuscated_file_gets_the_job_name() {
    let r = plan_deobfuscation(
        "My Important Download 2020",
        &[f("/d/111c1c9e2bdfb5114044bf25152b7eab.bin", BIG)],
    );
    assert_eq!(
        targets(&r),
        vec![(
            "/d/111c1c9e2bdfb5114044bf25152b7eab.bin".into(),
            "/d/My Important Download 2020.bin".into()
        )]
    );
}

#[test]
fn accompanying_files_follow_the_big_file() {
    let r = plan_deobfuscation(
        "My Important Download 2020",
        &[
            f("/d/myiso.iso", BIG),
            f("/d/myiso.srt", SMALL),
            f("/d/myiso-sample.iso", SMALL),
            f("/d/something.txt", SMALL),
        ],
    );
    let t = targets(&r);
    assert_eq!(t.len(), 3);
    assert!(t.contains(&(
        "/d/myiso.iso".into(),
        "/d/My Important Download 2020.iso".into()
    )));
    assert!(t.contains(&(
        "/d/myiso.srt".into(),
        "/d/My Important Download 2020.srt".into()
    )));
    assert!(t.contains(&(
        "/d/myiso-sample.iso".into(),
        "/d/My Important Download 2020-sample.iso".into()
    )));
}

#[test]
fn only_listed_files_are_considered_and_small_obfuscated_files_stay() {
    let r = plan_deobfuscation(
        "My Important Download 2020",
        &[
            f("/d/111c1c9e2bdfb5114044bf25152b7eaa.bin", BIG),
            f("/d/222c1c9e2bdfb5114044bf25152b7eaa.bin", SMALL),
        ],
    );
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].to, PathBuf::from("/d/My Important Download 2020.bin"));
}

#[test]
fn one_small_file_is_the_biggest() {
    let r = plan_deobfuscation("My Important Download 2020", &[f("/d/blabla.txt", SMALL)]);
    assert_eq!(r[0].to, PathBuf::from("/d/My Important Download 2020.txt"));
}

#[test]
fn files_in_subdirectories_are_renamed_in_place() {
    let p = "/d/testdir1/testdir2/111c1c9e2bdfb5114044bf25152b7eab.bin";
    let r = plan_deobfuscation("My Important Download 2020", &[f(p, BIG)]);
    assert_eq!(
        r[0].to,
        PathBuf::from("/d/testdir1/testdir2/My Important Download 2020.bin")
    );
}

#[test]
fn dvd_and_bluray_folders_disable_deobfuscation() {
    for dir in ["VIDEO_TS", "audio_ts", "BDMV", "video_ts"] {
        let p = format!("/d/{dir}/111c1c9e2bdfb5114044bf25152b7eab.bin");
        assert!(
            plan_deobfuscation("My DVD 2021", &[f(&p, BIG)]).is_empty(),
            "{dir}"
        );
    }
    // only whole folder names count
    let r = plan_deobfuscation(
        "X Y",
        &[f(
            "/d/my_video_ts_stuff/111c1c9e2bdfb5114044bf25152b7eab.bin",
            BIG,
        )],
    );
    assert_eq!(r.len(), 1);
}

#[test]
fn similar_sized_files_are_left_alone() {
    let files: Vec<_> = (1..=4)
        .map(|i| f(&format!("/d/file{i}.bin"), BIG))
        .collect();
    assert!(plan_deobfuscation("My Important Download 2020", &files).is_empty());
}

#[test]
fn readable_or_excluded_big_files_are_left_alone() {
    assert!(plan_deobfuscation("Job", &[f("/d/Great_File_1969.iso", BIG)]).is_empty());
    for ext in ["vob", "rar", "par2", "mts", "m2ts", "bdmv", "MPLS"] {
        let p = format!("/d/111c1c9e2bdfb5114044bf25152b7eaa.{ext}");
        assert!(plan_deobfuscation("Job", &[f(&p, BIG)]).is_empty(), "{ext}");
    }
}

#[test]
fn nasty_input() {
    assert!(plan_deobfuscation("Job", &[]).is_empty());
    // duplicates are collapsed
    let one = f("/d/111c1c9e2bdfb5114044bf25152b7eaa.bin", BIG);
    assert_eq!(plan_deobfuscation("Job", &[one.clone(), one]).len(), 1);
}

#[test]
fn extension_is_lowercased_and_names_are_sanitised() {
    let r = plan_deobfuscation("A/B", &[f("/d/111c1c9e2bdfb5114044bf25152b7eaa.MKV", BIG)]);
    assert_eq!(r[0].to, PathBuf::from("/d/A_B.mkv"));
}

#[test]
fn targets_avoid_other_listed_files() {
    let r = plan_deobfuscation(
        "Job",
        &[
            f("/d/111c1c9e2bdfb5114044bf25152b7eaa.bin", BIG),
            f("/d/Job.bin", SMALL),
        ],
    );
    assert_eq!(r[0].to, PathBuf::from("/d/Job.1.bin"));
}

#[test]
fn prefix_matching_is_textual_like_sabnzbd() {
    // "/d/myiso2.txt" shares the textual prefix "/d/myiso"
    let r = plan_deobfuscation("Job", &[f("/d/myiso.iso", BIG), f("/d/myiso2.txt", SMALL)]);
    assert!(targets(&r).contains(&("/d/myiso2.txt".into(), "/d/Job2.txt".into())));
}

// ---- subtitles -----------------------------------------------------------------------------------

#[test]
fn subtitles_are_renamed_after_the_big_file() {
    let files = [
        f("/d/bigfile.avi", BIG),
        f("/d/bigfile.srt", SMALL),
        f("/d/dut.srt", SMALL),
        f("/d/readme.txt", SMALL),
    ];
    let r = plan_subtitle_renames(&files);
    assert_eq!(
        targets(&r),
        vec![("/d/dut.srt".into(), "/d/bigfile.dut.srt".into())]
    );
    // second run with the result: nothing to do
    let again = [
        f("/d/bigfile.avi", BIG),
        f("/d/bigfile.srt", SMALL),
        f("/d/bigfile.dut.srt", SMALL),
        f("/d/readme.txt", SMALL),
    ];
    assert!(plan_subtitle_renames(&again).is_empty());
}

#[test]
fn subtitles_need_srt_and_a_clear_biggest_file() {
    assert!(plan_subtitle_renames(&[f("/d/a.avi", BIG), f("/d/b.txt", SMALL)]).is_empty());
    assert!(
        plan_subtitle_renames(&[f("/d/a.avi", BIG), f("/d/b.avi", BIG), f("/d/c.srt", SMALL)])
            .is_empty()
    );
    // case-sensitive like sabnzbd
    assert!(plan_subtitle_renames(&[f("/d/a.avi", BIG), f("/d/b.SRT", SMALL)]).is_empty());
}

// ---- extensions -----------------------------------------------------------------------------------

#[test]
fn popular_extensions() {
    for p in [
        "a.mkv",
        "a.MKV",
        "a.nzb",
        "a.par2",
        "a.r00",
        "a.part01.rar",
        "a.001",
        "a.s01",
        "a.7z",
        "a.srt",
    ] {
        assert!(has_popular_extension(Path::new(p), &[]), "{p}");
    }
    for p in ["a.xyz", "noext", "a.kjladsflkjads", ".hidden"] {
        assert!(!has_popular_extension(Path::new(p), &[]), "{p}");
    }
    assert!(has_popular_extension(
        Path::new("a.xyz"),
        &["xyz".to_owned()]
    ));
    assert!(has_popular_extension(
        Path::new("a.xyz"),
        &[".XYZ".to_owned()]
    ));
}

#[test]
fn extension_guessing() {
    assert_eq!(guess_extension(b"just some text\nmore text"), Some(".txt"));
    assert_eq!(
        guess_extension(
            b"<?xml version=\"1.0\"?>\n<!DOCTYPE nzb PUBLIC \"-//newzBin//DTD NZB 1.1//EN\" \"x\">"
        ),
        Some(".nzb")
    );
    assert_eq!(
        guess_extension(b"<nzb xmlns=\"http://www.newzbin.com/DTD/2003/nzb\">"),
        Some(".nzb")
    );
    assert_eq!(
        guess_extension(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"),
        Some(".png")
    );
    assert_eq!(guess_extension(b"\xff\xd8\xff\xe0\0\x10JFIF"), Some(".jpg"));
    assert_eq!(
        guess_extension(b"Rar!\x1a\x07\x01\x00\xff\xfe"),
        Some(".rar")
    );
    assert_eq!(guess_extension(b"\x1a\x45\xdf\xa3\x93\x42"), Some(".mkv"));
    assert_eq!(guess_extension(b"\0\0\0\x18ftypmp42\xff"), Some(".mp4"));
    assert_eq!(guess_extension(b"\xde\xad\xbe\xef\xff\xfe"), None);
    assert_eq!(guess_extension(b""), Some(".txt"));
    // a multi-byte character cut at the end of the buffer is still text
    let mut text = "é".repeat(10).into_bytes();
    text.pop();
    assert_eq!(guess_extension(&text), Some(".txt"));
}

#[test]
fn extension_fix_plan() {
    let files = vec![
        PathBuf::from("/d/aaa.xyz"),
        PathBuf::from("/d/bbb.mkv"),
        PathBuf::from("/d/ccc"),
    ];
    let r = plan_extension_fixes(&files, &[], |p| {
        Some(if p.ends_with("aaa.xyz") {
            b"\x89PNG\r\n\x1a\n".to_vec()
        } else {
            b"hello".to_vec()
        })
    });
    assert_eq!(
        targets(&r),
        vec![
            ("/d/aaa.xyz".into(), "/d/aaa.xyz.png".into()),
            ("/d/ccc".into(), "/d/ccc.txt".into())
        ]
    );
    // unreadable and unknown files are skipped
    let r = plan_extension_fixes(&files[..1], &[], |_| None);
    assert!(r.is_empty());
}

// ---- on disk -----------------------------------------------------------------------------------

fn create(dir: &Path, name: &str, size: u64) -> PathBuf {
    let p = dir.join(name);
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    let file = fs::File::create(&p).expect("create");
    file.set_len(size).expect("set_len");
    p
}

#[test]
fn deobfuscate_on_disk() {
    let tmp = TempDir::new().expect("tmp");
    let iso = create(tmp.path(), "myiso.iso", BIG);
    let srt = create(tmp.path(), "myiso.srt", SMALL);
    let sample = create(tmp.path(), "myiso-sample.iso", SMALL);
    let txt = create(tmp.path(), "something.txt", SMALL);
    let files: Vec<_> = [&iso, &srt, &sample, &txt]
        .iter()
        .map(|p| ((*p).clone(), fs::metadata(p).expect("meta").len()))
        .collect();
    let plan = plan_deobfuscation("My Important Download 2020", &files);
    let done = apply_renames(&plan).expect("apply");
    assert_eq!(done.len(), 3);
    assert!(!iso.exists() && !srt.exists() && !sample.exists());
    assert!(txt.exists());
    for n in [
        "My Important Download 2020.iso",
        "My Important Download 2020.srt",
        "My Important Download 2020-sample.iso",
    ] {
        assert!(tmp.path().join(n).is_file(), "{n}");
    }
}

#[test]
fn apply_renames_avoids_existing_files_on_disk() {
    let tmp = TempDir::new().expect("tmp");
    let src = create(tmp.path(), "111c1c9e2bdfb5114044bf25152b7eaa.bin", BIG);
    let taken = create(tmp.path(), "Job.bin", 1);
    let plan = plan_deobfuscation("Job", &[(src.clone(), BIG)]);
    let done = apply_renames(&plan).expect("apply");
    assert_eq!(done, vec![tmp.path().join("Job.1.bin")]);
    assert!(taken.is_file());
    assert!(!src.exists());
}

#[test]
fn par2_free_end_to_end_with_extension_fix() {
    let tmp = TempDir::new().expect("tmp");
    let obf = create(tmp.path(), "kjladsflkjadf.adsflkjads", 0);
    fs::write(
        &obf,
        [b"\x89PNG\r\n\x1a\n".as_slice(), &vec![0u8; 5000]].concat(),
    )
    .expect("write");
    let fixes = plan_extension_fixes(std::slice::from_ref(&obf), &[], |p| read_head(p, 512));
    let fixed = apply_renames(&fixes).expect("apply");
    assert_eq!(fixed, vec![tmp.path().join("kjladsflkjadf.adsflkjads.png")]);
}

#[test]
fn rename_of_missing_file_is_an_error() {
    let tmp = TempDir::new().expect("tmp");
    let r = Rename {
        from: tmp.path().join("nope"),
        to: tmp.path().join("x"),
    };
    assert!(matches!(apply_renames(&[r]), Err(Error::Move { .. })));
}
