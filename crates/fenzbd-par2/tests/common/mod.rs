#![allow(dead_code, unreachable_pub, clippy::unwrap_used)]

use md5::{Digest, Md5};
use std::path::{Path, PathBuf};

pub fn data_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("data")
}

pub fn files_with_ext(dir: &Path, ext: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)))
        .collect();
    v.sort();
    v
}

pub fn listing(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

/// Deterministic pseudo-random bytes.
pub fn random_bytes(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(len);
    out
}

pub fn md5_file(path: &Path) -> [u8; 16] {
    Md5::digest(std::fs::read(path).unwrap()).into()
}

pub fn md5(data: &[u8]) -> [u8; 16] {
    Md5::digest(data).into()
}

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Source files of an interop set: the par2 files in
/// `tests/data/par2cmdline/<name>/` were produced by running par2cmdline over
/// exactly these bytes (see `regenerate_par2cmdline_fixtures` in `interop.rs`).
pub struct InteropSet {
    /// Fixture folder name.
    pub name: &'static str,
    /// Source files, in the order passed to par2cmdline.
    pub files: Vec<(String, Vec<u8>)>,
    /// par2cmdline arguments that come before the archive name.
    pub par2_args: &'static [&'static str],
    /// Slice size, first exponent and recovery slice count of the set.
    pub slice: u64,
    pub first_exponent: u32,
    pub recovery: u32,
}

impl InteropSet {
    /// One 23 456 byte file, 1 KiB slices, five recovery slices spread
    /// one per volume file.
    pub fn single() -> Self {
        Self {
            name: "single",
            files: vec![("lone-sample.bin".to_owned(), random_bytes(23_456, 0x51))],
            par2_args: &["-s1024", "-c5", "-f0", "-u", "-n5"],
            slice: 1024,
            first_exponent: 0,
            recovery: 5,
        }
    }

    /// Six files with non-ASCII names and 52 byte slices (about 1 800 input
    /// slices), recovery exponents 3..=6 in a single volume file.
    pub fn multi() -> Self {
        let mut files: Vec<(String, Vec<u8>)> = (1..=5)
            .map(|n| {
                (
                    format!("Ünïcødé-archive.part{n}.rar"),
                    random_bytes(18_000 + n * 7, 0x100 + n as u64),
                )
            })
            .collect();
        files.push((
            "Ünïcødé-archive.part6.rar".to_owned(),
            random_bytes(1_337, 0x1FF),
        ));
        Self {
            name: "multi",
            files,
            par2_args: &["-s52", "-c4", "-f3", "-n1"],
            slice: 52,
            first_exponent: 3,
            recovery: 4,
        }
    }

    /// Write the source files into `dir` and return their paths.
    pub fn write_sources(&self, dir: &Path) -> Vec<PathBuf> {
        self.files
            .iter()
            .map(|(name, data)| {
                let p = dir.join(name);
                std::fs::write(&p, data).unwrap();
                p
            })
            .collect()
    }

    /// Committed par2cmdline output for this set.
    pub fn fixture_dir(&self) -> PathBuf {
        data_dir().join("par2cmdline").join(self.name)
    }

    /// Fresh temp dir with the sources and the par2cmdline files.
    pub fn stage(&self) -> tempfile::TempDir {
        let tmp = tempfile::tempdir().unwrap();
        self.write_sources(tmp.path());
        for entry in std::fs::read_dir(self.fixture_dir()).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), tmp.path().join(entry.file_name())).unwrap();
        }
        tmp
    }
}
