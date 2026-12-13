//! `docs/configuration.md` matches the settings schema.

#[test]
fn configuration_reference_is_current() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/configuration.md");
    let want = fenzbd_config::settings::fields::reference();
    if std::env::var_os("FENZBD_UPDATE_DOCS").is_some() {
        std::fs::write(&path, &want).unwrap();
        return;
    }
    // Checkouts may turn line endings into CRLF.
    let have = std::fs::read_to_string(&path)
        .unwrap_or_default()
        .replace("\r\n", "\n");
    assert!(
        have == want,
        "docs/configuration.md is stale: run FENZBD_UPDATE_DOCS=1 cargo test -p fenzbd-config --test reference"
    );
}
