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
    let compiler = b.get_compiler();
    b.compile("unrar");

    // On x86 macOS, unrar's CPU detection (`__builtin_cpu_supports`) needs `___cpu_model` from
    // clang's compiler-rt, which rustc's `-nodefaultlibs` link leaves out. Link it explicitly
    // (unbundled, so only the objects that are needed are pulled in).
    let apple = std::env::var("CARGO_CFG_TARGET_VENDOR").as_deref() == Ok("apple");
    let x86 = matches!(
        std::env::var("CARGO_CFG_TARGET_ARCH").as_deref(),
        Ok("x86_64" | "x86")
    );
    if apple && x86 {
        let out = std::process::Command::new(compiler.path())
            .arg("-print-resource-dir")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        let dir = Path::new(&out).join("lib").join("darwin");
        if dir.join("libclang_rt.osx.a").is_file() {
            println!("cargo:rustc-link-search=native={}", dir.display());
            println!("cargo:rustc-link-lib=static:-bundle=clang_rt.osx");
        } else {
            println!("cargo:warning=libclang_rt.osx.a not found under {out:?}; linking may fail");
        }
    }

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
