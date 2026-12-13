//! Declarations from `vendor/unrar/dll.hpp` (DLL API version 11), written by hand.
//!
//! `dll.hpp` wraps everything in `#pragma pack(push, 1)`, hence `repr(C, packed)`. Never take a
//! reference to a field of these structs; copy fields out or use `addr_of!`.

#![allow(non_snake_case, dead_code)]

use std::ffi::{c_char, c_int, c_uint, c_void};

/// `wchar_t`: UTF-16 code unit on Windows, UTF-32 code point elsewhere.
#[cfg(windows)]
pub(crate) type WChar = u16;
#[cfg(not(windows))]
pub(crate) type WChar = u32;

/// `LPARAM`: `LONG_PTR` on Windows, `long` elsewhere; both are pointer-sized on our targets.
pub(crate) type LParam = isize;

pub(crate) type Handle = *mut c_void;

pub(crate) type Callback =
    extern "system" fn(msg: c_uint, user_data: LParam, p1: LParam, p2: LParam) -> c_int;

pub(crate) const ERAR_SUCCESS: c_int = 0;
pub(crate) const ERAR_END_ARCHIVE: c_int = 10;
pub(crate) const ERAR_NO_MEMORY: c_int = 11;
pub(crate) const ERAR_BAD_DATA: c_int = 12;
pub(crate) const ERAR_BAD_ARCHIVE: c_int = 13;
pub(crate) const ERAR_UNKNOWN_FORMAT: c_int = 14;
pub(crate) const ERAR_EOPEN: c_int = 15;
pub(crate) const ERAR_ECREATE: c_int = 16;
pub(crate) const ERAR_ECLOSE: c_int = 17;
pub(crate) const ERAR_EREAD: c_int = 18;
pub(crate) const ERAR_EWRITE: c_int = 19;
pub(crate) const ERAR_SMALL_BUF: c_int = 20;
pub(crate) const ERAR_UNKNOWN: c_int = 21;
pub(crate) const ERAR_MISSING_PASSWORD: c_int = 22;
pub(crate) const ERAR_EREFERENCE: c_int = 23;
pub(crate) const ERAR_BAD_PASSWORD: c_int = 24;
pub(crate) const ERAR_LARGE_DICT: c_int = 25;
pub(crate) const ERAR_USER_LIMIT: c_int = 26;

pub(crate) const RAR_OM_EXTRACT: c_uint = 1;

pub(crate) const RAR_SKIP: c_int = 0;
pub(crate) const RAR_TEST: c_int = 1;

pub(crate) const RAR_VOL_ASK: LParam = 0;
pub(crate) const RAR_VOL_NOTIFY: LParam = 1;

pub(crate) const FSREDIR_UNIXSYMLINK: c_uint = 1;
pub(crate) const FSREDIR_WINSYMLINK: c_uint = 2;
pub(crate) const FSREDIR_JUNCTION: c_uint = 3;
pub(crate) const FSREDIR_HARDLINK: c_uint = 4;
pub(crate) const FSREDIR_FILECOPY: c_uint = 5;

/// `MAXPATHSIZE` in rardefs.hpp: the longest name unrar handles, in wide chars.
pub(crate) const MAXPATHSIZE: usize = 0x10000;

pub(crate) const RHDF_SPLITBEFORE: c_uint = 0x01;
pub(crate) const RHDF_SPLITAFTER: c_uint = 0x02;
pub(crate) const RHDF_ENCRYPTED: c_uint = 0x04;
pub(crate) const RHDF_SOLID: c_uint = 0x10;
pub(crate) const RHDF_DIRECTORY: c_uint = 0x20;

pub(crate) const ROADF_VOLUME: c_uint = 0x0001;
pub(crate) const ROADF_SOLID: c_uint = 0x0008;
pub(crate) const ROADF_ENCHEADERS: c_uint = 0x0080;
pub(crate) const ROADF_FIRSTVOLUME: c_uint = 0x0100;

pub(crate) const UCM_CHANGEVOLUME: c_uint = 0;
pub(crate) const UCM_PROCESSDATA: c_uint = 1;
pub(crate) const UCM_NEEDPASSWORD: c_uint = 2;
pub(crate) const UCM_CHANGEVOLUMEW: c_uint = 3;
pub(crate) const UCM_NEEDPASSWORDW: c_uint = 4;
pub(crate) const UCM_LARGEDICT: c_uint = 5;

#[repr(C, packed)]
pub(crate) struct RARHeaderDataEx {
    pub ArcName: [c_char; 1024],
    pub ArcNameW: [WChar; 1024],
    pub FileName: [c_char; 1024],
    pub FileNameW: [WChar; 1024],
    pub Flags: c_uint,
    pub PackSize: c_uint,
    pub PackSizeHigh: c_uint,
    pub UnpSize: c_uint,
    pub UnpSizeHigh: c_uint,
    pub HostOS: c_uint,
    pub FileCRC: c_uint,
    pub FileTime: c_uint,
    pub UnpVer: c_uint,
    pub Method: c_uint,
    pub FileAttr: c_uint,
    pub CmtBuf: *mut c_char,
    pub CmtBufSize: c_uint,
    pub CmtSize: c_uint,
    pub CmtState: c_uint,
    pub DictSize: c_uint,
    pub HashType: c_uint,
    pub Hash: [c_char; 32],
    pub RedirType: c_uint,
    pub RedirName: *mut WChar,
    pub RedirNameSize: c_uint,
    pub DirTarget: c_uint,
    pub MtimeLow: c_uint,
    pub MtimeHigh: c_uint,
    pub CtimeLow: c_uint,
    pub CtimeHigh: c_uint,
    pub AtimeLow: c_uint,
    pub AtimeHigh: c_uint,
    pub ArcNameEx: *mut WChar,
    pub ArcNameExSize: c_uint,
    pub FileNameEx: *mut WChar,
    pub FileNameExSize: c_uint,
    pub Reserved: [c_uint; 982],
}

#[repr(C, packed)]
pub(crate) struct RAROpenArchiveDataEx {
    pub ArcName: *mut c_char,
    pub ArcNameW: *mut WChar,
    pub OpenMode: c_uint,
    pub OpenResult: c_uint,
    pub CmtBuf: *mut c_char,
    pub CmtBufSize: c_uint,
    pub CmtSize: c_uint,
    pub CmtState: c_uint,
    pub Flags: c_uint,
    pub Callback: Option<Callback>,
    pub UserData: LParam,
    pub OpFlags: c_uint,
    pub CmtBufW: *mut WChar,
    pub MarkOfTheWeb: *mut WChar,
    pub MaxDiskWrite: c_uint,
    pub MaxAllocate: c_uint,
    pub MaxRuntime: c_uint,
    pub Reserved: [c_uint; 20],
}

// `-unwind`: these entry points catch only unrar's own exception type, so anything else
// (e.g. std::bad_alloc) may propagate; with this ABI that aborts cleanly instead of being UB.
unsafe extern "system-unwind" {
    pub(crate) fn RAROpenArchiveEx(data: *mut RAROpenArchiveDataEx) -> Handle;
    pub(crate) fn RARCloseArchive(h: Handle) -> c_int;
    pub(crate) fn RARReadHeaderEx(h: Handle, header: *mut RARHeaderDataEx) -> c_int;
    pub(crate) fn RARProcessFileW(
        h: Handle,
        operation: c_int,
        dest_path: *mut WChar,
        dest_name: *mut WChar,
    ) -> c_int;
    pub(crate) fn RARGetDllVersion() -> c_int;
}
