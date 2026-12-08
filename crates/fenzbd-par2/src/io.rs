//! Positional file I/O (thread-safe reads/writes at an offset) and a
//! multi-segment read-only data source used for joined (`.001`, `.002`...) files.

use crate::error::{IoContext, Result};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// `v` as `usize`, saturating (for use with `min` against buffer sizes).
pub(crate) fn sat_usize(v: u64) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

/// Fill `buf` from `file` at `offset`; errors on EOF.
pub(crate) fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match read_at(file, buf, offset) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Write all of `buf` to `file` at `offset`.
pub(crate) fn write_all_at(file: &File, mut buf: &[u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match write_at(file, buf, offset) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                buf = &buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(unix)]
fn write_at(file: &File, buf: &[u8], offset: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::write_at(file, buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

#[cfg(windows)]
fn write_at(file: &File, buf: &[u8], offset: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_write(file, buf, offset)
}

#[derive(Debug)]
struct Segment {
    path: PathBuf,
    file: File,
    start: u64,
    len: u64,
}

/// A read-only byte stream made of one or more files laid end to end.
#[derive(Debug)]
pub(crate) struct Source {
    segments: Vec<Segment>,
    len: u64,
}

impl Source {
    /// Open the files; `expected_lens`, when given, must match the current sizes.
    pub(crate) fn open(paths: &[PathBuf], expected_lens: Option<&[u64]>) -> Result<Self> {
        let mut segments = Vec::with_capacity(paths.len());
        let mut start = 0;
        for (i, path) in paths.iter().enumerate() {
            let file = File::open(path).at(path)?;
            let len = file.metadata().at(path)?.len();
            if let Some(lens) = expected_lens
                && lens.get(i) != Some(&len)
            {
                return Err(crate::Error::StaleReport(path.clone()));
            }
            segments.push(Segment {
                path: path.clone(),
                file,
                start,
                len,
            });
            start += len;
        }
        Ok(Self {
            segments,
            len: start,
        })
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }

    pub(crate) fn first_path(&self) -> &Path {
        self.segments.first().map_or(Path::new(""), |s| &s.path)
    }

    /// Read exactly `buf.len()` bytes at `offset` (must lie within the source).
    pub(crate) fn read_exact_at(&self, buf: &mut [u8], offset: u64) -> Result<()> {
        let mut done = 0usize;
        let mut pos = offset;
        let mut idx = self.segments.partition_point(|s| s.start + s.len <= pos);
        while done < buf.len() {
            let Some(seg) = self.segments.get(idx) else {
                return Err(crate::Error::io(
                    self.first_path(),
                    io::ErrorKind::UnexpectedEof.into(),
                ));
            };
            let within = pos - seg.start;
            let n = sat_usize(seg.len - within).min(buf.len() - done);
            read_exact_at(&seg.file, &mut buf[done..done + n], within).at(&seg.path)?;
            done += n;
            pos += n as u64;
            idx += 1;
        }
        Ok(())
    }

    /// Read `buf.len()` bytes at `offset`, zero-filling from `data_end` (or the
    /// end of the source) onwards.
    pub(crate) fn read_padded(&self, buf: &mut [u8], offset: u64, data_end: u64) -> Result<()> {
        let avail = data_end.min(self.len).saturating_sub(offset);
        let n = sat_usize(avail).min(buf.len());
        self.read_exact_at(&mut buf[..n], offset)?;
        buf[n..].fill(0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_read_as_one_stream() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Vec::new();
        let mut all = Vec::new();
        for (i, len) in [5usize, 0, 7, 3].iter().enumerate() {
            let data: Vec<u8> = (0..*len).map(|b| (i * 50 + b) as u8).collect();
            let p = dir.path().join(format!("f.{i:03}"));
            std::fs::write(&p, &data).unwrap();
            all.extend_from_slice(&data);
            paths.push(p);
        }
        let src = Source::open(&paths, None).unwrap();
        assert_eq!(src.len(), all.len() as u64);
        for start in 0..all.len() {
            for end in start..=all.len() {
                let mut buf = vec![0; end - start];
                src.read_exact_at(&mut buf, start as u64).unwrap();
                assert_eq!(buf, &all[start..end]);
            }
        }
        let mut buf = vec![9u8; 6];
        src.read_padded(&mut buf, 12, 14).unwrap();
        assert_eq!(buf, [all[12], all[13], 0, 0, 0, 0]);
        assert!(Source::open(&paths, Some(&[5, 0, 8, 3])).is_err());
    }
}
