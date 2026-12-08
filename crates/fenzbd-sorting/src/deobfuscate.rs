//! Deobfuscation of downloaded file names.
//!
//! Many posts use meaningless file names (`599c1c9e2bdfb5114044bf25152b7eaa.mkv`). When a job
//! contains one clearly biggest file whose name looks obfuscated, it and its look-alikes
//! (`-sample`, `.srt`, ...) are renamed after the job. Everything here is a pure planner that
//! returns [`Rename`]s; [`apply_renames`] performs them.
//!
//! Recovering names from par2 packets is handled elsewhere and should run first.
//!
//! Steps of [`plan_deobfuscation`]: skip entirely for DVD/Blu-ray folder structures, find the
//! clearly biggest file ([`biggest_file`]), skip excluded extensions and names that are not
//! [`is_probably_obfuscated`], then rename it and every file sharing its path prefix.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;

use crate::apply::unique_path;
use crate::error::{Error, Result};
use crate::sanitize::{sanitize_filename, split_ext};

/// Extensions of the biggest file for which deobfuscation is skipped.
const EXCLUDED_EXTS: [&str; 11] = [
    ".vob", ".rar", ".par2", ".mts", ".m2ts", ".cpi", ".clpi", ".mpl", ".mpls", ".bdm", ".bdmv",
];
/// Folder names that mark a DVD/Blu-ray structure.
const DVD_DIRS: [&str; 3] = ["/video_ts/", "/audio_ts/", "/bdmv/"];

/// A planned rename.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rename {
    /// Current path.
    pub from: PathBuf,
    /// New path.
    pub to: PathBuf,
}

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| {
            #[allow(clippy::expect_used)]
            Regex::new($pat).expect("static regex is valid")
        });
    };
}

re!(RE_HEX32, r"^[a-f0-9]{32}$");
re!(RE_HEX40, r"^[a-f0-9.]{40,}$");
re!(RE_HEX30, r"[a-f0-9]{30}");
re!(RE_BRACKET_WORD, r"\[\w+\]");

fn base_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Whether a file name (or path) looks obfuscated. The default is `true`: only names with
/// clear signs of being human-readable are accepted.
///
/// Obfuscated: pure hex names, long hex/dot runs, bracketed tags around a long hex run, names
/// starting with `abc.xyz`, and anything lacking the signs of a readable name (words separated
/// by spaces/dots, mixed case, a leading capital with mostly lowercase letters).
#[must_use]
pub fn is_probably_obfuscated(name: &str) -> bool {
    let (base, _) = split_ext(base_name(name));

    if RE_HEX32.is_match(base) || RE_HEX40.is_match(base) {
        return true;
    }
    if RE_HEX30.is_match(base) && RE_BRACKET_WORD.find_iter(base).count() >= 2 {
        return true;
    }
    if base.starts_with("abc.xyz") {
        return true;
    }

    let decimals = base.chars().filter(|c| c.is_numeric()).count();
    let upper = base.chars().filter(|c| c.is_uppercase()).count();
    let lower = base.chars().filter(|c| c.is_lowercase()).count();
    let spacesdots = base
        .chars()
        .filter(|c| matches!(c, ' ' | '.' | '_'))
        .count();

    if upper >= 2 && lower >= 2 && spacesdots >= 1 {
        return false;
    }
    if spacesdots >= 3 {
        return false;
    }
    if upper + lower >= 4 && decimals >= 4 && spacesdots >= 1 {
        return false;
    }
    let first_upper = base.chars().next().is_some_and(char::is_uppercase);
    if first_upper && lower > 2 && (upper as f64) / (lower as f64) <= 0.25 {
        return false;
    }
    true
}

/// The biggest file when it is more than three times the size of the runner-up, or the only
/// file. `None` for an empty list, for no clear winner, and (like sabnzbd) when the runner-up
/// has size zero.
#[must_use]
pub fn biggest_file(files: &[(PathBuf, u64)]) -> Option<&(PathBuf, u64)> {
    match files {
        [] => None,
        [only] => Some(only),
        _ => {
            let mut by_size: Vec<&(PathBuf, u64)> = files.iter().collect();
            by_size.sort_by_key(|f| std::cmp::Reverse(f.1));
            let (first, second) = (by_size[0], by_size[1]);
            (second.1 > 0 && u128::from(first.1) > 3 * u128::from(second.1)).then_some(first)
        }
    }
}

fn lossy(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn dedupe(files: &[(PathBuf, u64)]) -> Vec<(PathBuf, u64)> {
    let mut seen = HashSet::new();
    files
        .iter()
        .filter(|(p, _)| seen.insert(p.clone()))
        .cloned()
        .collect()
}

/// Pick a free name: `candidate` unless a listed file or an earlier planned target uses it.
fn plan_unique(
    candidate: PathBuf,
    listed: &HashSet<PathBuf>,
    planned: &HashSet<PathBuf>,
) -> PathBuf {
    let taken = |p: &Path| listed.contains(p) || planned.contains(p);
    if !taken(&candidate) {
        return candidate;
    }
    let dir = candidate
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let name = candidate
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let (stem, ext) = split_ext(&name);
    (1..)
        .map(|n| dir.join(format!("{stem}.{n}{ext}")))
        .find(|p| !taken(p))
        .unwrap_or(candidate)
}

/// Plan the renames that give the main file of a job (and its look-alikes) the job's name.
///
/// `files` are the existing files of the job with their sizes; `job_name` is the name to use.
/// Returns no renames when a DVD/Blu-ray folder is present, when there is no clearly biggest
/// file, when it has an excluded extension, or when its name does not look obfuscated. Targets
/// avoid names used by other listed files; collisions with files on disk are resolved by
/// [`apply_renames`].
#[must_use]
pub fn plan_deobfuscation(job_name: &str, files: &[(PathBuf, u64)]) -> Vec<Rename> {
    let files = dedupe(files);
    if files.iter().any(|(p, _)| {
        let l = lossy(p).to_lowercase();
        DVD_DIRS.iter().any(|d| l.contains(d))
    }) {
        tracing::info!("skipping deobfuscation because of DVD/Bluray directory names");
        return Vec::new();
    }
    let Some((biggest, _)) = biggest_file(&files) else {
        tracing::debug!("no clearly biggest file, nothing to deobfuscate");
        return Vec::new();
    };
    let biggest_str = lossy(biggest);
    let (big_base, big_ext) = split_ext(&biggest_str);
    let big_ext = big_ext.to_lowercase();
    if EXCLUDED_EXTS.contains(&big_ext.as_str()) {
        tracing::debug!(file = %biggest_str, "excluded extension");
        return Vec::new();
    }
    if !is_probably_obfuscated(&biggest_str) {
        tracing::debug!(file = %biggest_str, "name does not look obfuscated");
        return Vec::new();
    }

    let dir = biggest.parent().map(Path::to_path_buf).unwrap_or_default();
    let listed: HashSet<PathBuf> = files.iter().map(|(p, _)| p.clone()).collect();
    let mut planned: HashSet<PathBuf> = HashSet::new();
    let mut renames = Vec::new();

    let mut push = |from: &Path, ending: &str| {
        let name = sanitize_filename(&format!("{job_name}{ending}"));
        let target = plan_unique(dir.join(name), &listed, &planned);
        if target != from {
            planned.insert(target.clone());
            renames.push(Rename {
                from: from.to_path_buf(),
                to: target,
            });
        }
    };
    push(biggest, &big_ext);
    for (other, _) in &files {
        if other == biggest {
            continue;
        }
        let other_str = lossy(other);
        if let Some(ending) = other_str.strip_prefix(big_base) {
            push(other, ending);
        }
    }
    renames
}

/// Plan renames for subtitle files that do not share the biggest file's name: `14_English.srt`
/// next to `Big.File.avi` becomes `Big.File.14_English.srt`. Only `.srt` (lower case) counts and
/// only when there is a clearly biggest file.
#[must_use]
pub fn plan_subtitle_renames(files: &[(PathBuf, u64)]) -> Vec<Rename> {
    let files = dedupe(files);
    let srts: Vec<&PathBuf> = files
        .iter()
        .map(|(p, _)| p)
        .filter(|p| lossy(p).ends_with(".srt"))
        .collect();
    if srts.is_empty() {
        return Vec::new();
    }
    let Some((biggest, _)) = biggest_file(&files) else {
        return Vec::new();
    };
    let biggest_str = lossy(biggest);
    let big_base = split_ext(&biggest_str).0.to_owned();
    let listed: HashSet<PathBuf> = files.iter().map(|(p, _)| p.clone()).collect();
    let mut planned = HashSet::new();
    let mut renames = Vec::new();
    for srt in srts {
        let srt_str = lossy(srt);
        if split_ext(&srt_str).0.starts_with(&big_base) {
            continue;
        }
        let name = srt
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let target = plan_unique(
            PathBuf::from(format!("{big_base}.{name}")),
            &listed,
            &planned,
        );
        planned.insert(target.clone());
        renames.push(Rename {
            from: srt.clone(),
            to: target,
        });
    }
    renames
}

// ---------------------------------------------------------------------------------------------
// extensions

const POPULAR_EXT: &str = "3g2 3gp 7z aac abw ai aif apk arc arj asp aspx avi azw bak bat bin bmp bz bz2 c cab cda cer cfg cfm cgi class com cpl cpp cs csh css csv cur dat db dbf deb dll dmg dmp doc docx drv email eml emlx eot epub exe flv fnt fon gadget gif gz h h264 htm html icns ico ics ini iso jar java jpeg jpg js json jsonld jsp key lnk log m4v mdb mid midi mjs mkv mov mp3 mp4 mpa mpeg mpg mpkg msg msi odp ods odt oft oga ogg ogv ogx opus ost otf part pdf php pkg pl png pps ppt pptx ps psd pst py rar rm rpm rss rtf sav sh sql svg swf swift sys tar tex tif tiff tmp toast ts ttf txt vb vcd vcf vsd wav weba webm webp wma wmv woff woff2 wpd wpl wsf xhtml xls xlsm xlsx xml xul z zip";
const DOWNLOAD_EXT: &str = "ass avi azw3 bat bdmv bin bup cbr cbz clpi crx db diz djvu docx epub exe flac gif gz htm html icns ico idx ifo img inf info ini iso jpg log m2ts m3u m4a m4b mkv mobi mp3 mp4 mpls nfo nib nzb otf par2 part pdf pem plist png py rar releaseinfo rev sfv sh srr srs srt ssa strings sub sup sys tif ttf txt url vob wmv xpi";

re!(
    RE_RAR_EXT,
    r"(?i)\.(part\d*\.rar|rar|r\d\d|s\d\d|t\d\d|u\d\d|v\d\d|\d\d\d?\d)$"
);

/// Whether the file has a well-known extension (so it is assumed to be named properly), a RAR
/// volume extension, or one of `extra` (sabnzbd's `ext_rename_ignore`, given without dot).
#[must_use]
pub fn has_popular_extension(path: &Path, extra: &[String]) -> bool {
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let ext = split_ext(&name).1.to_lowercase();
    if ext.is_empty() {
        return false;
    }
    let bare = &ext[1..];
    POPULAR_EXT.split(' ').any(|e| e == bare)
        || DOWNLOAD_EXT.split(' ').any(|e| e == bare)
        || extra
            .iter()
            .any(|e| e.trim_start_matches('.').eq_ignore_ascii_case(bare))
        || RE_RAR_EXT.is_match(&name)
}

/// File signatures: `(offset, bytes, extension)`.
const MAGIC: [(usize, &[u8], &str); 22] = [
    (0, b"\x89PNG\r\n\x1a\n", ".png"),
    (0, b"\xff\xd8\xff", ".jpg"),
    (0, b"GIF87a", ".gif"),
    (0, b"GIF89a", ".gif"),
    (0, b"BM", ".bmp"),
    (0, b"%PDF-", ".pdf"),
    (0, b"PK\x03\x04", ".zip"),
    (0, b"Rar!\x1a\x07", ".rar"),
    (0, b"7z\xbc\xaf\x27\x1c", ".7z"),
    (0, b"\x1f\x8b", ".gz"),
    (0, b"BZh", ".bz2"),
    (0, b"\x1a\x45\xdf\xa3", ".mkv"),
    (4, b"ftyp", ".mp4"),
    (0, b"RIFF", ".avi"),
    (0, b"ID3", ".mp3"),
    (0, b"\xff\xfb", ".mp3"),
    (0, b"fLaC", ".flac"),
    (0, b"OggS", ".ogg"),
    (0, b"MZ", ".exe"),
    (0, b"\x00\x00\x01\xba", ".mpg"),
    (0, b"\x00\x00\x01\xb3", ".mpg"),
    (257, b"ustar", ".tar"),
];

/// The most likely extension (with leading dot) for a file, from its first bytes (at least 262
/// are useful, fewer work for most types). Text becomes `.nzb` when it contains NZB markers and
/// `.txt` otherwise; binary content is matched against a table of common signatures.
#[must_use]
pub fn guess_extension(head: &[u8]) -> Option<&'static str> {
    // Text? Look at the first 200 characters; a multi-byte character cut by the buffer is fine.
    let text_len = head.len().min(800);
    let valid = match std::str::from_utf8(&head[..text_len]) {
        Ok(s) => Some(s),
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&head[..e.valid_up_to()]).ok(),
        Err(_) => None,
    };
    if let Some(text) = valid.filter(|t| !t.contains('\0')) {
        let lower: String = text.chars().take(200).collect::<String>().to_lowercase();
        return Some(
            if lower.contains("!doctype nzb public") || lower.contains("<nzb xmlns=") {
                ".nzb"
            } else {
                ".txt"
            },
        );
    }
    MAGIC
        .iter()
        .find(|(off, sig, _)| head.get(*off..*off + sig.len()) == Some(*sig))
        .map(|(_, _, ext)| *ext)
}

/// Plan renames that append a probable extension to files whose extension is not a well-known
/// one (`kjladsf.adsfjk` that is really a PNG becomes `kjladsf.adsfjk.png`). `read_head` returns
/// the first bytes of a file (a few hundred are enough).
pub fn plan_extension_fixes(
    files: &[PathBuf],
    extra_known: &[String],
    mut read_head: impl FnMut(&Path) -> Option<Vec<u8>>,
) -> Vec<Rename> {
    let listed: HashSet<PathBuf> = files.iter().cloned().collect();
    let mut planned = HashSet::new();
    let mut out = Vec::new();
    for file in files {
        if has_popular_extension(file, extra_known) {
            continue;
        }
        let Some(ext) = read_head(file).and_then(|h| guess_extension(&h)) else {
            continue;
        };
        let mut name = file.clone().into_os_string();
        name.push(ext);
        let target = plan_unique(PathBuf::from(name), &listed, &planned);
        planned.insert(target.clone());
        out.push(Rename {
            from: file.clone(),
            to: target,
        });
    }
    out
}

/// Read the first `n` bytes of a file; a convenience for [`plan_extension_fixes`].
#[must_use]
pub fn read_head(path: &Path, n: usize) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::with_capacity(n);
    fs::File::open(path)
        .ok()?
        .take(n as u64)
        .read_to_end(&mut buf)
        .ok()?;
    Some(buf)
}

/// Perform renames in order, giving each target a unique name if something already exists
/// there. Returns the final paths in the same order.
///
/// # Errors
/// [`Error::Move`] for the first rename that fails.
pub fn apply_renames(renames: &[Rename]) -> Result<Vec<PathBuf>> {
    let mut out = Vec::with_capacity(renames.len());
    for r in renames {
        let target = unique_path(&r.to);
        tracing::info!(from = %r.from.display(), to = %target.display(), "deobfuscate renaming");
        fs::rename(&r.from, &target).map_err(|source| Error::Move {
            from: r.from.clone(),
            to: target.clone(),
            source,
        })?;
        out.push(target);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
