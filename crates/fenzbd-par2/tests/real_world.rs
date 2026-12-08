//! Tests against par2 files made by QuickPar and par2cmdline (fixtures from the
//! sabnzbd test suite), ported from tests/test_par2file.py and the par2 repair
//! cases of tests/test_newsunpack.py.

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

fn basic_16k() -> Vec<u8> {
    std::fs::read(data_dir().join("basic_16k.par2")).unwrap()
}

fn assert_basic_16k(idx: &Par2Index) {
    assert_eq!(idx.set_id.to_string(), "69af2273e8fa0b4d811b56d02a9c4b59");
    assert_eq!(idx.files.len(), 1);
    assert_eq!(idx.files[0].name, "rss_feed_test.xml");
}

fn write_tmp(name: &str, data: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join(name);
    std::fs::write(&p, data).unwrap();
    (dir, p)
}

#[test]
fn parse_par2_file_values_match_sabnzbd() {
    let i = index(&data_dir().join("deobfuscate_filenames").join("rename.par2"));
    assert_eq!(i.set_id.to_string(), "7e926efb97172cbcff9a5b32a6a4df55");
    assert_eq!(i.creator.as_deref(), Some("QuickPar 0.9"));
    let f = &i.files[0];
    assert_eq!(f.name, "random.bin");
    assert_eq!(
        f.hash16k,
        *b"\xbf\xe0\xe4\x10\xa2#\xf5\xbeN\x7f2\xe5\x9e\xdd\t\x03"
    );
    assert_eq!(f.crc32, Some(787_459_617));
    assert_eq!(f.size, 5120);
    assert_eq!(i.slice_size, Some(384_000));
    assert_eq!(f.slice_count, Some(1));

    let i = index(
        &data_dir()
            .join("test_win_unicode")
            .join("frènch_german_demö.rar.vol0+1.par2"),
    );
    assert_eq!(i.set_id.to_string(), "3ec589bd15a161194e2ec6b8189ec403");
    assert_eq!(i.files[0].name, "frènch_german_demö.rar");
    assert_eq!(i.files[0].crc32, Some(13_964_116));
    assert_eq!(i.files[0].size, 153);
    assert_eq!(i.slice_size, Some(156));
    assert_eq!(i.recovery_blocks, 1);

    let i = index(&data_dir().join("unicode_rar").join("我喜欢编程.par2"));
    assert_eq!(i.set_id.to_string(), "a96d3f9c00d63653d8e2cc171e8c5384");
    assert_eq!(
        i.creator.as_deref(),
        Some("Created by par2cmdline version 0.8.1.")
    );
    assert_eq!(i.slice_size, Some(52));
    let names: Vec<&str> = i.files.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        (1..=6)
            .map(|n| format!("我喜欢编程.part{n}.rar"))
            .collect::<Vec<_>>()
    );
    let expect = [
        (20480, 3_178_523_720u32, 394),
        (20480, 1_866_884_676, 394),
        (20480, 2_849_562_011, 394),
        (20480, 3_954_002_734, 394),
        (20480, 4_287_933_540, 394),
        (1191, 251_711_255, 23),
    ];
    for (f, (size, crc, count)) in i.files.iter().zip(expect) {
        assert_eq!(
            (f.size, f.crc32, f.slice_count),
            (size, Some(crc), Some(count))
        );
    }
    assert_eq!(i.recovery_blocks, 0);

    let i = index(&data_dir().join("basic_16k.par2"));
    assert_basic_16k(&i);
    assert_eq!(i.files[0].crc32, Some(1_157_097_199));
    assert_eq!(i.files[0].size, 17803);
    assert_eq!(
        i.unique_hash16k()
            .get(b"'ky\xd7\xd1\xd3wF\xed\x9c\xf7\x9b\x90\x93\x106"),
        Some(&"rss_feed_test.xml")
    );
}

#[test]
fn invalid_packet_length_does_not_consume_following_packets() {
    let valid = basic_16k();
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
        assert_basic_16k(&index(&p));
    }
}

#[test]
fn minimum_length_creator_packet_is_accepted() {
    let valid = basic_16k();
    let creator = packet(&valid[32..48], b"PAR 2.0\0Creator\0", b"");
    assert_eq!(creator.len(), 64);
    let (_d, p) = write_tmp("c.par2", &[creator, valid].concat());
    let i = index(&p);
    assert_basic_16k(&i);
    assert_eq!(i.creator.as_deref(), Some(""));
}

#[test]
fn packets_are_found_after_garbage_of_any_length() {
    let valid = basic_16k();
    for garbage in 1..=16 {
        let mut data = vec![0xFF; garbage];
        data.extend_from_slice(&valid);
        let (_d, p) = write_tmp("shifted.par2", &data);
        assert_basic_16k(&index(&p));
    }
    // A magic straddling the 64 KiB search chunk boundary.
    for offset in [65536 - 8, 65536 - 4, 65536 - 1, 65536] {
        let mut data = vec![0u8; offset];
        data.extend_from_slice(&valid);
        let (_d, p) = write_tmp("far.par2", &data);
        assert_basic_16k(&index(&p));
    }
}

#[test]
fn a_damaged_packet_does_not_hide_the_packets_its_length_covers() {
    let valid = basic_16k();
    let mut damaged = MAGIC.to_vec();
    damaged.extend_from_slice(&(64 + valid.len() as u64).to_le_bytes());
    damaged.extend_from_slice(&[0u8; 48]);
    let (_d, p) = write_tmp("damaged.par2", &[damaged, valid].concat());
    assert_basic_16k(&index(&p));
}

#[test]
fn corrupted_packets_are_skipped_and_good_copies_used() {
    // Corrupt the first copy of every packet; a second, intact copy follows.
    let valid = basic_16k();
    let mut broken = valid.clone();
    for i in (70..broken.len()).step_by(97) {
        broken[i] ^= 0x55;
    }
    let (_d, p) = write_tmp("twice.par2", &[broken.clone(), valid].concat());
    let i = index(&p);
    assert_basic_16k(&i);
    assert_eq!(i.files[0].crc32, Some(1_157_097_199));
    // Alone, the broken copy yields nothing usable.
    let (_d2, p2) = write_tmp("broken.par2", &broken);
    assert!(
        Par2Index::from_file(&p2).map_or(true, |i| i.files.is_empty() || i.slice_size.is_none())
    );
}

#[test]
fn packets_of_another_recovery_set_are_ignored() {
    let valid = basic_16k();
    let pk = packets(&valid);
    let main = pk
        .iter()
        .find(|p| &p[48..64] == b"PAR 2.0\0Main\0\0\0\0")
        .unwrap();
    let mut body = 4096u64.to_le_bytes().to_vec();
    body.extend_from_slice(&main[72..]);
    let other = packet(&[0x11; 16], b"PAR 2.0\0Main\0\0\0\0", &body);
    let (_d, p) = write_tmp("mixed.par2", &[valid, other].concat());
    let i = index(&p);
    assert_basic_16k(&i);
    assert_eq!(i.slice_size, Some(384_000));
}

#[test]
fn unicode_filename_packet_names_the_file() {
    let valid = basic_16k();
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
        &[valid.clone(), mk(&utf16("Café feed.xml"))].concat(),
    );
    assert_eq!(index(&p).files[0].name, "Café feed.xml");
    // NFD is normalised to NFC
    let (_d, p) = write_tmp(
        "u.par2",
        &[valid.clone(), mk(&utf16("Cafe\u{301} feed.xml"))].concat(),
    );
    assert_eq!(index(&p).files[0].name, "Café feed.xml");
    // Not UTF-16: discarded
    let (_d, p) = write_tmp("u.par2", &[valid.clone(), mk(b"\x00\xd8")].concat());
    assert_eq!(index(&p).files[0].name, "rss_feed_test.xml");
}

#[test]
fn checksums_that_do_not_cover_the_file_leave_no_block_geometry() {
    let valid = basic_16k();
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
    let vol = std::fs::read(
        data_dir()
            .join("unicode_rar")
            .join("我喜欢编程.vol002+04.par2"),
    )
    .unwrap();
    for offset in [0usize, 12, 68, 65536 - 60] {
        let mut data = vec![0u8; offset];
        data.extend_from_slice(&vol);
        let (_d, p) = write_tmp("Release.vol-03.par2", &data);
        assert_eq!(index(&p).recovery_blocks, 4);
        assert_eq!(count_recovery_markers(&p).unwrap(), 4);
        assert!(is_par2_file(&p) == (offset == 0));
    }
    assert_eq!(
        index(
            &data_dir()
                .join("unicode_rar")
                .join("我喜欢编程.vol002+04.par2")
        )
        .recovery_exponents,
        vec![2, 3, 4, 5]
    );
}

fn par2_and_extras(dir: &Path) -> (RecoverySet, Vec<PathBuf>) {
    let par2s = files_with_ext(dir, "par2");
    let set = RecoverySet::load(&par2s).unwrap();
    let extras = candidate_extra_files(&set, dir).unwrap();
    (set, extras)
}

#[test]
fn basic_set_with_misnamed_damaged_and_missing_files_is_repaired() {
    let tmp = stage("basic");
    let dir = tmp.path();
    // Load the index first, like sabnzbd does.
    let mut set = RecoverySet::load(&[dir.join("par2test.par2")]).unwrap();
    assert_eq!(set.recovery_block_count(), 0);
    set.add_files(&files_with_ext(dir, "par2")).unwrap();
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
            (dir.join("foorbar.rar"), dir.join("par2test.part3.rar")),
            (
                dir.join("stillrarbutnotagoodname.txt"),
                dir.join("par2test.part4.rar")
            ),
        ]
    );

    let outcome = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(outcome.renamed.len(), 2);
    assert!(!outcome.repaired.is_empty());

    let names = listing(dir);
    for n in 1..=6 {
        assert!(
            names.contains(&format!("par2test.part{n}.rar")),
            "{names:?}"
        );
    }
    assert!(names.contains(&"notarealfile.rar".to_owned()));
    assert!(!names.iter().any(|n| n.contains("fenzbd-par2")));

    let again = verify(&set, dir, &[], &VerifyOptions::default(), &NoProgress).unwrap();
    assert!(again.is_complete(), "{again:#?}");
    for f in &set.files {
        assert_eq!(md5_file(&dir.join(&f.name)), f.md5, "{}", f.name);
    }
}

#[test]
fn filejoin_rebuilds_the_file_from_its_pieces() {
    let tmp = stage("filejoin");
    let dir = tmp.path();
    let (set, extras) = par2_and_extras(dir);
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert_eq!(report.files[0].status, FileStatus::Missing);
    assert_eq!(report.blocks_needed, 0, "{report:#?}");
    let joined = report.extra_files_used();
    assert_eq!(joined.len(), 1);
    assert_eq!(joined[0].0.len(), 11);

    let outcome = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert!(outcome.renamed.is_empty());
    assert_eq!(outcome.repaired, vec![dir.join("par2test.bin")]);
    assert_eq!(md5_file(&dir.join("par2test.bin")), set.files[0].md5);
}

#[test]
fn broken_filejoin_uses_recovery_blocks() {
    let tmp = stage("filejoin");
    let dir = tmp.path();
    // Damage one piece and remove another.
    let p5 = dir.join("par2test.bin.005");
    let mut d = std::fs::read(&p5).unwrap();
    for b in &mut d[1000..1100] {
        *b ^= 0xFF;
    }
    std::fs::write(&p5, d).unwrap();
    std::fs::remove_file(dir.join("par2test.bin.010")).unwrap();

    let (set, extras) = par2_and_extras(dir);
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert!(report.blocks_needed > 0);
    assert!(report.repair_possible(), "{report:#?}");
    repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(md5_file(&dir.join("par2test.bin")), set.files[0].md5);
}

fn stage_unsolvable(with_spare: bool) -> (tempfile::TempDir, Vec<u8>) {
    let tmp = stage("unsolvable");
    if !with_spare {
        std::fs::remove_file(tmp.path().join("unsolvable.vol21846+1.par2")).unwrap();
    }
    let datafile = tmp.path().join("unsolvable.bin");
    let original = std::fs::read(&datafile).unwrap();
    let mut broken = vec![0u8; 64];
    broken.extend_from_slice(&original[64..128]);
    broken.extend_from_slice(&[0u8; 64]);
    std::fs::write(&datafile, broken).unwrap();
    (tmp, original)
}

#[test]
fn dependent_recovery_blocks_are_reported_unsolvable() {
    let (tmp, _) = stage_unsolvable(false);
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
    let (tmp, original) = stage_unsolvable(true);
    let dir = tmp.path();
    let (set, extras) = par2_and_extras(dir);
    assert_eq!(
        set.recovery.keys().copied().collect::<Vec<_>>(),
        vec![0, 21845, 21846]
    );
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    let outcome = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(outcome.blocks_used, 2);
    assert_eq!(std::fs::read(dir.join("unsolvable.bin")).unwrap(), original);
}

#[test]
fn win_unicode_set_verifies_complete() {
    let tmp = stage("test_win_unicode");
    let dir = tmp.path();
    let (set, extras) = par2_and_extras(dir);
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert!(report.is_complete(), "{report:#?}");
}

#[test]
fn obfuscated_file_is_found_by_content() {
    let tmp = stage("deobfuscate_filenames");
    let dir = tmp.path();
    let (set, extras) = par2_and_extras(dir);
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert_eq!(
        report.files[0].status,
        FileStatus::FoundAs(dir.join("E0CcYdGDFbeCAsT3LoID"))
    );
    // rename.par2 has no recovery slices, but a rename needs none.
    assert!(report.repair_possible());
    let out = repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(out.renamed.len(), 1);
    assert!(dir.join("random.bin").exists());
}

/// Recovery packets of a par2 file by exponent.
fn recovery_packets(path: &Path) -> std::collections::BTreeMap<u32, Vec<u8>> {
    let data = std::fs::read(path).unwrap();
    let mut out = std::collections::BTreeMap::new();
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

fn recreate(
    dir: &Path,
    files: &[PathBuf],
    slice: u64,
    first: u32,
    count: u32,
) -> (RecoverySet, std::collections::BTreeMap<u32, Vec<u8>>) {
    let out = tempfile::tempdir().unwrap();
    let opts = CreateOptions {
        slices: SliceSpec::Size(slice),
        recovery_slices: count,
        first_exponent: first,
        layout: VolumeLayout::Uniform(1),
        base_dir: Some(dir.to_path_buf()),
        ..Default::default()
    };
    let written = create(&out.path().join("ours.par2"), files, &opts, &NoProgress).unwrap();
    let set = RecoverySet::load(&written).unwrap();
    let mut packets = std::collections::BTreeMap::new();
    for p in &written {
        packets.extend(recovery_packets(p));
    }
    (set, packets)
}

#[test]
fn creation_is_byte_identical_to_quickpar() {
    // Rebuild par2test.bin from its pieces and recreate the QuickPar set.
    let tmp = stage("filejoin");
    let dir = tmp.path();
    let mut joined = Vec::new();
    for n in 1..=11 {
        joined.extend(std::fs::read(dir.join(format!("par2test.bin.{n:03}"))).unwrap());
    }
    let target = dir.join("par2test.bin");
    std::fs::write(&target, &joined).unwrap();
    let theirs = RecoverySet::load(&files_with_ext(dir, "par2")).unwrap();
    let (ours, packets) = recreate(dir, &[target], theirs.slice_size, 0, 5);
    assert_eq!(ours.set_id, theirs.set_id);
    assert_eq!(ours.files, theirs.files);
    let mut expected = std::collections::BTreeMap::new();
    for p in files_with_ext(dir, "par2") {
        expected.extend(recovery_packets(&p));
    }
    assert_eq!(expected.len(), 5);
    assert!(packets == expected, "recovery data differs from QuickPar's");
}

#[test]
fn creation_is_byte_identical_to_par2cmdline() {
    // Six files, 2000+ input slices: exercises file ordering and the input
    // slice constants well beyond the first few.
    let dir = data_dir().join("unicode_rar");
    let files: Vec<PathBuf> = (1..=6)
        .map(|n| dir.join(format!("我喜欢编程.part{n}.rar")))
        .collect();
    let theirs = RecoverySet::load(&files_with_ext(&dir, "par2")).unwrap();
    assert_eq!(theirs.source_block_count(), 5 * 394 + 23);
    let (ours, packets) = recreate(&dir, &files, 52, 2, 4);
    assert_eq!(ours.set_id, theirs.set_id);
    assert_eq!(ours.files, theirs.files);
    let expected = recovery_packets(&dir.join("我喜欢编程.vol002+04.par2"));
    assert_eq!(
        packets.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>()
    );
    assert!(
        packets == expected,
        "recovery data differs from par2cmdline's"
    );
}

#[test]
fn par2cmdline_set_repairs_many_missing_slices() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let src = data_dir().join("unicode_rar");
    for e in std::fs::read_dir(&src).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), dir.join(e.file_name())).unwrap();
    }
    // Four recovery slices (exponents 2..5): lose four slices across three
    // files, in non-zero data (the archives are mostly zeros, which have twins).
    let flip = |name: &str, at: &[i64]| {
        let p = dir.join(name);
        let mut d = std::fs::read(&p).unwrap();
        for &a in at {
            let i = if a < 0 { d.len() as i64 + a } else { a } as usize;
            d[i] ^= 1;
        }
        std::fs::write(&p, d).unwrap();
    };
    flip("我喜欢编程.part1.rar", &[5, 60]);
    flip("我喜欢编程.part2.rar", &[5]);
    flip("我喜欢编程.part6.rar", &[-1]); // the short final slice
    let (set, extras) = par2_and_extras(dir);
    let report = verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress).unwrap();
    assert_eq!(report.blocks_needed, 4);
    repair(&set, &report, &RepairOptions::default(), &NoProgress).unwrap();
    for f in &set.files {
        assert_eq!(
            md5_file(&dir.join(&f.name)),
            md5_file(&src.join(&f.name)),
            "{}",
            f.name
        );
    }
}
