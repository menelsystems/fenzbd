//! File and folder name sanitising.
//!
//! The canonical implementation lives in `fenzbd-nzb` (`sanitize_filename`,
//! `sanitize_foldername`, `sanitize_path`, [`FsRules`]); it is re-exported here for
//! convenience. The helpers below apply the platform-default rules for this crate's own use.

pub use fenzbd_nzb::{
    FsRules, sanitize_filename as sanitize_filename_with,
    sanitize_foldername as sanitize_foldername_with, sanitize_path,
};

/// Sanitise a file name with the platform-default [`FsRules`].
pub(crate) fn sanitize_filename(name: &str) -> String {
    sanitize_filename_with(name, &FsRules::default())
}

/// Sanitise a folder name with the platform-default [`FsRules`].
pub(crate) fn sanitize_foldername(name: &str) -> String {
    sanitize_foldername_with(name, &FsRules::default())
}

/// Split into (stem, extension-with-dot) like Python's `os.path.splitext`.
pub(crate) fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 && name[..i].chars().any(|c| c != '.') => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_ext_matches_python() {
        assert_eq!(split_ext("a.b"), ("a", ".b"));
        assert_eq!(split_ext("a.tar.gz"), ("a.tar", ".gz"));
        assert_eq!(split_ext(".hidden"), (".hidden", ""));
        assert_eq!(split_ext("..x"), ("..x", ""));
        assert_eq!(split_ext("noext"), ("noext", ""));
        assert_eq!(split_ext("a."), ("a", "."));
    }

    #[test]
    fn reexported_sanitisers_are_the_nzb_ones() {
        let strict = FsRules::strict();
        assert_eq!(sanitize_filename_with("a:b", &strict), "a_b");
        assert_eq!(sanitize_foldername_with("a:b.", &strict), "a_b");
        assert_eq!(sanitize_path("a/../b", &strict), "a/b");
        assert_eq!(sanitize_foldername("x/y"), "x_y");
    }
}
