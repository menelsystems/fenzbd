//! Interoperability with par2cmdline.
//!
//! `tests/data/par2cmdline/` holds par2 files that par2cmdline produced from
//! source files this crate generates deterministically ([`InteropSet`]); only
//! the par2 output is committed, the sources are rebuilt for every test. The
//! tests check that
//!
//! * our parser reads par2cmdline's packets, with every value cross-checked
//!   against an independent computation from the PAR2 2.0 specification
//!   (file id, set id, MD5-16k, CRC32, slice counts);
//! * our creator emits recovery packets byte-identical to par2cmdline's for
//!   the same slice size and exponents;
//! * par2cmdline's recovery data repairs damage through our verifier.
//!
//! To regenerate the fixtures (par2cmdline 0.8 or later on `PATH` as `par2`):
//!
//! ```text
//! FENZBD_REGEN_PAR2=1 cargo test -p fenzbd-par2 --test interop regenerate_par2cmdline_fixtures
//! ```
//!
//! The committed files were made with par2cmdline 2.0.0.

#![allow(clippy::unwrap_used, clippy::print_stderr)]

mod common;

use common::*;
use fenzbd_par2::*;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

const MAGIC: &[u8] = b"PAR2\0PKT";

fn sets() -> [InteropSet; 2] {
    [InteropSet::single(), InteropSet::multi()]
}

/// Rewrites tests/data/par2cmdline with par2cmdline's output. Does nothing unless
/// `FENZBD_REGEN_PAR2=1` (it needs `par2` on `PATH`).
#[test]
fn regenerate_par2cmdline_fixtures() {
    if std::env::var("FENZBD_REGEN_PAR2").as_deref() != Ok("1") {
        eprintln!("skipping par2cmdline fixture regeneration (set FENZBD_REGEN_PAR2=1 to run)");
        return;
    }
    for set in sets() {
        let work = tempfile::tempdir().unwrap();
        let sources = set.write_sources(work.path());
        let archive = work.path().join(format!("{}.par2", set.name));
        let status = std::process::Command::new("par2")
            .arg("create")
            .arg("-q")
            .args(set.par2_args)
            .arg(&archive)
            .args(&sources)
            .current_dir(work.path())
            .status()
            .expect("par2cmdline (`par2`) must be on PATH");
        assert!(status.success());
        let out = set.fixture_dir();
        let _ = std::fs::remove_dir_all(&out);
        std::fs::create_dir_all(&out).unwrap();
        for p in files_with_ext(work.path(), "par2") {
            std::fs::copy(&p, out.join(p.file_name().unwrap())).unwrap();
        }
        eprintln!("wrote {}", out.display());
    }
}

/// Packet bodies of a given type (everything after the 64 byte header).
fn bodies<'a>(data: &'a [u8], kind: &[u8; 16]) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(i) = data[pos..].windows(8).position(|w| w == MAGIC) {
        let start = pos + i;
        let len = u64::from_le_bytes(data[start + 8..start + 16].try_into().unwrap()) as usize;
        if &data[start + 48..start + 64] == kind {
            out.push(&data[start + 64..start + len]);
        }
        pos = start + len;
    }
    out
}

/// Recovery packets of a par2 file, keyed by exponent.
fn recovery_packets(path: &Path) -> BTreeMap<u32, Vec<u8>> {
    let data = std::fs::read(path).unwrap();
    let mut out = BTreeMap::new();
    let mut pos = 0;
    while let Some(i) = data[pos..].windows(8).position(|w| w == MAGIC) {
        let start = pos + i;
        let len = u64::from_le_bytes(data[start + 8..start + 16].try_into().unwrap()) as usize;
        let pkt = &data[start..start + len];
        if &pkt[48..64] == b"PAR 2.0\0RecvSlic" {
            let exp = u32::from_le_bytes(pkt[64..68].try_into().unwrap());
            out.insert(exp, pkt.to_vec());
        }
        pos = start + len;
    }
    out
}

/// File id as defined by the PAR2 spec: MD5 of (MD5-16k, length, name).
fn spec_file_id(name: &str, data: &[u8]) -> [u8; 16] {
    let mut input = md5(&data[..data.len().min(16 * 1024)]).to_vec();
    input.extend_from_slice(&(data.len() as u64).to_le_bytes());
    input.extend_from_slice(name.as_bytes());
    md5(&input)
}

#[test]
fn par2cmdline_packets_parse_to_spec_values() {
    for set in sets() {
        let tmp = set.stage();
        let dir = tmp.path();
        let par2s = files_with_ext(dir, "par2");
        let loaded = RecoverySet::load(&par2s).unwrap();
        assert_eq!(loaded.slice_size, set.slice, "{}", set.name);
        assert_eq!(loaded.files.len(), set.files.len());

        // Set id = MD5 of the main packet body (spec §"Main packet").
        let index = std::fs::read(dir.join(format!("{}.par2", set.name))).unwrap();
        let main = bodies(&index, b"PAR 2.0\0Main\0\0\0\0");
        assert!(!main.is_empty());
        assert_eq!(hex(&md5(main[0])), loaded.set_id.to_string());

        let idx = Par2Index::from_file(&dir.join(format!("{}.par2", set.name))).unwrap();
        assert!(
            idx.creator
                .as_deref()
                .is_some_and(|c| c.contains("par2cmdline")),
            "{:?}",
            idx.creator
        );
        for (name, data) in &set.files {
            let f = idx.files.iter().find(|f| &f.name == name).unwrap();
            assert_eq!(f.size, data.len() as u64);
            assert_eq!(f.crc32, Some(crc32fast::hash(data)), "{name}");
            assert_eq!(f.hash16k, md5(&data[..data.len().min(16 * 1024)]), "{name}");
            assert_eq!(
                f.slice_count,
                Some(data.len().div_ceil(set.slice as usize) as u32)
            );
            let entry = loaded.files.iter().find(|e| &e.name == name).unwrap();
            assert_eq!(entry.md5, md5(data));
            assert_eq!(
                entry.id.to_string(),
                hex(&spec_file_id(name, data)),
                "{name}"
            );
        }

        let total: u32 = par2s
            .iter()
            .map(|p| count_recovery_markers(p).unwrap())
            .sum();
        assert_eq!(total, set.recovery, "{}", set.name);
        let mut exps: Vec<u32> = loaded.recovery.keys().copied().collect();
        exps.sort_unstable();
        assert_eq!(
            exps,
            (set.first_exponent..set.first_exponent + set.recovery).collect::<Vec<_>>()
        );
    }
}

fn recreate(set: &InteropSet, dir: &Path) -> (RecoverySet, BTreeMap<u32, Vec<u8>>) {
    let files: Vec<PathBuf> = set.files.iter().map(|(n, _)| dir.join(n)).collect();
    let out = tempfile::tempdir().unwrap();
    let opts = CreateOptions {
        slices: SliceSpec::Size(set.slice),
        recovery_slices: set.recovery,
        first_exponent: set.first_exponent,
        layout: VolumeLayout::Uniform(1),
        base_dir: Some(dir.to_path_buf()),
        ..Default::default()
    };
    let written = create(&out.path().join("ours.par2"), &files, &opts, &NoProgress).unwrap();
    let ours = RecoverySet::load(&written).unwrap();
    let mut packets = BTreeMap::new();
    for p in &written {
        packets.extend(recovery_packets(p));
    }
    (ours, packets)
}

#[test]
fn creation_is_byte_identical_to_par2cmdline() {
    for set in sets() {
        let tmp = set.stage();
        let dir = tmp.path();
        let theirs = RecoverySet::load(&files_with_ext(dir, "par2")).unwrap();
        let (ours, packets) = recreate(&set, dir);
        assert_eq!(ours.set_id, theirs.set_id, "{}", set.name);
        assert_eq!(ours.files, theirs.files, "{}", set.name);
        let mut expected = BTreeMap::new();
        for p in files_with_ext(dir, "par2") {
            expected.extend(recovery_packets(&p));
        }
        assert_eq!(expected.len(), set.recovery as usize);
        assert_eq!(
            packets.keys().collect::<Vec<_>>(),
            expected.keys().collect::<Vec<_>>()
        );
        assert!(
            packets == expected,
            "{}: recovery data differs from par2cmdline's",
            set.name
        );
    }
}

#[test]
fn par2cmdline_recovery_data_repairs_scattered_damage() {
    let set = InteropSet::multi();
    let tmp = set.stage();
    let dir = tmp.path();
    // Four recovery slices: damage four slices across three files, including
    // the short final slice of the last one.
    let flip = |name: &str, at: &[i64]| {
        let p = dir.join(name);
        let mut d = std::fs::read(&p).unwrap();
        for &a in at {
            let i = if a < 0 { d.len() as i64 + a } else { a } as usize;
            d[i] ^= 0x20;
        }
        std::fs::write(&p, d).unwrap();
    };
    flip("Ünïcødé-archive.part2.rar", &[3, 300]);
    flip("Ünïcødé-archive.part4.rar", &[1000]);
    flip("Ünïcødé-archive.part6.rar", &[-2]);
    let par2s = files_with_ext(dir, "par2");
    let loaded = RecoverySet::load(&par2s).unwrap();
    let extras = candidate_extra_files(&loaded, dir).unwrap();
    let report = verify(
        &loaded,
        dir,
        &extras,
        &VerifyOptions::default(),
        &NoProgress,
    )
    .unwrap();
    assert_eq!(report.blocks_needed, 4);
    repair(&loaded, &report, &RepairOptions::default(), &NoProgress).unwrap();
    for (name, data) in &set.files {
        assert_eq!(&std::fs::read(dir.join(name)).unwrap(), data, "{name}");
    }
}

#[test]
fn par2cmdline_volume_repairs_a_missing_file() {
    let set = InteropSet::single();
    let tmp = set.stage();
    let dir = tmp.path();
    let (name, data) = &set.files[0];
    // Drop the last 3 KiB: three slices lost, five recovery slices on hand.
    let p = dir.join(name);
    std::fs::write(&p, &data[..data.len() - 3 * 1024]).unwrap();
    let loaded = RecoverySet::load(&files_with_ext(dir, "par2")).unwrap();
    let report = verify(&loaded, dir, &[], &VerifyOptions::default(), &NoProgress).unwrap();
    assert!(report.repair_possible(), "{report:#?}");
    repair(&loaded, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(&std::fs::read(&p).unwrap(), data);
}
