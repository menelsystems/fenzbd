//! Chooses the folder `rust-embed` embeds as the web UI.
//!
//! The UI is the static SPA built by `pnpm -C web build` into `web/dist/client`. When that is
//! missing (a plain `cargo build` without node), a one-page placeholder is generated in
//! `OUT_DIR` instead, so the crate always compiles. `FENZBD_UI_DIR` overrides the location.

use std::path::{Path, PathBuf};

/// The SPA shell TanStack Start prerenders; the server serves it for every client route.
const SHELL: &str = "_shell.html";

const PLACEHOLDER: &str = "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
<meta name=\"fenzbd-apikey\" content=\"{{APIKEY}}\"><meta name=\"fenzbd-csrf\" content=\"{{CSRF}}\">\
<title>fenzbd</title></head><body><p>fenzbd UI not built — run: \
<code>pnpm -C web install &amp;&amp; pnpm -C web build</code></p></body></html>\n";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=FENZBD_UI_DIR");
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let built = std::env::var_os("FENZBD_UI_DIR")
        .map_or_else(|| manifest.join("../../web/dist/client"), PathBuf::from);
    // Watch the build output (cargo rescans a directory's contents) and its parent, so a
    // fresh `pnpm build` or a deleted dist both trigger a rebuild.
    println!("cargo:rerun-if-changed={}", built.display());
    if let Some(parent) = built.parent() {
        println!("cargo:rerun-if-changed={}", parent.display());
    }
    let dir = if built.join(SHELL).is_file() {
        built
    } else {
        placeholder()
    };
    let dir = dir.canonicalize().unwrap_or(dir);
    // Debug-formatting the path gives a valid Rust string literal (quotes and escapes).
    let source = format!(
        "#[derive(rust_embed::RustEmbed)]\n#[folder = {:?}]\nstruct UiAssets;\n",
        dir.display().to_string()
    );
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default());
    if let Err(e) = std::fs::write(out.join("ui_assets.rs"), source) {
        println!("cargo:warning=cannot write ui_assets.rs: {e}");
    }
}

fn placeholder() -> PathBuf {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap_or_default()).join("ui-placeholder");
    write_placeholder(&out);
    out
}

fn write_placeholder(dir: &Path) {
    if let Err(e) = std::fs::create_dir_all(dir) {
        println!("cargo:warning=cannot create {}: {e}", dir.display());
        return;
    }
    if let Err(e) = std::fs::write(dir.join(SHELL), PLACEHOLDER) {
        println!("cargo:warning=cannot write the UI placeholder: {e}");
    }
    println!(
        "cargo:warning=fenzbd UI not built; embedding a placeholder (pnpm -C web install && pnpm -C web build)"
    );
}
