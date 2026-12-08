//! Turning a [`SortLayout`] plus the extracted files into a [`SortPlan`].
//!
//! Planning is pure: it looks only at the paths and sizes it is given. sabnzbd renames files
//! inside the job folder and then moves everything one level up into the sorted directory; the
//! plan folds both steps into one list of `(from, to)` moves relative to the job folder's parent.
//! Name collisions with files that already exist on disk are resolved when the plan is applied
//! (see [`mod@crate::apply`]).
//!
//! The renaming strategy, in order:
//!
//! 1. Keep files that are big enough (`min_size`), not samples, and not `.vob`/`.bin`.
//! 2. Several files and a season-pack layout: rename each by its own episode number.
//! 3. Several files that look like `CD1`/`Part 2`: rename sequentially with the multipart label.
//! 4. Otherwise rename the largest file; companion files with other extensions follow it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::guess::{Guess, ParseOptions, parse_release};
use crate::sanitize::{sanitize_filename, split_ext};
use crate::sorter::SortLayout;
use crate::template::{Mapping, path_subst, to_lowercase};

/// Extensions never renamed (DVD images and similar).
const EXCLUDED_EXTS: [&str; 2] = [".vob", ".bin"];
/// Folders that mark a DVD/Blu-ray structure which must stay intact.
pub(crate) const IGNORED_MOVIE_FOLDERS: [&str; 3] = ["video_ts", "audio_ts", "bdmv"];
/// Indicators that mark a file as one part of several.
const PART_INDICATORS: [&str; 2] = ["cd", "part"];

static RE_SAMPLE: LazyLock<Regex> = LazyLock::new(|| {
    #[allow(clippy::expect_used)]
    Regex::new(r"(?i)(^|[\W_])(sample|proof)").expect("static regex is valid")
});

/// A file of a finished job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Absolute path of the file.
    pub path: PathBuf,
    /// Size in bytes.
    pub size: u64,
}

impl FileEntry {
    /// Convenience constructor.
    pub fn new(path: impl Into<PathBuf>, size: u64) -> Self {
        Self {
            path: path.into(),
            size,
        }
    }
}

/// Planning knobs.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlanOptions {
    /// Refines the filename-based sample check: called for files whose *name* looks like a
    /// sample, it returns whether the file really is one (sabnzbd consults the media duration so
    /// `The.Moment.of.Proof.S01E01` is not mistaken for a sample). Without it every name match
    /// counts as a sample.
    pub confirm_sample: Option<fn(&Path) -> bool>,
}

/// The moves that sort a finished job.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SortPlan {
    /// Directory the files end up in (the parent of the job folder, or the job folder itself
    /// when it holds a DVD/Blu-ray structure and nothing is moved up).
    pub target_dir: PathBuf,
    /// `(from, to)` moves in the order they should be applied. Files whose name and place do not
    /// change are omitted.
    pub renames: Vec<(PathBuf, PathBuf)>,
    /// Job folder to remove once it is empty after the moves (and empty sub-folders below it).
    pub cleanup_dir: Option<PathBuf>,
}

impl SortPlan {
    /// The final location of `original` according to the plan.
    #[must_use]
    pub fn destination_of<'a>(&'a self, original: &'a Path) -> &'a Path {
        self.renames
            .iter()
            .find(|(from, _)| from == original)
            .map_or(original, |(_, to)| to.as_path())
    }
}

/// Whether a file name looks like a sample (`sample`/`proof` at a word start).
#[must_use]
pub fn is_sample_name(file_name: &str) -> bool {
    RE_SAMPLE.is_match(file_name)
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

fn lower_ext(name: &str) -> String {
    split_ext(name).1.to_lowercase()
}

#[derive(Debug, Clone)]
struct Tracked {
    orig: PathBuf,
    cur: PathBuf,
    size: u64,
}

struct Planner<'a> {
    workdir: &'a Path,
    files: Vec<Tracked>,
}

/// Plan the renames and moves for a finished job.
///
/// `workdir` is the job folder (where the files were extracted) and `files` every file the job
/// produced, with sizes. With a layout that does not rename files, everything is simply moved
/// one level up into the sorted directory.
#[must_use]
pub fn plan_sort(
    layout: &SortLayout,
    workdir: &Path,
    files: &[FileEntry],
    opts: &PlanOptions,
) -> SortPlan {
    let mut p = Planner {
        workdir,
        files: files
            .iter()
            .map(|f| Tracked {
                orig: f.path.clone(),
                cur: f.path.clone(),
                size: f.size,
            })
            .collect(),
    };
    if let Some(template) = &layout.filename {
        p.rename(layout, template, opts);
    }
    p.finish()
}

impl Planner<'_> {
    fn inside(&self, p: &Path) -> bool {
        p.starts_with(self.workdir) && p != self.workdir
    }

    /// Whether the file sits in a DVD/Blu-ray folder structure that must stay intact.
    fn in_movie_folder(&self, t: &Tracked) -> bool {
        t.orig
            .strip_prefix(self.workdir)
            .ok()
            .and_then(|rel| rel.components().next())
            .is_some_and(|c| {
                let c = c.as_os_str().to_string_lossy().to_lowercase();
                IGNORED_MOVIE_FOLDERS.contains(&c.as_str())
            })
    }

    fn finish(self) -> SortPlan {
        let has_movie_folder = self.files.iter().any(|t| self.in_movie_folder(t));
        let parent = self.workdir.parent().unwrap_or(self.workdir);
        let (target_dir, move_up) = if has_movie_folder {
            (self.workdir.to_path_buf(), false)
        } else {
            (parent.to_path_buf(), true)
        };
        let renames = self
            .files
            .iter()
            .filter_map(|t| {
                let dest = match t.cur.strip_prefix(self.workdir) {
                    Ok(rel) if move_up && self.inside(&t.cur) => parent.join(rel),
                    _ => t.cur.clone(),
                };
                (dest != t.orig).then(|| (t.orig.clone(), dest))
            })
            .collect();
        SortPlan {
            target_dir,
            renames,
            cleanup_dir: move_up.then(|| self.workdir.to_path_buf()),
        }
    }

    /// A name for `path` that no other tracked file (other than `except`) currently uses.
    fn unique(&self, path: PathBuf, except: Option<usize>) -> PathBuf {
        let taken = |p: &Path| {
            self.files
                .iter()
                .enumerate()
                .any(|(i, t)| Some(i) != except && t.cur == p)
        };
        if !taken(&path) {
            return path;
        }
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = file_name(&path);
        let (stem, ext) = split_ext(&name);
        (1..)
            .map(|n| dir.join(format!("{stem}.{n}{ext}")))
            .find(|p| !taken(p))
            .unwrap_or(path)
    }

    fn set_cur(&mut self, idx: usize, new_name: &str) -> PathBuf {
        let target = self.unique(self.workdir.join(sanitize_filename(new_name)), Some(idx));
        self.files[idx].cur = target.clone();
        target
    }

    fn eligible(&self, opts: &PlanOptions, min_size: u64) -> Vec<usize> {
        self.files
            .iter()
            .enumerate()
            .filter(|(_, t)| {
                let name = file_name(&t.cur);
                !EXCLUDED_EXTS.contains(&lower_ext(&name).as_str())
                    && t.size >= min_size
                    && !(is_sample_name(&name)
                        && opts.confirm_sample.is_none_or(|confirm| confirm(&t.cur)))
            })
            .map(|(i, _)| i)
            .collect()
    }

    fn rename(&mut self, layout: &SortLayout, template: &str, opts: &PlanOptions) {
        if self.files.is_empty() {
            return;
        }
        let eligible = self.eligible(opts, layout.min_size);
        if eligible.is_empty() {
            tracing::debug!("no files left to rename after filtering");
            return;
        }
        if eligible.len() > 1 {
            if let Some(pack) = &layout.season_pack_name {
                if self.rename_season_pack(&eligible, pack) {
                    return;
                }
                tracing::debug!("season pack sorting did not rename any files");
            }
            if !layout.multipart_label.is_empty()
                && self.rename_sequential(&eligible, layout, template)
            {
                return;
            }
        }
        self.rename_largest(&eligible, template);
    }

    fn rename_season_pack(&mut self, eligible: &[usize], pack_name: &str) -> bool {
        let mut success = false;
        for &idx in eligible {
            let name = file_name(&self.files[idx].cur);
            let (stem, ext) = split_ext(&name);
            let (stem, ext) = (stem.to_owned(), ext.to_owned());
            let episodes = parse_release(&stem, ParseOptions::default()).episodes;
            if episodes.is_empty() {
                tracing::debug!(file = %name, "no episode info in season pack file name");
                continue;
            }
            let (plain, padded) = crate::template::format_numbers(&episodes);
            let mapping: Mapping = [
                ("%e", plain.as_str()),
                ("%GI<episode>", &plain),
                ("%G.I<episode>", &plain),
                ("%G_I<episode>", &plain),
                ("%0e", &padded),
                ("%fn", &stem),
                ("%ext", ext.trim_start_matches('.')),
            ]
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
            let new_stem = to_lowercase(&path_subst(pack_name, &mapping));
            self.set_cur(idx, &format!("{new_stem}{ext}"));
            success = true;

            // Companion files ("similar": same stem, not eligible themselves) follow.
            for (j, sim_name) in self.top_level_names() {
                if j == idx || eligible.contains(&j) || !sim_name.starts_with(&stem) {
                    continue;
                }
                let renamed = sim_name.replacen(&stem, &new_stem, 1);
                self.set_cur(j, &renamed);
            }
        }
        success
    }

    /// `(index, file name)` of tracked files that sit directly in the job folder.
    fn top_level_names(&self) -> Vec<(usize, String)> {
        self.files
            .iter()
            .enumerate()
            .filter(|(_, t)| t.cur.parent() == Some(self.workdir))
            .map(|(i, t)| (i, file_name(&t.cur)))
            .collect()
    }

    fn rename_sequential(
        &mut self,
        eligible: &[usize],
        layout: &SortLayout,
        template: &str,
    ) -> bool {
        let names: Vec<String> = eligible
            .iter()
            .map(|&i| file_name(&self.files[i].cur))
            .collect();
        let Some(parts) = check_for_multiple(&names) else {
            return false;
        };
        let mut renamed: BTreeSet<PathBuf> = BTreeSet::new();
        let mut done: Vec<(usize, String)> = Vec::new();
        for (number, name) in &parts {
            let Some(&idx) = eligible
                .iter()
                .find(|&&i| file_name(&self.files[i].cur) == *name)
            else {
                continue;
            };
            let (stem, ext) = split_ext(name);
            let mapping: Mapping = [
                ("%1", number.to_string()),
                ("%fn", stem.to_owned()),
                ("%ext", ext.trim_start_matches('.').to_owned()),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect();
            let base = path_subst(&format!("{template}{}", layout.multipart_label), &mapping);
            let new_name = format!("{}{ext}", to_lowercase(&base));
            let target = self.set_cur(idx, &new_name);
            renamed.insert(target);
            done.push((idx, ext.to_owned()));
        }
        if done.is_empty() {
            return false;
        }
        for (_, ext) in done {
            self.rename_similar(&ext, template, &renamed);
        }
        true
    }

    fn rename_largest(&mut self, eligible: &[usize], template: &str) {
        let mut largest: Option<usize> = None;
        for &i in eligible {
            if largest.is_none_or(|l| self.files[i].size > self.files[l].size) {
                largest = Some(i);
            }
        }
        let Some(idx) = largest else { return };
        let name = file_name(&self.files[idx].cur);
        let (stem, ext) = split_ext(&name);
        let mapping: Mapping = [
            ("%fn", stem.to_owned()),
            ("%ext", ext.trim_start_matches('.').to_owned()),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let new_name = sanitize_filename(&format!(
            "{}{ext}",
            to_lowercase(&path_subst(template, &mapping))
        ));
        let new_path = self.workdir.join(&new_name);
        let ext = ext.to_owned();
        if new_path == self.files[idx].cur {
            tracing::debug!(path = %new_path.display(), "new path equals old path, skipping rename");
        } else if self.files.iter().any(|t| t.cur == new_path) {
            tracing::debug!(path = %new_path.display(), "target already exists, skipping rename");
        } else {
            self.files[idx].cur = new_path.clone();
            let skipped = BTreeSet::from([new_path]);
            self.rename_similar(&ext, template, &skipped);
        }
    }

    /// Give the other files of the job names matching the renamed main file. Files with the
    /// same extension as the main file are moved but keep their name; `skipped` are left alone.
    fn rename_similar(&mut self, skip_ext: &str, template: &str, skipped: &BTreeSet<PathBuf>) {
        let skip_ext = skip_ext.to_lowercase();
        for i in 0..self.files.len() {
            let cur = self.files[i].cur.clone();
            if !self.inside(&cur) || skipped.contains(&cur) || self.in_movie_folder(&self.files[i])
            {
                continue;
            }
            let name = file_name(&cur);
            let (stem, ext) = split_ext(&name);
            let new_name = if ext.to_lowercase() == skip_ext {
                name.clone()
            } else {
                let mapping: Mapping = [
                    ("%fn", stem.to_owned()),
                    ("%ext", ext.trim_start_matches('.').to_owned()),
                ]
                .into_iter()
                .map(|(k, v)| (k.to_owned(), v))
                .collect();
                format!("{}{ext}", path_subst(template, &mapping))
            };
            let target = self.workdir.join(sanitize_filename(&new_name));
            if target != cur {
                let target = self.unique(target, Some(i));
                self.files[i].cur = target;
            }
        }
    }
}

/// Find a set of files that look like the parts of a multi-part release (`Movie.CD1.iso`,
/// `Movie.Part2.iso`): same title, a `cd` or `part` number each (the first indicator found locks
/// the kind), all numbers distinct and consecutive. `names` are file names, not paths.
///
/// Returns `(number, name)` pairs in input order, or `None` when there is no such set.
#[must_use]
pub fn check_for_multiple(names: &[String]) -> Option<Vec<(u32, String)>> {
    let mut candidates: Vec<(u32, String)> = Vec::new();
    let mut wanted_title: Option<String> = None;
    let mut indicators: Vec<&str> = PART_INDICATORS.to_vec();
    let opts = ParseOptions { parts: true };

    for name in names {
        // The prefix lets indicators at the very start of a file name register as well.
        let guess = parse_release(&format!("PREFIX {name}"), opts);
        let Some(title) = guess.title.clone() else {
            continue;
        };
        if indicator(&guess, "cd").is_none() && indicator(&guess, "part").is_none() {
            continue;
        }
        let wanted = wanted_title.get_or_insert_with(|| title.clone());
        if *wanted != title {
            continue;
        }
        for ind in indicators.clone() {
            if let Some(value) = indicator(&guess, ind) {
                if value != 0 && !candidates.iter().any(|(n, _)| *n == value) {
                    candidates.push((value, name.clone()));
                    indicators = vec![ind];
                    break;
                }
            }
        }
    }

    let (min, max) = (
        candidates.iter().map(|c| c.0).min()?,
        candidates.iter().map(|c| c.0).max()?,
    );
    let consecutive = u32::try_from(candidates.len()).is_ok_and(|n| max - min + 1 == n);
    (candidates.len() >= 2 && consecutive).then_some(candidates)
}

fn indicator(g: &Guess, which: &str) -> Option<u32> {
    match which {
        "cd" => g.cd,
        _ => g.part,
    }
}

#[cfg(test)]
mod tests;
