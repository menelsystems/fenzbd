//! Makes sure the embedded UI directory exists so `rust-embed` compiles before the UI lands.

fn main() {
    let ui = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("ui");
    if !ui.exists() {
        let _ = std::fs::create_dir_all(&ui);
    }
    println!("cargo:rerun-if-changed=ui");
    println!("cargo:rerun-if-changed=build.rs");
}
