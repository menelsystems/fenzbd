//! Native PAR 2.0: parse, verify, repair and create recovery sets.
//!
//! A pure-Rust, safe implementation compatible with files produced by
//! par2cmdline, par2cmdline-turbo, QuickPar and MultiPar. It replaces the
//! `sabctools.Par2Repairer` C++ library sabnzbd uses.
//!
//! # Design
//!
//! - **Parsing** ([`RecoverySet::load`], [`Par2Index::from_file`]): a robust
//!   packet scanner resyncs on the magic after damaged packets, verifies packet
//!   MD5s and ignores unknown types. Recovery slice data is never loaded, only
//!   located (path + offset). [`Par2Index`] skips recovery bodies entirely and
//!   is cheap enough for the downloader (names, 16k hashes, sizes, whole-file
//!   CRC32s, recovery block counts).
//! - **Verification** ([`verify()`]): every target file and extra file is
//!   scanned for slices, aligned windows in parallel first, then a rolling
//!   CRC32 search (MD5-confirmed) over unmatched gaps to find displaced data.
//!   Misnamed complete copies are reported as [`FileStatus::FoundAs`]; split
//!   pieces `name.001`, `name.002`, ... are scanned as one joined stream.
//! - **Repair** ([`repair()`]): Reed-Solomon over GF(2^16) (polynomial
//!   `0x1100B`). Recovery slices are chosen greedily so dependent ones are
//!   skipped, the submatrix is inverted by Gauss-Jordan, and every missing
//!   slice becomes a single linear combination of present input and recovery
//!   slices, streamed in memory-bounded windows with rayon-parallel
//!   multiply-accumulate (split 8-bit tables, 8 bytes per step). Output is
//!   written to temporary files, MD5-checked per slice and per file, then
//!   renamed into place. Files outside the recoverable set never block the
//!   repair of the others; they are listed in [`RepairOutcome::unrecoverable`].
//! - **Limits and hostile input**: slice sizes are capped at 2^32, critical
//!   packets at 4 MiB, packet ids are checked (main packet MD5 = set id, file
//!   ids derived from their descriptions), names are sanitised to stay inside
//!   the target directory, and no buffer is ever sized by an untrusted slice
//!   size: large slices are hashed from disk in 1 MiB chunks.
//! - **Creation** ([`create()`]): writes an index file and volume files in
//!   par2cmdline's layout; used for fixtures and end-to-end tests.
//!
//! # Usage
//!
//! ```no_run
//! use fenzbd_par2::{RecoverySet, VerifyOptions, RepairOptions, NoProgress};
//! # fn main() -> Result<(), fenzbd_par2::Error> {
//! let dir = std::path::Path::new("/downloads/job");
//! let par2s = vec![dir.join("set.par2"), dir.join("set.vol00+01.par2")];
//! let set = RecoverySet::load(&par2s)?;
//! let extras = fenzbd_par2::candidate_extra_files(&set, dir)?;
//! let report = fenzbd_par2::verify(&set, dir, &extras, &VerifyOptions::default(), &NoProgress)?;
//! if !report.is_complete() {
//!     if report.repair_possible() {
//!         fenzbd_par2::repair(&set, &report, &RepairOptions::default(), &NoProgress)?;
//!     } else {
//!         let short = report.blocks_needed - report.blocks_available;
//!         println!("need {short} more recovery blocks");
//!     }
//! }
//! # Ok(()) }
//! ```

mod crc;
mod create;
mod engine;
mod error;
mod gf;
mod io;
mod matrix;
mod names;
mod packet;
mod progress;
mod repair;
mod scan;
mod set;
mod verify;

pub use crc::{crc32, crc32_combine, crc32_zero_pad, crc32_zero_unpad};
pub use create::{CreateOptions, SliceSpec, VolumeLayout, create};
pub use error::{Error, Result};
pub use names::{
    VolumeName, count_recovery_markers, has_par2_in_filename, is_par2_file, parse_volume_name,
    uncovered_blocks,
};
pub use packet::{FileId, HASH16K_LEN, MAX_SLICE_SIZE, Md5Hash, SetId, SliceChecksum};
pub use progress::{NoProgress, Progress, ProgressEvent, Stage};
pub use repair::{RepairOptions, RepairOutcome, repair};
pub use set::{FileEntry, IndexedFile, LoadOptions, Par2Index, RecoverySet, RecoverySlice};
pub use verify::{
    FileReport, FileStatus, RollingScan, SourceReport, VerifyOptions, VerifyReport,
    candidate_extra_files, verify,
};
