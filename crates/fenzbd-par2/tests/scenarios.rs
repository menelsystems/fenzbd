//! Download-shaped scenarios on sets built at test time: misnamed and missing
//! volumes, split files, singular recovery matrices, obfuscated names, and a
//! parser fed damaged or mixed packet streams.
//!
//! Every set here is made by this crate's own creator from generated data;
//! third-party output is covered by `interop.rs`.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use fenzbd_par2::*;
use std::path::{Path, PathBuf};

const MAGIC: &[u8] = b"PAR2\0PKT";

fn index(path: &Path) -> Par2Index {
    Par2Index::from_file(path).unwrap()
}

fn packets(data: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut rest = data;
    while rest.len() >= 64 {
        let len = u64::from_le_bytes(rest[8..16].try_into().unwrap()) as usize;
        out.push(&rest[..len]);
        rest = &rest[len..];
    }
    out
}

fn packet(set_id: &[u8], kind: &[u8; 16], body: &[u8]) -> Vec<u8> {
    let mut body = body.to_vec();
    body.resize(body.len().div_ceil(4) * 4, 0);
    let mut data = set_id.to_vec();
    data.extend_from_slice(kind);
    data.extend_from_slice(&body);
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&(32 + data.len() as u64).to_le_bytes());
    out.extend_from_slice(&md5(&data));
    out.extend_from_slice(&data);
    out
}

fn write_tmp(name: &str, data: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join(name);
    std::fs::write(&p, data).unwrap();
    (dir, p)
}

/// Write `files` into `dir` and create a par2 set over them.
fn build(
    dir: &Path,
    index_name: &str,
    files: &[(&str, Vec<u8>)],
    tweak: impl FnOnce(&mut CreateOptions),
) -> Vec<PathBuf> {
    let paths: Vec<PathBuf> = files
        .iter()
        .map(|(n, d)| {
            let p = dir.join(n);
            std::fs::write(&p, d).unwrap();
            p
        })
        .collect();
    let mut opts = CreateOptions::default();
    tweak(&mut opts);
    create(&dir.join(index_name), &paths, &opts, &NoProgress).unwrap()
}

/// A clean single-file index from par2cmdline: the reference stream that the
/// parser-robustness tests below damage, shift and splice.
fn reference_index() -> Vec<u8> {
    let set = InteropSet::single();
    std::fs::read(set.fixture_dir().join("single.par2")).unwrap()
}

fn reference_name() -> String {
    InteropSet::single().files[0].0.clone()
}

fn assert_reference(idx: &Par2Index) {
    let clean = {
        let (_d, p) = write_tmp("clean.par2", &reference_index());
        index(&p)
    };
    assert_eq!(idx.set_id, clean.set_id);
    assert_eq!(idx.files.len(), 1);
    assert_eq!(idx.files[0].name, reference_name());
    assert_eq!(idx.files[0].crc32, clean.files[0].crc32);
}

#[test]
fn invalid_packet_length_does_not_consume_following_packets() {
    let valid = reference_index();
    for len in [
        0u64,
        4,
        8,
        12,
        16,
        20,
        22,
        24,
        28,
        32,
        60,
        1 << 20,
        1 << 62,
        u64::MAX - 3,
    ] {
        let mut data = MAGIC.to_vec();
        data.extend_from_slice(&len.to_le_bytes());
        data.extend_from_slice(&valid);
        let (_d, p) = write_tmp("malformed.par2", &data);
        assert_reference(&index(&p));
    }
}

#[test]
fn minimum_length_creator_packet_is_accepted() {
    let valid = reference_index();
    let creator = packet(&valid[32..48], b"PAR 2.0\0Creator\0", b"");
    assert_eq!(creator.len(), 64);
    // Put the empty creator after the real one so it is the last seen.
    let (_d, p) = write_tmp("c.par2", &[valid, creator].concat());
    let i = index(&p);
    assert_reference(&i);
    assert!(i.creator.is_some());
}

#[test]
fn packets_are_found_after_garbage_of_any_length() {
    let valid = reference_index();
    for garbage in 1..=16 {
        let mut data = vec![0xA5; garbage];
        data.extend_from_slice(&valid);
        let (_d, p) = write_tmp("shifted.par2", &data);
        assert_reference(&index(&p));
    }
    // A magic straddling the 64 KiB search chunk boundary.
    for offset in [65536 - 8, 65536 - 5, 65536 - 1, 65536, 65536 + 3] {
        let mut data = vec![0u8; offset];
        data.extend_from_slice(&valid);
        let (_d, p) = write_tmp("far.par2", &data);
        assert_reference(&index(&p));
    }
}

#[test]
fn a_damaged_packet_does_not_hide_the_packets_its_length_covers() {
    let valid = reference_index();
    let mut damaged = MAGIC.to_vec();
    damaged.extend_from_slice(&(64 + valid.len() as u64).to_le_bytes());
    damaged.extend_from_slice(&[0u8; 48]);
    let (_d, p) = write_tmp("damaged.par2", &[damaged, valid].concat());
    assert_reference(&index(&p));
}

#[test]
fn corrupted_packets_are_skipped_and_good_copies_used() {
    // Corrupt the first copy of every packet; a second, intact copy follows.
    let valid = reference_index();
    let mut broken = valid.clone();
    for i in (70..broken.len()).step_by(61) {
        broken[i] ^= 0x3C;
    }
    let (_d, p) = write_tmp("twice.par2", &[broken.clone(), valid].concat());
    assert_reference(&index(&p));
    // Alone, the broken copy yields nothing usable.
    let (_d2, p2) = write_tmp("broken.par2", &broken);
    assert!(
        Par2Index::from_file(&p2).map_or(true, |i| i.files.is_empty() || i.slice_size.is_none())
    );
}

#[test]
fn packets_of_another_recovery_set_are_ignored() {
    let valid = reference_index();
    let pk = packets(&valid);
    let main = pk
        .iter()
        .find(|p| &p[48..64] == b"PAR 2.0\0Main\0\0\0\0")
        .unwrap();
    let mut body = 8192u64.to_le_bytes().to_vec();
    body.extend_from_slice(&main[72..]);
    let other = packet(&[0x5A; 16], b"PAR 2.0\0Main\0\0\0\0", &body);
    let (_d, p) = write_tmp("mixed.par2", &[valid, other].concat());
    let i = index(&p);
    assert_reference(&i);
    assert_eq!(i.slice_size, Some(InteropSet::single().slice));
}

#[test]
fn unicode_filename_packet_names_the_file() {
    let valid = reference_index();
    let pk = packets(&valid);
    let desc = pk
        .iter()
        .find(|p| &p[48..64] == b"PAR 2.0\0FileDesc")
        .unwrap();
    let mk = |name: &[u8]| {
        let mut body = desc[64..80].to_vec();
        body.extend_from_slice(name);
        packet(&desc[32..48], b"PAR 2.0\0UniFileN", &body)
    };
    let utf16 = |s: &str| {
        s.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>()
    };

    let (_d, p) = write_tmp(
        "u.par2",
        &[valid.clone(), mk(&utf16("Smörgåsbord menu.bin"))].concat(),
    );
    assert_eq!(index(&p).files[0].name, "Smörgåsbord menu.bin");
    // NFD is normalised to NFC
    let (_d, p) = write_tmp(
        "u.par2",
        &[
            valid.clone(),
            mk(&utf16("Smo\u{308}rga\u{30a}sbord menu.bin")),
        ]
        .concat(),
    );
    assert_eq!(index(&p).files[0].name, "Smörgåsbord menu.bin");
    // Not UTF-16 (a lone surrogate): discarded
    let (_d, p) = write_tmp("u.par2", &[valid.clone(), mk(b"\x00\xdc")].concat());
    assert_eq!(index(&p).files[0].name, reference_name());
}

#[test]
fn checksums_that_do_not_cover_the_file_leave_no_block_geometry() {
    let valid = reference_index();
    let pk = packets(&valid);
    let mut out = Vec::new();
    for p in pk {
        if &p[48..64] == b"PAR 2.0\0IFSC\0\0\0\0" {
            let mut body = p[64..].to_vec();
            body.extend_from_slice(&[0u8; 20]);
            out.extend(packet(&p[32..48], b"PAR 2.0\0IFSC\0\0\0\0", &body));
        } else {
            out.extend_from_slice(p);
        }
    }
    let (_d, p) = write_tmp("extra.par2", &out);
    let i = index(&p);
    assert_eq!(i.files[0].slice_count, None);
    assert_eq!(i.files[0].crc32, None);
    // The full loader refuses such a set.
    assert!(matches!(
        RecoverySet::load(&[p]),
        Err(Error::IncompleteSet(_))
    ));
}

#[test]
fn recovery_blocks_are_counted_at_any_offset() {
    let set = InteropSet::multi();
    let vol = std::fs::read(set.fixture_dir().join("multi.vol3+4.par2")).unwrap();
    for offset in [0usize, 9, 64, 65536 - 61] {
        let mut data = vec![0u8; offset];
        data.extend_from_slice(&vol);
        let (_d, p) = write_tmp("Pack.vol-02.par2", &data);
        assert_eq!(index(&p).recovery_blocks, 4);
        assert_eq!(count_recovery_markers(&p).unwrap(), 4);
        assert!(is_par2_file(&p) == (offset == 0));
    }
    let (_d, p) = write_tmp("v.par2", &vol);
    assert_eq!(index(&p).recovery_exponents, vec![3, 4, 5, 6]);
}

fn par2_and_extras(dir: &Path) -> (RecoverySet, Vec<PathBuf>) {
    let par2s = files_with_ext(dir, "par2");
    let set = RecoverySet::load(&par2s).unwrap();
    let extras = candidate_extra_files(&set, dir).unwrap();
    (set, extras)
}

#[test]
fn rar_set_with_misnamed_damaged_and_missing_volumes_is_repaired() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let originals: Vec<(String, Vec<u8>)> = (1..=6)
        .map(|n| {
            (
                format!("holiday.part{n}.rar"),
                random_bytes(if n == 6 { 2_500 } else { 9_000 }, 40 + n),
            )
        })
        .collect();
    let named: Vec<(&str, Vec<u8>)> = originals
        .iter()
        .map(|(n, d)| (n.as_str(), d.clone()))
        .collect();
    build(dir, "holiday.par2", &named, |o| {
        o.slices = SliceSpec::Size(1_000);
        o.recovery_slices = 12;
        o.layout = VolumeLayout::Doubling;
    });
    // The download went wrong in every way at once: two volumes arrived under
    // other names, one is damaged, one never arrived, and a decoy sits beside.
    std::fs::rename(dir.join("holiday.part3.rar"), dir.join("x7f3k.rar")).unwrap();
    std::fs::rename(dir.join("holiday.part4.rar"), dir.join("holiday.txt")).unwrap();
    let p2 = dir.join("holiday.part2.rar");
    let mut d = std::fs::read(&p2).unwrap();
    d[4_321] ^= 0x80;
    std::fs::write(&p2, d).unwrap();
    std::fs::remove_file(dir.join("holiday.part5.rar")).unwrap();
    std::fs::write(dir.join("decoy.rar"), random_bytes(3_000, 99)).unwrap();

    // Load the index alone first, then add the volumes.
    let mut set = RecoverySet::load(&[dir.join("holiday.par2")]).unwrap();
    assert_eq!(set.recovery_block_count(), 0);
    set.add_files(&files_with_ext(dir, "par2")).unwrap();
    assert_eq!(set.recovery_block_count(), 12);
    assert_eq!(set.files.len(), 6);
    let extras = candidate_extra_files(&set, dir).unwrap();
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert!(!report.is_complete());
    assert!(report.repair_possible(), "{report:#?}");
    let mut renames = report.renames();
    renames.sort();
    assert_eq!(
        renames,
        vec![
            (dir.join("holiday.txt"), dir.join("holiday.part4.rar")),
            (dir.join("x7f3k.rar"), dir.join("holiday.part3.rar")),
        ]
    );

    let outcome = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(outcome.renamed.len(), 2);
    assert!(!outcome.repaired.is_empty());

    let names = listing(dir);
    assert!(names.contains(&"decoy.rar".to_owned()));
    assert!(!names.iter().any(|n| n.contains("fenzbd-par2")));
    for (name, data) in &originals {
        assert_eq!(&std::fs::read(dir.join(name)).unwrap(), data, "{name}");
    }
    let again = verify(&set, dir, &[], &VerifyOptions::default(), &NoProgress).unwrap();
    assert!(again.is_complete(), "{again:#?}");
}

/// One file covered by par2, then cut into numbered pieces and removed.
fn split_set(dir: &Path) -> Vec<u8> {
    let whole = random_bytes(10_500, 7);
    build(
        dir,
        "movie.bin.par2",
        &[("movie.bin", whole.clone())],
        |o| {
            o.slices = SliceSpec::Size(500);
            o.recovery_slices = 5;
            o.layout = VolumeLayout::Uniform(1);
        },
    );
    std::fs::remove_file(dir.join("movie.bin")).unwrap();
    for (i, piece) in whole.chunks(1_000).enumerate() {
        std::fs::write(dir.join(format!("movie.bin.{:03}", i + 1)), piece).unwrap();
    }
    whole
}

#[test]
fn split_pieces_rebuild_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let whole = split_set(dir);
    let (set, extras) = par2_and_extras(dir);
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert_eq!(report.files[0].status, FileStatus::Missing);
    assert_eq!(report.blocks_needed, 0, "{report:#?}");
    let joined = report.extra_files_used();
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].0.len(), 11);

    let outcome = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert!(outcome.renamed.is_empty());
    assert_eq!(outcome.repaired, vec![dir.join("movie.bin")]);
    assert_eq!(std::fs::read(dir.join("movie.bin")).unwrap(), whole);
}

#[test]
fn damaged_and_missing_pieces_use_recovery_blocks() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let whole = split_set(dir);
    let p = dir.join("movie.bin.004");
    let mut d = std::fs::read(&p).unwrap();
    for b in &mut d[200..260] {
        *b = !*b;
    }
    std::fs::write(&p, d).unwrap();
    std::fs::remove_file(dir.join("movie.bin.009")).unwrap();

    let (set, extras) = par2_and_extras(dir);
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert!(report.blocks_needed > 0);
    assert!(report.repair_possible(), "{report:#?}");
    repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(std::fs::read(dir.join("movie.bin")).unwrap(), whole);
}

/// Three 64 byte slices with recovery exponents 0, 21845 and (optionally)
/// 21846; the first and last slice are then zeroed.
///
/// The PAR2 input-slice constants are powers of 2 in GF(2^16): slice 0 uses
/// 2^1 and slice 2 uses 2^4. Raised to 21845 (= 65535 / 3) both give
/// 2^21845, so the rows for exponents 0 and 21845 are linearly dependent
/// over those two slices and cannot solve for them; exponent 21846 can.
fn singular_set(with_spare: bool) -> (tempfile::TempDir, Vec<u8>) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let original = random_bytes(192, 2024);
    let make = |first: u32, count: u32| {
        let work = tempfile::tempdir().unwrap();
        let written = build(
            work.path(),
            "grid.par2",
            &[("grid.bin", original.clone())],
            |o| {
                o.slices = SliceSpec::Size(64);
                o.recovery_slices = count;
                o.first_exponent = first;
                o.layout = VolumeLayout::Uniform(1);
            },
        );
        for p in written {
            std::fs::copy(&p, dir.join(p.file_name().unwrap())).unwrap();
        }
    };
    make(0, 1);
    make(21_845, if with_spare { 2 } else { 1 });
    let mut broken = vec![0u8; 64];
    broken.extend_from_slice(&original[64..128]);
    broken.extend_from_slice(&[0u8; 64]);
    std::fs::write(dir.join("grid.bin"), broken).unwrap();
    (tmp, original)
}

#[test]
fn dependent_recovery_blocks_are_reported_unsolvable() {
    let (tmp, _) = singular_set(false);
    let dir = tmp.path();
    let (set, extras) = par2_and_extras(dir);
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert_eq!(report.blocks_needed, 2);
    assert_eq!(report.blocks_available, 2);
    match repair(&set, &report, &RepairOptions::default(), &NoProgress) {
        Err(Error::Unsolvable { needed, usable }) => assert_eq!((needed, usable), (2, 1)),
        other => panic!("expected Unsolvable, got {other:?}"),
    }
    // Nothing was left behind.
    assert!(!listing(dir).iter().any(|n| n.contains("fenzbd-par2")));
}

#[test]
fn a_spare_recovery_block_solves_it() {
    let (tmp, original) = singular_set(true);
    let dir = tmp.path();
    let (set, extras) = par2_and_extras(dir);
    assert_eq!(
        set.recovery.keys().copied().collect::<Vec<_>>(),
        vec![0, 21845, 21846]
    );
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    let outcome = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(outcome.blocks_used, 2);
    assert_eq!(std::fs::read(dir.join("grid.bin")).unwrap(), original);
}

#[test]
fn accented_file_name_verifies_complete() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    build(
        dir,
        "Ölberg_niño_café.rar.par2",
        &[("Ölberg_niño_café.rar", random_bytes(311, 5))],
        |o| {
            o.slices = SliceSpec::Size(100);
            o.recovery_slices = 1;
        },
    );
    let (set, extras) = par2_and_extras(dir);
    assert_eq!(set.files[0].name, "Ölberg_niño_café.rar");
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert!(report.is_complete(), "{report:#?}");
}

#[test]
fn obfuscated_file_is_found_by_content() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    build(
        dir,
        "names.par2",
        &[("payload.bin", random_bytes(4_000, 77))],
        |o| {
            o.slices = SliceSpec::Size(400_000);
            o.recovery_slices = 0;
        },
    );
    let obfuscated = dir.join("Qm8ZtR2vXc5LpW0nHy4K");
    std::fs::rename(dir.join("payload.bin"), &obfuscated).unwrap();
    let (set, extras) = par2_and_extras(dir);
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert_eq!(report.files[0].status, FileStatus::FoundAs(obfuscated));
    // No recovery slices at all, but a rename needs none.
    assert!(report.repair_possible());
    let out = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(out.renamed.len(), 1);
    assert!(dir.join("payload.bin").exists());
}
