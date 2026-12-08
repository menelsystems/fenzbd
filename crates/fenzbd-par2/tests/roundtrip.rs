//! Create → damage → verify → repair round trips on generated data.

#![allow(clippy::unwrap_used, clippy::print_stderr)]

mod common;

use common::*;
use fenzbd_par2::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

struct Fixture {
    dir: tempfile::TempDir,
    files: Vec<(PathBuf, Vec<u8>)>,
    par2: Vec<PathBuf>,
}

impl Fixture {
    fn new(sizes: &[usize], slice: u64, recovery: u32) -> Self {
        Self::with(sizes, |o| {
            o.slices = SliceSpec::Size(slice);
            o.recovery_slices = recovery;
        })
    }

    fn with(sizes: &[usize], tweak: impl FnOnce(&mut CreateOptions)) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let mut files = Vec::new();
        for (i, &size) in sizes.iter().enumerate() {
            let p = dir.path().join(format!("file{i}.bin"));
            let data = random_bytes(size, i as u64 + 1);
            std::fs::write(&p, &data).unwrap();
            files.push((p, data));
        }
        let mut opts = CreateOptions::default();
        tweak(&mut opts);
        let paths: Vec<PathBuf> = files.iter().map(|f| f.0.clone()).collect();
        let par2 = create(&dir.path().join("set.par2"), &paths, &opts, &NoProgress).unwrap();
        Self { dir, files, par2 }
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn set(&self) -> RecoverySet {
        RecoverySet::load(&self.par2).unwrap()
    }

    fn verify(&self, set: &RecoverySet) -> VerifyReport {
        let extras = candidate_extra_files(set, self.path()).unwrap();
        verify(
            set,
            self.path(),
            &extras,
            &VerifyOptions::default(),
            &NoProgress,
        )
        .unwrap()
    }

    fn assert_intact(&self) {
        for (p, data) in &self.files {
            assert_eq!(&std::fs::read(p).unwrap(), data, "{}", p.display());
        }
    }

    fn corrupt(&self, file: usize, at: usize, len: usize) {
        let p = &self.files[file].0;
        let mut d = std::fs::read(p).unwrap();
        for b in &mut d[at..at + len] {
            *b = b.wrapping_add(1);
        }
        std::fs::write(p, d).unwrap();
    }

    fn repair_ok(&self) -> RepairOutcome {
        let set = self.set();
        let report = self.verify(&set);
        assert!(report.repair_possible(), "{report:#?}");
        let out = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
        self.assert_intact();
        assert!(self.verify(&set).is_complete());
        out
    }
}

#[test]
fn created_set_parses_and_verifies_complete() {
    let fx = Fixture::new(&[10_000, 0, 333, 4096], 1024, 8);
    let set = fx.set();
    assert_eq!(set.slice_size, 1024);
    assert_eq!(set.files.len(), 4);
    assert_eq!(set.files.iter().filter(|f| f.recoverable).count(), 3);
    assert!(
        !set.files.last().unwrap().recoverable,
        "empty file goes last"
    );
    assert_eq!(set.source_block_count(), 10 + 1 + 4);
    assert_eq!(set.recovery_block_count(), 8);
    assert_eq!(
        set.recovery.keys().copied().collect::<Vec<_>>(),
        (0..8).collect::<Vec<_>>()
    );
    assert!(set.creator.as_deref().unwrap().starts_with("fenzbd-par2"));
    let names: Vec<String> = listing(fx.path());
    assert!(names.contains(&"set.vol0+1.par2".to_owned()), "{names:?}");
    assert!(names.contains(&"set.vol1+2.par2".to_owned()));
    assert!(names.contains(&"set.vol3+4.par2".to_owned()));
    assert!(names.contains(&"set.vol7+1.par2".to_owned()));
    let report = fx.verify(&set);
    assert!(report.is_complete(), "{report:#?}");
    assert_eq!(report.blocks_needed, 0);

    // The cheap index agrees with the full loader and with crc32 of the data.
    let idx = Par2Index::from_file(&fx.par2[0]).unwrap();
    assert_eq!(idx.set_id, set.set_id);
    assert_eq!(idx.recovery_blocks, 0);
    for f in &idx.files {
        let data = std::fs::read(fx.path().join(&f.name)).unwrap();
        assert_eq!(f.crc32, Some(crc32(&data)), "{}", f.name);
        assert_eq!(f.md5, md5(&data));
        assert_eq!(f.hash16k, md5(&data[..data.len().min(HASH16K_LEN)]));
    }
}

#[test]
fn repairs_missing_slices_for_many_size_shapes() {
    // (sizes, slice size, recovery) — empty file, smaller than a slice,
    // exact multiples, non-multiples, several files.
    let cases: &[(&[usize], u64, u32)] = &[
        (&[100], 128, 1),
        (&[128], 128, 1),
        (&[1000], 128, 8),
        (&[1023, 1, 0, 4096, 77], 256, 12),
        (&[65_536, 65_537], 4096, 34),
    ];
    for (sizes, slice, recovery) in cases {
        let fx = Fixture::new(sizes, *slice, *recovery);
        // Damage as many slices as we have recovery for: first slice of each
        // non-empty file, then more slices in the largest file.
        let mut budget = *recovery as usize;
        for (i, &size) in sizes.iter().enumerate() {
            if size > 0 && budget > 0 {
                fx.corrupt(i, 0, 1);
                budget -= 1;
            }
        }
        let largest = (0..sizes.len()).max_by_key(|&i| sizes[i]).unwrap();
        let mut k = 1;
        while budget > 0 && (k as u64) * slice < sizes[largest] as u64 {
            fx.corrupt(largest, (k as u64 * slice) as usize, 1);
            budget -= 1;
            k += 1;
        }
        let set = fx.set();
        let report = fx.verify(&set);
        assert!(report.blocks_needed > 0);
        fx.repair_ok();
    }
}

#[test]
fn missing_files_are_rebuilt_including_empty_ones() {
    let fx = Fixture::new(&[3000, 0, 500], 512, 10);
    std::fs::remove_file(&fx.files[0].0).unwrap();
    std::fs::remove_file(&fx.files[1].0).unwrap();
    let set = fx.set();
    let report = fx.verify(&set);
    assert_eq!(report.missing_count(), 2);
    assert_eq!(report.blocks_needed, 6);
    let out = fx.repair_ok();
    assert_eq!(out.created_empty, vec![fx.files[1].0.clone()]);
    assert_eq!(out.blocks_used, 6);
}

#[test]
fn truncated_and_extended_files_are_fixed() {
    let fx = Fixture::new(&[5000, 5000], 1000, 2);
    // Truncate file 0 inside its last slice, append garbage to file 1.
    let p0 = &fx.files[0].0;
    std::fs::write(p0, &fx.files[0].1[..4500]).unwrap();
    let p1 = &fx.files[1].0;
    let mut d = fx.files[1].1.clone();
    d.extend_from_slice(b"trailing garbage");
    std::fs::write(p1, d).unwrap();
    let set = fx.set();
    let report = fx.verify(&set);
    assert_eq!(
        report.files[set
            .files
            .iter()
            .position(|f| f.name == "file1.bin")
            .unwrap()]
        .status,
        FileStatus::Damaged {
            good_slices: 5,
            bad_slices: 0
        }
    );
    assert_eq!(report.blocks_needed, 1);
    fx.repair_ok();
}

#[test]
fn insufficient_blocks_is_a_typed_error_with_counts() {
    let fx = Fixture::new(&[10_000], 1000, 2);
    for s in 0..3 {
        fx.corrupt(0, s * 1000 + 10, 1);
    }
    let set = fx.set();
    let report = fx.verify(&set);
    assert_eq!(report.blocks_needed, 3);
    assert_eq!(report.blocks_available, 2);
    assert!(!report.repair_possible());
    match repair(&set, &report, &RepairOptions::default(), &NoProgress) {
        Err(
            e @ Error::InsufficientRecovery {
                needed: 3,
                available: 2,
            },
        ) => {
            assert!(e.to_string().contains("1 short"));
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn misnamed_files_are_detected_and_renamed() {
    let fx = Fixture::new(&[5000, 200, 7000], 1024, 1);
    let renamed = fx.path().join("obfuscated123");
    std::fs::rename(&fx.files[0].0, &renamed).unwrap();
    let small = fx.path().join("x.dat");
    std::fs::rename(&fx.files[1].0, &small).unwrap();
    // Plus a damaged target file whose good copy also exists under another name.
    let copy = fx.path().join("copy.bin");
    std::fs::copy(&fx.files[2].0, &copy).unwrap();
    fx.corrupt(2, 0, 3000);

    let set = fx.set();
    let report = fx.verify(&set);
    let status = |name: &str| {
        report
            .files
            .iter()
            .find(|f| f.name == name)
            .unwrap()
            .status
            .clone()
    };
    assert_eq!(status("file0.bin"), FileStatus::FoundAs(renamed.clone()));
    assert_eq!(status("file1.bin"), FileStatus::FoundAs(small.clone()));
    assert_eq!(status("file2.bin"), FileStatus::FoundAs(copy.clone()));
    assert_eq!(report.blocks_needed, 0);
    let out = fx.repair_ok();
    assert_eq!(out.renamed.len(), 3);
    assert!(!renamed.exists() && !small.exists() && !copy.exists());
    // The damaged file2.bin was moved aside and its backup removed.
    assert!(!listing(fx.path()).iter().any(|n| n.contains("fenzbd-par2")));
}

#[test]
fn duplicate_files_are_not_stolen_from_each_other() {
    // Two identical files in the set; one is missing.
    let dir = tempfile::tempdir().unwrap();
    let data = random_bytes(3000, 9);
    let a = dir.path().join("a.bin");
    let b = dir.path().join("b.bin");
    std::fs::write(&a, &data).unwrap();
    std::fs::write(&b, &data).unwrap();
    let opts = CreateOptions {
        slices: SliceSpec::Size(1000),
        recovery_slices: 0,
        ..Default::default()
    };
    let par2 = create(
        &dir.path().join("dup.par2"),
        &[a.clone(), b.clone()],
        &opts,
        &NoProgress,
    )
    .unwrap();
    std::fs::remove_file(&b).unwrap();
    let set = RecoverySet::load(&par2).unwrap();
    let report = verify(
        &set,
        dir.path(),
        &[],
        &VerifyOptions::default(),
        &NoProgress,
    )
    .unwrap();
    assert!(report.renames().is_empty());
    // Identical 16k hashes are ambiguous for renaming.
    assert!(
        Par2Index::from_file(&par2[0])
            .unwrap()
            .unique_hash16k()
            .is_empty()
    );
    assert_eq!(report.blocks_needed, 0);
    repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(std::fs::read(&a).unwrap(), data);
    assert_eq!(std::fs::read(&b).unwrap(), data);
}

#[test]
fn displaced_data_is_found_by_the_rolling_scan() {
    let fx = Fixture::new(&[20_000], 1000, 3);
    let p = &fx.files[0].0;
    // Insert 3 bytes after offset 2500: slices 3.. are shifted.
    let mut d = fx.files[0].1.clone();
    d.splice(2500..2500, [1, 2, 3]);
    std::fs::write(p, &d).unwrap();
    let set = fx.set();
    let report = fx.verify(&set);
    // Only slice 2 (holding the insertion) is lost.
    assert_eq!(report.blocks_needed, 1, "{report:#?}");

    let aligned = VerifyOptions {
        rolling_scan: RollingScan::Off,
        ..Default::default()
    };
    let r2 = verify(&set, fx.path(), &[], &aligned, &NoProgress).unwrap();
    assert_eq!(r2.blocks_needed, 18);
    fx.repair_ok();
}

#[test]
fn deleted_bytes_and_misnamed_short_tail_are_handled() {
    let fx = Fixture::new(&[9_999, 1_234], 1000, 2);
    // Delete 2 bytes inside file 0; the file's short tail moves too.
    let mut d = fx.files[0].1.clone();
    d.drain(4100..4102);
    std::fs::write(&fx.files[0].0, &d).unwrap();
    let set = fx.set();
    let report = fx.verify(&set);
    assert_eq!(report.blocks_needed, 1, "{report:#?}");
    fx.repair_ok();
}

#[test]
fn known_blocks_skip_reading_and_mark_bad() {
    let fx = Fixture::new(&[8000], 1000, 4);
    fx.corrupt(0, 5000, 1);
    let set = fx.set();
    let name = set.files[0].name.clone();
    // Claim everything is good: the damage goes unnoticed (trusted).
    let trusting = VerifyOptions {
        known_blocks: [(name.clone(), vec![Some(true); 8])].into(),
        ..Default::default()
    };
    let r = verify(&set, fx.path(), &[], &trusting, &NoProgress).unwrap();
    assert_eq!(r.blocks_needed, 0);
    // Known bad blocks are not checked in place.
    let mut kb = vec![None; 8];
    kb[1] = Some(false);
    let bad = VerifyOptions {
        known_blocks: [(name, kb)].into(),
        rolling_scan: RollingScan::Off,
        ..Default::default()
    };
    let r = verify(&set, fx.path(), &[], &bad, &NoProgress).unwrap();
    assert_eq!(r.blocks_needed, 2);
}

#[test]
fn small_memory_limit_uses_many_windows() {
    let fx = Fixture::new(&[400_000, 123_456], 100_000, 4);
    fx.corrupt(0, 0, 1);
    fx.corrupt(0, 150_000, 1);
    std::fs::remove_file(&fx.files[1].0).unwrap();
    let set = fx.set();
    let report = fx.verify(&set);
    assert_eq!(report.blocks_needed, 4);
    let opts = RepairOptions { memory_limit: 1 };
    repair(&set, &report, &opts, &NoProgress).unwrap();
    fx.assert_intact();
}

#[test]
fn subdirectory_names_are_restored() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir.path().join("sub");
    std::fs::create_dir(&sub).unwrap();
    let f = sub.join("inner.bin");
    let data = random_bytes(5000, 3);
    std::fs::write(&f, &data).unwrap();
    let opts = CreateOptions {
        slices: SliceSpec::Count(10),
        recovery_slices: 10,
        base_dir: Some(dir.path().to_path_buf()),
        ..Default::default()
    };
    let par2 = create(
        &dir.path().join("s.par2"),
        std::slice::from_ref(&f),
        &opts,
        &NoProgress,
    )
    .unwrap();
    std::fs::remove_dir_all(&sub).unwrap();
    let set = RecoverySet::load(&par2).unwrap();
    assert_eq!(set.files[0].name, "sub/inner.bin");
    let report = verify(
        &set,
        dir.path(),
        &[],
        &VerifyOptions::default(),
        &NoProgress,
    )
    .unwrap();
    repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(std::fs::read(&f).unwrap(), data);
}

#[test]
fn damaged_recovery_packets_are_skipped() {
    let fx = Fixture::with(&[4000], |o| {
        o.slices = SliceSpec::Size(1000);
        o.recovery_slices = 2;
        o.layout = VolumeLayout::Single;
    });
    let vol = fx
        .par2
        .iter()
        .find(|p| p.to_string_lossy().contains(".vol"))
        .unwrap();
    let mut d = std::fs::read(vol).unwrap();
    d[64 + 4 + 500] ^= 1; // inside the data of the first recovery packet
    std::fs::write(vol, d).unwrap();
    let set = fx.set();
    assert_eq!(set.recovery.keys().copied().collect::<Vec<_>>(), vec![1]);
    // The cheap index does not hash recovery data.
    assert_eq!(Par2Index::from_file(vol).unwrap().recovery_blocks, 2);
}

#[test]
fn load_all_separates_sets_and_load_picks_the_first() {
    let a = Fixture::new(&[1000], 100, 1);
    let b = Fixture::new(&[2000], 200, 1);
    let mut paths = a.par2.clone();
    paths.extend(b.par2.iter().cloned());
    let sets = RecoverySet::load_all(&paths).unwrap();
    assert_eq!(sets.len(), 2);
    assert_eq!(sets[0].set_id, a.set().set_id);
    assert_eq!(sets[1].slice_size, 200);
    let first = RecoverySet::load(&paths).unwrap();
    assert_eq!(first.set_id, sets[0].set_id);
    assert_eq!(first.recovery_block_count(), 1);
}

#[derive(Default)]
struct Counting {
    started: AtomicUsize,
    advanced: AtomicUsize,
    cancel: AtomicBool,
}

impl Progress for Counting {
    fn event(&self, e: &ProgressEvent<'_>) {
        match e {
            ProgressEvent::FileStarted { .. } => {
                self.started.fetch_add(1, Ordering::Relaxed);
            }
            ProgressEvent::Advanced { .. } => {
                self.advanced.fetch_add(1, Ordering::Relaxed);
            }
            _ => {}
        }
    }
    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

#[test]
fn progress_events_and_cancellation() {
    let fx = Fixture::new(&[50_000, 50_000], 1000, 5);
    fx.corrupt(0, 0, 1);
    let set = fx.set();
    let p = Counting::default();
    let report = verify(&set, fx.path(), &[], &VerifyOptions::default(), &p).unwrap();
    assert_eq!(p.started.load(Ordering::Relaxed), 2);
    repair(&set, &report, &RepairOptions::default(), &p).unwrap();
    assert!(p.advanced.load(Ordering::Relaxed) > 0);

    fx.corrupt(1, 0, 1);
    let report = fx.verify(&set);
    p.cancel.store(true, Ordering::Relaxed);
    assert!(matches!(
        repair(&set, &report, &RepairOptions::default(), &p),
        Err(Error::Cancelled)
    ));
    assert!(!listing(fx.path()).iter().any(|n| n.contains("fenzbd-par2")));
    assert!(matches!(
        verify(&set, fx.path(), &[], &VerifyOptions::default(), &p),
        Err(Error::Cancelled)
    ));
}

#[test]
fn missing_non_recoverable_file_does_not_block_repair() {
    let fx = Fixture::with(&[5000, 3000], |o| {
        o.slices = SliceSpec::Size(1000);
        o.recovery_slices = 2;
    });
    // Recreate with file1 outside the recoverable set.
    let opts = CreateOptions {
        slices: SliceSpec::Size(1000),
        recovery_slices: 2,
        non_recoverable: vec![fx.files[1].0.clone()],
        ..Default::default()
    };
    let paths: Vec<PathBuf> = fx.files.iter().map(|f| f.0.clone()).collect();
    for p in &fx.par2 {
        std::fs::remove_file(p).unwrap();
    }
    let par2 = create(&fx.path().join("nr.par2"), &paths, &opts, &NoProgress).unwrap();
    let set = RecoverySet::load(&par2).unwrap();
    assert_eq!(set.source_block_count(), 5);
    assert!(!set.file("file1.bin").unwrap().recoverable);

    std::fs::remove_file(&fx.files[1].0).unwrap();
    fx.corrupt(0, 10, 1);
    let report = verify(&set, fx.path(), &[], &VerifyOptions::default(), &NoProgress).unwrap();
    assert!(report.repair_possible());
    assert!(!report.fully_repairable());
    assert_eq!(report.unrecoverable(), vec!["file1.bin".to_owned()]);
    let out = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(out.unrecoverable, vec!["file1.bin".to_owned()]);
    assert_eq!(out.repaired, vec![fx.files[0].0.clone()]);
    assert_eq!(std::fs::read(&fx.files[0].0).unwrap(), fx.files[0].1);

    // Put it back under another name: found by whole-file MD5 and renamed.
    let stray = fx.path().join("stray.bin");
    std::fs::write(&stray, &fx.files[1].1).unwrap();
    let report = verify(
        &set,
        fx.path(),
        std::slice::from_ref(&stray),
        &VerifyOptions::default(),
        &NoProgress,
    )
    .unwrap();
    assert_eq!(report.renames(), vec![(stray, fx.files[1].0.clone())]);
    let out = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert!(out.unrecoverable.is_empty());
    fx.assert_intact();
}

#[test]
fn large_slices_are_hashed_from_disk_in_chunks() {
    // Slices above the in-memory threshold, with displaced data.
    let slice = 1_572_864u64;
    let fx = Fixture::new(&[5_000_000, 1_000_000], slice, 2);
    let mut d = fx.files[0].1.clone();
    d.splice(2_000_000..2_000_000, [9u8; 5]);
    std::fs::write(&fx.files[0].0, &d).unwrap();
    std::fs::rename(&fx.files[1].0, fx.path().join("moved.bin")).unwrap();
    let set = fx.set();
    let report = fx.verify(&set);
    assert_eq!(report.blocks_needed, 1, "{report:#?}");
    let out = repair(
        &set,
        &report,
        &RepairOptions {
            memory_limit: 1 << 20,
        },
        &NoProgress,
    )
    .unwrap();
    assert_eq!(out.renamed.len(), 1);
    fx.assert_intact();
}

#[test]
fn stale_report_is_rejected() {
    let fx = Fixture::new(&[4000], 1000, 2);
    fx.corrupt(0, 0, 1);
    let set = fx.set();
    let report = fx.verify(&set);
    std::fs::write(&fx.files[0].0, b"changed").unwrap();
    assert!(matches!(
        repair(&set, &report, &RepairOptions::default(), &NoProgress),
        Err(Error::StaleReport(_))
    ));
}

#[test]
fn performance_smoke_20mb_with_5_percent_damage() {
    let size = 20 * 1024 * 1024;
    let slice = 64 * 1024u64;
    let fx = Fixture::new(&[size], slice, 20);
    // 16 of 320 slices damaged (5%).
    let slices = size as u64 / slice;
    for k in 0..16 {
        let s = (k * slices / 16) as usize;
        fx.corrupt(0, s * slice as usize + 100, 10);
    }
    let set = fx.set();
    let start = Instant::now();
    let report = fx.verify(&set);
    assert_eq!(report.blocks_needed, 16);
    let verified = start.elapsed();
    repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    let total = start.elapsed();
    fx.assert_intact();
    eprintln!("verify {verified:?}, verify+repair {total:?}");
    assert!(total.as_secs_f64() < 10.0, "too slow: {total:?}");
}

/// Cross-check with par2cmdline when it is installed (optional).
#[test]
fn par2cmdline_interop_when_available() {
    let Some(par2) = std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|p| p.join("par2"))
            .find(|p| p.is_file())
    }) else {
        eprintln!("par2 not on PATH; skipping interop check");
        return;
    };
    // Our files verified by par2cmdline.
    let fx = Fixture::new(&[100_000, 3333], 4096, 5);
    fx.corrupt(0, 0, 10);
    let st = std::process::Command::new(&par2)
        .arg("r")
        .arg("-q")
        .arg(&fx.par2[0])
        .current_dir(fx.path())
        .status()
        .unwrap();
    assert!(st.success(), "par2cmdline could not repair our set");
    fx.assert_intact();

    // par2cmdline's files repaired by us.
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("data.bin");
    let data = random_bytes(200_000, 77);
    std::fs::write(&f, &data).unwrap();
    let st = std::process::Command::new(&par2)
        .args(["c", "-q", "-s4096", "-r10", "p.par2", "data.bin"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(st.success());
    let mut d = data.clone();
    for b in &mut d[50_000..60_000] {
        *b = 0;
    }
    std::fs::write(&f, d).unwrap();
    let par2s = files_with_ext(dir.path(), "par2");
    let set = RecoverySet::load(&par2s).unwrap();
    let report = verify(
        &set,
        dir.path(),
        &[],
        &VerifyOptions::default(),
        &NoProgress,
    )
    .unwrap();
    repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(std::fs::read(&f).unwrap(), data);
}
