//! `mode=browse`: filesystem listing for the UI's folder picker (`pathbrowser`).

use std::path::{Path, PathBuf};

use crate::value::{Map, Value};

/// Folder names the browser never shows.
const JUNK_FOLDERS: &[&str] = &[
    "boot",
    "bootmgr",
    "cache",
    "msocache",
    "recovery",
    "$recycle.bin",
    "recycler",
    "system volume information",
    "$windows.~bt",
    "lost+found",
    "proc",
    "sys",
    "dev",
];

/// One directory entry as shown by the browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
}

/// Lists the folder at `path` (walking up to the nearest existing folder), folders first and
/// sorted case-insensitively; hidden entries are skipped unless `show_hidden`; files only with
/// `show_files`.
pub(crate) fn list(path: &str, show_hidden: bool, show_files: bool) -> Vec<Entry> {
    let mut dir = if path.is_empty() {
        PathBuf::from("/")
    } else {
        PathBuf::from(path)
    };
    while !dir.is_dir() {
        match dir.parent() {
            Some(p) if p != dir => dir = p.to_path_buf(),
            _ => {
                dir = PathBuf::from("/");
                break;
            }
        }
    }
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out: Vec<Entry> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let p = e.path();
            let is_dir = p.is_dir();
            if is_dir && JUNK_FOLDERS.contains(&name.to_lowercase().as_str()) {
                return None;
            }
            if !is_dir && !show_files {
                return None;
            }
            if !show_hidden && name.starts_with('.') {
                return None;
            }
            Some(Entry {
                name,
                path: p.to_string_lossy().into_owned(),
                dir: is_dir,
            })
        })
        .collect();
    out.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    // The parent entry, so the UI can navigate up.
    if let Some(parent) = dir.parent() {
        out.insert(
            0,
            Entry {
                name: "..".to_owned(),
                path: parent.to_string_lossy().into_owned(),
                dir: true,
            },
        );
    }
    out
}

/// The `paths` value for the response.
pub(crate) fn browse_value(
    name: &str,
    compact: bool,
    show_hidden: bool,
    show_files: bool,
) -> Value {
    if compact {
        // Typeahead: entries of the dirname of `name`, paths only.
        let parent = Path::new(name)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let paths: Vec<String> = list(&parent, show_hidden, show_files)
            .into_iter()
            .filter(|e| e.name != "..")
            .map(|e| e.path)
            .collect();
        Value::from(paths)
    } else {
        Value::List(
            list(name, show_hidden, show_files)
                .into_iter()
                .map(|e| {
                    Value::Map(
                        Map::new()
                            .with("name", e.name)
                            .with("path", e.path)
                            .with("dir", e.dir),
                    )
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_folders_first_and_hides_dotfiles() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("b")).unwrap();
        std::fs::create_dir(t.path().join("A")).unwrap();
        std::fs::create_dir(t.path().join(".hidden")).unwrap();
        std::fs::write(t.path().join("f.txt"), b"x").unwrap();
        let names: Vec<String> = list(t.path().to_str().unwrap(), false, false)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(names, ["..", "A", "b"]);
        let all: Vec<String> = list(t.path().to_str().unwrap(), true, true)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(all, ["..", ".hidden", "A", "b", "f.txt"]);
    }

    #[test]
    fn walks_up_to_existing_folder() {
        let t = tempfile::tempdir().unwrap();
        let missing = t.path().join("nope/deeper");
        let e = list(missing.to_str().unwrap(), false, false);
        assert_eq!(e[0].name, "..");
    }

    #[test]
    fn compact_is_path_strings() {
        let t = tempfile::tempdir().unwrap();
        std::fs::create_dir(t.path().join("movies")).unwrap();
        let v = browse_value(t.path().join("mo").to_str().unwrap(), true, false, false);
        let l = v.as_list().unwrap();
        assert_eq!(l.len(), 1);
        assert!(l[0].as_str().unwrap().ends_with("movies"));
    }
}
