//! Native (in-process) extraction of zip and 7z archives into a staging directory.

use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sevenz_rust2::{ArchiveReader, Password};
use zip::ZipArchive;
use zip::result::ZipError;

use crate::detect::ArchiveSet;
use crate::error::ExtractError;
use crate::options::{ExtractOptions, Progress};
use crate::stage::safe_join;

/// Entries written by one attempt: `rel` paths inside the stage.
pub(crate) type Written = Vec<PathBuf>;

/// Copy `src` to a new file at `target`, polling the cancel flag between chunks.
/// Read errors are returned separately from write errors so callers can classify them.
///
/// Returns the number of bytes copied and their CRC-32, so callers can verify decoders that
/// end a stream early or silently yield garbage (a wrong 7z key can decode to an empty stream).
fn copy_entry(
    src: &mut dyn Read,
    target: &Path,
    opts: &ExtractOptions,
) -> Result<(u64, u32), CopyError> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(CopyError::Write)?;
    }
    let mut out = File::create(target).map_err(CopyError::Write)?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    let mut crc = crc32fast::Hasher::new();
    loop {
        if opts.is_cancelled() {
            return Err(CopyError::Cancelled);
        }
        let n = match src.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(CopyError::Read(e)),
        };
        out.write_all(&buf[..n]).map_err(CopyError::Write)?;
        crc.update(&buf[..n]);
        total += n as u64;
    }
    out.flush().map_err(CopyError::Write)?;
    Ok((total, crc.finalize()))
}

enum CopyError {
    Read(io::Error),
    Write(io::Error),
    Cancelled,
}

// ---------------------------------------------------------------------------------------
// zip
// ---------------------------------------------------------------------------------------

fn zip_err(e: ZipError) -> ExtractError {
    match e {
        ZipError::InvalidPassword => ExtractError::WrongPassword,
        ZipError::UnsupportedArchive(m) if m == ZipError::PASSWORD_REQUIRED => {
            ExtractError::WrongPassword
        }
        ZipError::UnsupportedArchive(m) => ExtractError::Unsupported(m.to_string()),
        ZipError::Io(e) => e.into(),
        other => ExtractError::Corrupt(other.to_string()),
    }
}

pub(crate) fn extract_zip(
    set: &ArchiveSet,
    stage: &Path,
    password: Option<&str>,
    opts: &ExtractOptions,
    encrypted: &mut bool,
) -> Result<Written, ExtractError> {
    let [volume] = set.volumes.as_slice() else {
        return Err(ExtractError::Unsupported(
            "split (multi-segment) zip archives".into(),
        ));
    };
    let mut archive = ZipArchive::new(BufReader::new(File::open(volume)?)).map_err(zip_err)?;
    let mut written = Vec::new();
    for i in 0..archive.len() {
        opts.check_cancel()?;
        if archive.by_index_raw(i).map_err(zip_err)?.encrypted() {
            *encrypted = true;
        }
        let mut entry = match password {
            Some(p) => archive.by_index_decrypt(i, p.as_bytes()),
            None => archive.by_index(i),
        }
        .map_err(zip_err)?;
        let name = entry.name().to_owned();
        let Some(target) = safe_join(stage, &name) else {
            return Err(ExtractError::PathTraversal { entry: name });
        };
        // Windows tools write backslash separators, so a trailing one marks a directory too.
        if entry.is_dir() || name.ends_with(['/', '\\']) {
            fs::create_dir_all(&target)?;
            continue;
        }
        if entry.is_symlink() {
            tracing::warn!(entry = %name, "skipping symlink in zip");
            continue;
        }
        let mode = entry.unix_mode();
        let entry_encrypted = entry.encrypted();
        match copy_entry(&mut entry, &target, opts) {
            Ok(_) => {}
            Err(CopyError::Cancelled) => return Err(ExtractError::Cancelled),
            Err(CopyError::Write(e)) => return Err(e.into()),
            // ZipCrypto's 1-byte check lets ~1/256 wrong passwords through; they then fail
            // inflate or the CRC. On an encrypted entry that means a wrong password.
            Err(CopyError::Read(e))
                if entry_encrypted && e.kind() == io::ErrorKind::InvalidData =>
            {
                return Err(ExtractError::WrongPassword);
            }
            // Bad checksum on a plain entry.
            Err(CopyError::Read(e)) if e.kind() == io::ErrorKind::InvalidData => {
                return Err(ExtractError::CrcError { file: name });
            }
            Err(CopyError::Read(e)) => return Err(e.into()),
        }
        #[cfg(unix)]
        if let Some(mode) = mode {
            use std::os::unix::fs::PermissionsExt;
            // Keep permission (and exec) bits but never lock ourselves out of the file.
            fs::set_permissions(&target, fs::Permissions::from_mode((mode & 0o777) | 0o600))?;
        }
        #[cfg(not(unix))]
        let _ = mode;
        let rel = target
            .strip_prefix(stage)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        opts.emit(&Progress::File { path: rel.clone() });
        written.push(rel);
    }
    Ok(written)
}

// ---------------------------------------------------------------------------------------
// 7z
// ---------------------------------------------------------------------------------------

/// Presents the volumes of a `.7z.001` series as one seekable stream.
#[derive(Debug)]
struct MultiVolumeReader {
    files: Vec<File>,
    /// Start offset of each file in the logical stream; last element is the total length.
    starts: Vec<u64>,
    pos: u64,
}

impl MultiVolumeReader {
    fn open(paths: &[PathBuf]) -> io::Result<Self> {
        let mut files = Vec::with_capacity(paths.len());
        let mut starts = Vec::with_capacity(paths.len() + 1);
        let mut total = 0u64;
        for p in paths {
            let f = File::open(p)?;
            starts.push(total);
            total += f.metadata()?.len();
            files.push(f);
        }
        starts.push(total);
        Ok(Self {
            files,
            starts,
            pos: 0,
        })
    }

    fn len(&self) -> u64 {
        self.starts.last().copied().unwrap_or(0)
    }
}

impl Read for MultiVolumeReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len() || buf.is_empty() {
            return Ok(0);
        }
        // Index of the file containing `pos`.
        let idx = self.starts.partition_point(|&s| s <= self.pos) - 1;
        let idx = idx.min(self.files.len() - 1);
        let offset = self.pos - self.starts[idx];
        let remaining_in_file = self.starts[idx + 1] - self.pos;
        let want = buf
            .len()
            .min(usize::try_from(remaining_in_file).unwrap_or(usize::MAX));
        let file = &mut self.files[idx];
        file.seek(SeekFrom::Start(offset))?;
        let n = file.read(&mut buf[..want])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for MultiVolumeReader {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        let new = match from {
            SeekFrom::Start(n) => i128::from(n),
            SeekFrom::End(d) => i128::from(self.len()) + i128::from(d),
            SeekFrom::Current(d) => i128::from(self.pos) + i128::from(d),
        };
        if new < 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "seek before start",
            ));
        }
        self.pos = u64::try_from(new).unwrap_or(u64::MAX);
        Ok(self.pos)
    }
}

fn sz_err(e: sevenz_rust2::Error, encrypted: bool, has_password: bool) -> ExtractError {
    use sevenz_rust2::Error as E;
    match e {
        E::PasswordRequired | E::MaybeBadPassword(_) => ExtractError::WrongPassword,
        E::Io(io, _) | E::FileOpen(io, _) if super::error::is_disk_full(&io) => {
            ExtractError::DiskFull
        }
        E::ChecksumVerificationFailed | E::NextHeaderCrcMismatch if encrypted && has_password => {
            ExtractError::WrongPassword
        }
        // Decrypting with the wrong key yields garbage, which then fails to decode.
        E::Io(io, _) if encrypted && is_decode_failure(&io) => ExtractError::WrongPassword,
        E::ChecksumVerificationFailed => ExtractError::CrcError {
            file: String::new(),
        },
        E::Io(io, _) | E::FileOpen(io, _) => ExtractError::Io(io),
        E::UnsupportedCompressionMethod(m) => {
            ExtractError::Unsupported(format!("7z compression method {m}"))
        }
        E::Unsupported(m) | E::Other(m) => ExtractError::Corrupt(m.into_owned()),
        other => ExtractError::Corrupt(other.to_string()),
    }
}

/// Whether an error from the 7z decoder pipeline is a *data* problem (bad checksum, invalid
/// or truncated compressed stream, which is what decrypting with a wrong key produces) as
/// opposed to a genuine I/O failure, which always carries an OS error code.
fn is_decode_failure(e: &io::Error) -> bool {
    e.raw_os_error().is_none()
}

/// Whether the 7z error chain wraps a CRC failure.
fn io_is_checksum(e: &io::Error) -> bool {
    e.get_ref()
        .and_then(|inner| inner.downcast_ref::<sevenz_rust2::Error>())
        .is_some_and(|inner| matches!(inner, sevenz_rust2::Error::ChecksumVerificationFailed))
}

pub(crate) fn extract_sevenz(
    set: &ArchiveSet,
    stage: &Path,
    password: Option<&str>,
    opts: &ExtractOptions,
    encrypted_out: &mut bool,
) -> Result<Written, ExtractError> {
    let reader = MultiVolumeReader::open(&set.volumes)?;
    let pw = password.map_or_else(Password::empty, Password::new);
    let has_password = password.is_some();
    let mut archive =
        ArchiveReader::new(reader, pw).map_err(|e| sz_err(e, has_password, has_password))?;
    let encrypted = archive.archive().blocks.iter().any(|b| {
        b.coders
            .iter()
            .any(|c| c.encoder_method_id() == sevenz_rust2::EncoderMethod::ID_AES256_SHA256)
    });

    *encrypted_out = encrypted;
    let mut written: Written = Vec::new();
    let mut failure: Option<ExtractError> = None;
    let result = archive.for_each_entries(|entry, reader| {
        if let Err(e) = opts.check_cancel() {
            failure = Some(e);
            return Err(sevenz_rust2::Error::Other("aborted".into()));
        }
        if entry.is_anti_item() {
            return Ok(true);
        }
        let name = entry.name();
        let Some(target) = safe_join(stage, name) else {
            failure = Some(ExtractError::PathTraversal {
                entry: name.to_owned(),
            });
            return Err(sevenz_rust2::Error::Other("unsafe path".into()));
        };
        if entry.is_directory() {
            fs::create_dir_all(&target)?;
            return Ok(true);
        }
        match copy_entry(reader, &target, opts) {
            Ok((len, crc)) => {
                // The decoder may stop early or yield garbage without erroring (a wrong key
                // can decode to an empty LZMA2 stream), so verify size and CRC ourselves.
                let bad_crc = entry.has_crc && u64::from(crc) != entry.crc;
                if len != entry.size() || bad_crc {
                    failure = Some(if encrypted {
                        ExtractError::WrongPassword
                    } else {
                        ExtractError::CrcError {
                            file: name.to_owned(),
                        }
                    });
                    return Err(sevenz_rust2::Error::Other("size or crc mismatch".into()));
                }
            }
            Err(CopyError::Cancelled) => {
                failure = Some(ExtractError::Cancelled);
                return Err(sevenz_rust2::Error::Other("aborted".into()));
            }
            Err(CopyError::Write(e)) => {
                failure = Some(e.into());
                return Err(sevenz_rust2::Error::Other("write failed".into()));
            }
            Err(CopyError::Read(e)) => {
                // On an encrypted archive a data error means the key was wrong (also when
                // no password was given); real I/O errors stay I/O errors.
                failure = Some(
                    if encrypted && (io_is_checksum(&e) || is_decode_failure(&e)) {
                        ExtractError::WrongPassword
                    } else if io_is_checksum(&e) || e.kind() == io::ErrorKind::InvalidData {
                        ExtractError::CrcError {
                            file: name.to_owned(),
                        }
                    } else {
                        e.into()
                    },
                );
                return Err(sevenz_rust2::Error::Other("read failed".into()));
            }
        }
        let rel = target
            .strip_prefix(stage)
            .map(Path::to_path_buf)
            .unwrap_or_default();
        opts.emit(&Progress::File { path: rel.clone() });
        written.push(rel);
        Ok(true)
    });
    if let Some(f) = failure {
        return Err(f);
    }
    result.map_err(|e| sz_err(e, encrypted, true))?;
    Ok(written)
}
