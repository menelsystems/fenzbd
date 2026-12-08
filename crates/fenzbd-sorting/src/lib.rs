//! Release-name guessing, sort strings, file sorting and deobfuscation for fenzbd.
//!
//! This crate is sync and runtime-free: planning functions are pure and return plans that a
//! small, separate step applies to the filesystem.
//!
//! # Modules
//!
//! * [`guess`]: a release-name parser standing in for Python's `guessit` (title, year,
//!   season/episode, dates, resolution, codecs, release group, ...).
//! * [`sorter`]: sorter configuration, matching a job to a sorter, expanding sort strings.
//! * [`mod@plan`] and [`mod@apply`]: turn a job's files into a [`SortPlan`] and perform it.
//! * [`deobfuscate`]: rename obfuscated file names after the job.
//! * [`sanitize`]: file and folder name sanitisation.
//!
//! # Example
//!
//! ```
//! use std::path::Path;
//! use fenzbd_sorting::*;
//!
//! let sorters = vec![Sorter {
//!     name: "tv".into(),
//!     order: 0,
//!     min_size: 0,
//!     multipart_label: String::new(),
//!     sort_string: "%sn/Season %s/%sn - S%0sE%0e - %en.%ext".into(),
//!     sort_cats: vec!["tv".into()],
//!     sort_type: vec![SortType::Tv],
//!     is_active: true,
//! }];
//! let job = "Some.Show.S02E05.The.Title.720p.HDTV.x264-GRP";
//! let sel = select(&sorters, Some("TV"), job, &SortOptions::default()).unwrap();
//! let layout = sel.layout(&JobMeta::default());
//!
//! // before extraction: where does the job folder go?
//! let dir = layout.final_dir(Path::new("/complete"));
//! assert_eq!(dir, Path::new("/complete/Some Show/Season 2"));
//!
//! // after extraction: what happens to the files?
//! let workdir = dir.join(job);
//! let files = [FileEntry::new(workdir.join("0123456789abcdef.mkv"), 700_000_000)];
//! let plan = plan_sort(&layout, &workdir, &files, &PlanOptions::default());
//! assert_eq!(
//!     plan.renames[0].1,
//!     Path::new("/complete/Some Show/Season 2/Some Show - S02E05 - The Title.mkv")
//! );
//! // apply(&plan, &ApplyOptions::default()) performs the moves.
//! ```

pub mod apply;
pub mod deobfuscate;
pub mod error;
mod fsutil;
pub mod guess;
pub mod plan;
pub mod sanitize;
pub mod sorter;
mod template;

pub use apply::{Applied, ApplyOptions, apply, unique_path};
pub use deobfuscate::{
    Rename, apply_renames, biggest_file, guess_extension, has_popular_extension,
    is_probably_obfuscated, plan_deobfuscation, plan_extension_fixes, plan_subtitle_renames,
};
pub use error::{Error, Result};
pub use fenzbd_nzb::scan_password;
pub use fsutil::{copy_move, move_path};
pub use guess::{Date, Guess, MediaKind, ParseOptions, guess_release, parse_release};
pub use plan::{FileEntry, PlanOptions, SortPlan, check_for_multiple, is_sample_name, plan_sort};
pub use sanitize::{FsRules, sanitize_filename_with, sanitize_foldername_with, sanitize_path};
pub use sorter::{
    JobKind, JobMeta, Selection, SortLayout, SortOptions, SortType, Sorter, eval_sort, select,
    select_forced,
};
pub use template::{ends_in_file, from_units, strip_path_elements};
