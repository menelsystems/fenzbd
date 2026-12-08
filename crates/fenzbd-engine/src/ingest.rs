//! NZB → job (engine spec §1).
//!
//! [`prepare`] runs in the caller's task (not the actor): it parses the NZB on a blocking
//! thread, resolves name/password/category/pp/script/priority, runs the pre-queue hook,
//! applies size-limit / unwanted-extension / propagation rules, checks duplicates and creates
//! the work directory with a gzip copy of the NZB. The actor then only inserts the result.

use std::collections::{BTreeMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fenzbd_core::work::FileTarget;
use fenzbd_core::{JobKey, JobStatus, NzoId, Priority, ServerSet};
use fenzbd_nzb::{JOB_ADMIN, JobName, Nzb};
use fenzbd_store::Store;

use crate::config::{
    DupeAction, EngineConfig, UnwantedAction, cat_convert, cat_to_opts, stateless_priority,
};
use crate::deps::{DuplicateKeyFn, PreQueueHook};
use crate::model::{Article, DuplicateStatus, FilePhase, Job, JobFile, Par2Name, Par2State};
use crate::naming::apply_name_replacements;
use crate::types::{AddError, AddOptions, PreQueueInput, PreQueueVerdict};

/// A job ready for insertion by the actor.
#[derive(Debug)]
pub(crate) struct Prepared {
    pub job: Job,
    /// Send straight to history as failed with this message.
    pub to_history: Option<String>,
    /// Insert at this queue position instead of by priority (URL fulfilment).
    pub position: Option<usize>,
    /// Duplicate detection applies: the actor re-checks the queue atomically at insertion.
    pub dupe_check: bool,
}

/// Queue-side duplicate facts the actor answers during [`prepare`].
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct QueueDupes {
    pub name_or_md5: bool,
    pub smart: bool,
}

/// Services [`prepare`] needs.
pub(crate) struct IngestEnv<'a> {
    pub config: Arc<EngineConfig>,
    pub store: &'a Store,
    pub now: i64,
    pub pre_queue: Option<Arc<dyn PreQueueHook>>,
    pub duplicate_key: Option<DuplicateKeyFn>,
    /// Asks the actor whether a queued job matches `(name, md5, smart key)`.
    pub queue_dupes: &'a (
            dyn Fn(
        String,
        Option<String>,
        Option<String>,
    ) -> crate::deps::BoxFuture<'static, QueueDupes>
                + Send
                + Sync
        ),
    /// Paused priorities (scheduler `pause_all_low` etc.).
    pub paused_priorities: Vec<Priority>,
}

/// How a retry re-uses an existing job.
#[derive(Debug, Clone, Default)]
pub(crate) struct Reuse {
    /// Existing work dir to download into.
    pub work_dir: Option<PathBuf>,
}

/// Parses and prepares every NZB contained in `data`.
pub(crate) async fn prepare(
    env: &IngestEnv<'_>,
    data: Vec<u8>,
    filename: String,
    mut opts: AddOptions,
    reuse: Reuse,
) -> Result<Vec<Prepared>, AddError> {
    sanitize_opts(&mut opts);
    let hint = filename.clone();
    let parsed =
        tokio::task::spawn_blocking(move || fenzbd_nzb::parse_container(&data, Some(&hint)))
            .await
            .map_err(|e| AddError::Io(std::io::Error::other(e)))?
            .map_err(|e| AddError::NoFiles(e.to_string()))?;
    let single = parsed.len() == 1;
    let mut out = Vec::with_capacity(parsed.len());
    for (i, (member, nzb)) in parsed.into_iter().enumerate() {
        let mut o = opts.clone();
        if !single {
            o.name = None;
        }
        if i > 0 {
            o.nzo_id = None;
        }
        let member_name = if member.is_empty() {
            filename.clone()
        } else {
            member
        };
        match prepare_one(env, &nzb, &member_name, o, &reuse).await {
            Ok(p) => out.push(p),
            Err(e) if single => return Err(e),
            Err(e) => tracing::warn!(error = %e, "skipping NZB {member_name}"),
        }
    }
    if out.is_empty() {
        return Err(AddError::NoFiles(filename));
    }
    Ok(out)
}

fn sanitize_opts(o: &mut AddOptions) {
    if o.category
        .as_deref()
        .is_some_and(|c| c.trim().is_empty() || c.trim().eq_ignore_ascii_case("none"))
    {
        o.category = None;
    }
    if o.script
        .as_deref()
        .is_some_and(|s| s.trim().is_empty() || s.trim().eq_ignore_ascii_case("default"))
    {
        o.script = None;
    }
    if o.name.as_deref().is_some_and(|n| n.trim().is_empty()) {
        o.name = None;
    }
    if o.password.as_deref().is_some_and(str::is_empty) {
        o.password = None;
    }
}

async fn prepare_one(
    env: &IngestEnv<'_>,
    nzb: &Nzb,
    filename: &str,
    opts: AddOptions,
    reuse: &Reuse,
) -> Result<Prepared, AddError> {
    let config = &env.config;
    let rules = &config.fs_rules;

    // Naming (O:224-280).
    let from_file = JobName::from_filename_with(filename, rules);
    let (mut name, mut password) = match &opts.name {
        Some(n) => {
            let j = JobName::from_job_name_with(n, rules);
            (j.name, j.password)
        }
        None => (from_file.name.clone(), from_file.password.clone()),
    };
    if password.is_none() {
        password = from_file.password.clone();
    }
    if let Some(p) = &opts.password {
        password = Some(p.clone());
    }
    if password.is_none() {
        password = nzb.meta.password().map(str::to_owned);
    }
    name = apply_name_replacements(
        &name,
        config.replace_spaces,
        config.replace_dots,
        config.replace_underscores,
    );

    // Category from the NZB when none was given (O:459-463).
    let mut category = opts.category.clone().or_else(|| from_file.category.clone());
    if category.is_none() {
        category = nzb
            .meta
            .category
            .iter()
            .chain(
                nzb.meta
                    .other
                    .iter()
                    .filter(|(k, _)| k == "category")
                    .map(|(_, v)| v),
            )
            .find_map(|c| cat_convert(config, c));
    }
    if category.is_none() {
        category = nzb
            .groups()
            .into_iter()
            .find_map(|g| cat_convert(config, g));
    }
    let mut r = cat_to_opts(
        config,
        category.as_deref(),
        opts.pp,
        opts.script.as_deref(),
        opts.priority,
    );

    // Pre-queue script; explicit add-time values outrank its category-derived ones.
    let groups: Vec<String> = nzb.groups().into_iter().map(str::to_owned).collect();
    if let Some(hook) = &env.pre_queue {
        let verdict = hook
            .check(PreQueueInput {
                name: name.clone(),
                pp: r.pp,
                category: r.category.clone(),
                script: r.script.clone(),
                priority: r.priority,
                bytes: nzb.total_bytes(),
                groups: groups.clone(),
                url: opts.url.clone(),
                password: password.clone(),
            })
            .await;
        match verdict {
            PreQueueVerdict::Reject => return Err(AddError::PreQueueRejected),
            PreQueueVerdict::RejectToHistory => {
                let job = build_job(
                    env, nzb, filename, name, password, &r, &opts, reuse, &groups,
                )
                .await?;
                return Ok(Prepared {
                    job,
                    to_history: Some("Rejected by pre-queue script".to_owned()),
                    position: None,
                    dupe_check: false,
                });
            }
            PreQueueVerdict::Accept {
                name: n,
                pp,
                category: c,
                script,
                priority,
            } => {
                if let Some(n) = n.filter(|n| !n.trim().is_empty()) {
                    name = JobName::from_job_name_with(&n, rules).name;
                }
                if let Some(c) = c {
                    let cat_r = cat_to_opts(
                        config,
                        Some(&c),
                        opts.pp.or(pp),
                        opts.script.as_deref().or(script.as_deref()),
                        if opts.priority == Priority::Default {
                            priority.unwrap_or(Priority::Default)
                        } else {
                            opts.priority
                        },
                    );
                    r = cat_r;
                } else {
                    if opts.pp.is_none()
                        && let Some(pp) = pp
                    {
                        r.pp = pp;
                    }
                    if opts.script.is_none()
                        && let Some(s) = script
                    {
                        r.script = Some(s).filter(|s| !s.eq_ignore_ascii_case("none"));
                    }
                    if opts.priority == Priority::Default
                        && let Some(p) = priority
                    {
                        r.priority = p;
                    }
                }
            }
        }
    }

    let mut job = build_job(
        env, nzb, filename, name, password, &r, &opts, reuse, &groups,
    )
    .await?;
    let mut to_history = None;

    // Paused priority (O:538-540) and scheduler priority pauses.
    if job.priority == Priority::Paused {
        job.status = JobStatus::Paused;
        job.priority = stateless_priority(config, &job.category);
    }
    if env.paused_priorities.contains(&job.priority) {
        job.status = JobStatus::Paused;
    }
    // Size limit (O:543-548).
    if reuse.work_dir.is_none() && config.size_limit > 0 && job.bytes > config.size_limit {
        job.status = JobStatus::Paused;
        job.oversized = true;
        job.priority = Priority::Low;
    }
    // Unwanted extensions (O:553-565).
    if config.action_on_unwanted != UnwantedAction::Off && !config.unwanted_extensions.is_empty() {
        let unwanted = job.files.iter().any(|f| {
            let (_, ext) = crate::naming::splitext(&f.subject_name);
            let ext = ext.trim_start_matches('.').to_lowercase();
            !ext.is_empty()
                && config
                    .unwanted_extensions
                    .iter()
                    .any(|u| u.eq_ignore_ascii_case(&ext))
        });
        if unwanted {
            job.unwanted = true;
            match config.action_on_unwanted {
                UnwantedAction::Pause => job.status = JobStatus::Paused,
                UnwantedAction::Abort => {
                    to_history = Some("Aborted, unwanted extension detected".to_owned());
                }
                UnwantedAction::Off => {}
            }
        }
    }
    // Propagation delay (O:483-486).
    let delay = i64::try_from(config.propagation_delay.as_secs()).unwrap_or(0);
    if delay > 0 && job.avg_stamp + delay > env.now {
        job.propagate_until = Some(job.avg_stamp + delay);
    }
    // Duplicates (O:1848-1935).
    let dupe_check = !opts.skip_dupe_check
        && reuse.work_dir.is_none()
        && job.priority != Priority::Repair
        && (config.no_dupes != DupeAction::Off || config.no_smart_dupes != DupeAction::Off);
    if dupe_check && let Some(msg) = check_duplicates(env, &mut job).await? {
        to_history = Some(msg);
    }
    Ok(Prepared {
        job,
        to_history,
        position: None,
        dupe_check,
    })
}

/// Applies duplicate detection; returns a fail-to-history message when the action says so.
async fn check_duplicates(env: &IngestEnv<'_>, job: &mut Job) -> Result<Option<String>, AddError> {
    let config = &env.config;
    if config.no_dupes == DupeAction::Off && config.no_smart_dupes == DupeAction::Off {
        return Ok(None);
    }
    let key = if config.no_smart_dupes == DupeAction::Off {
        None
    } else {
        env.duplicate_key.as_ref().and_then(|f| f(&job.name))
    };
    job.duplicate_key.clone_from(&key);
    let store = env.store.clone();
    let name = job.name.clone();
    let md5 = job.md5sum.clone();
    let k = key.clone();
    let check_name = config.no_dupes != DupeAction::Off;
    let (hist_name, hist_smart) = tokio::task::spawn_blocking(move || {
        let n = if check_name {
            store.history_has_name_or_md5(&name, md5.as_deref())?
        } else {
            false
        };
        let s = match &k {
            Some(k) => store.history_has_duplicate_key(k)?,
            None => false,
        };
        Ok::<_, fenzbd_store::Error>((n, s))
    })
    .await
    .map_err(|e| AddError::Io(std::io::Error::other(e)))?
    .map_err(|e| AddError::Store(e.to_string()))?;
    let queue = (env.queue_dupes)(job.name.clone(), job.md5sum.clone(), key.clone()).await;

    let status = if key.is_some() && queue.smart {
        Some(DuplicateStatus::SmartDuplicateAlternative)
    } else if check_name && queue.name_or_md5 {
        Some(DuplicateStatus::DuplicateAlternative)
    } else if key.is_some() && hist_smart {
        Some(DuplicateStatus::SmartDuplicate)
    } else if check_name && hist_name {
        Some(DuplicateStatus::Duplicate)
    } else {
        None
    };
    let Some(status) = status else {
        return Ok(None);
    };
    if job.priority == Priority::Force {
        return Ok(None);
    }
    job.duplicate = Some(status);
    let action = match status {
        DuplicateStatus::SmartDuplicate | DuplicateStatus::SmartDuplicateAlternative => {
            config.no_smart_dupes
        }
        _ => config.no_dupes,
    };
    match status {
        DuplicateStatus::Duplicate | DuplicateStatus::SmartDuplicate => match action {
            DupeAction::Discard => Err(AddError::Duplicate(job.name.clone())),
            DupeAction::FailToHistory => Ok(Some("Duplicate NZB".to_owned())),
            DupeAction::Pause => {
                job.status = JobStatus::Paused;
                Ok(None)
            }
            DupeAction::Tag | DupeAction::Off => Ok(None),
        },
        _ => {
            if action != DupeAction::Tag {
                job.status = JobStatus::Paused;
            }
            Ok(None)
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn build_job(
    env: &IngestEnv<'_>,
    nzb: &Nzb,
    filename: &str,
    name: String,
    password: Option<String>,
    r: &crate::config::ResolvedOpts,
    opts: &AddOptions,
    reuse: &Reuse,
    groups: &[String],
) -> Result<Job, AddError> {
    let config = &env.config;
    let nzo_id = opts.nzo_id.clone().unwrap_or_else(fenzbd_store::new_nzo_id);
    // Work dir: unique under the incomplete dir, or the re-used one.
    let (work_dir, nzb_path) = {
        let base = config.incomplete_dir.clone();
        let wanted = name.clone();
        let reuse_dir = reuse.work_dir.clone();
        let nzb_xml = nzb.to_xml();
        let nzb_file = format!(
            "{}.nzb.gz",
            fenzbd_nzb::sanitize_filename(&name, &config.fs_rules)
        );
        tokio::task::spawn_blocking(move || {
            create_work_dir(&base, &wanted, reuse_dir, &nzb_file, nzb_xml.as_bytes())
        })
        .await
        .map_err(|e| AddError::Io(std::io::Error::other(e)))??
    };
    let key = JobKey(0);
    let mut job = new_job(nzb, nzo_id, key, name, filename, &work_dir, config, r.pp);
    job.password = password;
    job.category.clone_from(&r.category);
    job.script.clone_from(&r.script);
    job.priority = r.priority;
    job.time_added = env.now;
    job.url.clone_from(&opts.url);
    job.nzb_path = Some(nzb_path);
    job.reuse = reuse.work_dir.is_some();
    if config.pre_check && !job.reuse {
        job.precheck = true;
        job.status = JobStatus::Checking;
    }
    let _ = groups;
    Ok(job)
}

/// Creates `<base>/<name>[.N]/__ADMIN__` (or re-uses `reuse`) and writes the gzip NZB.
fn create_work_dir(
    base: &Path,
    name: &str,
    reuse: Option<PathBuf>,
    nzb_file: &str,
    nzb: &[u8],
) -> std::io::Result<(PathBuf, PathBuf)> {
    let dir = match reuse {
        Some(d) => {
            std::fs::create_dir_all(&d)?;
            d
        }
        None => {
            std::fs::create_dir_all(base)?;
            let mut n = 0u32;
            loop {
                let candidate = if n == 0 {
                    base.join(name)
                } else {
                    base.join(format!("{name}.{n}"))
                };
                match std::fs::create_dir(&candidate) {
                    Ok(()) => break candidate,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                    Err(e) => return Err(e),
                }
            }
        }
    };
    let admin = dir.join(JOB_ADMIN);
    std::fs::create_dir_all(&admin)?;
    let path = admin.join(nzb_file);
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(nzb)?;
    std::fs::write(&path, enc.finish()?)?;
    Ok((dir, path))
}

/// Builds the in-memory job from a parsed NZB (pure apart from the given paths).
#[allow(clippy::too_many_arguments)]
pub(crate) fn new_job(
    nzb: &Nzb,
    nzo_id: NzoId,
    key: JobKey,
    name: String,
    nzb_name: &str,
    work_dir: &Path,
    config: &EngineConfig,
    pp: fenzbd_core::PostProcessing,
) -> Job {
    let admin = work_dir.join(JOB_ADMIN);
    let index_sets: HashSet<String> = nzb
        .files
        .iter()
        .filter_map(|f| Par2Name::from_filename(f.filename()))
        .filter(|p| p.blocks.is_none())
        .map(|p| p.set)
        .collect();
    let postpone = config.postpone_par2_volumes(pp);
    let files: Vec<JobFile> = nzb
        .files
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let articles: Vec<Article> = f
                .segments
                .iter()
                .map(|s| {
                    Article::new(
                        s.number,
                        u32::try_from(s.bytes).unwrap_or(u32::MAX),
                        Arc::from(s.message_id.as_str()),
                    )
                })
                .collect();
            let bytes = f.total_bytes();
            let par2 = Par2Name::from_filename(f.filename());
            let postponed = postpone
                && par2
                    .as_ref()
                    .is_some_and(|p| p.blocks.is_some() && index_sets.contains(&p.set));
            JobFile {
                subject: f.subject.clone(),
                subject_name: f.filename().to_owned(),
                date: f.date,
                bytes,
                bytes_left: bytes,
                unsettled: articles.len() as u32,
                articles,
                first_settled: false,
                cursor: 0,
                in_flight: 0,
                exhausted: ServerSet::new(),
                par2,
                postponed,
                phase: FilePhase::Downloading,
                encoded_name: None,
                yenc_size: None,
                md5_16k: None,
                final_name: None,
                final_size: 0,
                crc32: None,
                failed_articles: 0,
                failed_bytes: 0,
                target: Arc::new(FileTarget {
                    job: key,
                    file: i as u32,
                    part_path: admin.join(format!("{i}.part")),
                    expected_size: None,
                }),
                removed: false,
                server_cursor: Vec::new(),
                retry: Vec::new(),
                finalize_attempts: 0,
            }
        })
        .collect();
    let mut order: Vec<u32> = (0..files.len() as u32)
        .filter(|i| !files[*i as usize].postponed)
        .collect();
    order.sort_by_key(|i| nzb.files[*i as usize].download_order_key());
    let bytes = files.iter().map(|f| f.bytes).sum();
    let bytes_par2 = nzb.par2_bytes();
    let mut meta: BTreeMap<String, Vec<String>> = BTreeMap::new();
    if let Some(t) = &nzb.meta.title {
        meta.entry("title".into()).or_default().push(t.clone());
    }
    for p in &nzb.meta.passwords {
        meta.entry("password".into()).or_default().push(p.clone());
    }
    if let Some(c) = &nzb.meta.category {
        meta.entry("category".into()).or_default().push(c.clone());
    }
    for t in &nzb.meta.tags {
        meta.entry("tag".into()).or_default().push(t.clone());
    }
    for (k, v) in &nzb.meta.other {
        meta.entry(k.clone()).or_default().push(v.clone());
    }
    let report = nzb.report;
    let count = files.len() as u32;
    Job {
        key,
        nzo_id,
        name,
        nzb_name: nzb_name.to_owned(),
        password: None,
        category: "*".to_owned(),
        script: None,
        priority: Priority::Normal,
        pp,
        status: JobStatus::Queued,
        time_added: 0,
        avg_stamp: nzb.average_date().unwrap_or(0),
        url: None,
        md5sum: Some(nzb.md5sum.clone()).filter(|s| !s.is_empty()),
        duplicate_key: None,
        duplicate: None,
        oversized: false,
        unwanted: false,
        fail_message: String::new(),
        work_dir: work_dir.to_path_buf(),
        nzb_path: None,
        meta,
        files,
        order,
        bytes,
        bytes_par2,
        bytes_downloaded: 0,
        bytes_missing: 0,
        bad_articles: report.conflicting_segments + report.bad_segments,
        missing_articles: 0,
        malformed_articles: report.bad_segments,
        duplicate_articles: report.conflicting_segments,
        first_pending: count,
        first_count: count,
        in_flight: 0,
        exhausted: ServerSet::new(),
        retention_excluded: ServerSet::new(),
        precheck: false,
        reuse: false,
        propagate_until: None,
        par2: Par2State::default(),
        server_bytes: BTreeMap::new(),
        download_ms: 0,
        finalizing: 0,
        last_prospective: None,
        renames: BTreeMap::new(),
        used_names: HashSet::new(),
        refetches: 0,
        ending: false,
        alive: Arc::new(std::sync::atomic::AtomicBool::new(true)),
        prospective_pending: false,
        unwanted_override: false,
    }
}

/// Marks files already present in a re-used work dir as complete (sabnzbd
/// `check_existing_files`, simplified to exact name matches).
pub(crate) fn mark_existing_files(job: &mut Job) {
    let dir = job.work_dir.clone();
    for f in &mut job.files {
        let path = dir.join(&f.subject_name);
        if let Ok(meta) = std::fs::metadata(&path)
            && meta.is_file()
        {
            for a in &mut f.articles {
                a.state = crate::model::ArtState::Done;
            }
            job.bytes_downloaded += f.bytes;
            f.bytes_left = 0;
            f.unsettled = 0;
            f.first_settled = true;
            f.phase = FilePhase::Complete;
            f.final_name = Some(f.subject_name.clone());
            f.final_size = meta.len();
            f.postponed = false;
            job.used_names.insert(f.subject_name.clone());
        }
    }
    job.first_pending = job.files.iter().filter(|f| !f.first_settled).count() as u32;
    let order: HashSet<u32> = job.order.iter().copied().collect();
    for (i, f) in job.files.iter().enumerate() {
        if !f.postponed && !order.contains(&(i as u32)) {
            job.order.push(i as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn sample_nzb() -> Nzb {
        let xml = r#"<?xml version="1.0"?>
<nzb xmlns="http://www.newzbin.com/DTD/2003/nzb">
  <head><meta type="password">secret</meta><meta type="category">TV</meta></head>
  <file poster="p" date="1700000000" subject='"show.vol00+01.par2" yEnc (1/1)'>
    <groups><group>alt.binaries.test</group></groups>
    <segments><segment bytes="100" number="1">v1@x</segment></segments>
  </file>
  <file poster="p" date="1700000000" subject='"show.rar" yEnc (1/2)'>
    <groups><group>alt.binaries.test</group></groups>
    <segments><segment bytes="500" number="1">a1@x</segment><segment bytes="400" number="2">a2@x</segment></segments>
  </file>
  <file poster="p" date="1700000000" subject='"show.par2" yEnc (1/1)'>
    <groups><group>alt.binaries.test</group></groups>
    <segments><segment bytes="50" number="1">p1@x</segment></segments>
  </file>
</nzb>"#;
        Nzb::parse_plain(xml.as_bytes(), 0).unwrap()
    }

    #[test]
    fn job_from_nzb() {
        let nzb = sample_nzb();
        let cfg = EngineConfig::default();
        let job = new_job(
            &nzb,
            NzoId::new("x"),
            JobKey(3),
            "show".into(),
            "show.nzb",
            Path::new("/w/show"),
            &cfg,
            fenzbd_core::PostProcessing::Delete,
        );
        assert_eq!(job.bytes, 1050);
        assert_eq!(job.bytes_par2, 150);
        // vol file postponed (index present), order: par2 index first, then rar.
        assert!(job.files[0].postponed);
        assert_eq!(job.order, vec![2, 1]);
        assert_eq!(job.first_pending, 3);
        assert_eq!(
            job.files[1].target.part_path,
            Path::new("/w/show/__ADMIN__/1.part")
        );
        assert_eq!(job.meta["password"], vec!["secret".to_string()]);
        assert_eq!(job.remaining(), 950);

        // pp without repair: nothing postponed.
        let job = new_job(
            &nzb,
            NzoId::new("x"),
            JobKey(3),
            "show".into(),
            "show.nzb",
            Path::new("/w"),
            &cfg,
            fenzbd_core::PostProcessing::Nothing,
        );
        assert!(!job.files[0].postponed);
        assert_eq!(job.order, vec![2, 1, 0]);
    }

    #[test]
    fn work_dir_unique() {
        let dir = tempfile::tempdir().unwrap();
        let (a, nzb) = create_work_dir(dir.path(), "job", None, "job.nzb.gz", b"<nzb/>").unwrap();
        let (b, _) = create_work_dir(dir.path(), "job", None, "job.nzb.gz", b"<nzb/>").unwrap();
        assert_eq!(a, dir.path().join("job"));
        assert_eq!(b, dir.path().join("job.1"));
        assert!(nzb.exists());
        assert!(a.join("__ADMIN__").is_dir());
        let (c, _) =
            create_work_dir(dir.path(), "x", Some(a.clone()), "job.nzb.gz", b"<nzb/>").unwrap();
        assert_eq!(c, a);
    }
}
