//! NZB parsing, writing and naming helpers (sync, runtime-free).
//!
//! # Usage
//!
//! ```
//! use fenzbd_nzb::{Nzb, JobName};
//!
//! let xml = r#"<?xml version="1.0"?>
//! <nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
//!   <head><meta type="password">hunter2</meta></head>
//!   <file poster="a@b" date="1700000000" subject='"movie.part1.rar" yEnc (1/2)'>
//!     <groups><group>alt.binaries.test</group></groups>
//!     <segments>
//!       <segment bytes="1000" number="1">&lt;one@example&gt;</segment>
//!       <segment bytes="900" number="2">two@example</segment>
//!     </segments>
//!   </file>
//! </nzb>"#;
//! let nzb = Nzb::parse(xml.as_bytes()).unwrap();
//! assert_eq!(nzb.meta.password(), Some("hunter2"));
//! assert_eq!(nzb.files[0].filename(), "movie.part1.rar");
//! assert_eq!(nzb.total_bytes(), 1900);
//! assert_eq!(Nzb::parse(nzb.to_xml().as_bytes()).unwrap().files, nzb.files);
//!
//! let job = JobName::from_filename("Some.Show{{pw}}.nzb");
//! assert_eq!((job.name.as_str(), job.password.as_deref()), ("Some.Show", Some("pw")));
//! ```
//!
//! # Design
//!
//! * [`Nzb::parse`] is tolerant like sabnzbd: namespace optional, DOCTYPE and BOM accepted,
//!   declared legacy encodings transcoded, unknown entities kept, message-ids trimmed and
//!   un-bracketed, duplicate segment numbers dropped (first wins), implausible segments
//!   (size 0 or >= 8 MiB) dropped, files left without segments dropped. What was repaired
//!   is counted in [`Nzb::report`]. Malformed or truncated XML is an error, as is a
//!   document with no usable file.
//! * Compressed input is detected by magic bytes ([`decode_container`], [`parse_container`]).
//! * Names are *derived* from the subject on demand ([`NzbFile::filename`]) rather than
//!   stored, so the model round-trips exactly through [`Nzb::to_xml`].
//! * Job names, embedded passwords and folder/file sanitising live in [`JobName`],
//!   [`scan_password`], [`sanitize_filename`] and [`sanitize_foldername`].

mod container;
mod error;
mod jobname;
mod model;
mod obfuscation;
mod parse;
mod subject;
mod write;

pub use container::{MAX_DECODED_SIZE, decode_container};
pub use error::Error;
pub use jobname::{
    DEFAULT_FILE_MAX, DEFAULT_FOLDER_MAX, FsRules, JOB_ADMIN, JobName, sanitize_filename,
    sanitize_foldername, sanitize_path, scan_password,
};
pub use model::{MessageId, Meta, Nzb, NzbFile, ParseReport, Segment};
pub use obfuscation::is_probably_obfuscated;
pub use subject::{DownloadOrderKey, FileKind, Par2Volume, filename_from_subject};

impl Nzb {
    /// Parse an NZB from raw bytes: plain XML, or gzip/bzip2/zip wrapped (see
    /// [`decode_container`]). For a zip with several `.nzb` members only the first one that
    /// parses is returned; use [`parse_container`] to get them all.
    ///
    /// Files without a usable `date` attribute get the current time.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        parse_container(bytes, None)?
            .into_iter()
            .next()
            .map(|(_, nzb)| nzb)
            .ok_or(Error::NoFiles)
    }

    /// Like [`parse`](Self::parse) for plain XML only, with an explicit fallback date for
    /// files lacking one (deterministic for tests).
    pub fn parse_plain(bytes: &[u8], default_date: i64) -> Result<Self, Error> {
        parse::parse_plain(bytes, default_date)
    }
}

/// Decode `bytes` with [`decode_container`] and parse every contained NZB.
///
/// Members that fail to parse are skipped with a log message, as sabnzbd does; if none
/// parses the first error is returned. Names are the NZB file names (without compression
/// suffix), possibly empty when no hint was given.
pub fn parse_container(
    bytes: &[u8],
    filename_hint: Option<&str>,
) -> Result<Vec<(String, Nzb)>, Error> {
    let now = parse::now_unix();
    let mut first_err = None;
    let mut out = Vec::new();
    for (name, data) in decode_container(bytes, filename_hint)? {
        match parse::parse_plain(&data, now) {
            Ok(nzb) => out.push((name, nzb)),
            Err(e) => {
                tracing::warn!(%name, error = %e, "skipping unparsable NZB");
                first_err.get_or_insert(e);
            }
        }
    }
    match (out.is_empty(), first_err) {
        (true, Some(e)) => Err(e),
        (true, None) => Err(Error::NoFiles),
        _ => Ok(out),
    }
}
