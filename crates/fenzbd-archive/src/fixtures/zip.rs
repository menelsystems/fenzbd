//! Zip fixture writer.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;

use ::zip::write::SimpleFileOptions;
use ::zip::{AesMode, CompressionMethod, ZipWriter};

/// Write a zip archive. With `password` every file is AES-256 encrypted. Entry names are
/// stored verbatim (so tests can create hostile names such as `../evil.txt`).
pub fn write(path: &Path, files: &[(&str, &[u8])], password: Option<&str>) -> io::Result<()> {
    let mut zip = ZipWriter::new(File::create(path)?);
    for (name, data) in files {
        let mut opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
        if let Some(pw) = password {
            opts = opts.with_aes_encryption(AesMode::Aes256, pw);
        }
        if name.ends_with('/') {
            zip.add_directory(*name, SimpleFileOptions::default())
                .map_err(io::Error::other)?;
            continue;
        }
        zip.start_file(*name, opts).map_err(io::Error::other)?;
        zip.write_all(data)?;
    }
    zip.finish().map_err(io::Error::other)?;
    Ok(())
}
