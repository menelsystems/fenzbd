//! 7z fixture writer.

use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};

use sevenz_rust2::encoder_options::AesEncoderOptions;
use sevenz_rust2::{ArchiveEntry, ArchiveWriter, EncoderMethod, Password};

/// Write a 7z archive (LZMA2). With `password` the content is AES-256 encrypted, and with
/// `encrypt_headers` the file names are hidden too.
pub fn write(
    path: &Path,
    files: &[(&str, &[u8])],
    password: Option<&str>,
    encrypt_headers: bool,
) -> io::Result<()> {
    let mut w = ArchiveWriter::new(File::create(path)?).map_err(io::Error::other)?;
    if let Some(pw) = password {
        w.set_content_methods(vec![
            AesEncoderOptions::new(Password::new(pw)).into(),
            EncoderMethod::LZMA2.into(),
        ]);
        w.set_encrypt_header(encrypt_headers);
    }
    for (name, data) in files {
        w.push_archive_entry(ArchiveEntry::new_file(name), Some(*data))
            .map_err(io::Error::other)?;
    }
    w.finish()?;
    Ok(())
}

/// Split `archive` into `archive.001`, `archive.002`, ... of at most `volume_size` bytes
/// (the way 7-Zip's `-v` switch does) and remove the original. Returns the volume paths.
pub fn split(archive: &Path, volume_size: usize) -> io::Result<Vec<PathBuf>> {
    assert!(volume_size > 0, "volume_size must be positive");
    let bytes = fs::read(archive)?;
    let mut paths = Vec::new();
    for (i, chunk) in bytes.chunks(volume_size).enumerate() {
        let mut name = archive.as_os_str().to_owned();
        name.push(format!(".{:03}", i + 1));
        let p = PathBuf::from(name);
        fs::write(&p, chunk)?;
        paths.push(p);
    }
    fs::remove_file(archive)?;
    Ok(paths)
}
