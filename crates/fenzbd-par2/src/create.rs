//! Creating PAR 2.0 recovery sets (used for test fixtures and end-to-end tests,
//! and interoperable with par2cmdline).
//!
//! Layout follows par2cmdline: an index file `<base>.par2` holding only the
//! critical packets, plus volume files `<base>.volFFF+CC.par2` holding recovery
//! slices followed by a copy of the critical packets. Empty files go into the
//! non-recoverable part of the main packet (they need no recovery data).

use crate::engine::{self, Input};
use crate::error::{Error, IoContext, Result};
use crate::gf;
use crate::io::{Source, sat_usize, write_all_at};
use crate::packet::{self, FileId, HASH16K_LEN, MAX_SLICE_SIZE, Md5Hash, SetId, SliceChecksum};
use crate::progress::{Progress, ProgressEvent, Stage, check_cancel};
use crate::verify::md5_zeros;
use md5::{Digest, Md5};
use rayon::prelude::*;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

/// How to choose the slice size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliceSpec {
    /// Explicit slice size in bytes (multiple of 4).
    Size(u64),
    /// Smallest slice size giving at most this many input slices.
    Count(u32),
}

/// How recovery slices are distributed over volume files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeLayout {
    /// All recovery slices in one volume file.
    Single,
    /// Volumes holding 1, 2, 4, 8, ... slices (par2cmdline's default scheme).
    Doubling,
    /// Volumes of (at most) this many slices each.
    Uniform(u32),
}

/// Options for [`create`].
#[derive(Clone, Debug)]
pub struct CreateOptions {
    /// Slice size selection.
    pub slices: SliceSpec,
    /// Number of recovery slices to create.
    pub recovery_slices: u32,
    /// Exponent of the first recovery slice.
    pub first_exponent: u32,
    /// Distribution over volume files.
    pub layout: VolumeLayout,
    /// Creator packet text.
    pub creator: String,
    /// Names are stored relative to this directory (with `/` separators);
    /// without it only the file name is stored.
    pub base_dir: Option<PathBuf>,
    /// Memory bound for hashing buffers and for the recovery computation
    /// windows and tables (with a floor of about `recovery_slices * 1.1 KiB`).
    pub memory_limit: usize,
    /// Files to describe without covering them by recovery data (they go
    /// into the non-recoverable part of the main packet). Empty files always do.
    pub non_recoverable: Vec<PathBuf>,
}

impl Default for CreateOptions {
    fn default() -> Self {
        Self {
            slices: SliceSpec::Count(100),
            recovery_slices: 10,
            first_exponent: 0,
            layout: VolumeLayout::Doubling,
            creator: concat!("fenzbd-par2 ", env!("CARGO_PKG_VERSION")).to_owned(),
            base_dir: None,
            non_recoverable: Vec::new(),
            memory_limit: 256 * 1024 * 1024,
        }
    }
}

struct Hashed {
    recoverable: bool,
    path: PathBuf,
    name: Vec<u8>,
    size: u64,
    md5: Md5Hash,
    md5_16k: Md5Hash,
    slices: Vec<SliceChecksum>,
    id: FileId,
}

fn stored_name(path: &Path, base: Option<&Path>) -> Result<Vec<u8>> {
    let rel = match base.and_then(|b| path.strip_prefix(b).ok()) {
        Some(r) => r.to_path_buf(),
        None => PathBuf::from(path.file_name().ok_or_else(|| {
            Error::InvalidOptions(format!("{} has no file name", path.display()))
        })?),
    };
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    Ok(parts.join("/").into_bytes())
}

fn hash_file(
    path: &Path,
    slice: u64,
    chunk: usize,
) -> Result<(u64, Md5Hash, Md5Hash, Vec<SliceChecksum>)> {
    let mut f = File::open(path).at(path)?;
    let size = f.metadata().at(path)?.len();
    let mut full = Md5::new();
    let mut first = Md5::new();
    let mut hashed16k = 0usize;
    let mut slices = Vec::with_capacity(sat_usize(size.div_ceil(slice)));
    let mut slice_md5 = Md5::new();
    let mut slice_crc = crc32fast::Hasher::new();
    let mut in_slice = 0u64;
    let mut buf = vec![0u8; sat_usize(size).min(chunk).max(1)];
    let mut remaining = size;
    while remaining > 0 {
        let n = sat_usize(remaining).min(buf.len());
        f.read_exact(&mut buf[..n]).at(path)?;
        remaining -= n as u64;
        let data = &buf[..n];
        full.update(data);
        if hashed16k < HASH16K_LEN {
            let take = (HASH16K_LEN - hashed16k).min(n);
            first.update(&data[..take]);
            hashed16k += take;
        }
        let mut rest = data;
        while !rest.is_empty() {
            let take = sat_usize(slice - in_slice).min(rest.len());
            slice_md5.update(&rest[..take]);
            slice_crc.update(&rest[..take]);
            in_slice += take as u64;
            rest = &rest[take..];
            if in_slice == slice {
                slices.push(SliceChecksum {
                    md5: std::mem::take(&mut slice_md5).finalize().into(),
                    crc32: std::mem::take(&mut slice_crc).finalize(),
                });
                in_slice = 0;
            }
        }
    }
    if in_slice > 0 {
        // Zero-pad the final slice without allocating the padding.
        let pad = slice - in_slice;
        md5_zeros(&mut slice_md5, pad);
        slices.push(SliceChecksum {
            md5: slice_md5.finalize().into(),
            crc32: crate::crc::crc32_zero_pad(slice_crc.finalize(), pad),
        });
    }
    Ok((
        size,
        full.finalize().into(),
        first.finalize().into(),
        slices,
    ))
}

fn choose_slice_size(spec: SliceSpec, sizes: &[u64]) -> Result<u64> {
    match spec {
        SliceSpec::Size(s) => {
            if s == 0 || !s.is_multiple_of(4) || s > MAX_SLICE_SIZE {
                return Err(Error::InvalidOptions(format!(
                    "slice size {s} must be a positive multiple of 4 up to 2^32"
                )));
            }
            Ok(s)
        }
        SliceSpec::Count(0) => Err(Error::InvalidOptions("slice count must be positive".into())),
        SliceSpec::Count(count) => {
            let slices_for = |s: u64| sizes.iter().map(|z| z.div_ceil(s)).sum::<u64>();
            let max = sizes.iter().copied().max().unwrap_or(0);
            let mut hi = max.div_ceil(4).max(1) * 4;
            let mut lo = 4u64;
            if slices_for(lo) <= u64::from(count) {
                return Ok(lo);
            }
            if slices_for(hi) > u64::from(count) {
                return Err(Error::InvalidOptions(format!(
                    "{count} slices cannot cover {} non-empty files",
                    sizes.iter().filter(|&&z| z > 0).count()
                )));
            }
            // invariant: slices_for(hi) <= count < slices_for(lo)
            while hi - lo > 4 {
                let mid = (lo + (hi - lo) / 2) / 4 * 4;
                if slices_for(mid) <= u64::from(count) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            if hi > MAX_SLICE_SIZE {
                return Err(Error::InvalidOptions(format!(
                    "{count} slices would need slices larger than 2^32 bytes"
                )));
            }
            Ok(hi)
        }
    }
}

fn volume_counts(layout: VolumeLayout, total: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut left = total;
    match layout {
        VolumeLayout::Single => {
            if total > 0 {
                out.push(total);
            }
        }
        VolumeLayout::Uniform(n) => {
            let n = n.max(1);
            while left > 0 {
                let c = n.min(left);
                out.push(c);
                left -= c;
            }
        }
        VolumeLayout::Doubling => {
            let mut c = 1u32;
            while left > 0 {
                let take = c.min(left);
                out.push(take);
                left -= take;
                c = c.saturating_mul(2);
            }
        }
    }
    out
}

/// Temporary name used while a par2 file is being written.
fn partial(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".partial");
    PathBuf::from(s)
}

/// Files written under temporary names; removed on drop unless committed.
struct PendingFiles(Vec<(PathBuf, PathBuf)>);

impl PendingFiles {
    fn commit(mut self) -> Result<Vec<PathBuf>> {
        let mut out = Vec::with_capacity(self.0.len());
        for (tmp, path) in std::mem::take(&mut self.0) {
            if let Err(e) = std::fs::rename(&tmp, &path) {
                let _ = std::fs::remove_file(&tmp);
                return Err(Error::io(&path, e));
            }
            out.push(path);
        }
        Ok(out)
    }
}

impl Drop for PendingFiles {
    fn drop(&mut self) {
        for (tmp, _) in &self.0 {
            let _ = std::fs::remove_file(tmp);
        }
    }
}

fn digits(n: u32) -> usize {
    n.to_string().len()
}

/// Create a recovery set for `files`. `index_path` names the index file and
/// must end in `.par2`; volumes are written next to it. Returns the written
/// paths (index first).
pub fn create(
    index_path: &Path,
    files: &[PathBuf],
    options: &CreateOptions,
    progress: &dyn Progress,
) -> Result<Vec<PathBuf>> {
    let index_str = index_path.to_string_lossy();
    let Some(base) = index_str
        .strip_suffix(".par2")
        .or_else(|| index_str.strip_suffix(".PAR2"))
    else {
        return Err(Error::InvalidOptions("index path must end in .par2".into()));
    };
    if files.is_empty() {
        return Err(Error::InvalidOptions("no input files".into()));
    }
    if u64::from(options.first_exponent) + u64::from(options.recovery_slices) > u64::from(gf::ORDER)
    {
        return Err(Error::InvalidOptions(
            "recovery exponents must stay below 65535".into(),
        ));
    }

    let sizes: Vec<u64> = files
        .iter()
        .map(|p| std::fs::metadata(p).at(p).map(|m| m.len()))
        .collect::<Result<_>>()?;
    let slice = choose_slice_size(options.slices, &sizes)?;
    let total_slices: u64 = files
        .iter()
        .zip(&sizes)
        .filter(|(p, _)| !options.non_recoverable.contains(p))
        .map(|(_, z)| z.div_ceil(slice))
        .sum();
    if total_slices > gf::MAX_INPUT_SLICES as u64 {
        return Err(Error::TooManySlices(total_slices));
    }

    let count = files.len();
    // Each file hashed in parallel uses one chunk buffer.
    let chunk = (options.memory_limit / rayon::current_num_threads().max(1)).clamp(4096, 1 << 20);
    let mut hashed: Vec<Hashed> = files
        .par_iter()
        .enumerate()
        .map(|(index, p)| {
            check_cancel(progress)?;
            progress.event(&ProgressEvent::FileStarted {
                stage: Stage::Creating,
                path: p,
                index,
                total: count,
            });
            let name = stored_name(p, options.base_dir.as_deref())?;
            let (size, md5, md5_16k, slices) = hash_file(p, slice, chunk)?;
            let id = packet::file_id(&md5_16k, size, &name);
            Ok(Hashed {
                recoverable: size > 0 && !options.non_recoverable.contains(p),
                path: p.clone(),
                name,
                size,
                md5,
                md5_16k,
                slices,
                id,
            })
        })
        .collect::<Result<_>>()?;
    hashed.sort_by(|a, b| {
        (!a.recoverable)
            .cmp(&!b.recoverable)
            .then_with(|| packet::par2cmdline_id_order(&a.id, &b.id))
    });
    hashed.dedup_by(|a, b| a.id == b.id);
    let recoverable: Vec<FileId> = hashed
        .iter()
        .filter(|h| h.recoverable)
        .map(|h| h.id)
        .collect();
    let non: Vec<FileId> = hashed
        .iter()
        .filter(|h| !h.recoverable)
        .map(|h| h.id)
        .collect();
    let main_body = packet::main_body(slice, &recoverable, &non);
    let set_id = SetId(Md5::digest(&main_body).into());

    let mut critical = Vec::new();
    for h in &hashed {
        critical.extend(packet::encode(
            &set_id,
            packet::TYPE_FILE_DESC,
            &packet::file_desc_body(&h.id, &h.md5, &h.md5_16k, h.size, &h.name),
        ));
        if h.recoverable {
            critical.extend(packet::encode(
                &set_id,
                packet::TYPE_IFSC,
                &packet::ifsc_body(&h.id, &h.slices),
            ));
        }
        if std::str::from_utf8(&h.name).is_ok_and(|n| !n.is_ascii()) {
            let name = String::from_utf8_lossy(&h.name);
            critical.extend(packet::encode(
                &set_id,
                packet::TYPE_UNICODE_NAME,
                &packet::unicode_name_body(&h.id, &name),
            ));
        }
    }
    critical.extend(packet::encode(&set_id, packet::TYPE_MAIN, &main_body));
    let creator = packet::encode(&set_id, packet::TYPE_CREATOR, options.creator.as_bytes());

    // Every file is written under a temporary name and renamed at the end.
    let mut pending = PendingFiles(Vec::new());
    let index_tmp = partial(index_path);
    pending
        .0
        .push((index_tmp.clone(), index_path.to_path_buf()));
    std::fs::write(
        &index_tmp,
        [critical.as_slice(), creator.as_slice()].concat(),
    )
    .at(&index_tmp)?;

    let counts = volume_counts(options.layout, options.recovery_slices);
    if counts.is_empty() {
        return pending.commit();
    }

    // Volume files: [recovery packets...][critical packets][creator].
    let first_width = digits(options.first_exponent + options.recovery_slices);
    let count_width = counts.iter().copied().max().map_or(1, digits);
    let packet_len = packet::HEADER_LEN + 4 + slice;
    struct Out {
        path: PathBuf,
        file: File,
        offset: u64,
        hasher: Md5,
        exponent: u32,
    }
    let mut outs: Vec<Out> = Vec::with_capacity(options.recovery_slices as usize);
    let mut exponent = options.first_exponent;
    for c in &counts {
        let path = PathBuf::from(format!(
            "{base}.vol{exponent:0first_width$}+{c:0count_width$}.par2"
        ));
        let tmp = partial(&path);
        let file = File::create(&tmp).at(&tmp)?;
        pending.0.push((tmp.clone(), path.clone()));
        let path = tmp;
        let body_end = packet_len * u64::from(*c);
        write_all_at(&file, &critical, body_end).at(&path)?;
        write_all_at(&file, &creator, body_end + critical.len() as u64).at(&path)?;
        for i in 0..*c {
            let mut hasher = Md5::new();
            hasher.update(set_id.0);
            hasher.update(packet::TYPE_RECOVERY);
            hasher.update((exponent + i).to_le_bytes());
            outs.push(Out {
                path: path.clone(),
                file: file.try_clone().at(&path)?,
                offset: packet_len * u64::from(i),
                hasher,
                exponent: exponent + i,
            });
        }
        exponent += c;
    }

    let sources: Vec<Source> = hashed
        .iter()
        .filter(|h| h.recoverable)
        .map(|h| Source::open(std::slice::from_ref(&h.path), Some(&[h.size])))
        .collect::<Result<_>>()?;
    let mut inputs = Vec::with_capacity(sat_usize(total_slices));
    for (src, h) in sources.iter().zip(hashed.iter().filter(|h| h.recoverable)) {
        for i in 0..h.slices.len() as u64 {
            inputs.push(Input {
                source: src,
                offset: i * slice,
                len: (h.size - i * slice).min(slice),
            });
        }
    }
    let logs = gf::input_logs(inputs.len()).ok_or(Error::TooManySlices(total_slices))?;
    let coeffs: Vec<Vec<u16>> = outs
        .iter()
        .map(|o| {
            logs.iter()
                .map(|&l| gf::coefficient(l, o.exponent))
                .collect()
        })
        .collect();
    engine::combine(
        &inputs,
        &coeffs,
        slice,
        options.memory_limit,
        progress,
        Stage::Creating,
        |w, bufs| {
            outs.par_iter_mut()
                .zip(bufs.par_iter())
                .try_for_each(|(o, buf)| {
                    o.hasher.update(buf);
                    write_all_at(&o.file, buf, o.offset + packet::HEADER_LEN + 4 + w).at(&o.path)
                })
        },
    )?;
    for o in outs {
        let digest: Md5Hash = o.hasher.finalize().into();
        let mut header = Vec::with_capacity(packet::HEADER_LEN as usize + 4);
        header.extend_from_slice(packet::MAGIC);
        header.extend_from_slice(&packet_len.to_le_bytes());
        header.extend_from_slice(&digest);
        header.extend_from_slice(&set_id.0);
        header.extend_from_slice(packet::TYPE_RECOVERY);
        header.extend_from_slice(&o.exponent.to_le_bytes());
        write_all_at(&o.file, &header, o.offset).at(&o.path)?;
    }
    pending.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slice_count_gives_smallest_size_within_budget() {
        let sizes = [1000u64, 10, 0, 333];
        for count in [3u32, 4, 5, 10, 50, 1000, 100_000] {
            let s = choose_slice_size(SliceSpec::Count(count), &sizes).unwrap();
            assert_eq!(s % 4, 0);
            let n: u64 = sizes.iter().map(|z| z.div_ceil(s)).sum();
            assert!(n <= u64::from(count), "count {count} size {s} -> {n}");
            if s > 4 {
                let n2: u64 = sizes.iter().map(|z| z.div_ceil(s - 4)).sum();
                assert!(n2 > u64::from(count));
            }
        }
        assert!(choose_slice_size(SliceSpec::Size(6), &sizes).is_err());
    }

    #[test]
    fn volume_schemes() {
        assert_eq!(volume_counts(VolumeLayout::Doubling, 10), vec![1, 2, 4, 3]);
        assert_eq!(volume_counts(VolumeLayout::Uniform(4), 10), vec![4, 4, 2]);
        assert_eq!(volume_counts(VolumeLayout::Single, 10), vec![10]);
        assert!(volume_counts(VolumeLayout::Single, 0).is_empty());
    }
}
