//! Sorter configuration, matching a job against the configured sorters, and expanding the sort
//! string into a [`SortLayout`] (target directory and file name template).
//!
//! # Flow
//!
//! 1. [`select`] picks the first active sorter (by `order`) whose categories contain the job's
//!    category and whose `sort_type` accepts the guessed job type.
//! 2. [`Selection::layout`] expands the sort string with values from the release-name guess and
//!    optional NZB metadata, yielding the directory (relative to the complete folder) and the
//!    file-name template.
//! 3. [`crate::plan_sort`] turns a layout plus the extracted files into a [`crate::SortPlan`].

use std::path::{Path, PathBuf};

use crate::guess::{Guess, MediaKind, guess_release};
use crate::sanitize::sanitize_foldername;
use crate::template::{
    Marker, descriptions, ends_in_file, expand, format_numbers, lowercase_braced,
    strip_path_elements, tidy_joints, titles,
};

/// Content type a sorter is restricted to (sabnzbd's numeric `sort_type` codes).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SortType {
    /// Any content (0).
    All,
    /// TV episodes and season packs (1).
    Tv,
    /// Date-based shows (2).
    Date,
    /// Movies (3).
    Movie,
    /// Everything that is not recognisably media (4).
    Unknown,
}

impl SortType {
    /// Convert from sabnzbd's numeric code.
    #[must_use]
    pub fn from_code(code: i64) -> Option<Self> {
        Some(match code {
            0 => SortType::All,
            1 => SortType::Tv,
            2 => SortType::Date,
            3 => SortType::Movie,
            4 => SortType::Unknown,
            _ => return None,
        })
    }

    /// The numeric code used in the ini file.
    #[must_use]
    pub fn code(self) -> u8 {
        match self {
            SortType::All => 0,
            SortType::Tv => 1,
            SortType::Date => 2,
            SortType::Movie => 3,
            SortType::Unknown => 4,
        }
    }
}

/// The type detected for a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum JobKind {
    /// TV episode or season pack.
    Tv,
    /// Date-based episode.
    Date,
    /// Movie.
    Movie,
    /// Anything else.
    Unknown,
}

impl JobKind {
    /// sabnzbd's name for the type.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            JobKind::Tv => "tv",
            JobKind::Date => "date",
            JobKind::Movie => "movie",
            JobKind::Unknown => "unknown",
        }
    }

    /// The matching [`SortType`] value.
    #[must_use]
    pub fn sort_type(self) -> SortType {
        match self {
            JobKind::Tv => SortType::Tv,
            JobKind::Date => SortType::Date,
            JobKind::Movie => SortType::Movie,
            JobKind::Unknown => SortType::Unknown,
        }
    }

    fn of(guess: &Guess) -> Self {
        match guess.kind {
            MediaKind::Episode if guess.date.is_some() => JobKind::Date,
            MediaKind::Episode => JobKind::Tv,
            MediaKind::Movie => JobKind::Movie,
            MediaKind::Unknown => JobKind::Unknown,
        }
    }
}

/// One configured sorter (`[[name]]` in the `sorters` ini section).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sorter {
    /// Section name.
    pub name: String,
    /// Evaluation order, lowest first.
    pub order: u32,
    /// Minimum size in bytes for a file to be renamed (see [`crate::from_units`]).
    pub min_size: u64,
    /// Label appended to the file name for multi-part releases, with `%1` the part number.
    pub multipart_label: String,
    /// The sort string, e.g. `%sn/Season %s/%sn - S%0sE%0e - %en.%ext`.
    pub sort_string: String,
    /// Categories this sorter applies to (case-insensitive).
    pub sort_cats: Vec<String>,
    /// Content types it applies to; empty or containing [`SortType::All`] means all.
    pub sort_type: Vec<SortType>,
    /// Inactive sorters never match.
    pub is_active: bool,
}

impl Sorter {
    fn category_matches(&self, cat: Option<&str>) -> bool {
        self.is_active
            && !self.sort_string.is_empty()
            && !self.sort_cats.is_empty()
            && cat.is_some_and(|c| {
                let c = c.to_lowercase();
                self.sort_cats.iter().any(|s| s.to_lowercase() == c)
            })
    }

    /// Whether the sorter accepts jobs of `kind`.
    #[must_use]
    pub fn accepts(&self, kind: JobKind) -> bool {
        self.sort_type.is_empty()
            || self
                .sort_type
                .iter()
                .any(|t| *t == SortType::All || *t == kind.sort_type())
    }
}

/// Global switches that influence matching.
#[derive(Debug, Clone, Copy)]
pub struct SortOptions {
    /// `enable_season_sorting`: handle season packs (default on).
    pub enable_season_sorting: bool,
}

impl Default for SortOptions {
    fn default() -> Self {
        Self {
            enable_season_sorting: true,
        }
    }
}

/// Optional NZB metadata that overrides guessed values. Untrusted: it is sanitised before use.
#[derive(Debug, Clone, Copy, Default)]
pub struct JobMeta<'a> {
    /// `propername` metadata, replaces the title.
    pub proper_name: Option<&'a str>,
    /// `episodename` metadata, replaces the episode title.
    pub episode_name: Option<&'a str>,
    /// `year` metadata.
    pub year: Option<&'a str>,
}

/// A sorter that matched a job.
#[derive(Debug, Clone)]
pub struct Selection<'a> {
    /// The matching sorter.
    pub sorter: &'a Sorter,
    /// What the job name was guessed to be.
    pub guess: Guess,
    /// The detected job type.
    pub kind: JobKind,
    /// The job name the guess was made from.
    pub job_name: String,
    season_pack_candidate: bool,
}

/// Pick the sorter for a job: the first (by `order`) that is active, lists `cat` and accepts the
/// guessed type. Returns `None` when no sorter matches or the job name is empty.
#[must_use]
pub fn select<'a>(
    sorters: &'a [Sorter],
    cat: Option<&str>,
    job_name: &str,
    opts: &SortOptions,
) -> Option<Selection<'a>> {
    let mut ordered: Vec<&Sorter> = sorters.iter().collect();
    ordered.sort_by_key(|s| s.order);
    let mut guessed: Option<(Guess, JobKind)> = None;
    for sorter in ordered {
        if !sorter.category_matches(cat) {
            continue;
        }
        if guessed.is_none() {
            let guess = guess_release(job_name).ok()?;
            let kind = JobKind::of(&guess);
            guessed = Some((guess, kind));
        }
        let (guess, kind) = guessed.clone()?;
        if !sorter.accepts(kind) {
            tracing::debug!(job = job_name, sorter = %sorter.name, ?kind, "sorter restricted to other types");
            continue;
        }
        tracing::debug!(job = job_name, sorter = %sorter.name, "matched sorter");
        return Some(Selection::new(sorter, guess, kind, job_name, opts));
    }
    tracing::debug!(job = job_name, "no matching sorter");
    None
}

/// Use `sorter` regardless of its category, type or active flag (sabnzbd's `force`, used for
/// previews). Returns `None` for an empty job name.
#[must_use]
pub fn select_forced<'a>(
    sorter: &'a Sorter,
    job_name: &str,
    opts: &SortOptions,
) -> Option<Selection<'a>> {
    let guess = guess_release(job_name).ok()?;
    let kind = JobKind::of(&guess);
    Some(Selection::new(sorter, guess, kind, job_name, opts))
}

impl<'a> Selection<'a> {
    fn new(
        sorter: &'a Sorter,
        guess: Guess,
        kind: JobKind,
        job_name: &str,
        opts: &SortOptions,
    ) -> Self {
        // A single season with no episodes (`S01`) or several (`S01E01-02-03`) is a season pack.
        let season_pack_candidate = kind == JobKind::Tv
            && opts.enable_season_sorting
            && guess.seasons.len() == 1
            && guess.episodes.len() != 1;
        Selection {
            sorter,
            guess,
            kind,
            job_name: job_name.to_owned(),
            season_pack_candidate,
        }
    }

    /// Expand the sort string into the directory and file name template for this job.
    #[must_use]
    pub fn layout(&self, meta: &JobMeta<'_>) -> SortLayout {
        build_layout(self, meta)
    }
}

/// The expanded sort string.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SortLayout {
    /// Name of the sorter that produced this layout.
    pub sorter_name: String,
    /// The detected job type.
    pub kind: JobKind,
    /// Directory relative to the complete folder (absolute when the sort string is). Empty when
    /// the sort string has no directory part.
    pub dir: PathBuf,
    /// File name template (without extension) when the sort string ends in `.%ext` or `%fn`;
    /// `None` means files are not renamed. May still contain `%fn` and `%1`.
    pub filename: Option<String>,
    /// Name template for season packs, with episode markers still unexpanded.
    pub season_pack_name: Option<String>,
    /// Label for multi-part files (`%1` is the part number).
    pub multipart_label: String,
    /// Minimum size in bytes for a file to be renamed.
    pub min_size: u64,
    /// The sort string is absolute, so it may lead outside of the complete folder.
    pub absolute: bool,
}

impl SortLayout {
    /// The directory the job ends up in: `complete_dir` joined with [`SortLayout::dir`].
    #[must_use]
    pub fn final_dir(&self, complete_dir: &Path) -> PathBuf {
        if self.dir.as_os_str().is_empty() {
            complete_dir.to_path_buf()
        } else {
            complete_dir.join(&self.dir)
        }
    }

    /// Whether files get renamed at all.
    #[must_use]
    pub fn renames_files(&self) -> bool {
        self.filename.is_some()
    }

    /// Whether season-pack handling applies.
    #[must_use]
    pub fn is_season_pack(&self) -> bool {
        self.season_pack_name.is_some()
    }
}

fn digits_at(s: &str, from: usize, len: usize) -> String {
    s.chars().skip(from).take(len).collect()
}

/// `os.path.split` for `/`-separated strings.
fn split_last(path: &str) -> (&str, &str) {
    match path.rfind('/') {
        None => ("", path),
        Some(i) => {
            let head = &path[..i];
            let head = if head.is_empty() || head.chars().all(|c| c == '/') {
                "/"
            } else {
                head.trim_end_matches('/')
            };
            (head, &path[i + 1..])
        }
    }
}

/// Make every element of a `/`-separated directory safe to create (illegal characters, length,
/// trailing dots), keeping a leading `/`.
fn sanitize_dir(dir: &str) -> PathBuf {
    let mut out = PathBuf::new();
    if dir.starts_with('/') {
        out.push("/");
    }
    for element in dir.split('/').filter(|e| !e.is_empty()) {
        out.push(sanitize_foldername(element));
    }
    out
}

fn build_layout(sel: &Selection<'_>, meta: &JobMeta<'_>) -> SortLayout {
    let g = &sel.guess;
    let sorter = sel.sorter;

    // --- values -------------------------------------------------------------------------------
    let title_case = titles(meta.proper_name, g, &sel.job_name, true);
    let title = titles(meta.proper_name, g, &sel.job_name, false);
    let ep_name = descriptions(meta.episode_name, g);

    let mut year = meta.year.map(sanitize_foldername).unwrap_or_default();
    if year.is_empty() {
        year = g
            .year
            .map(|y| y.to_string())
            .or_else(|| g.date.map(|d| d.year.to_string()))
            .unwrap_or_default();
    }
    let (decade, decade_two) = if year.is_empty() {
        (String::new(), String::new())
    } else {
        (
            format!("{}0", digits_at(&year, 2, 1)),
            format!("{}0", digits_at(&year, 0, 3)),
        )
    };
    let (season, season_two) = format_numbers(&g.seasons);
    let (episode, episode_two) = format_numbers(&g.episodes);
    let (month, month_two, day, day_two) = g.date.map_or_else(Default::default, |d| {
        (
            d.month.to_string(),
            format!("{:02}", d.month),
            d.day.to_string(),
            format!("{:02}", d.day),
        )
    });

    // --- sort string --------------------------------------------------------------------------
    let mut sort_string = sorter.sort_string.clone();
    let mut is_season_pack = sel.season_pack_candidate;
    let mut season_pack_name = String::new();
    let extension = ends_in_file(&sort_string);
    if extension {
        // `.%ext` goes (also when followed by a closing `}`); other %ext markers stay.
        if let Some(stripped) = sort_string.strip_suffix(".%ext") {
            sort_string = stripped.to_owned();
        } else if let Some(stripped) = sort_string.strip_suffix(".%ext}") {
            sort_string = format!("{stripped}}}");
        }
        if is_season_pack {
            season_pack_name = split_last(&sort_string).1.to_owned();
            if ![
                "%e",
                "%0e",
                "%GI<episode>",
                "%G.I<episode>",
                "%G_I<episode>",
            ]
            .iter()
            .any(|m| season_pack_name.contains(m))
            {
                tracing::debug!(job = %sel.job_name, "season pack handling cancelled: no episode marker");
                is_season_pack = false;
            }
        }
    } else if is_season_pack {
        tracing::debug!(job = %sel.job_name, "season pack handling cancelled: sort string does not rename files");
        is_season_pack = false;
    }

    // Value of each marker. Episode numbers are held back while the season-pack file name
    // is built, so that it keeps them as markers for the per-file rename.
    let desc = if sel.kind == JobKind::Date {
        ep_name.plain.as_str()
    } else {
        ""
    };
    let value_of = |marker: &Marker<'_>, with_episode: bool| -> Option<String> {
        if marker.is_episode() && !with_episode {
            return None;
        }
        let text = match *marker {
            Marker::Guessed {
                property: "episode",
                ..
            } => episode.as_str(),
            Marker::Guessed { spacer, property } => {
                let v = g.property(property).unwrap_or_default();
                return Some(match spacer {
                    Some(c) => v.replace(' ', &c.to_string()),
                    None => v,
                });
            }
            Marker::Fixed(m) => match m {
                "%title" | "%t" | "%sN" => title.plain.as_str(),
                "%.title" | "%.t" | "%s.N" => title.dots.as_str(),
                "%_title" | "%_t" | "%s_N" => title.underscores.as_str(),
                "%sn" => title_case.plain.as_str(),
                "%s.n" => title_case.dots.as_str(),
                "%s_n" => title_case.underscores.as_str(),
                "%dn" => sel.job_name.as_str(),
                "%r" => g.screen_size.as_deref().unwrap_or(""),
                "%year" | "%y" => year.as_str(),
                "%decade" => decade.as_str(),
                "%0decade" => decade_two.as_str(),
                "%en" => ep_name.plain.as_str(),
                "%e.n" => ep_name.dots.as_str(),
                "%e_n" => ep_name.underscores.as_str(),
                // Legacy: only dated shows have a description.
                "%desc" => desc,
                "%s" => season.as_str(),
                "%0s" => season_two.as_str(),
                "%m" => month.as_str(),
                "%0m" => month_two.as_str(),
                "%d" => day.as_str(),
                "%0d" => day_two.as_str(),
                "%e" => episode.as_str(),
                "%0e" => episode_two.as_str(),
                // `%fn`, `%ext` (and anything else) are filled in per file later.
                _ => return None,
            },
        };
        Some(text.to_owned())
    };
    if is_season_pack {
        season_pack_name = tidy_joints(&expand(&season_pack_name, |m| value_of(m, false)));
    }

    let path = tidy_joints(&expand(&sort_string, |m| value_of(m, true)));
    let path = strip_path_elements(&lowercase_braced(&path));
    let path = if path == "." { String::new() } else { path };

    let (dir, filename) = if extension {
        let (head, tail) = split_last(&path);
        (head.to_owned(), Some(tail.to_owned()))
    } else {
        (path, None)
    };
    // A relative sort string must not turn absolute because a leading marker expanded to nothing.
    let dir = if dir.starts_with('/') && !sort_string.starts_with('/') {
        dir.trim_start_matches('/').to_owned()
    } else {
        dir
    };
    let filename = filename.filter(|f| !f.is_empty() && f != ".");
    let dir = sanitize_dir(&dir);

    let absolute = !sorter.sort_string.is_empty()
        && (Path::new(&sorter.sort_string).is_absolute()
            || sorter.sort_string.starts_with(['/', '\\']));

    SortLayout {
        sorter_name: sorter.name.clone(),
        kind: sel.kind,
        dir,
        filename: filename.clone(),
        season_pack_name: (is_season_pack && filename.is_some()).then_some(season_pack_name),
        multipart_label: sorter.multipart_label.clone(),
        min_size: sorter.min_size,
        absolute,
    }
}

/// Preview the result of a sort string for a job name, as shown in the UI: the path with a
/// placeholder file name, `.ext` appended when files are renamed, a trailing `/` otherwise.
/// Returns `None` for an empty job name or sort string.
#[must_use]
pub fn eval_sort(sort_string: &str, job_name: &str, multipart_label: &str) -> Option<String> {
    const PLACEHOLDER: &str = "Original Filename";
    let job_name = sanitize_foldername(job_name);
    if job_name.is_empty() || sort_string.is_empty() {
        return None;
    }
    let sorter = Sorter {
        name: "config__eval_sort".to_owned(),
        order: 0,
        min_size: 0,
        multipart_label: multipart_label.to_owned(),
        sort_string: sort_string.to_owned(),
        sort_cats: Vec::new(),
        sort_type: Vec::new(),
        is_active: true,
    };
    let sel = select_forced(&sorter, &job_name, &SortOptions::default())?;
    let layout = sel.layout(&JobMeta::default());
    // A preview for people and API clients: `/` on every OS.
    let mut dir = layout.dir.to_string_lossy().into_owned();
    if cfg!(windows) {
        dir = dir.replace('\\', "/");
    }
    let mut path = match (&layout.filename, dir.is_empty()) {
        (Some(f), true) => f.clone(),
        (Some(f), false) => format!("{dir}/{f}"),
        (None, _) => dir,
    };
    path = path.replace("%fn", PLACEHOLDER);
    if !multipart_label.is_empty() {
        path = path.replace("%1", &multipart_label.replace("%1", "1"));
    }
    if layout.renames_files() {
        path.push_str(".ext");
    } else if path.is_empty() {
        return Some("./".to_owned());
    } else {
        path.push('/');
    }
    Some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sorter(sort_string: &str) -> Sorter {
        Sorter {
            name: "test".to_owned(),
            order: 0,
            min_size: 1234,
            multipart_label: String::new(),
            sort_string: sort_string.to_owned(),
            sort_cats: vec!["*".to_owned(), "sortme".to_owned()],
            sort_type: Vec::new(),
            is_active: true,
        }
    }

    fn layout_of(sort_string: &str, job: &str) -> SortLayout {
        let s = sorter(sort_string);
        select_forced(&s, job, &SortOptions::default())
            .expect("selection")
            .layout(&JobMeta::default())
    }

    #[test]
    fn split_last_behaves_like_os_path_split() {
        assert_eq!(split_last("a/b/c"), ("a/b", "c"));
        assert_eq!(split_last("c"), ("", "c"));
        assert_eq!(split_last("/c"), ("/", "c"));
        assert_eq!(split_last("a/c"), ("a", "c"));
    }

    #[test]
    fn eval_sort_previews() {
        let job = "Fenzbd.rocks.2024.xvid.576p-Crew";
        assert_eq!(eval_sort("", "", ""), None);
        assert_eq!(eval_sort("XYZ", "", ""), None);
        assert_eq!(eval_sort("", "Job", ""), None);
        assert_eq!(
            eval_sort("%r/%y/%sn", job, "").as_deref(),
            Some("576p/2024/Fenzbd Rocks/")
        );
        assert_eq!(
            eval_sort("%r/%y/%sn.%ext", job, "").as_deref(),
            Some("576p/2024/Fenzbd Rocks.ext")
        );
        assert_eq!(
            eval_sort("{%s.n.%r.%y}+%GI<release_group>", job, "").as_deref(),
            Some("fenzbd.rocks.576p.2024+Crew/")
        );
        assert_eq!(
            eval_sort("%s_n_%r_%y_%GI<release_group>%1.%ext", job, "_part%1").as_deref(),
            Some("Fenzbd_Rocks_576p_2024_Crew_part1.ext")
        );
        assert_eq!(
            eval_sort("{%s.n.%r.%y}+%GI<release_group>/%fn", job, "").as_deref(),
            Some("fenzbd.rocks.576p.2024+Crew/Original Filename.ext")
        );
        assert_eq!(
            eval_sort("%dn%1.%ext", job, "-part%1").as_deref(),
            Some("Fenzbd.rocks.2024.xvid.576p-Crew-part1.ext")
        );
    }

    #[test]
    fn final_path_and_filename_cases() {
        // (job, sort string, dir, filename)
        let cases: &[(&str, &str, &str, &str)] = &[
            // dated show, padded and unpadded date parts, %desc
            (
                "Their.Daily.Program.20290305.Big.Win.1080p.aac.hdtv-grpx.mkv",
                "%0m.%y/%t (%0d.%0m.%y) %desc.%ext",
                "03.2029",
                "Their Daily Program (05.03.2029) Big Win",
            ),
            (
                "Their.Daily.Program.20290707.Bigger.Wins.2160p.dts.bluray-grpx.mkv",
                "%m.%y/%t (%d.%m.%y) %desc.%ext",
                "7.2029",
                "Their Daily Program (7.7.2029) Bigger Wins",
            ),
            // lower-cased directory, decade
            (
                "WOW!.1988.11.30.720p.hd-tv",
                "{%t}/%r_%0decade/%t %0d-%0m-%y.%ext",
                "wow!/720p_1980",
                "WOW! 30-11-1988",
            ),
            // day-month-year date and the raw job name
            (
                "1999 B.C. 17-03-2001 360i dvd-r.avi",
                "%0d/%0m/%y/%dn.%r.%ext",
                "17/03/2001",
                "1999 B.C. 17-03-2001 360i dvd-r.avi.360i",
            ),
            (
                "Hallo_Hallo_09-OCT-1985",
                "%0m/%0d/%y/%.t.%ext",
                "10/09/1985",
                "Hallo.Hallo",
            ),
            // generic properties; unknown or missing ones expand to nothing
            (
                "www.example.net Hallo_Hallo_09-OCT-1985",
                "%GI<website>/%GI<missing_prop>/%y-%0m-%0d/%.t%GI<audio_codec>.%ext",
                "www.example.net/1985-10-09",
                "Hallo.Hallo",
            ),
            // title case keeps minor words lower case
            (
                "wilbur.joins.the.circus.s07e55-crw.mkv",
                "%sn/S%s/%sn %sx%0e %en.%ext",
                "Wilbur Joins the Circus/S7",
                "Wilbur Joins the Circus 7x55 crw",
            ),
            // no season or episode: markers vanish, joints are tidied
            (
                "dot's_SILLY_cafe",
                "%sn/E%0e S%0s - %en/%sn - E%0eS%0s - %en.%ext",
                "Dot's Silly Cafe/E S -",
                "Dot's Silly Cafe - ES -",
            ),
            (
                "Baking with Marjorie S01E14 Scones 2160p DD5.1 Tea",
                "{%s.N}/%0sx%e %en/%s_N %0sx%0e %en (%r).%ext",
                "baking.with.marjorie/01x14 Scones",
                "Baking_with_Marjorie 01x14 Scones (2160p)",
            ),
            (
                "Poppy _ (1989) _ S01E03 _ 480i.avi",
                "%dn.%ext",
                "",
                "Poppy _ (1989) _ S01E03 _ 480i.avi",
            ),
            // %desc is empty outside dated shows
            (
                "Cats.and.Dogs.S125E201.Oh.My.Word.4320p.mkv",
                "%sn/Series %s/X%0e_%desc.%ext",
                "Cats and Dogs/Series 125",
                "X201",
            ),
            // spacer variants of generic properties
            (
                "[www.example.com]Window.Box.Gardens.S03E14.Herb.Pots.dts.hvec-GrpLuv.mkv",
                "%s.N.%G.I<audio_codec>.S%0sE%0e.(%e.n).%GI<release_group>@%GI<website>.%ext",
                "",
                "Window.Box.Gardens.DTS.S03E14.(Herb.Pots).hvec-GrpLuv@www.example.com",
            ),
            (
                "Window.Box.Gardens.S03E14.DD+5.1.x265.Hi10-GrpLuv.mkv",
                "%s_N_%G_I<audio_codec>_%G.I<color_depth>_%G_I<video_codec>_S%0sE%0e.%ext",
                "",
                "Window_Box_Gardens_Dolby_Digital_Plus_10-bit_H.265_S03E14",
            ),
            (
                "Lumieres.Dansantes.1983.2160p.WEB-DL.DDP5.1.H.264-OptGrp.mkv",
                "%year/%r/%title+%G.I<release_group>.%ext",
                "1983/2160p",
                "Lumieres Dansantes+OptGrp",
            ),
            (
                "The Lucky Cat 1922 540i Tape ac3 mono-HnL proof sample.avi",
                "%year/%_t_%G.I<other>.%ext",
                "1922",
                "The_Lucky_Cat_Proof-Sample",
            ),
            // no file part: everything is directory
            (
                "Toy_Car_Races_at_Brighton_[2015]",
                "%0decade-era/%_t_%y",
                "2010-era/Toy_Car_Races_at_Brighton_2015",
                "",
            ),
        ];
        for (job, sort_string, dir, filename) in cases {
            let l = layout_of(sort_string, job);
            assert_eq!(l.dir, PathBuf::from(dir), "dir of {job}");
            assert_eq!(
                l.filename.as_deref().unwrap_or(""),
                *filename,
                "filename of {job}"
            );
        }
    }

    #[test]
    fn lowercase_braces_closing_ext() {
        // `.%ext` inside the closing brace is stripped too, so the extension is not doubled
        let l = layout_of("{%sn.%ext}", "Some.Movie.2020.1080p");
        assert_eq!(l.filename.as_deref(), Some("some movie"));
    }

    #[test]
    fn absolute_sort_strings() {
        let l = layout_of("/media/%y/%sn.%ext", "Some.Movie.2020.1080p");
        assert!(l.absolute);
        assert_eq!(l.dir, PathBuf::from("/media/2020"));
        assert_eq!(
            l.final_dir(Path::new("/complete")),
            PathBuf::from("/media/2020")
        );
        let l = layout_of("%y/%sn.%ext", "Some.Movie.2020.1080p");
        assert!(!l.absolute);
        assert_eq!(
            l.final_dir(Path::new("/complete")),
            PathBuf::from("/complete/2020")
        );
    }

    #[test]
    fn empty_leading_marker_never_makes_a_path_absolute() {
        // %r is empty: "/ Title" must not become "/Title"
        let l = layout_of("%r/%sn.%ext", "Some.Movie.2020");
        assert_eq!(l.dir, PathBuf::new());
        assert!(!l.dir.has_root());
    }

    #[test]
    fn directory_elements_are_sanitised() {
        let l = layout_of("%sn/Season: %s/%sn.%ext", "Show:Name.S01E01.720p");
        assert_eq!(l.dir, PathBuf::from("Show_Name/Season_ 1"));
    }

    #[test]
    fn traversal_in_values_is_neutralised() {
        // a job name cannot climb out through ".." elements
        let l = layout_of("%dn/%dn.%ext", "../../etc");
        assert!(!l.dir.to_string_lossy().contains(".."));
    }

    #[test]
    fn no_rename_when_sort_string_has_no_file_part() {
        let l = layout_of("%sn/Season %s", "Show.S01E02.720p");
        assert!(!l.renames_files());
        assert_eq!(l.dir, PathBuf::from("Show/Season 1"));
        let l = layout_of("%sn/Season %s/%fn", "Show.S01E02.720p");
        assert_eq!(l.filename.as_deref(), Some("%fn"));
    }

    #[test]
    fn season_pack_detection() {
        let s = sorter("%sn.S%0sE%0e.%ext");
        let opts = SortOptions::default();
        for (job, expected) in [
            ("Box.Set.Sorter.S31.2160p-Crew", true),
            ("Show.Name.S01E01-E03.720p.HDTV", true),
            ("Show.Name.S01E01.720p.HDTV", false),
            ("Show.Name.S01-S03.720p.HDTV", false),
            ("Show.Name.E01E02.720p.HDTV", true),
            ("Some.Movie.2020.1080p", false),
        ] {
            let l = select_forced(&s, job, &opts)
                .expect("sel")
                .layout(&JobMeta::default());
            assert_eq!(l.is_season_pack(), expected, "{job}");
        }
        // disabled globally
        let off = SortOptions {
            enable_season_sorting: false,
        };
        let l = select_forced(&s, "Box.Set.Sorter.S31.2160p", &off)
            .expect("sel")
            .layout(&JobMeta::default());
        assert!(!l.is_season_pack());
    }

    #[test]
    fn season_pack_cancelled_without_episode_marker_or_file_part() {
        // (sort string, should stay a pack)
        for (sort_string, keep) in [
            ("%sn.S%0sE%0e.%ext", true),
            ("%sn.S%sE%e.%ext", true),
            ("{%sn.}S%sE%e.%ext", true),
            ("%sn.%ext", false),
            ("%sn_S%0sE%0e", false),
            ("%r/%sn.S%0sE%0e.%ext", true),
            ("%r/{%sn}.S%sE%e.%ext", true),
            ("%r/%sn.%ext", false),
            ("%r/%sn_S%0sE%0e", false),
            ("%sn.E%GI<episode>.%ext", true),
        ] {
            let l = layout_of(sort_string, "Box.Set.Sorter.S31.2160p-Crew");
            assert_eq!(l.is_season_pack(), keep, "{sort_string}");
        }
    }

    #[test]
    fn season_pack_name_keeps_episode_markers() {
        let l = layout_of("%r/%sn.S%0sE%0e.%ext", "Box.Set.Sorter.S31.2160p-Crew");
        assert_eq!(
            l.season_pack_name.as_deref(),
            Some("Box Set Sorter.S31E%0e")
        );
        let l = layout_of("{%sn}.S%sE%e.%ext", "Box.Set.Sorter.S31.2160p-Crew");
        assert_eq!(
            l.season_pack_name.as_deref(),
            Some("{Box Set Sorter}.S31E%e")
        );
    }

    #[test]
    fn meta_overrides() {
        let s = sorter("%y/%sn - %en.%ext");
        let sel =
            select_forced(&s, "Some.Show.S01E01.Guess.720p", &SortOptions::default()).expect("sel");
        let meta = JobMeta {
            proper_name: Some("Proper: Name"),
            episode_name: Some("Real Episode"),
            year: Some("1999"),
        };
        let l = sel.layout(&meta);
        assert_eq!(l.dir, PathBuf::from("1999"));
        assert_eq!(l.filename.as_deref(), Some("Proper_ Name - Real Episode"));
    }

    #[test]
    fn year_decade_fallbacks() {
        let l = layout_of("%decade/%0decade/%y", "WOW!.1988.11.30.720p");
        assert_eq!(l.dir, PathBuf::from("80/1980/1988"));
        let l = layout_of("%decade/%y/%sn", "No.Year.Here.720p");
        assert_eq!(l.dir, PathBuf::from("No Year Here"));
    }

    // ---- matching ------------------------------------------------------------------------------

    fn matching_sorter(order: u32, cats: &[&str], types: &[SortType], sort_string: &str) -> Sorter {
        Sorter {
            name: format!("s{order}"),
            order,
            min_size: 0,
            multipart_label: String::new(),
            sort_string: sort_string.to_owned(),
            sort_cats: cats.iter().map(|c| (*c).to_owned()).collect(),
            sort_type: types.to_vec(),
            is_active: true,
        }
    }

    #[test]
    fn matching_by_category_type_and_order() {
        let sorters = vec![
            matching_sorter(2, &["movies"], &[SortType::Movie], "%y/%sn"),
            matching_sorter(
                1,
                &["tv", "*"],
                &[SortType::Tv, SortType::Date],
                "%sn/Season %s",
            ),
            matching_sorter(3, &["*"], &[], "other/%dn"),
        ];
        let opts = SortOptions::default();
        let name_of = |cat: Option<&str>, job: &str| {
            select(&sorters, cat, job, &opts).map(|s| s.sorter.name.clone())
        };
        assert_eq!(
            name_of(Some("TV"), "Show.S01E01.720p").as_deref(),
            Some("s1")
        );
        assert_eq!(
            name_of(Some("tv"), "Daily.2024.01.31.720p").as_deref(),
            Some("s1")
        );
        // category matches s1 but the type is movie: falls through to the catch-all
        assert_eq!(
            name_of(Some("*"), "Some.Movie.2020.1080p").as_deref(),
            Some("s3")
        );
        assert_eq!(
            name_of(Some("movies"), "Some.Movie.2020.1080p").as_deref(),
            Some("s2")
        );
        assert_eq!(name_of(Some("movies"), "Show.S01E01.720p"), None);
        assert_eq!(name_of(Some("nosort"), "Show.S01E01.720p"), None);
        assert_eq!(name_of(None, "Show.S01E01.720p"), None);
        assert_eq!(name_of(Some("tv"), ""), None);
    }

    #[test]
    fn inactive_sorters_and_empty_sort_strings_never_match() {
        let mut inactive = matching_sorter(0, &["*"], &[], "%sn");
        inactive.is_active = false;
        let empty = matching_sorter(1, &["*"], &[], "");
        let no_cats = matching_sorter(2, &[], &[], "%sn");
        let sorters = vec![inactive, empty, no_cats];
        assert!(select(&sorters, Some("*"), "Show.S01E01", &SortOptions::default()).is_none());
    }

    #[test]
    fn all_type_matches_everything() {
        let sorters = vec![matching_sorter(0, &["*"], &[SortType::All], "%dn")];
        for job in [
            "Show.S01E01.720p",
            "Some.Movie.2020.1080p",
            "Setup.exe",
            "Daily.2024.01.31",
        ] {
            assert!(
                select(&sorters, Some("*"), job, &SortOptions::default()).is_some(),
                "{job}"
            );
        }
    }

    #[test]
    fn sort_type_codes_roundtrip() {
        for code in 0..=4 {
            let t = SortType::from_code(code).expect("valid code");
            assert_eq!(i64::from(t.code()), code);
        }
        assert_eq!(SortType::from_code(5), None);
        assert_eq!(SortType::from_code(-1), None);
    }

    #[test]
    fn job_kinds() {
        let s = sorter("%dn");
        let o = SortOptions::default();
        let kind = |job: &str| select_forced(&s, job, &o).expect("sel").kind;
        assert_eq!(
            kind("KCOLB.Builders.of.Spinzone.S12.1080p.CN.WEB-DL.AAC2.0.H.264"),
            JobKind::Tv
        );
        assert_eq!(kind("노래자랑.1986-10-19.480p.Sun.KorSub"), JobKind::Date);
        assert_eq!(kind("Virus.cmd"), JobKind::Unknown);
        assert_eq!(
            kind(
                "The.Search.for.Green.October.1991.NORDiC.REMUX.2160p.DV.HDR.UHD-BluRay.HEVC.TrueHD.5.1-FaSTSHeeP"
            ),
            JobKind::Movie
        );
    }
}
