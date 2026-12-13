//! RAR extraction through the built-in UnRAR library, against archives from the fixture
//! writer (stored RAR5, optionally multi-volume or AES-encrypted).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::blob;
use fenzbd_archive::fixtures::rar::{self, StoredOptions};
use fenzbd_archive::{
    ArchiveKind, ArchiveSet, ExtractError, ExtractOptions, Progress, ProgressCallback, detect_dir,
    extract,
};

fn files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("readme.txt", b"hello rar".to_vec()),
        ("sub/data.bin", blob(40_000, 11)),
        ("sub/deeper/more.bin", blob(9_000, 12)),
    ]
}

fn write_set(dir: &Path, name: &str, volume_size: Option<u64>) -> Vec<PathBuf> {
    let f = files();
    let refs: Vec<(&str, &[u8])> = f.iter().map(|(n, d)| (*n, d.as_slice())).collect();
    rar::write_stored(dir, name, &refs, &StoredOptions { volume_size }).unwrap()
}

fn assert_extracted(dest: &Path) {
    for (name, data) in files() {
        assert_eq!(fs::read(dest.join(name)).unwrap(), data, "{name}");
    }
}

fn opts() -> ExtractOptions {
    ExtractOptions::default()
}

fn with_passwords(pw: &[&str]) -> ExtractOptions {
    ExtractOptions {
        passwords: pw.iter().map(|p| (*p).to_owned()).collect(),
        ..ExtractOptions::default()
    }
}

#[test]
fn single_volume() {
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "single", None);
    let det = detect_dir(t.path()).unwrap();
    assert_eq!(det.sets.len(), 1);
    let dest = t.path().join("out");
    let rep = extract(&det.sets[0], &dest, &opts()).unwrap();
    assert_extracted(&dest);
    assert_eq!(rep.files.len(), 3);
    assert_eq!(rep.password_used, None);
    assert_eq!(rep.volumes_used, vols);
}

#[test]
fn multi_volume() {
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "multi", Some(12_000));
    assert!(vols.len() >= 4, "{}", vols.len());
    let det = detect_dir(t.path()).unwrap();
    assert_eq!(det.sets[0].volumes, vols);
    assert!(det.sets[0].is_complete());

    let progress = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&progress);
    let mut opts = opts();
    opts.progress = Some(ProgressCallback::new(move |p: &Progress| {
        sink.lock().unwrap().push(p.clone());
    }));
    let dest = t.path().join("out");
    let rep = extract(&det.sets[0], &dest, &opts).unwrap();
    assert_extracted(&dest);
    assert_eq!(rep.volumes_used, vols);
    let volumes_seen = progress
        .lock()
        .unwrap()
        .iter()
        .filter(|p| matches!(p, Progress::Volume { .. }))
        .count();
    assert_eq!(volumes_seen, vols.len());
}

#[test]
fn flatten_and_overwrite() {
    let t = tempfile::tempdir().unwrap();
    write_set(t.path(), "flat", None);
    let det = detect_dir(t.path()).unwrap();
    let dest = t.path().join("out");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("readme.txt"), "old").unwrap();
    let mut opts = opts();
    opts.keep_paths = false;
    extract(&det.sets[0], &dest, &opts).unwrap();
    assert_eq!(fs::read(dest.join("readme.txt")).unwrap(), b"hello rar");
    assert_eq!(fs::read(dest.join("more.bin")).unwrap(), blob(9_000, 12));
    assert!(!dest.join("sub").exists());
}

#[test]
fn missing_middle_volume_reported_by_detection() {
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "gap", Some(12_000));
    fs::remove_file(&vols[1]).unwrap();
    let det = detect_dir(t.path()).unwrap();
    let err = extract(&det.sets[0], &t.path().join("o"), &opts()).unwrap_err();
    assert!(
        matches!(&err, ExtractError::MissingVolume { name } if name == "gap.part02.rar"),
        "{err:?}"
    );
}

#[test]
fn missing_volume_reported_by_the_archive() {
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "tail", Some(12_000));
    // Names alone cannot reveal a missing last volume; the archive must.
    fs::remove_file(vols.last().unwrap()).unwrap();
    let det = detect_dir(t.path()).unwrap();
    assert!(det.sets[0].is_complete());
    let err = extract(&det.sets[0], &t.path().join("o"), &opts()).unwrap_err();
    let last = vols.last().unwrap().file_name().unwrap().to_string_lossy();
    assert!(
        matches!(&err, ExtractError::MissingVolume { name } if *name == last),
        "{err:?}"
    );

    // And a hole in the middle that the caller did not notice.
    let vols = write_set(t.path(), "hole", Some(12_000));
    fs::remove_file(&vols[1]).unwrap();
    let set = ArchiveSet {
        name: "hole".into(),
        kind: ArchiveKind::Rar,
        volumes: vec![vols[0].clone(), vols[2].clone()],
        missing: Vec::new(),
    };
    let err = extract(&set, &t.path().join("o2"), &opts()).unwrap_err();
    assert!(matches!(err, ExtractError::MissingVolume { .. }), "{err:?}");
}

#[test]
fn corrupted_data_is_a_crc_error() {
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "bad", None);
    let mut bytes = fs::read(&vols[0]).unwrap();
    // Flip a byte inside the stored contents of data.bin.
    let marker = &blob(40_000, 11)[100..116];
    let at = bytes
        .windows(marker.len())
        .position(|w| w == marker)
        .expect("stored data is verbatim");
    bytes[at + 4] ^= 0xff;
    fs::write(&vols[0], bytes).unwrap();
    let det = detect_dir(t.path()).unwrap();
    let dest = t.path().join("out");
    let err = extract(&det.sets[0], &dest, &opts()).unwrap_err();
    assert!(matches!(err, ExtractError::CrcError { .. }), "{err:?}");
    assert!(
        fs::read_dir(&dest).unwrap().next().is_none(),
        "failed extraction leaves nothing behind"
    );
}

#[test]
fn garbage_is_an_error() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("junk.rar");
    fs::write(&p, b"not really a rar file, just text").unwrap();
    let err = extract(
        &ArchiveSet::single(ArchiveKind::Rar, &p),
        &t.path().join("o"),
        &opts(),
    )
    .unwrap_err();
    assert!(
        matches!(err, ExtractError::Corrupt(_) | ExtractError::Tool { .. }),
        "{err:?}"
    );
}

// --------------------------------------------------------------------------- passwords

fn write_locked(dir: &Path) -> PathBuf {
    let f = files();
    let refs: Vec<(&str, &[u8])> = f.iter().map(|(n, d)| (*n, d.as_slice())).collect();
    rar::write_encrypted(dir, "locked", &refs, "s3cret").unwrap()
}

#[test]
fn encrypted_with_the_right_password() {
    let t = tempfile::tempdir().unwrap();
    let p = write_locked(t.path());
    let dest = t.path().join("out");
    let rep = extract(
        &ArchiveSet::single(ArchiveKind::Rar, &p),
        &dest,
        &with_passwords(&["nope", "s3cret"]),
    )
    .unwrap();
    assert_extracted(&dest);
    assert_eq!(rep.password_used.as_deref(), Some("s3cret"));
}

#[test]
fn encrypted_with_wrong_or_no_password() {
    let t = tempfile::tempdir().unwrap();
    let p = write_locked(t.path());
    let set = ArchiveSet::single(ArchiveKind::Rar, &p);
    for o in [opts(), with_passwords(&["nope", "also nope"])] {
        let dest = t.path().join("out");
        let err = extract(&set, &dest, &o).unwrap_err();
        assert!(matches!(err, ExtractError::WrongPassword), "{err:?}");
        assert!(fs::read_dir(&dest).unwrap().next().is_none());
    }
}

#[test]
fn non_ascii_password() {
    let t = tempfile::tempdir().unwrap();
    let p = rar::write_encrypted(t.path(), "u", &[("a.txt", b"hi")], "pässwörd✓").unwrap();
    let dest = t.path().join("out");
    let rep = extract(
        &ArchiveSet::single(ArchiveKind::Rar, &p),
        &dest,
        &with_passwords(&["pässwörd✓"]),
    )
    .unwrap();
    assert_eq!(fs::read(dest.join("a.txt")).unwrap(), b"hi");
    assert!(rep.password_used.is_some());
}

// ------------------------------------------------------------------------------- names

#[test]
fn non_ascii_names_in_archive_and_on_disk() {
    let t = tempfile::tempdir().unwrap();
    let dir = t.path().join("Überordner 日本");
    fs::create_dir_all(&dir).unwrap();
    let data = blob(5_000, 9);
    let vols = rar::write_stored(
        &dir,
        "Fïlm.2020",
        &[("Fïlm 日本/ça.bin", &data), ("plain.txt", b"x")],
        &StoredOptions {
            volume_size: Some(2_000),
        },
    )
    .unwrap();
    assert!(vols.len() > 1);
    let det = detect_dir(&dir).unwrap();
    let dest = t.path().join("out ✓");
    let rep = extract(&det.sets[0], &dest, &opts()).unwrap();
    assert_eq!(fs::read(dest.join("Fïlm 日本/ça.bin")).unwrap(), data);
    assert_eq!(rep.volumes_used, vols);
}

#[test]
fn traversal_names_never_leave_the_destination() {
    let t = tempfile::tempdir().unwrap();
    let p = rar::write_stored(
        t.path(),
        "evil",
        &[("../../escape.txt", b"x")],
        &StoredOptions::default(),
    )
    .unwrap();
    let dest = t.path().join("a").join("b");
    let err = extract(&ArchiveSet::single(ArchiveKind::Rar, &p[0]), &dest, &opts()).unwrap_err();
    assert!(matches!(err, ExtractError::PathTraversal { .. }), "{err:?}");
    assert!(!t.path().join("escape.txt").exists());
    assert!(!t.path().join("a").join("escape.txt").exists());
}

// -------------------------------------------------------------------------- cancelling

#[test]
fn cancel_during_extraction() {
    let t = tempfile::tempdir().unwrap();
    let big = blob(8 << 20, 3);
    let p = rar::write_stored(
        t.path(),
        "big",
        &[("first.bin", b"tiny"), ("big.bin", &big)],
        &StoredOptions::default(),
    )
    .unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&cancel);
    let o = ExtractOptions {
        cancel: Some(Arc::clone(&cancel)),
        progress: Some(ProgressCallback::new(move |p: &Progress| {
            if matches!(p, Progress::File { .. }) {
                flag.store(true, Ordering::Relaxed);
            }
        })),
        ..ExtractOptions::default()
    };
    let dest = t.path().join("out");
    let started = Instant::now();
    let err = extract(&ArchiveSet::single(ArchiveKind::Rar, &p[0]), &dest, &o).unwrap_err();
    assert!(matches!(err, ExtractError::Cancelled), "{err:?}");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(fs::read_dir(&dest).unwrap().next().is_none());
}

#[test]
fn every_file_reports_progress() {
    let t = tempfile::tempdir().unwrap();
    write_set(t.path(), "prog", None);
    let det = detect_dir(t.path()).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let o = ExtractOptions {
        progress: Some(ProgressCallback::new(move |p: &Progress| {
            if let Progress::File { path } = p {
                sink.lock().unwrap().push(path.clone());
            }
        })),
        ..ExtractOptions::default()
    };
    extract(&det.sets[0], &t.path().join("out"), &o).unwrap();
    let mut got = seen.lock().unwrap().clone();
    got.sort();
    let mut want: Vec<PathBuf> = files().iter().map(|(n, _)| PathBuf::from(n)).collect();
    want.sort();
    assert_eq!(got, want);
}

// ------------------------------------------------------------------------------- links

#[test]
fn file_copies_become_real_files() {
    let t = tempfile::tempdir().unwrap();
    let data = blob(3_000, 5);
    let p = rar::write_with_copies(
        t.path(),
        "dupes",
        &[("CD1/sample.mkv", &data)],
        &[("CD2/sample.mkv", "CD1/sample.mkv")],
    )
    .unwrap();
    let dest = t.path().join("out");
    let rep = extract(&ArchiveSet::single(ArchiveKind::Rar, &p), &dest, &opts()).unwrap();
    assert_eq!(fs::read(dest.join("CD1/sample.mkv")).unwrap(), data);
    assert_eq!(fs::read(dest.join("CD2/sample.mkv")).unwrap(), data);
    assert_eq!(rep.files.len(), 2);
}

#[test]
fn file_copy_cannot_reach_outside_the_stage() {
    let t = tempfile::tempdir().unwrap();
    let p = rar::write_with_copies(
        t.path(),
        "sneaky",
        &[("a.txt", b"a")],
        &[("b.txt", "../../etc/passwd")],
    )
    .unwrap();
    let err = extract(
        &ArchiveSet::single(ArchiveKind::Rar, &p),
        &t.path().join("out"),
        &opts(),
    )
    .unwrap_err();
    assert!(matches!(err, ExtractError::PathTraversal { .. }), "{err:?}");
}
