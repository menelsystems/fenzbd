//! Synthetic Usenet releases: payload → archive → par2 → yEnc articles → NZB.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use bytes::Bytes;
use fenzbd_archive::fixtures;
use fenzbd_nntp::mock::{MockServer, MockServerBuilder};
use fenzbd_nzb::{MessageId, Nzb, NzbFile, Segment};
use fenzbd_par2::{CreateOptions, NoProgress, SliceSpec, VolumeLayout};
use fenzbd_yenc::EncodeOptions;

use crate::rng::Rng;

/// Fixed posting date of every article (2023-11-14).
pub const POST_DATE: i64 = 1_700_000_000;

/// How the payload is packed before posting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Packing {
    /// Post the payload files as they are.
    None,
    /// RAR5 (stored); `volume_size` splits into `.partNN.rar` volumes.
    Rar {
        /// Maximum volume size in bytes.
        volume_size: Option<u64>,
    },
    /// One 7z archive (LZMA2).
    SevenZip,
    /// One zip archive.
    Zip,
}

/// One article of a posted file.
#[derive(Debug, Clone)]
pub struct Article {
    /// Message id without angle brackets.
    pub message_id: String,
    /// 1-based part number.
    pub number: u32,
    /// yEnc-encoded body (not dot-stuffed).
    pub body: Bytes,
    /// Decoded payload size.
    pub size: usize,
}

/// A file as posted (archive volume, par2 file or payload file).
#[derive(Debug, Clone)]
pub struct PostedFile {
    /// File name.
    pub name: String,
    /// Content.
    pub data: Vec<u8>,
    /// Articles in part order.
    pub articles: Vec<Article>,
    /// Is a par2 file.
    pub is_par2: bool,
}

/// A built release.
#[derive(Debug, Clone)]
pub struct Release {
    /// Release (job) name.
    pub name: String,
    /// The payload files `(name, content)` as the user should end up with them.
    pub payload: Vec<(String, Vec<u8>)>,
    /// Posted files in NZB order.
    pub files: Vec<PostedFile>,
    /// Article size used.
    pub article_size: usize,
}

/// Builder for [`Release`].
#[derive(Debug, Clone)]
pub struct ReleaseBuilder {
    name: String,
    payload: Vec<(String, usize)>,
    packing: Packing,
    par2_percent: u32,
    article_size: usize,
    seed: u64,
}

impl Release {
    /// Starts building a release called `name`.
    #[must_use]
    pub fn builder(name: impl Into<String>) -> ReleaseBuilder {
        ReleaseBuilder {
            name: name.into(),
            payload: Vec::new(),
            packing: Packing::None,
            par2_percent: 0,
            article_size: 32 * 1024,
            seed: 1,
        }
    }

    /// The NZB document.
    #[must_use]
    pub fn nzb(&self) -> String {
        let total = self.files.len();
        let files = self
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let segments = f
                    .articles
                    .iter()
                    .filter_map(|a| {
                        Some(Segment {
                            number: a.number,
                            bytes: a.body.len() as u64,
                            message_id: MessageId::new(&a.message_id)?,
                        })
                    })
                    .collect();
                NzbFile::new(
                    "fenzbd-testkit <test@example.com>".to_owned(),
                    POST_DATE,
                    format!(
                        "{} [{}/{}] - \"{}\" yEnc (1/{})",
                        self.name,
                        i + 1,
                        total,
                        f.name,
                        f.articles.len()
                    ),
                    vec!["alt.binaries.test".to_owned()],
                    segments,
                )
            })
            .collect();
        Nzb {
            files,
            ..Nzb::default()
        }
        .to_xml()
    }

    /// File name to upload the NZB as.
    #[must_use]
    pub fn nzb_filename(&self) -> String {
        format!("{}.nzb", self.name)
    }

    /// Every article `(file, article)`.
    pub fn articles(&self) -> impl Iterator<Item = (&PostedFile, &Article)> {
        self.files
            .iter()
            .flat_map(|f| f.articles.iter().map(move |a| (f, a)))
    }

    /// Message ids of data (non-par2) articles that are not the first article of their file,
    /// in posting order. Losing these never hides a file name from the downloader.
    #[must_use]
    pub fn data_article_ids(&self) -> Vec<String> {
        self.articles()
            .filter(|(f, a)| !f.is_par2 && a.number > 1)
            .map(|(_, a)| a.message_id.clone())
            .collect()
    }

    /// Recovery capacity in slices (= articles when slice size equals article size).
    #[must_use]
    pub fn recovery_blocks(&self) -> usize {
        self.files
            .iter()
            .filter(|f| f.is_par2)
            .filter_map(|f| par2_volume_blocks(&f.name))
            .sum()
    }

    /// Picks `count` ids from `candidates` deterministically (`seed`), excluding `exclude`.
    #[must_use]
    pub fn pick(
        candidates: &[String],
        count: usize,
        seed: u64,
        exclude: &HashSet<String>,
    ) -> HashSet<String> {
        let mut pool: Vec<&String> = candidates
            .iter()
            .filter(|c| !exclude.contains(*c))
            .collect();
        let mut rng = Rng::new(seed);
        let mut out = HashSet::new();
        while out.len() < count && !pool.is_empty() {
            let i = (rng.next_u64() % pool.len() as u64) as usize;
            out.insert(pool.swap_remove(i).clone());
        }
        out
    }

    /// A mock server holding every article except `missing`.
    pub async fn mock_server(&self, missing: &HashSet<String>) -> MockServer {
        self.mock_server_with(missing, |b| b).await
    }

    /// Like [`Self::mock_server`], with extra builder settings (latency, auth, ...).
    pub async fn mock_server_with(
        &self,
        missing: &HashSet<String>,
        configure: impl FnOnce(MockServerBuilder) -> MockServerBuilder,
    ) -> MockServer {
        let mut b = MockServer::builder();
        for (_, a) in self.articles() {
            if missing.contains(&a.message_id) {
                b = b.missing(&a.message_id);
            } else {
                b = b.article(&a.message_id, a.body.clone());
            }
        }
        configure(b).build().await
    }
}

/// Number of recovery blocks in a `*.volNN+MM.par2` name.
fn par2_volume_blocks(name: &str) -> Option<usize> {
    let lower = name.to_lowercase();
    let stem = lower.strip_suffix(".par2")?;
    let vol = stem.rsplit_once(".vol")?.1;
    let (_, count) = vol.split_once('+')?;
    count.parse().ok()
}

fn content(seed: u64, name: &str, size: usize) -> Vec<u8> {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    let mut rng = Rng::new(seed ^ h);
    let mut out = vec![0u8; size];
    rng.fill(&mut out);
    out
}

fn split_articles(name: &str, data: &[u8], article_size: usize, prefix: &str) -> Vec<Article> {
    let total = data.len().div_ceil(article_size).max(1);
    let crc = crc32(data);
    (0..total)
        .map(|i| {
            let begin = i * article_size;
            let end = (begin + article_size).min(data.len());
            let part = &data[begin..end];
            let mut opts = EncodeOptions::new(name).part(
                (i + 1) as u32,
                total as u32,
                begin as u64,
                data.len() as u64,
            );
            opts.file_crc32 = Some(crc);
            Article {
                message_id: format!("{prefix}.{}@fenzbd.test", i + 1),
                number: (i + 1) as u32,
                body: Bytes::from(fenzbd_yenc::encode_part(part, &opts)),
                size: part.len(),
            }
        })
        .collect()
}

fn crc32(data: &[u8]) -> u32 {
    crc32fast::hash(data)
}

impl ReleaseBuilder {
    /// Adds a payload file of `size` deterministic pseudo-random bytes.
    #[must_use]
    pub fn file(mut self, name: impl Into<String>, size: usize) -> Self {
        self.payload.push((name.into(), size));
        self
    }

    /// Packing of the payload.
    #[must_use]
    pub fn packing(mut self, packing: Packing) -> Self {
        self.packing = packing;
        self
    }

    /// Creates par2 recovery data worth `percent` of the posted data (0 = no par2).
    #[must_use]
    pub fn par2(mut self, percent: u32) -> Self {
        self.par2_percent = percent;
        self
    }

    /// Article (and par2 slice) size; rounded to a multiple of 4.
    #[must_use]
    pub fn article_size(mut self, size: usize) -> Self {
        self.article_size = (size / 4).max(1) * 4;
        self
    }

    /// Seed for the payload content and message ids.
    #[must_use]
    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Builds the release (archives and par2 are made in a temp dir).
    ///
    /// # Errors
    /// Archive or par2 creation failures.
    pub fn build(self) -> Result<Release> {
        if self.payload.is_empty() {
            bail!("a release needs at least one file");
        }
        let payload: Vec<(String, Vec<u8>)> = self
            .payload
            .iter()
            .map(|(n, s)| (n.clone(), content(self.seed, n, *s)))
            .collect();
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let refs: Vec<(&str, &[u8])> = payload
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
            .collect();
        let posted_paths: Vec<PathBuf> = match self.packing {
            Packing::None => {
                let mut v = Vec::new();
                for (n, d) in &payload {
                    let p = dir.join(n);
                    std::fs::write(&p, d)?;
                    v.push(p);
                }
                v
            }
            Packing::Rar { volume_size } => fixtures::rar::write_stored(
                dir,
                &self.name,
                &refs,
                &fixtures::rar::StoredOptions { volume_size },
            )?,
            Packing::SevenZip => {
                let p = dir.join(format!("{}.7z", self.name));
                fixtures::sevenz::write(&p, &refs, None, false)?;
                vec![p]
            }
            Packing::Zip => {
                let p = dir.join(format!("{}.zip", self.name));
                fixtures::zip::write(&p, &refs, None)?;
                vec![p]
            }
        };
        let mut all_paths = posted_paths.clone();
        if self.par2_percent > 0 {
            all_paths.extend(self.make_par2(dir, &posted_paths)?);
        }
        let mut files = Vec::new();
        for (i, p) in all_paths.iter().enumerate() {
            let name = file_name(p)?;
            let data = std::fs::read(p).with_context(|| format!("read {}", p.display()))?;
            let prefix = format!("{}.{}.f{i}", self.seed, sanitize(&self.name));
            let articles = split_articles(&name, &data, self.article_size, &prefix);
            files.push(PostedFile {
                is_par2: name.to_lowercase().ends_with(".par2"),
                name,
                data,
                articles,
            });
        }
        Ok(Release {
            name: self.name,
            payload,
            files,
            article_size: self.article_size,
        })
    }

    fn make_par2(&self, dir: &Path, inputs: &[PathBuf]) -> Result<Vec<PathBuf>> {
        let slice = self.article_size as u64;
        let total_slices: u64 = inputs
            .iter()
            .map(|p| {
                std::fs::metadata(p)
                    .map(|m| m.len().div_ceil(slice))
                    .unwrap_or(0)
            })
            .sum();
        let recovery = (total_slices * u64::from(self.par2_percent))
            .div_ceil(100)
            .max(1);
        let opts = CreateOptions {
            slices: SliceSpec::Size(slice),
            recovery_slices: u32::try_from(recovery).unwrap_or(u32::MAX),
            layout: VolumeLayout::Doubling,
            ..CreateOptions::default()
        };
        let index = dir.join(format!("{}.par2", self.name));
        Ok(fenzbd_par2::create(&index, inputs, &opts, &NoProgress)?)
    }
}

fn file_name(p: &Path) -> Result<String> {
    Ok(p.file_name()
        .context("no file name")?
        .to_string_lossy()
        .into_owned())
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

/// Ids of every article of the par2 files.
#[must_use]
pub fn par2_ids(release: &Release) -> BTreeSet<String> {
    release
        .articles()
        .filter(|(f, _)| f.is_par2)
        .map(|(_, a)| a.message_id.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_rar_with_par2() {
        let r = Release::builder("Test.Release")
            .file("a.bin", 100_000)
            .file("b.bin", 50_000)
            .packing(Packing::Rar {
                volume_size: Some(60_000),
            })
            .par2(10)
            .article_size(16 * 1024)
            .build()
            .unwrap();
        assert!(
            r.files
                .iter()
                .any(|f| f.name.ends_with(".part1.rar") || f.name.ends_with(".part01.rar"))
        );
        assert!(r.files.iter().any(|f| f.name == "Test.Release.par2"));
        assert!(r.recovery_blocks() >= 1);
        let nzb = Nzb::parse(r.nzb().as_bytes()).unwrap();
        assert_eq!(nzb.files.len(), r.files.len());
        // Deterministic.
        let r2 = Release::builder("Test.Release")
            .file("a.bin", 100_000)
            .file("b.bin", 50_000)
            .build()
            .unwrap();
        assert_eq!(r.payload[0].1, r2.payload[0].1);
    }

    #[test]
    fn crc_matches_reference() {
        assert_eq!(crc32(b"123456789"), 0xcbf4_3926);
    }

    #[test]
    fn volume_blocks() {
        assert_eq!(par2_volume_blocks("x.vol03+04.par2"), Some(4));
        assert_eq!(par2_volume_blocks("x.par2"), None);
    }
}
