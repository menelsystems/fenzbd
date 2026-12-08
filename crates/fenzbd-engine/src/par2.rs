//! par2 metadata used while downloading, read with [`fenzbd_par2::Par2Index`].
//!
//! The engine only needs a par2 file's description data: slice size, each protected file's
//! name, size and first-16 KiB MD5 (to rename obfuscated files), and the number of recovery
//! slices the file carries. [`Par2Info`] is that subset.

use std::path::Path;

/// One file described by a par2 set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Par2FileDesc {
    pub name: String,
    pub size: u64,
}

/// What a par2 file tells the engine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Par2Info {
    pub slice_size: Option<u64>,
    pub files: Vec<Par2FileDesc>,
    /// Unambiguous first-16 KiB MD5 → file name.
    pub hash16k: Vec<([u8; 16], String)>,
    /// Hashes shared by several files (must not be used for renaming).
    pub ambiguous: Vec<[u8; 16]>,
    pub recovery_blocks: u32,
}

/// Whether `head` starts with the par2 packet signature.
pub(crate) fn has_par2_signature(head: &[u8]) -> bool {
    head.starts_with(b"PAR2\0PKT")
}

/// Reads `path` (blocking).
pub(crate) fn inspect(path: &Path) -> Result<Par2Info, fenzbd_par2::Error> {
    let index = fenzbd_par2::Par2Index::from_file(path)?;
    let unique = index.unique_hash16k();
    let hash16k: Vec<([u8; 16], String)> = unique
        .iter()
        .map(|(h, n)| (*h, (*n).to_owned()))
        .collect();
    let mut ambiguous: Vec<[u8; 16]> = index
        .files
        .iter()
        .map(|f| f.hash16k)
        .filter(|h| !unique.contains_key(h))
        .collect();
    ambiguous.sort_unstable();
    ambiguous.dedup();
    Ok(Par2Info {
        slice_size: index.slice_size,
        files: index
            .files
            .iter()
            .map(|f| Par2FileDesc {
                name: f.name.clone(),
                size: f.size,
            })
            .collect(),
        hash16k,
        ambiguous,
        recovery_blocks: index.recovery_blocks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_created_set() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.bin");
        let b = dir.path().join("b.bin");
        std::fs::write(&a, vec![1u8; 40_000]).unwrap();
        std::fs::write(&b, vec![2u8; 30_000]).unwrap();
        let opts = fenzbd_par2::CreateOptions {
            recovery_slices: 2,
            layout: fenzbd_par2::VolumeLayout::Single,
            ..Default::default()
        };
        let paths = fenzbd_par2::create(
            &dir.path().join("set.par2"),
            &[a, b],
            &opts,
            &fenzbd_par2::NoProgress,
        )
        .unwrap();
        let head = std::fs::read(&paths[0]).unwrap();
        assert!(has_par2_signature(&head));
        let info = inspect(&paths[0]).unwrap();
        assert_eq!(info.files.len(), 2);
        assert_eq!(info.files[0].name, "a.bin");
        assert_eq!(info.files[0].size, 40_000);
        assert!(info.slice_size.is_some());
        assert_eq!(info.hash16k.len(), 2);
        assert_eq!(info.recovery_blocks, 0);
        let vol = inspect(&paths[1]).unwrap();
        assert_eq!(vol.recovery_blocks, 2);
    }
}
