//! The committed TypeScript declarations must match the Rust response types.
//!
//! Regenerate with `FENZBD_UPDATE_TS=1 cargo test -p fenzbd-api --test ts_export`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

fn target() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../web/src/api/generated/index.ts")
}

#[test]
fn generated_typescript_is_current() {
    let want = fenzbd_api::v1::typescript();
    let path = target();
    if std::env::var_os("FENZBD_UPDATE_TS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &want).unwrap();
        return;
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        have == want,
        "{} is stale; run `FENZBD_UPDATE_TS=1 cargo test -p fenzbd-api --test ts_export`",
        path.display()
    );
}
