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
    // Checkouts may turn line endings into CRLF.
    let have = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    let first_difference = have
        .lines()
        .zip(want.lines())
        .enumerate()
        .find(|(_, (a, b))| a != b)
        .map(|(i, (a, b))| format!("line {}: file {a:?}, built {b:?}", i + 1));
    assert!(
        have == want,
        "{} is stale ({}); run `FENZBD_UPDATE_OPENAPI=1 cargo test -p fenzbd-api --test openapi_export` \
         then `pnpm -C web gen:api`",
        path.display(),
        first_difference.unwrap_or_else(|| "lengths differ".to_owned())
    );
}

/// Every `$ref` points at a schema in `components` (the web codegen rejects dangling ones).
#[test]
fn every_ref_resolves() {
    fn walk(v: &serde_json::Value, out: &mut Vec<String>) {
        match v {
            serde_json::Value::Object(m) => {
                if let Some(serde_json::Value::String(r)) = m.get("$ref") {
                    out.push(r.clone());
                }
                m.values().for_each(|c| walk(c, out));
            }
            serde_json::Value::Array(a) => a.iter().for_each(|c| walk(c, out)),
            _ => {}
        }
    }
    let doc = serde_json::to_value(fenzbd_api::openapi()).unwrap();
    let mut refs = Vec::new();
    walk(&doc, &mut refs);
    for r in refs {
        let name = r.strip_prefix("#/components/schemas/").expect("schema ref");
        assert!(
            doc["components"]["schemas"].get(name).is_some(),
            "dangling $ref {r}"
        );
    }
}

/// Operation ids name the generated client's functions; they must be unique.
#[test]
fn operation_ids_are_unique() {
    let doc = serde_json::to_value(fenzbd_api::openapi()).unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for item in doc["paths"].as_object().unwrap().values() {
        for op in item.as_object().unwrap().values() {
            if let Some(id) = op.get("operationId").and_then(|v| v.as_str()) {
                assert!(seen.insert(id.to_owned()), "duplicate operationId {id}");
            }
        }
    }
}
