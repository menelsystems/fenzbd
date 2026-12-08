//! RAR extraction.
//!
//! * Tests prefixed `real_` run the real `unrar` against archives from the fixture writer.
//!   They panic when `unrar` is missing unless `FENZBD_SKIP_UNRAR_TESTS=1` (CI installs it).
//! * Tests prefixed `fake_` drive the process handling (output parsing, exit codes, kill on
//!   failure, cancellation) with a shell script standing in for `unrar`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{blob, require_unrar};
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

fn real_opts(unrar: PathBuf) -> ExtractOptions {
    ExtractOptions {
        unrar: Some(unrar),
        ..ExtractOptions::default()
    }
}

// ------------------------------------------------------------------------ real unrar

#[test]
fn real_single_volume() {
    let Some(unrar) = require_unrar() else { return };
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "single", None);
    let det = detect_dir(t.path()).unwrap();
    assert_eq!(det.sets.len(), 1);
    let dest = t.path().join("out");
    let rep = extract(&det.sets[0], &dest, &real_opts(unrar)).unwrap();
    assert_extracted(&dest);
    assert_eq!(rep.files.len(), 3);
    assert_eq!(rep.password_used, None);
    assert_eq!(rep.volumes_used, vols);
}

#[test]
fn real_multi_volume() {
    let Some(unrar) = require_unrar() else { return };
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "multi", Some(12_000));
    assert!(vols.len() >= 4, "{}", vols.len());
    let det = detect_dir(t.path()).unwrap();
    assert_eq!(det.sets[0].volumes, vols);
    assert!(det.sets[0].is_complete());

    let progress = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&progress);
    let mut opts = real_opts(unrar);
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
fn real_flatten_and_overwrite() {
    let Some(unrar) = require_unrar() else { return };
    let t = tempfile::tempdir().unwrap();
    write_set(t.path(), "flat", None);
    let det = detect_dir(t.path()).unwrap();
    let dest = t.path().join("out");
    fs::create_dir_all(&dest).unwrap();
    fs::write(dest.join("readme.txt"), "old").unwrap();
    let mut opts = real_opts(unrar);
    opts.keep_paths = false;
    extract(&det.sets[0], &dest, &opts).unwrap();
    assert_eq!(fs::read(dest.join("readme.txt")).unwrap(), b"hello rar");
    assert_eq!(fs::read(dest.join("more.bin")).unwrap(), blob(9_000, 12));
    assert!(!dest.join("sub").exists());
}

#[test]
fn real_missing_middle_volume_reported_by_detection() {
    let Some(unrar) = require_unrar() else { return };
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "gap", Some(12_000));
    fs::remove_file(&vols[1]).unwrap();
    let det = detect_dir(t.path()).unwrap();
    let err = extract(&det.sets[0], &t.path().join("o"), &real_opts(unrar)).unwrap_err();
    assert!(
        matches!(&err, ExtractError::MissingVolume { name } if name == "gap.part02.rar"),
        "{err:?}"
    );
}

#[test]
fn real_missing_volume_reported_by_unrar() {
    let Some(unrar) = require_unrar() else { return };
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "tail", Some(12_000));
    // Names alone cannot reveal a missing last volume; unrar must.
    fs::remove_file(vols.last().unwrap()).unwrap();
    let det = detect_dir(t.path()).unwrap();
    assert!(det.sets[0].is_complete());
    let err = extract(&det.sets[0], &t.path().join("o"), &real_opts(unrar.clone())).unwrap_err();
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
    let err = extract(&set, &t.path().join("o2"), &real_opts(unrar)).unwrap_err();
    assert!(matches!(err, ExtractError::MissingVolume { .. }), "{err:?}");
}

#[test]
fn real_corrupted_data_is_a_crc_error() {
    let Some(unrar) = require_unrar() else { return };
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
    let err = extract(&det.sets[0], &dest, &real_opts(unrar)).unwrap_err();
    assert!(matches!(err, ExtractError::CrcError { .. }), "{err:?}");
    assert!(
        fs::read_dir(&dest).unwrap().next().is_none(),
        "failed extraction leaves nothing behind"
    );
}

#[test]
fn real_garbage_is_an_error() {
    let Some(unrar) = require_unrar() else { return };
    let t = tempfile::tempdir().unwrap();
    let p = t.path().join("junk.rar");
    fs::write(&p, b"not really a rar file, just text").unwrap();
    let err = extract(
        &ArchiveSet::single(ArchiveKind::Rar, &p),
        &t.path().join("o"),
        &real_opts(unrar),
    )
    .unwrap_err();
    assert!(
        matches!(err, ExtractError::Corrupt(_) | ExtractError::Tool { .. }),
        "{err:?}"
    );
}

// ------------------------------------------------------------------------- no unrar

#[test]
fn missing_binary_is_not_installed() {
    let t = tempfile::tempdir().unwrap();
    let vols = write_set(t.path(), "x", None);
    let opts = ExtractOptions {
        unrar: Some(t.path().join("definitely-not-unrar")),
        ..ExtractOptions::default()
    };
    let err = extract(
        &ArchiveSet::single(ArchiveKind::Rar, &vols[0]),
        t.path(),
        &opts,
    )
    .unwrap_err();
    assert!(matches!(err, ExtractError::NotInstalled), "{err:?}");
}

// ----------------------------------------------------------------------- fake unrar

#[cfg(unix)]
mod fake {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::OnceLock;

    /// Behaves according to the archive's file name; see the `case` below.
    const SCRIPT: &str = r#"#!/bin/sh
pw=""
archive=""
dest=""
prev=""
for a in "$@"; do
  case "$a" in -p*) pw="$a";; esac
  archive="$dest"
  dest="$a"
done
name=$(basename "$archive")
case "$name" in
  ok.rar)
    mkdir -p "$dest/sub"
    printf one > "$dest/sub/f.txt"
    printf two > "$dest/top.txt"
    echo "Extracting from $archive"
    echo "Extracting  sub/f.txt                  OK"
    echo "Extracting  top.txt                    OK"
    echo "All OK"
    exit 0 ;;
  pw.rar)
    if [ "$pw" = "-psecret" ]; then
      printf data > "$dest/x.txt"
      echo "Extracting from $archive"
      echo "Extracting  x.txt                    OK"
      exit 0
    fi
    echo "Incorrect password for $name"
    exit 11 ;;
  oldpw.rar)
    # old unrar: wrong password shows up as a plain CRC error on an encrypted archive
    if [ "$pw" = "-psecret" ]; then printf data > "$dest/x.txt"; exit 0; fi
    echo "Archive is encrypted"
    echo "Extracting  x.txt                      - CRC failed"
    exit 3 ;;
  hdr.rar)
    # header-encrypted archive: nothing can be listed without the password
    if [ "$pw" = "-psecret" ]; then printf data > "$dest/x.txt"; exit 0; fi
    echo "The specified password is incorrect."
    exit 11 ;;
  count.rar)
    echo x >> "$(dirname "$archive")/count"
    echo "Extracting  x.txt                      - CRC failed"
    exit 3 ;;
  crc.rar)
    printf partial > "$dest/a.bin"
    echo "Extracting  a.bin                      - CRC failed"
    exec sleep 30
    exit 3 ;;
  warn.rar)
    printf w > "$dest/w.txt"
    echo "WARNING: something minor"
    exit 1 ;;
  missing.rar)
    echo "Cannot find volume /data/job/missing.part02.rar"
    exec sleep 30
    exit 1 ;;
  recovery.rar)
    echo "2 recovery volumes found"
    echo "Cannot find volume /data/job/recovery.part02.rar"
    echo "Reconstructing... 100%"
    printf r > "$dest/r.txt"
    exit 0 ;;
  disk.rar)
    echo "There is not enough space on the disk"
    exec sleep 30
    exit 5 ;;
  exit11.rar) exit 11 ;;
  exit3.rar) exit 3 ;;
  boom.rar)
    echo "something exploded" >&2
    exit 2 ;;
  slow.rar)
    while true; do echo "tick"; sleep 0.05; done ;;
  volumes.rar)
    d=$(dirname "$archive")
    echo "Extracting from $d/v.part01.rar"
    echo "Extracting  a                          OK"
    echo "Extracting from $d/v.part02.rar"
    echo "...         a                          OK"
    printf a > "$dest/a"
    exit 0 ;;
  args.rar)
    # Prove the command line: print it into a file in the destination.
    printf '%s\n' "$@" > "$dest/args.txt"
    exit 0 ;;
esac
echo "unexpected archive $name" >&2
exit 99
"#;

    fn script() -> &'static Path {
        static PATH: OnceLock<PathBuf> = OnceLock::new();
        PATH.get_or_init(|| {
            let dir = tempfile::tempdir().unwrap().keep();
            let p = dir.join("fake-unrar");
            fs::write(&p, SCRIPT).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            p
        })
    }

    fn run(
        name: &str,
        opts: &ExtractOptions,
    ) -> (Result<fenzbd_archive::ExtractReport, ExtractError>, PathBuf) {
        let t = tempfile::tempdir().unwrap().keep();
        let archive = t.join(name);
        fs::write(&archive, b"Rar!\x1a\x07\x01\x00").unwrap();
        let mut o = opts.clone();
        o.unrar = Some(script().to_path_buf());
        let dest = t.join("out");
        let res = extract(&ArchiveSet::single(ArchiveKind::Rar, &archive), &dest, &o);
        (res, dest)
    }

    fn no_staging_left(dest: &Path) {
        assert!(
            fs::read_dir(dest).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".fenzbd-")),
            "staging dir left behind"
        );
    }

    #[test]
    fn success_collects_files_from_staging() {
        let (res, dest) = run("ok.rar", &ExtractOptions::default());
        let rep = res.unwrap();
        assert_eq!(rep.files, [dest.join("sub/f.txt"), dest.join("top.txt")]);
        assert_eq!(fs::read_to_string(dest.join("sub/f.txt")).unwrap(), "one");
        no_staging_left(&dest);
    }

    #[test]
    fn command_line_matches_sabnzbd() {
        let (res, dest) = run("args.rar", &ExtractOptions::default());
        res.unwrap();
        let args = fs::read_to_string(dest.join("args.txt")).unwrap();
        let args: Vec<&str> = args.lines().collect();
        assert_eq!(&args[..7], ["x", "-idp", "-scf", "-o+", "-ai", "-p-", "--"]);
        assert!(args[7].ends_with("args.rar"));
        assert!(args[8].contains(".fenzbd-unpack-") && args[8].ends_with('/'));
    }

    #[test]
    fn password_is_tried_after_no_password() {
        let opts = ExtractOptions {
            passwords: vec!["nope".into(), "secret".into()],
            ..ExtractOptions::default()
        };
        let (res, dest) = run("pw.rar", &opts);
        let rep = res.unwrap();
        assert_eq!(rep.password_used.as_deref(), Some("secret"));
        assert_eq!(fs::read_to_string(dest.join("x.txt")).unwrap(), "data");
        no_staging_left(&dest);
    }

    #[test]
    fn wrong_password_message_and_exit_code() {
        let (res, dest) = run("pw.rar", &ExtractOptions::default());
        assert!(matches!(res, Err(ExtractError::WrongPassword)));
        assert!(fs::read_dir(&dest).unwrap().next().is_none());
        let (res, _) = run("exit11.rar", &ExtractOptions::default());
        assert!(matches!(res, Err(ExtractError::WrongPassword)));
    }

    #[test]
    fn old_unrar_reports_wrong_password_as_crc_and_is_retried() {
        let opts = ExtractOptions {
            passwords: vec!["secret".into()],
            ..ExtractOptions::default()
        };
        let (res, _) = run("oldpw.rar", &opts);
        assert_eq!(res.unwrap().password_used.as_deref(), Some("secret"));
        // Without candidates the CRC error is reported as such.
        let (res, _) = run("oldpw.rar", &ExtractOptions::default());
        assert!(matches!(res, Err(ExtractError::CrcError { file }) if file == "x.txt"));
    }

    #[test]
    fn plain_crc_error_is_not_retried_with_other_passwords() {
        let opts = ExtractOptions {
            passwords: vec!["a".into(), "b".into(), "c".into()],
            ..ExtractOptions::default()
        };
        let t = tempfile::tempdir().unwrap().keep();
        let archive = t.join("count.rar");
        fs::write(&archive, b"Rar!\x1a\x07\x01\x00").unwrap();
        let mut o = opts;
        o.unrar = Some(script().to_path_buf());
        let res = extract(
            &ArchiveSet::single(ArchiveKind::Rar, &archive),
            &t.join("out"),
            &o,
        );
        assert!(matches!(res, Err(ExtractError::CrcError { .. })), "{res:?}");
        assert_eq!(
            fs::read_to_string(t.join("count")).unwrap().lines().count(),
            1
        );
    }

    #[test]
    fn header_encrypted_archive_needs_the_password() {
        let (res, _) = run("hdr.rar", &ExtractOptions::default());
        assert!(matches!(res, Err(ExtractError::WrongPassword)), "{res:?}");
        let opts = ExtractOptions {
            passwords: vec!["secret".into()],
            ..ExtractOptions::default()
        };
        let (res, dest) = run("hdr.rar", &opts);
        assert_eq!(res.unwrap().password_used.as_deref(), Some("secret"));
        assert!(dest.join("x.txt").exists());
    }

    #[test]
    fn crc_failure_kills_the_process_immediately() {
        let start = Instant::now();
        let (res, dest) = run("crc.rar", &ExtractOptions::default());
        assert!(matches!(res, Err(ExtractError::CrcError { file }) if file == "a.bin"));
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "did not kill unrar"
        );
        assert!(fs::read_dir(&dest).unwrap().next().is_none());
    }

    #[test]
    fn missing_volume_and_recovery_volumes() {
        let (res, _) = run("missing.rar", &ExtractOptions::default());
        assert!(
            matches!(&res, Err(ExtractError::MissingVolume { name }) if name == "missing.part02.rar"),
            "{res:?}"
        );
        // Missing volumes are tolerated while unrar reconstructs from recovery volumes.
        let (res, dest) = run("recovery.rar", &ExtractOptions::default());
        res.unwrap();
        assert!(dest.join("r.txt").exists());
    }

    #[test]
    fn disk_full() {
        let start = Instant::now();
        let (res, _) = run("disk.rar", &ExtractOptions::default());
        assert!(matches!(res, Err(ExtractError::DiskFull)), "{res:?}");
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn exit_codes_without_output() {
        let (res, _) = run("exit3.rar", &ExtractOptions::default());
        assert!(matches!(res, Err(ExtractError::CrcError { .. })), "{res:?}");
        let (res, _) = run("boom.rar", &ExtractOptions::default());
        match res {
            Err(ExtractError::Tool { exit_code, stderr }) => {
                assert_eq!(exit_code, Some(2));
                assert!(stderr.contains("something exploded"), "{stderr}");
            }
            other => panic!("{other:?}"),
        }
        let (res, _) = run("unknown-name.rar", &ExtractOptions::default());
        assert!(matches!(
            res,
            Err(ExtractError::Tool {
                exit_code: Some(99),
                ..
            })
        ));
    }

    #[test]
    fn warning_exit_code_is_success() {
        let (res, dest) = run("warn.rar", &ExtractOptions::default());
        res.unwrap();
        assert!(dest.join("w.txt").exists());
    }

    #[test]
    fn progress_and_volumes_used() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let opts = ExtractOptions {
            progress: Some(ProgressCallback::new(move |p: &Progress| {
                sink.lock().unwrap().push(p.clone());
            })),
            ..ExtractOptions::default()
        };
        let (res, _) = run("volumes.rar", &opts);
        let rep = res.unwrap();
        let ev = events.lock().unwrap();
        assert_eq!(
            ev.iter()
                .filter_map(|p| match p {
                    Progress::Volume { index, name, .. } => Some((*index, name.clone())),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            [
                (1, "v.part01.rar".to_owned()),
                (2, "v.part02.rar".to_owned())
            ]
        );
        assert_eq!(
            ev.iter()
                .filter(|p| matches!(p, Progress::File { .. }))
                .count(),
            2
        );
        // Volumes unrar named that we do not know are kept as reported.
        assert_eq!(rep.volumes_used.len(), 2);
        assert_eq!(rep.files.len(), 1);
    }

    #[test]
    fn cancel_kills_a_running_unrar() {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&cancel);
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            flag.store(true, Ordering::Relaxed);
        });
        let opts = ExtractOptions {
            cancel: Some(cancel),
            ..ExtractOptions::default()
        };
        let start = Instant::now();
        let (res, dest) = run("slow.rar", &opts);
        t.join().unwrap();
        assert!(matches!(res, Err(ExtractError::Cancelled)), "{res:?}");
        assert!(start.elapsed() < Duration::from_secs(10));
        assert!(fs::read_dir(&dest).unwrap().next().is_none());
    }
}
