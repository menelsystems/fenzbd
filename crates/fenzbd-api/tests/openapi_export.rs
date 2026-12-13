//! The committed OpenAPI document (`web/openapi.json`) must match the routes and types.
//! The web client is generated from it (`pnpm -C web gen:api`).
//!
//! Regenerate with `FENZBD_UPDATE_OPENAPI=1 cargo test -p fenzbd-api --test openapi_export`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

fn target() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../web/openapi.json")
}

#[test]
fn openapi_document_is_current() {
    let mut want = fenzbd_api::openapi().to_pretty_json().unwrap();
    want.push('\n');
    let path = target();
    if std::env::var_os("FENZBD_UPDATE_OPENAPI").is_some() {
        std::fs::write(&path, &want).unwrap();
        return;
    }
    let have = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        have == want,
        "{} is stale; run `FENZBD_UPDATE_OPENAPI=1 cargo test -p fenzbd-api --test openapi_export` \
         then `pnpm -C web gen:api`",
        path.display()
    );
}
