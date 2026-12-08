//! zip and 7z extraction, overwrite policies, cancellation, obfuscated-name detection.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::blob;
use fenzbd_archive::fixtures::{rar, sevenz, zip};
use fenzbd_archive::{
    ArchiveKind, ArchiveSet, ExtractError, ExtractOptions, OverwritePolicy, Progress,
    ProgressCallback, detect_dir, extract,
};

fn sample() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("readme.txt", b"hello archive".to_vec()),
        ("sub/dir/data.bin", blob(100_000, 1)),
        ("sub/other.bin", blob(5_000, 2)),
    ]
}

fn refs<'a>(s: &'a [(&'static str, Vec<u8>)]) -> Vec<(&'static str, &'a [u8])> {
    s.iter().map(|(n, d)| (*n, d.as_slice())).collect()
}

fn assert_extracted(dest: &Path, s: &[(&'static str, Vec<u8>)]) {
    for (name, data) in s {
        assert_eq!(&fs::read(dest.join(name)).unwrap(), data, "{name}");
    }
}

fn opts_pw(pws: &[&str]) -> ExtractOptions {
    ExtractOptions {
        passwords: pws.iter().map(|s| (*s).to_owned()).collect(),
        ..ExtractOptions::default()
    }
}

fn leftover_staging(dest: &Path) -> bool {
    fs::read_dir(dest).unwrap().any(|e| {
        e.unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".fenzbd-")
    })
}

// ------------------------------------------------------------------------------- zip

#[test]
fn zip_extracts_with_structure() {
    let t = tempfile::tempdir().unwrap();
    let s = sample();
    let zp = t.path().join("a.zip");
    zip::write(&zp, &refs(&s), None).unwrap();
    let set = ArchiveSet::single(ArchiveKind::Zip, &zp);
    let dest = t.path().join("out");
    let rep = extract(&set, &dest, &ExtractOptions::default()).unwrap();
    assert_extracted(&dest, &s);
    assert_eq!(rep.files.len(), 3);
    assert!(
        rep.files
            .iter()
            .all(|f| f.starts_with(&dest) && f.is_file())
    );
    assert_eq!(rep.password_used, None);
    assert_eq!(rep.volumes_used, [zp]);
    assert!(!leftover_staging(&dest));
}

#[test]
fn zip_aes_password_selection() {
    let t = tempfile::tempdir().unwrap();
    let s = sample();
    let zp = t.path().join("p.zip");
    zip::write(&zp, &refs(&s), Some("secret")).unwrap();
    let set = ArchiveSet::single(ArchiveKind::Zip, &zp);

    let dest = t.path().join("ok");
    let rep = extract(&set, &dest, &opts_pw(&["nope", "secret", "other"])).unwrap();
    assert_eq!(rep.password_used.as_deref(), Some("secret"));
    assert_extracted(&dest, &s);

    let dest = t.path().join("bad");
    let err = extract(&set, &dest, &opts_pw(&["nope", "wrong"])).unwrap_err();
    assert!(matches!(err, ExtractError::WrongPassword), "{err:?}");
    assert!(
        fs::read_dir(&dest).unwrap().next().is_none(),
        "failed attempts leave nothing behind"
    );

    let err = extract(&set, &t.path().join("none"), &ExtractOptions::default()).unwrap_err();
    assert!(matches!(err, ExtractError::WrongPassword), "{err:?}");
}

#[test]
fn zip_password_on_plain_archive_reports_none_used() {
    let t = tempfile::tempdir().unwrap();
    let zp = t.path().join("a.zip");
    zip::write(&zp, &[("a", b"x")], None).unwrap();
    let rep = extract(
        &ArchiveSet::single(ArchiveKind::Zip, &zp),
        &t.path().join("o"),
        &opts_pw(&["unused"]),
    )
    .unwrap();
    assert_eq!(rep.password_used, None);
}

#[test]
fn zip_slip_is_rejected() {
    for evil in [
        "../evil.txt",
        "a/../../evil.txt",
        "..\\evil.txt",
        "C:\\evil.txt",
    ] {
        let t = tempfile::tempdir().unwrap();
        let dest = t.path().join("out/inner");
        let zp = t.path().join("evil.zip");
        zip::write(&zp, &[("fine.txt", b"ok"), (evil, b"pwned")], None).unwrap();
        let err = extract(
            &ArchiveSet::single(ArchiveKind::Zip, &zp),
            &dest,
            &ExtractOptions::default(),
        )
        .unwrap_err();
        assert!(
            matches!(err, ExtractError::PathTraversal { .. }),
            "{evil}: {err:?}"
        );
        assert!(!t.path().join("out/evil.txt").exists(), "{evil}");
        assert!(!t.path().join("evil.txt").exists(), "{evil}");
        assert!(
            !dest.join("fine.txt").exists(),
            "{evil}: nothing is committed after a rejected entry"
        );
    }
}

#[test]
fn zip_corrupt_data_is_a_crc_error() {
    let t = tempfile::tempdir().unwrap();
    let zp = t.path().join("c.zip");
    zip::write(&zp, &[("big.bin", &blob(20_000, 9))], None).unwrap();
    let mut bytes = fs::read(&zp).unwrap();
    bytes[2_000] ^= 0xff;
    fs::write(&zp, bytes).unwrap();
    let err = extract(
        &ArchiveSet::single(ArchiveKind::Zip, &zp),
        &t.path().join("o"),
        &ExtractOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(err, ExtractError::CrcError { .. }), "{err:?}");
}

#[test]
fn garbage_zip_is_corrupt() {
    let t = tempfile::tempdir().unwrap();
    let zp = t.path().join("g.zip");
    fs::write(&zp, b"this is not a zip file at all").unwrap();
    let err = extract(
        &ArchiveSet::single(ArchiveKind::Zip, &zp),
        &t.path().join("o"),
        &ExtractOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(err, ExtractError::Corrupt(_)), "{err:?}");
}

#[test]
fn split_zip_is_detected_but_unsupported() {
    let t = tempfile::tempdir().unwrap();
    for n in ["s.z01", "s.zip"] {
        fs::write(t.path().join(n), b"PK\x03\x04").unwrap();
    }
    let det = detect_dir(t.path()).unwrap();
    assert_eq!(det.sets.len(), 1);
    assert_eq!(det.sets[0].volumes.len(), 2);
    let err = extract(
        &det.sets[0],
        &t.path().join("o"),
        &ExtractOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(err, ExtractError::Unsupported(_)), "{err:?}");
}

// -------------------------------------------------------------------------------- 7z

#[test]
fn sevenz_extracts() {
    let t = tempfile::tempdir().unwrap();
    let s = sample();
    let p = t.path().join("a.7z");
    sevenz::write(&p, &refs(&s), None, false).unwrap();
    let dest = t.path().join("out");
    let rep = extract(
        &ArchiveSet::single(ArchiveKind::SevenZip, &p),
        &dest,
        &ExtractOptions::default(),
    )
    .unwrap();
    assert_extracted(&dest, &s);
    assert_eq!(rep.files.len(), 3);
    assert_eq!(rep.password_used, None);
}

#[test]
fn sevenz_password_content_and_header_encryption() {
    for encrypt_headers in [false, true] {
        let t = tempfile::tempdir().unwrap();
        let s = sample();
        let p = t.path().join("p.7z");
        sevenz::write(&p, &refs(&s), Some("hunter2"), encrypt_headers).unwrap();
        let set = ArchiveSet::single(ArchiveKind::SevenZip, &p);

        let dest = t.path().join("ok");
        let rep = extract(&set, &dest, &opts_pw(&["bad", "hunter2"])).unwrap();
        assert_eq!(rep.password_used.as_deref(), Some("hunter2"));
        assert_extracted(&dest, &s);

        for pws in [&["bad", "worse"][..], &[][..]] {
            let dest = t.path().join("fail");
            let err = extract(&set, &dest, &opts_pw(pws)).unwrap_err();
            assert!(
                matches!(err, ExtractError::WrongPassword),
                "headers={encrypt_headers} pws={pws:?}: {err:?}"
            );
            assert!(fs::read_dir(&dest).unwrap().next().is_none());
        }
    }
}

#[test]
fn sevenz_multi_volume() {
    let t = tempfile::tempdir().unwrap();
    let s = sample();
    let p = t.path().join("m.7z");
    sevenz::write(&p, &refs(&s), None, false).unwrap();
    let vols = sevenz::split(&p, 30_000).unwrap();
    assert!(vols.len() >= 3);

    let det = detect_dir(t.path()).unwrap();
    assert_eq!(det.sets.len(), 1);
    let set = &det.sets[0];
    assert_eq!(set.kind, ArchiveKind::SevenZip);
    assert_eq!(set.volumes, vols);
    let dest = t.path().join("out");
    let rep = extract(set, &dest, &ExtractOptions::default()).unwrap();
    assert_extracted(&dest, &s);
    assert_eq!(rep.volumes_used, vols);
}

#[test]
fn sevenz_missing_volume_is_reported() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("m.7z");
    sevenz::write(&p, &[("big", &blob(120_000, 4))], None, false).unwrap();
    let vols = sevenz::split(&p, 30_000).unwrap();
    fs::remove_file(&vols[1]).unwrap();
    let det = detect_dir(t.path()).unwrap();
    assert_eq!(det.sets[0].missing, ["m.7z.002"]);
    let err = extract(
        &det.sets[0],
        &t.path().join("o"),
        &ExtractOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(&err, ExtractError::MissingVolume { name } if name == "m.7z.002"),
        "{err:?}"
    );
}

#[test]
fn sevenz_truncated_last_volume_is_an_error_not_a_hang() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("m.7z");
    sevenz::write(&p, &[("big", &blob(120_000, 4))], None, false).unwrap();
    let vols = sevenz::split(&p, 30_000).unwrap();
    fs::remove_file(vols.last().unwrap()).unwrap();
    let det = detect_dir(t.path()).unwrap();
    let err = extract(
        &det.sets[0],
        &t.path().join("o"),
        &ExtractOptions::default(),
    )
    .unwrap_err();
    assert!(
        !matches!(err, ExtractError::Cancelled),
        "unexpected: {err:?}"
    );
}

#[test]
fn sevenz_zip_slip_is_rejected() {
    let t = tempfile::tempdir().unwrap();
    let dest = t.path().join("out/inner");
    let p = t.path().join("evil.7z");
    sevenz::write(
        &p,
        &[("ok.txt", b"ok"), ("../evil.txt", b"pwned")],
        None,
        false,
    )
    .unwrap();
    let err = extract(
        &ArchiveSet::single(ArchiveKind::SevenZip, &p),
        &dest,
        &ExtractOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(err, ExtractError::PathTraversal { .. }), "{err:?}");
    assert!(!t.path().join("out/evil.txt").exists());
    assert!(!dest.join("ok.txt").exists());
}

#[test]
fn sevenz_corrupt_data() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("c.7z");
    sevenz::write(&p, &[("big", &blob(50_000, 5))], None, false).unwrap();
    let mut bytes = fs::read(&p).unwrap();
    bytes[3_000] ^= 0xff;
    fs::write(&p, bytes).unwrap();
    let err = extract(
        &ArchiveSet::single(ArchiveKind::SevenZip, &p),
        &t.path().join("o"),
        &ExtractOptions::default(),
    )
    .unwrap_err();
    assert!(
        matches!(
            err,
            ExtractError::CrcError { .. } | ExtractError::Corrupt(_)
        ),
        "{err:?}"
    );
}

// --------------------------------------------------------------------- options/behaviour

#[test]
fn overwrite_policies_and_flatten() {
    let t = tempfile::tempdir().unwrap();
    let zp = t.path().join("a.zip");
    zip::write(&zp, &[("f.txt", b"new"), ("d/g.txt", b"new")], None).unwrap();
    let set = ArchiveSet::single(ArchiveKind::Zip, &zp);
    let dest = t.path().join("out");
    fs::create_dir_all(dest.join("d")).unwrap();
    fs::write(dest.join("f.txt"), "old").unwrap();
    fs::write(dest.join("d/g.txt"), "old").unwrap();

    let mut o = ExtractOptions {
        overwrite: OverwritePolicy::Skip,
        ..ExtractOptions::default()
    };
    let rep = extract(&set, &dest, &o).unwrap();
    assert!(rep.files.is_empty());
    assert_eq!(fs::read_to_string(dest.join("f.txt")).unwrap(), "old");

    o.overwrite = OverwritePolicy::Rename;
    let rep = extract(&set, &dest, &o).unwrap();
    assert_eq!(rep.files.len(), 2);
    assert_eq!(fs::read_to_string(dest.join("f(1).txt")).unwrap(), "new");
    assert_eq!(fs::read_to_string(dest.join("d/g(1).txt")).unwrap(), "new");
    assert_eq!(fs::read_to_string(dest.join("f.txt")).unwrap(), "old");

    o.overwrite = OverwritePolicy::Overwrite;
    o.keep_paths = false;
    let rep = extract(&set, &dest, &o).unwrap();
    assert_eq!(rep.files, [dest.join("g.txt"), dest.join("f.txt")]);
    assert_eq!(fs::read_to_string(dest.join("f.txt")).unwrap(), "new");
    assert_eq!(fs::read_to_string(dest.join("g.txt")).unwrap(), "new");
}

#[test]
fn cancel_before_start_and_progress_events() {
    let t = tempfile::tempdir().unwrap();
    let s = sample();
    let zp = t.path().join("a.zip");
    zip::write(&zp, &refs(&s), None).unwrap();
    let set = ArchiveSet::single(ArchiveKind::Zip, &zp);

    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&events);
    let cancel = Arc::new(AtomicBool::new(false));
    let opts = ExtractOptions {
        cancel: Some(Arc::clone(&cancel)),
        progress: Some(ProgressCallback::new(move |p: &Progress| {
            sink.lock().unwrap().push(p.clone());
        })),
        ..ExtractOptions::default()
    };
    extract(&set, &t.path().join("ok"), &opts).unwrap();
    assert_eq!(events.lock().unwrap().len(), 3);

    cancel.store(true, Ordering::Relaxed);
    let dest = t.path().join("cancelled");
    let err = extract(&set, &dest, &opts).unwrap_err();
    assert!(matches!(err, ExtractError::Cancelled));
    assert!(!dest.exists() || fs::read_dir(&dest).unwrap().next().is_none());
}

#[test]
fn cancel_during_sevenz_extraction() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("a.7z");
    sevenz::write(
        &p,
        &[("a", &blob(1000, 1)), ("b", &blob(1000, 2))],
        None,
        false,
    )
    .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    // Raise the flag as soon as the first file is reported.
    let opts = ExtractOptions {
        cancel: Some(cancel),
        progress: Some(ProgressCallback::new(move |_| {
            flag.store(true, Ordering::Relaxed);
        })),
        ..ExtractOptions::default()
    };
    let dest = t.path().join("o");
    let err = extract(&ArchiveSet::single(ArchiveKind::SevenZip, &p), &dest, &opts).unwrap_err();
    assert!(matches!(err, ExtractError::Cancelled), "{err:?}");
    assert!(fs::read_dir(&dest).unwrap().next().is_none());
}

#[test]
fn set_with_missing_volume_fails_fast() {
    let set = ArchiveSet {
        name: "x".into(),
        kind: ArchiveKind::Rar,
        volumes: vec!["/nonexistent/x.part1.rar".into()],
        missing: vec!["x.part2.rar".into()],
    };
    let t = tempfile::tempdir().unwrap();
    let err = extract(&set, t.path(), &ExtractOptions::default()).unwrap_err();
    assert!(matches!(err, ExtractError::MissingVolume { name } if name == "x.part2.rar"));
}

// ------------------------------------------------------------ detection on obfuscated names

#[test]
fn obfuscated_names_are_found_by_magic() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    rar::write_stored(d, "tmp", &[("a", b"x")], &rar::StoredOptions::default()).unwrap();
    fs::rename(d.join("tmp.rar"), d.join("qZ8x1kP0mW")).unwrap();
    sevenz::write(&d.join("tmp.7z"), &[("a", b"x")], None, false).unwrap();
    fs::rename(d.join("tmp.7z"), d.join("a8f3.bin")).unwrap();
    zip::write(&d.join("tmp.zip"), &[("a", b"x")], None).unwrap();
    fs::rename(d.join("tmp.zip"), d.join("noextension")).unwrap();
    // A zip with a real extension that is not .zip (e.g. a jar) is left alone.
    zip::write(&d.join("tmp2.zip"), &[("a", b"x")], None).unwrap();
    fs::rename(d.join("tmp2.zip"), d.join("lib.jar")).unwrap();
    fs::write(d.join("readme.nfo"), "text").unwrap();

    let det = detect_dir(d).unwrap();
    let mut found: Vec<(String, ArchiveKind)> = det
        .sets
        .iter()
        .map(|s| {
            (
                s.volumes[0]
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                s.kind,
            )
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        found,
        [
            ("a8f3.bin".to_owned(), ArchiveKind::SevenZip),
            ("noextension".to_owned(), ArchiveKind::Zip),
            ("qZ8x1kP0mW".to_owned(), ArchiveKind::Rar),
        ]
    );
    assert_eq!(det.others.len(), 2);
}

#[test]
fn obfuscated_rar_volumes_are_not_guessed_into_sets() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let s = blob(10_000, 3);
    let vols = rar::write_stored(
        d,
        "tmp",
        &[("big", &s)],
        &rar::StoredOptions {
            volume_size: Some(4000),
        },
    )
    .unwrap();
    for (i, v) in vols.iter().enumerate() {
        fs::rename(v, d.join(format!("obf{i}xq"))).unwrap();
    }
    let det = detect_dir(d).unwrap();
    assert!(det.sets.is_empty());
    // The first volume is flagged so the caller can rename the set and retry.
    assert_eq!(det.orphan_rar_volumes, [d.join("obf0xq")]);
    assert_eq!(det.others.len(), vols.len() - 1);
}

#[test]
fn rar_set_names_from_fixture_writer_round_trip_through_detect() {
    let t = tempfile::tempdir().unwrap();
    let vols = rar::write_stored(
        t.path(),
        "movie",
        &[("a", &blob(9000, 1))],
        &rar::StoredOptions {
            volume_size: Some(3000),
        },
    )
    .unwrap();
    let det = detect_dir(t.path()).unwrap();
    assert_eq!(det.sets.len(), 1);
    assert_eq!(det.sets[0].name, "movie");
    assert_eq!(det.sets[0].volumes, vols);
    assert!(det.sets[0].is_complete());
}

#[test]
fn duplicate_volume_numbers_go_to_others() {
    let t = tempfile::tempdir().unwrap();
    for n in ["a.part1.rar", "a.part01.rar", "a.part2.rar"] {
        fs::write(t.path().join(n), b"x").unwrap();
    }
    let det = detect_dir(t.path()).unwrap();
    assert_eq!(det.sets.len(), 1);
    assert_eq!(det.sets[0].volumes.len(), 2);
    assert_eq!(det.others.len(), 1);
}

#[test]
fn zip_backslash_names_are_directories_and_separators() {
    let t = tempfile::tempdir().unwrap();
    let zp = t.path().join("w.zip");
    zip::write(
        &zp,
        &[("win\\dir\\", b""), ("win\\dir\\f.txt", b"hi")],
        None,
    )
    .unwrap();
    let dest = t.path().join("o");
    extract(
        &ArchiveSet::single(ArchiveKind::Zip, &zp),
        &dest,
        &ExtractOptions::default(),
    )
    .unwrap();
    assert_eq!(fs::read(dest.join("win/dir/f.txt")).unwrap(), b"hi");
}

#[cfg(unix)]
#[test]
fn zip_keeps_unix_mode_bits() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let zp = t.path().join("m.zip");
    zip::write(&zp, &[("run.sh", b"#!/bin/sh"), ("plain.txt", b"x")], None).unwrap();
    let dest = t.path().join("o");
    extract(
        &ArchiveSet::single(ArchiveKind::Zip, &zp),
        &dest,
        &ExtractOptions::default(),
    )
    .unwrap();
    let mode = |n: &str| fs::metadata(dest.join(n)).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode("run.sh"), 0o755);
    assert_eq!(mode("plain.txt"), 0o644);
}

#[test]
fn overwrite_never_replaces_a_directory() {
    let t = tempfile::tempdir().unwrap();
    let zp = t.path().join("a.zip");
    zip::write(&zp, &[("ok.txt", b"x"), ("clash", b"file")], None).unwrap();
    let dest = t.path().join("o");
    fs::create_dir_all(dest.join("clash")).unwrap();
    fs::write(dest.join("clash/keep"), "k").unwrap();
    let err = extract(
        &ArchiveSet::single(ArchiveKind::Zip, &zp),
        &dest,
        &ExtractOptions::default(),
    )
    .unwrap_err();
    assert!(matches!(err, ExtractError::Io(_)), "{err:?}");
    assert!(dest.join("clash/keep").exists());
    assert!(!dest.join("ok.txt").exists());
}

/// Wrong passwords that slip past the cheap password checks (zip verifier bytes, a 7z LZMA2
/// stream that happens to start with an end marker) must still be reported as
/// `WrongPassword`, never as a successful (empty or garbage) extraction. Brute-forces
/// candidate strings so the property is checked against the real failure mode.
#[test]
fn wrong_passwords_never_extract_successfully() {
    let payload = blob(2000, 9);
    for kind in ["zip", "7z"] {
        let t = tempfile::tempdir().unwrap();
        let p = t.path().join(format!("p.{kind}"));
        let files: [(&str, &[u8]); 1] = [("f.bin", &payload)];
        let set = if kind == "zip" {
            zip::write(&p, &files, Some("right")).unwrap();
            ArchiveSet::single(ArchiveKind::Zip, &p)
        } else {
            sevenz::write(&p, &files, Some("right"), false).unwrap();
            ArchiveSet::single(ArchiveKind::SevenZip, &p)
        };
        for i in 0..1000 {
            let wrong = format!("wrong-{i}");
            let dest = t.path().join(format!("d{i}"));
            fs::create_dir(&dest).unwrap();
            let res = extract(&set, &dest, &opts_pw(&[&wrong]));
            assert!(
                matches!(res, Err(ExtractError::WrongPassword)),
                "{kind}: candidate {wrong:?} -> {res:?}"
            );
            // The correct password is still found after a bad candidate.
            if i % 500 == 0 {
                let ok = t.path().join(format!("ok{i}"));
                let rep = extract(&set, &ok, &opts_pw(&[&wrong, "right"])).unwrap();
                assert_eq!(rep.password_used.as_deref(), Some("right"));
            }
        }
    }
}
