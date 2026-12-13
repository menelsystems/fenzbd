//! RARLAB's UnRAR library (vendored `unrarsrc-7.3.2`, compiled into the binary) behind a small
//! safe API. Nothing on the host is used: no `unrar` executable, no shared library.
//!
//! unrar only *reads*: entries are decompressed in test mode and their bytes are streamed to a
//! [`Write`] the caller provides, while unrar still verifies every checksum. The caller decides
//! where (and whether) anything is written, so path sanitising, link handling and I/O errors
//! stay on the Rust side.
//!
//! ```no_run
//! # fn main() -> Result<(), fenzbd_unrar::Error> {
//! use fenzbd_unrar::{Archive, OpenOptions};
//! let mut arc = Archive::open("movie.part01.rar".as_ref(), OpenOptions::default())?;
//! while let Some(entry) = arc.next_entry()? {
//!     if entry.is_dir || entry.is_link {
//!         arc.skip()?;
//!     } else {
//!         let mut out = Vec::new();
//!         arc.read_to(&mut out)?;
//!     }
//! }
//! # Ok(()) }
//! ```
//!
//! unrar keeps its error state in one process-wide object, so archives cannot be processed
//! concurrently: an open [`Archive`] holds a global lock until it is dropped. Opening a second
//! archive on the same thread while one is open would deadlock.
//!
//! The vendored source is under RARLAB's UnRAR licence (`vendor/unrar/license.txt`): free to
//! use for extracting RAR archives, not for re-creating the RAR compression algorithm.

#![allow(unsafe_code)] // FFI to the vendored C++ library; everything unsafe lives in this crate.

mod ffi;

use std::ffi::{c_int, c_uint};
use std::io::{self, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::ptr::{self, addr_of};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use ffi::{LParam, WChar};

/// Why an unrar operation failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Data failed its checksum (damage, or a wrong password on archives without a password
    /// check value).
    #[error("checksum error")]
    BadData,
    /// The password is wrong (RAR5 password check failed).
    #[error("wrong password")]
    BadPassword,
    /// The archive is encrypted and no password was given.
    #[error("password required")]
    MissingPassword,
    /// A volume of a multi-volume set could not be opened.
    #[error("missing volume {}", .0.display())]
    MissingVolume(PathBuf),
    /// Damaged archive structure.
    #[error("damaged archive")]
    BadArchive,
    /// Not a RAR archive, or a newer format than this unrar knows.
    #[error("not a RAR archive or unknown format")]
    UnknownFormat,
    /// The dictionary is larger than unrar is willing to allocate.
    #[error("dictionary too large")]
    LargeDictionary,
    /// The archive (or a volume) could not be opened or read.
    #[error("cannot open or read the archive")]
    Open,
    /// The output [`Write`] failed.
    #[error("write error: {0}")]
    Write(#[source] io::Error),
    /// Stopped through [`OpenOptions::cancel`].
    #[error("cancelled")]
    Cancelled,
    /// Any other unrar error code.
    #[error("unrar error {0}")]
    Other(c_int),
}

/// Options for [`Archive::open`].
#[derive(Default)]
pub struct OpenOptions<'a> {
    /// Password for encrypted entries or headers.
    pub password: Option<&'a str>,
    /// Called each time unrar moves on to the next volume, with that volume's path.
    pub on_volume: Option<&'a mut dyn FnMut(&Path)>,
    /// Raising this aborts the current operation with [`Error::Cancelled`].
    pub cancel: Option<&'a AtomicBool>,
}

impl std::fmt::Debug for OpenOptions<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OpenOptions")
            .field("password", &self.password.map(|_| "***"))
            .field("cancel", &self.cancel)
            .finish_non_exhaustive()
    }
}

/// Archive-level flags reported on open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveFlags {
    /// Part of a multi-volume set.
    pub volume: bool,
    /// The first volume of a set (RAR 3.0+ archives only).
    pub first_volume: bool,
    /// Solid archive.
    pub solid: bool,
    /// File names are encrypted too (`-hp`).
    pub encrypted_headers: bool,
}

/// One archive entry, as returned by [`Archive::next_entry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Name stored in the archive; either separator may appear.
    pub name: String,
    /// Uncompressed size in bytes.
    pub size: u64,
    /// A directory entry.
    pub is_dir: bool,
    /// A symbolic link, hard link, junction or file copy reference.
    pub is_link: bool,
    /// The entry's data is encrypted.
    pub is_encrypted: bool,
    /// Modification time, when stored.
    pub modified: Option<SystemTime>,
    /// Volume the entry's header was read from.
    pub volume: PathBuf,
}

/// State shared with the C callback. Boxed so its address is stable.
struct State<'a> {
    password: Option<Vec<WChar>>,
    password_asks: u32,
    on_volume: Option<&'a mut dyn FnMut(&Path)>,
    cancel: Option<&'a AtomicBool>,
    /// Destination of `UCM_PROCESSDATA` while [`Archive::read_to`] runs.
    sink: Option<*mut dyn Write>,
    write_error: Option<io::Error>,
    missing_volume: Option<PathBuf>,
    cancelled: bool,
}

impl State<'_> {
    fn take_error(&mut self, code: c_int) -> Error {
        if let Some(e) = self.write_error.take() {
            return Error::Write(e);
        }
        if self.cancelled {
            return Error::Cancelled;
        }
        if let Some(p) = self.missing_volume.take() {
            return Error::MissingVolume(p);
        }
        match code {
            ffi::ERAR_BAD_DATA => Error::BadData,
            ffi::ERAR_BAD_PASSWORD => Error::BadPassword,
            ffi::ERAR_MISSING_PASSWORD => Error::MissingPassword,
            ffi::ERAR_BAD_ARCHIVE => Error::BadArchive,
            ffi::ERAR_UNKNOWN_FORMAT => Error::UnknownFormat,
            ffi::ERAR_LARGE_DICT => Error::LargeDictionary,
            ffi::ERAR_EOPEN | ffi::ERAR_EREAD => Error::Open,
            ffi::ERAR_NO_MEMORY => Error::Write(io::Error::from(io::ErrorKind::OutOfMemory)),
            other => Error::Other(other),
        }
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.is_some_and(|c| c.load(Ordering::Relaxed))
    }
}

/// Serialises all use of the library (see the crate docs).
static LIBRARY: Mutex<()> = Mutex::new(());

/// An open archive (or volume set), read entry by entry.
pub struct Archive<'a> {
    handle: ffi::Handle,
    state: Box<State<'a>>,
    flags: ArchiveFlags,
    // Declared last: released only after Drop has closed the handle.
    _lock: MutexGuard<'static, ()>,
}

impl std::fmt::Debug for Archive<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Archive")
            .field("flags", &self.flags)
            .finish_non_exhaustive()
    }
}

impl<'a> Archive<'a> {
    /// Open `path` (the first volume of a set) for extraction.
    ///
    /// # Errors
    /// [`Error::Open`] if the file cannot be read, [`Error::UnknownFormat`] for non-RAR data,
    /// [`Error::MissingPassword`] / [`Error::BadPassword`] for header-encrypted archives.
    pub fn open(path: &Path, opts: OpenOptions<'a>) -> Result<Self, Error> {
        init_locale();
        let lock = LIBRARY
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut state = Box::new(State {
            password: opts.password.map(to_wide_str),
            password_asks: 0,
            on_volume: opts.on_volume,
            cancel: opts.cancel,
            sink: None,
            write_error: None,
            missing_volume: None,
            cancelled: false,
        });
        let mut name = to_wide_path(path);
        // SAFETY: an all-zero RAROpenArchiveDataEx is valid (null pointers, zero counts).
        let mut data: ffi::RAROpenArchiveDataEx = unsafe { std::mem::zeroed() };
        data.ArcNameW = name.as_mut_ptr();
        data.OpenMode = ffi::RAR_OM_EXTRACT;
        data.Callback = Some(callback);
        data.UserData = ptr::from_mut::<State<'a>>(&mut state).cast::<()>() as LParam;
        // SAFETY: `data` and `name` outlive the call; UserData points at the boxed state,
        // which outlives the handle (closed in Drop before the box is freed).
        let handle = unsafe { ffi::RAROpenArchiveEx(&raw mut data) };
        let result = data.OpenResult;
        if handle.is_null() || result != 0 {
            if !handle.is_null() {
                // SAFETY: a non-null handle from RAROpenArchiveEx, closed once.
                unsafe { ffi::RARCloseArchive(handle) };
            }
            let code = c_int::try_from(result).unwrap_or(ffi::ERAR_UNKNOWN);
            return Err(state.take_error(if code == 0 { ffi::ERAR_EOPEN } else { code }));
        }
        let f = data.Flags;
        Ok(Self {
            _lock: lock,
            handle,
            state,
            flags: ArchiveFlags {
                volume: f & ffi::ROADF_VOLUME != 0,
                first_volume: f & ffi::ROADF_FIRSTVOLUME != 0,
                solid: f & ffi::ROADF_SOLID != 0,
                encrypted_headers: f & ffi::ROADF_ENCHEADERS != 0,
            },
        })
    }

    /// Archive-level flags.
    pub fn flags(&self) -> ArchiveFlags {
        self.flags
    }

    /// Read the next entry header; `None` at the end of the archive (or set).
    ///
    /// After `Some`, call exactly one of [`read_to`](Self::read_to) or [`skip`](Self::skip).
    ///
    /// # Errors
    /// Damage, a missing volume, or a wrong password for encrypted headers.
    pub fn next_entry(&mut self) -> Result<Option<Entry>, Error> {
        let mut h: Box<ffi::RARHeaderDataEx> = boxed_zeroed();
        // SAFETY: valid handle; `h` is a writable header struct.
        let code = unsafe { ffi::RARReadHeaderEx(self.handle, &raw mut *h) };
        match code {
            ffi::ERAR_SUCCESS => {}
            ffi::ERAR_END_ARCHIVE => return Ok(None),
            c => return Err(self.state.take_error(c)),
        }
        // SAFETY: fields are copied out of the packed struct by value (read_unaligned).
        let (name_w, arc_w) = unsafe {
            (
                ptr::read_unaligned(addr_of!(h.FileNameW)),
                ptr::read_unaligned(addr_of!(h.ArcNameW)),
            )
        };
        let flags = h.Flags;
        let size = (u64::from(h.UnpSizeHigh) << 32) | u64::from(h.UnpSize);
        let mtime = (u64::from(h.MtimeHigh) << 32) | u64::from(h.MtimeLow);
        Ok(Some(Entry {
            name: from_wide(&name_w),
            size,
            is_dir: flags & ffi::RHDF_DIRECTORY != 0,
            is_link: h.RedirType != 0,
            is_encrypted: flags & ffi::RHDF_ENCRYPTED != 0,
            modified: filetime(mtime),
            volume: PathBuf::from(from_wide(&arc_w)),
        }))
    }

    /// Decompress the current entry into `out`, verifying its checksum.
    ///
    /// # Errors
    /// [`Error::BadData`] on a checksum mismatch, [`Error::Write`] when `out` fails,
    /// [`Error::Cancelled`], [`Error::MissingVolume`], password errors.
    pub fn read_to(&mut self, out: &mut dyn Write) -> Result<(), Error> {
        // Erase the borrow's lifetime: the pointer is only used during the call below and
        // cleared before returning.
        let sink: *mut (dyn Write + '_) = out;
        // SAFETY: only the trait-object lifetime changes; see above.
        self.state.sink = Some(unsafe {
            std::mem::transmute::<*mut (dyn Write + '_), *mut (dyn Write + 'static)>(sink)
        });
        self.state.password_asks = 0;
        // SAFETY: valid handle; null destinations are allowed in test mode.
        let code = unsafe {
            ffi::RARProcessFileW(self.handle, ffi::RAR_TEST, ptr::null_mut(), ptr::null_mut())
        };
        self.state.sink = None;
        if code == ffi::ERAR_SUCCESS && self.state.write_error.is_none() && !self.state.cancelled {
            return Ok(());
        }
        Err(self.state.take_error(code))
    }

    /// Skip the current entry.
    ///
    /// # Errors
    /// As [`read_to`](Self::read_to); skipping in a solid archive still decompresses.
    pub fn skip(&mut self) -> Result<(), Error> {
        // SAFETY: valid handle.
        let code = unsafe {
            ffi::RARProcessFileW(self.handle, ffi::RAR_SKIP, ptr::null_mut(), ptr::null_mut())
        };
        if code == ffi::ERAR_SUCCESS && !self.state.cancelled {
            Ok(())
        } else {
            Err(self.state.take_error(code))
        }
    }
}

impl Drop for Archive<'_> {
    fn drop(&mut self) {
        // SAFETY: the handle came from RAROpenArchiveEx and is closed exactly once.
        unsafe { ffi::RARCloseArchive(self.handle) };
    }
}

/// The UnRAR DLL API version compiled in (11 for unrar 7.x).
pub fn dll_version() -> i32 {
    // SAFETY: no arguments, no state.
    unsafe { ffi::RARGetDllVersion() }
}

extern "system" fn callback(msg: c_uint, user: LParam, p1: LParam, p2: LParam) -> c_int {
    // A panic must not unwind into C++.
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: `user` is the boxed State registered in `open`, alive while the handle is.
        let state = unsafe { &mut *(user as *mut State<'_>) };
        handle(state, msg, p1, p2)
    }))
    .unwrap_or(-1)
}

fn handle(state: &mut State<'_>, msg: c_uint, p1: LParam, p2: LParam) -> c_int {
    match msg {
        ffi::UCM_PROCESSDATA => {
            if state.is_cancelled() {
                state.cancelled = true;
                return -1;
            }
            let Some(sink) = state.sink else { return 1 };
            let len = usize::try_from(p2).unwrap_or(0);
            // SAFETY: unrar passes `len` readable bytes at `p1` for the duration of the call.
            let data = unsafe { std::slice::from_raw_parts(p1 as *const u8, len) };
            // SAFETY: `sink` is set only while `read_to` holds the `&mut dyn Write`.
            match unsafe { (*sink).write_all(data) } {
                Ok(()) => 1,
                Err(e) => {
                    state.write_error = Some(e);
                    -1
                }
            }
        }
        ffi::UCM_CHANGEVOLUMEW => {
            // SAFETY: p1 is a NUL-terminated wide string owned by unrar.
            let path = PathBuf::from(unsafe { from_wide_ptr(p1 as *const WChar) });
            if p2 == ffi::RAR_VOL_ASK {
                state.missing_volume = Some(path);
                -1
            } else if state.is_cancelled() {
                state.cancelled = true;
                -1
            } else {
                if let Some(f) = state.on_volume.as_mut() {
                    f(&path);
                }
                1
            }
        }
        // The ANSI variant follows only when the wide one did not decide; refuse to guess.
        ffi::UCM_CHANGEVOLUME => {
            if p2 == ffi::RAR_VOL_ASK {
                -1
            } else {
                1
            }
        }
        ffi::UCM_NEEDPASSWORDW => {
            state.password_asks += 1;
            // Never feed the same password twice in a loop: one answer per operation.
            let (Some(pw), 1) = (&state.password, state.password_asks) else {
                return -1;
            };
            let cap = usize::try_from(p2).unwrap_or(0);
            if cap == 0 {
                return -1;
            }
            let n = pw.len().min(cap - 1);
            // SAFETY: unrar provides a writable buffer of `cap` wide chars at p1.
            unsafe {
                let buf = p1 as *mut WChar;
                ptr::copy_nonoverlapping(pw.as_ptr(), buf, n);
                *buf.add(n) = 0;
            }
            1
        }
        // ANSI password request after an empty wide answer, and oversized dictionaries.
        ffi::UCM_NEEDPASSWORD | ffi::UCM_LARGEDICT => -1,
        _ => 0,
    }
}

fn boxed_zeroed<T>() -> Box<T> {
    let layout = std::alloc::Layout::new::<T>();
    // SAFETY: only used for the plain-data FFI structs above, for which all-zero bytes are
    // valid; the layout is non-zero-sized.
    unsafe {
        let p = std::alloc::alloc_zeroed(layout).cast::<T>();
        if p.is_null() {
            std::alloc::handle_alloc_error(layout);
        }
        Box::from_raw(p)
    }
}

/// Windows FILETIME (100 ns ticks since 1601-01-01) to `SystemTime`.
fn filetime(ticks: u64) -> Option<SystemTime> {
    const UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
    if ticks == 0 {
        return None;
    }
    let since_unix = ticks.checked_sub(UNIX_EPOCH_TICKS)?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_nanos(since_unix.saturating_mul(100)))
}

fn to_wide_str(s: &str) -> Vec<WChar> {
    #[cfg(windows)]
    let v: Vec<WChar> = s.encode_utf16().collect();
    #[cfg(not(windows))]
    let v: Vec<WChar> = s.chars().map(u32::from).collect();
    v
}

fn to_wide_path(p: &Path) -> Vec<WChar> {
    #[cfg(windows)]
    let mut v: Vec<WChar> = {
        use std::os::windows::ffi::OsStrExt;
        p.as_os_str().encode_wide().collect()
    };
    #[cfg(not(windows))]
    let mut v: Vec<WChar> = {
        use std::os::unix::ffi::OsStrExt;
        // Bytes that are not UTF-8 go to U+E000+byte, the area unrar maps back to raw bytes.
        let mut out = Vec::new();
        for chunk in p.as_os_str().as_bytes().utf8_chunks() {
            out.extend(chunk.valid().chars().map(u32::from));
            out.extend(chunk.invalid().iter().map(|&b| 0xE000 + u32::from(b)));
        }
        out
    };
    v.push(0);
    v
}

fn from_wide(buf: &[WChar]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s = &buf[..end];
    #[cfg(windows)]
    let out = String::from_utf16_lossy(s);
    #[cfg(not(windows))]
    let out = s
        .iter()
        .map(|&c| char::from_u32(c).unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect();
    out
}

/// # Safety
/// `p` must be null or point at a NUL-terminated wide string.
unsafe fn from_wide_ptr(p: *const WChar) -> String {
    if p.is_null() {
        return String::new();
    }
    let mut len = 0;
    // SAFETY: the caller guarantees a terminating NUL.
    while unsafe { *p.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` elements were just read.
    from_wide(unsafe { std::slice::from_raw_parts(p, len) })
}

/// unrar converts wide names to bytes with `wcsrtombs` on non-Apple Unix, which follows
/// `LC_CTYPE`. The process starts in the "C" locale, where any non-ASCII name fails, so switch
/// the character type (only) to UTF-8 once.
fn init_locale() {
    #[cfg(all(unix, not(target_vendor = "apple")))]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            for name in [c"C.UTF-8", c"C.utf8", c"en_US.UTF-8"] {
                // SAFETY: valid NUL-terminated locale name. Called once, before any unrar use.
                if !unsafe { libc::setlocale(libc::LC_CTYPE, name.as_ptr()) }.is_null() {
                    return;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dll_api_version() {
        assert_eq!(dll_version(), 11);
    }

    #[test]
    fn struct_sizes_match_dll_hpp() {
        let w = std::mem::size_of::<WChar>();
        let p = std::mem::size_of::<usize>();
        assert_eq!(
            std::mem::size_of::<ffi::RARHeaderDataEx>(),
            1024 * 2
                + 1024 * w * 2
                + 4 * 11
                + p
                + 4 * 5
                + 32
                + 4
                + p
                + 4 * 8
                + (p + 4) * 2
                + 982 * 4
        );
        assert_eq!(
            std::mem::size_of::<ffi::RAROpenArchiveDataEx>(),
            p * 2 + 4 * 2 + p + 4 * 4 + p * 2 + 4 + p * 2 + 4 * 3 + 20 * 4
        );
    }

    #[test]
    fn filetime_epoch() {
        assert_eq!(
            filetime(116_444_736_000_000_000),
            Some(SystemTime::UNIX_EPOCH)
        );
        assert_eq!(filetime(0), None);
    }

    #[test]
    fn missing_file_is_open_error() {
        let err = Archive::open(
            Path::new("/definitely/not/here.rar"),
            OpenOptions::default(),
        )
        .unwrap_err();
        assert!(matches!(err, Error::Open), "{err:?}");
    }
}
