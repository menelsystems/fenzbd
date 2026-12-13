//! Compiles the vendored RARLAB UnRAR source (vendor/unrar, unrarsrc-7.3.2) as the static
//! `RARDLL` library: the same object list as the makefile's `lib` target (Unix) or
//! `UnRARDll.vcxproj` (Windows). No system unrar is used.

use std::path::Path;

/// Sources common to every platform (makefile `OBJECTS` without the console `rar.cpp`
/// entry point, plus the `lib` extras).
const COMMON: &[&str] = &[
    "rar",
    "strlist",
    "strfn",
    "pathfn",
    "smallfn",
    "global",
    "file",
    "filefn",
    "filcreat",
    "archive",
    "arcread",
    "unicode",
    "system",
    "crypt",
    "crc",
    "rawread",
    "encname",
    "match",
    "timefn",
    "rdwrfn",
    "consio",
    "options",
    "errhnd",
    "rarvm",
    "secpassword",
    "rijndael",
    "getbits",
    "sha1",
    "sha256",
    "blake2s",
    "hash",
    "extinfo",
    "extract",
    "volume",
    "find",
    "unpack",
    "headers",
    "threadpool",
    "rs16",
    "cmddata",
    "ui",
    "largepage",
    "filestr",
    "scantree",
    "dll",
    "qopen",
];
/// Unix-only (makefile): resource strings and the archive lister.
const UNIX: &[&str] = &["resource", "list"];
/// Windows-only (UnRARDll.vcxproj).
const WINDOWS: &[&str] = &["isnt", "motw", "rs"];

fn main() {
    let dir = Path::new("vendor/unrar");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", dir.display());

    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");

    let mut b = cc::Build::new();
    b.cpp(true)
        .warnings(false)
        .define("RARDLL", None)
        .define("SILENT", None)
        .define("RAR_SMP", None);
    let extra = if windows { WINDOWS } else { UNIX };
    for f in COMMON.iter().chain(extra) {
        b.file(dir.join(format!("{f}.cpp")));
    }
    if msvc {
        // UnRARDll.vcxproj: MultiByte character set, synchronous C++ exceptions.
        b.flag("/EHsc");
    } else {
        b.std("c++14")
            .define("_FILE_OFFSET_BITS", "64")
            .define("_LARGEFILE_SOURCE", None)
            .flag_if_supported("-fexceptions");
    }
    b.compile("unrar");

    if windows {
        for lib in [
            "advapi32", "ole32", "oleaut32", "shell32", "shlwapi", "powrprof", "psapi", "bcrypt",
            "wbemuuid", "user32",
        ] {
            println!("cargo:rustc-link-lib={lib}");
        }
    } else {
        println!("cargo:rustc-link-lib=pthread");
    }
}
