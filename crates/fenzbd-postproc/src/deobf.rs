//! Restoring file names after unpacking: par2 names, extension fixes, deobfuscation.

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use fenzbd_par2::{HASH16K_LEN, Par2Index, is_par2_file};
use fenzbd_sorting::{
    Rename, apply_renames, plan_deobfuscation, plan_extension_fixes, plan_subtitle_renames,
    unique_path,
};
use md5::{Digest, Md5};

use crate::state::{DEOBFUSCATE, Stages};

/// MD5 of the first 16 KiB of a file.
fn hash16k(path: &Path) -> Option<[u8; 16]> {
    let mut f = fs::File::open(path).ok()?;
    let mut buf = vec![0u8; HASH16K_LEN];
    let mut filled = 0;
    while filled < buf.len() {
        let n = f.read(&mut buf[filled..]).ok()?;
        if n == 0 {
            break;
        }
        filled += n;
    }
    Some(Md5::digest(&buf[..filled]).into())
}

/// Use `.par2` files among the unpacked `files` to give their siblings their real names
/// (`recover_par2_names`). `files` is updated with the new paths.
pub(crate) fn recover_par2_names(files: &mut [PathBuf]) {
    let par2s: Vec<PathBuf> = files
        .iter()
        .filter(|f| {
            f.file_name()
                .is_some_and(|n| n.to_string_lossy().ends_with(".par2"))
                && f.is_file()
                && is_par2_file(f)
        })
        .cloned()
        .collect();
    for par2 in par2s {
        let Ok(index) = Par2Index::from_file(&par2) else {
            continue;
        };
        let names: HashMap<[u8; 16], String> = index
            .unique_hash16k()
            .into_iter()
            .map(|(h, n)| (h, n.to_owned()))
            .collect();
        let Some(dir) = par2.parent() else { continue };
        let Ok(rd) = fs::read_dir(dir) else { continue };
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(hash) = hash16k(&path) else { continue };
            let Some(wanted) = names.get(&hash) else {
                continue;
            };
            let current = entry.file_name().to_string_lossy().into_owned();
            if &current == wanted {
                continue;
            }
            let rel = Path::new(wanted);
            if !rel.components().all(|c| matches!(c, Component::Normal(_))) {
                continue;
            }
            let target = unique_path(&dir.join(rel));
            if let Some(parent) = target.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if fs::rename(&path, &target).is_ok() {
                tracing::info!(from = %path.display(), to = %target.display(), "par2 renamed file");
                for f in files.iter_mut().filter(|f| **f == path) {
                    f.clone_from(&target);
                }
            }
        }
    }
}

/// Perform renames, mapping the tracked files to their new paths. Returns how many happened.
fn apply(renames: &[Rename], files: &mut [PathBuf]) -> usize {
    match apply_renames(renames) {
        Ok(done) => {
            for (r, new) in renames.iter().zip(done) {
                for f in files.iter_mut().filter(|f| **f == r.from) {
                    f.clone_from(&new);
                }
            }
            renames.len()
        }
        Err(e) => {
            tracing::warn!(error = %e, "deobfuscation rename failed");
            0
        }
    }
}

fn sized(files: &[PathBuf]) -> Vec<(PathBuf, u64)> {
    files
        .iter()
        .filter_map(|f| fs::metadata(f).ok().map(|m| (f.clone(), m.len())))
        .collect()
}

/// Fix extensions, give the main file the job's name and tie subtitles to it
/// (`deobfuscate` + `deobfuscate_subtitles`). Adds the `Deobfuscate` stage lines.
pub(crate) fn deobfuscate(
    job_name: &str,
    ext_ignore: &[String],
    files: &mut [PathBuf],
    stages: &mut Stages,
) {
    let existing: Vec<PathBuf> = files.iter().filter(|f| f.is_file()).cloned().collect();
    let dvd = existing.iter().any(|p| {
        let l = p.to_string_lossy().replace('\\', "/").to_lowercase();
        ["/video_ts/", "/audio_ts/", "/bdmv/"]
            .iter()
            .any(|d| l.contains(d))
    });
    if dvd {
        stages.add(
            DEOBFUSCATE,
            "Deobfuscate skipped due to DVD/Bluray directories",
        );
        return;
    }
    let fixes = plan_extension_fixes(&existing, ext_ignore, |p| {
        fenzbd_sorting::deobfuscate::read_head(p, 200)
    });
    if !fixes.is_empty() {
        let n = apply(&fixes, files);
        if n > 0 {
            stages.add(
                DEOBFUSCATE,
                format!("Deobfuscate corrected the extension of {n} file(s)"),
            );
        }
    }
    let current: Vec<PathBuf> = files.iter().filter(|f| f.is_file()).cloned().collect();
    let renames = plan_deobfuscation(job_name, &sized(&current));
    if !renames.is_empty() {
        let n = apply(&renames, files);
        if n > 0 {
            stages.add(DEOBFUSCATE, format!("Deobfuscate renamed {n} file(s)"));
        }
    }
    let current: Vec<PathBuf> = files.iter().filter(|f| f.is_file()).cloned().collect();
    let subs = plan_subtitle_renames(&sized(&current));
    if !subs.is_empty() {
        let n = apply(&subs, files);
        if n > 0 {
            stages.add(
                DEOBFUSCATE,
                format!("Deobfuscate renamed {n} subtitle file(s)"),
            );
        }
    }
}
