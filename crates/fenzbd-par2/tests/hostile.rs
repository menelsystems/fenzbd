//! Hostile and malformed input: hand-built par2 sets with traversal names,
//! bad sizes, lying lengths and inconsistent ids.

#![allow(clippy::unwrap_used)]

mod common;

use common::*;
use fenzbd_par2::*;
use std::path::{Path, PathBuf};

const MAGIC: &[u8] = b"PAR2\0PKT";
const MAIN: &[u8; 16] = b"PAR 2.0\0Main\0\0\0\0";
const DESC: &[u8; 16] = b"PAR 2.0\0FileDesc";
const IFSC: &[u8; 16] = b"PAR 2.0\0IFSC\0\0\0\0";
const RECV: &[u8; 16] = b"PAR 2.0\0RecvSlic";

fn pkt(set: &[u8; 16], kind: &[u8; 16], body: &[u8]) -> Vec<u8> {
    let mut body = body.to_vec();
    body.resize(body.len().div_ceil(4) * 4, 0);
    let mut data = set.to_vec();
    data.extend_from_slice(kind);
    data.extend_from_slice(&body);
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&(32 + data.len() as u64).to_le_bytes());
    out.extend_from_slice(&md5(&data));
    out.extend_from_slice(&data);
    out
}

/// Parts of a single-file set, so tests can tamper with each.
struct Parts {
    set: [u8; 16],
    file_id: [u8; 16],
    main_body: Vec<u8>,
    desc_body: Vec<u8>,
    ifsc_body: Vec<u8>,
    recv_body: Vec<u8>,
}

/// A set for one file with an exponent-0 (XOR parity) recovery slice.
fn parts(name: &[u8], data: &[u8], slice: u64) -> Parts {
    let s = slice as usize;
    let padded: Vec<Vec<u8>> = data
        .chunks(s)
        .map(|c| {
            let mut v = c.to_vec();
            v.resize(s, 0);
            v
        })
        .collect();
    let md5_16k = md5(&data[..data.len().min(16384)]);
    let mut id_input = md5_16k.to_vec();
    id_input.extend_from_slice(&(data.len() as u64).to_le_bytes());
    id_input.extend_from_slice(name);
    let file_id = md5(&id_input);
    let mut main_body = slice.to_le_bytes().to_vec();
    main_body.extend_from_slice(&1u32.to_le_bytes());
    main_body.extend_from_slice(&file_id);
    let set = md5(&main_body);
    let mut desc_body = file_id.to_vec();
    desc_body.extend_from_slice(&md5(data));
    desc_body.extend_from_slice(&md5_16k);
    desc_body.extend_from_slice(&(data.len() as u64).to_le_bytes());
    desc_body.extend_from_slice(name);
    let mut ifsc_body = file_id.to_vec();
    let mut parity = vec![0u8; s];
    for p in &padded {
        ifsc_body.extend_from_slice(&md5(p));
        ifsc_body.extend_from_slice(&crc32fast::hash(p).to_le_bytes());
        for (a, b) in parity.iter_mut().zip(p) {
            *a ^= b;
        }
    }
    let mut recv_body = 0u32.to_le_bytes().to_vec();
    recv_body.extend_from_slice(&parity);
    Parts {
        set,
        file_id,
        main_body,
        desc_body,
        ifsc_body,
        recv_body,
    }
}

impl Parts {
    fn bytes(&self) -> Vec<u8> {
        [
            pkt(&self.set, MAIN, &self.main_body),
            pkt(&self.set, DESC, &self.desc_body),
            pkt(&self.set, IFSC, &self.ifsc_body),
            pkt(&self.set, RECV, &self.recv_body),
        ]
        .concat()
    }
}

fn write(dir: &Path, name: &str, data: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, data).unwrap();
    p
}

fn all_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.is_dir() {
            out.extend(all_files(&p));
        } else {
            out.push(p);
        }
    }
    out.sort();
    out
}

#[test]
fn hand_built_set_is_valid() {
    let tmp = tempfile::tempdir().unwrap();
    let data = random_bytes(1000, 1);
    let p = parts(b"plain.bin", &data, 128);
    let par2 = write(tmp.path(), "s.par2", &p.bytes());
    write(tmp.path(), "plain.bin", &data);
    let set = RecoverySet::load(&[par2]).unwrap();
    assert_eq!(set.files[0].name, "plain.bin");
    let r = verify(
        &set,
        tmp.path(),
        &[],
        &VerifyOptions::default(),
        &NoProgress,
    )
    .unwrap();
    assert!(r.is_complete());
}

#[test]
fn traversal_names_stay_inside_the_directory_through_repair_and_rename() {
    let outer = tempfile::tempdir().unwrap();
    let job = outer.path().join("job");
    std::fs::create_dir(&job).unwrap();
    let data = random_bytes(1000, 2);
    let p = parts(b"../../etc/evil.bin", &data, 1024);
    let par2 = write(&job, "s.par2", &p.bytes());
    let set = RecoverySet::load(std::slice::from_ref(&par2)).unwrap();
    let target = job.join("etc").join("evil.bin");

    // Missing entirely: rebuilt from the parity slice.
    let r = verify(&set, &job, &[], &VerifyOptions::default(), &NoProgress).unwrap();
    assert_eq!(r.files[0].target, target);
    let out = repair(&set, &r, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(out.repaired, vec![target.clone()]);
    assert_eq!(std::fs::read(&target).unwrap(), data);

    // Misnamed: renamed into place, still inside the job directory.
    std::fs::remove_file(&target).unwrap();
    let stray = write(&job, "random.dat", &data);
    let r = verify(
        &set,
        &job,
        std::slice::from_ref(&stray),
        &VerifyOptions::default(),
        &NoProgress,
    )
    .unwrap();
    assert_eq!(r.files[0].status, FileStatus::FoundAs(stray.clone()));
    let out = repair(&set, &r, &RepairOptions::default(), &NoProgress).unwrap();
    assert_eq!(out.renamed, vec![(stray, target)]);
    for f in all_files(outer.path()) {
        assert!(f.starts_with(&job), "{} escaped", f.display());
    }
}

#[test]
fn zero_and_huge_slice_sizes_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    for slice in [0u64, 2, 1 << 33, u64::MAX - 3] {
        let data = random_bytes(100, 3);
        let mut p = parts(b"a.bin", &data, 4);
        p.main_body[..8].copy_from_slice(&slice.to_le_bytes());
        p.set = md5(&p.main_body);
        let par2 = write(tmp.path(), "s.par2", &p.bytes());
        assert!(
            matches!(RecoverySet::load(&[par2]), Err(Error::NoMainPacket(_))),
            "slice {slice}"
        );
    }
    let f = write(tmp.path(), "x.bin", b"x");
    for s in [0u64, 6, (1 << 32) + 4] {
        let opts = CreateOptions {
            slices: SliceSpec::Size(s),
            ..Default::default()
        };
        assert!(matches!(
            create(
                &tmp.path().join("c.par2"),
                std::slice::from_ref(&f),
                &opts,
                &NoProgress
            ),
            Err(Error::InvalidOptions(_))
        ));
    }
}

#[test]
fn lying_lengths_and_truncation_do_not_hide_packets() {
    let tmp = tempfile::tempdir().unwrap();
    let data = random_bytes(1000, 4);
    let p = parts(b"a.bin", &data, 256);
    let good = p.bytes();
    // A header claiming to span everything, one claiming more than the file,
    // and the last packet cut short.
    let mut evil = MAGIC.to_vec();
    evil.extend_from_slice(&(64 + good.len() as u64).to_le_bytes());
    evil.extend_from_slice(&[0u8; 48]);
    let mut huge = MAGIC.to_vec();
    huge.extend_from_slice(&(u64::MAX / 2).to_le_bytes());
    let mut bytes = [evil, huge, good.clone()].concat();
    bytes.extend_from_slice(&good[..100]);
    let par2 = write(tmp.path(), "s.par2", &bytes);
    let set = RecoverySet::load(&[par2]).unwrap();
    assert_eq!(set.files[0].name, "a.bin");
    assert_eq!(set.recovery_block_count(), 1);
}

#[test]
fn truncated_slice_table_is_an_incomplete_set() {
    let tmp = tempfile::tempdir().unwrap();
    let data = random_bytes(1000, 5);
    let mut p = parts(b"a.bin", &data, 256);
    p.ifsc_body.truncate(16 + 20 * 2);
    let par2 = write(tmp.path(), "s.par2", &p.bytes());
    assert!(matches!(
        RecoverySet::load(&[par2]),
        Err(Error::IncompleteSet(_))
    ));
}

#[test]
fn main_packet_with_no_files() {
    let tmp = tempfile::tempdir().unwrap();
    let mut main_body = 64u64.to_le_bytes().to_vec();
    main_body.extend_from_slice(&0u32.to_le_bytes());
    let set = md5(&main_body);
    let par2 = write(tmp.path(), "s.par2", &pkt(&set, MAIN, &main_body));
    let set = RecoverySet::load(&[par2]).unwrap();
    assert!(set.files.is_empty());
    let r = verify(
        &set,
        tmp.path(),
        &[],
        &VerifyOptions::default(),
        &NoProgress,
    )
    .unwrap();
    assert!(r.is_complete());
    assert_eq!(
        repair(&set, &r, &RepairOptions::default(), &NoProgress).unwrap(),
        RepairOutcome::default()
    );
}

#[test]
fn packets_with_inconsistent_ids_are_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let data = random_bytes(1000, 6);

    // File description whose id is not derived from its contents.
    let mut p = parts(b"a.bin", &data, 256);
    p.desc_body[57] ^= 1; // inside the name
    let par2 = write(tmp.path(), "s.par2", &p.bytes());
    assert!(matches!(
        RecoverySet::load(&[par2]),
        Err(Error::IncompleteSet(_))
    ));

    // Main packet whose MD5 is not the set id.
    let mut p = parts(b"a.bin", &data, 256);
    p.set[0] ^= 1;
    let par2 = write(tmp.path(), "s.par2", &p.bytes());
    assert!(matches!(
        RecoverySet::load(&[par2]),
        Err(Error::NoMainPacket(_))
    ));
    let _ = p.file_id;
}

#[test]
fn the_set_with_most_packets_wins() {
    let tmp = tempfile::tempdir().unwrap();
    let a = parts(b"a.bin", &random_bytes(1000, 7), 256);
    let b = parts(b"b.bin", &random_bytes(1000, 8), 256);
    // One stray packet of set B comes first, then the whole of set A.
    let stray = write(tmp.path(), "stray.par2", &pkt(&b.set, MAIN, &b.main_body));
    let full = write(tmp.path(), "a.par2", &a.bytes());
    let set = RecoverySet::load(&[stray.clone(), full.clone()]).unwrap();
    assert_eq!(set.files[0].name, "a.bin");
    let idx = Par2Index::from_files(&[stray, full]).unwrap();
    assert_eq!(idx.files.len(), 1);
    assert_eq!(idx.files[0].name, "a.bin");
    assert_eq!(idx.recovery_blocks, 1);
}
