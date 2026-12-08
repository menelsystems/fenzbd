//! The post-processing pipeline for one job.
//!
//! Order (sabnzbd's `process_job`): failure/empty checks, par2 repair, unpack, move into the
//! complete folder, cleanup, deobfuscation, folder rename, sorting, user script, final
//! cleanup. Every step appends to the stage log; cancellation unwinds as [`Aborted`].

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fenzbd_archive::find_unrar;
use fenzbd_core::JobStatus;
use fenzbd_core::post::{PostJob, PostOutcome, PostProgress, PpStatus, RetryRequest, stage};
use fenzbd_nzb::{sanitize_filename, sanitize_foldername};
use fenzbd_sorting::{
    ApplyOptions, FileEntry, JobMeta, PlanOptions, SortLayout, SortOptions, apply, plan_sort,
    select,
};
use tokio::sync::mpsc;

use crate::cleanup::{cleanup_list, remove_samples, remove_unwanted};
use crate::config::PostConfig;
use crate::deobf;
use crate::fsutil::{
    is_admin, list_files, name_of, one_file_or_folder, remove_empty_tree, set_file_permissions,
    set_permissions, unique_dir,
};
use crate::par::ParOutcome;
use crate::script::{last_line, resolve_script, run_script, wrapper_prefix};
use crate::state::{Flow, Reporter, Stages};
use crate::unpack::{Dest, UnpackFail};
use fenzbd_sorting::move_path;

const NOT_COMPLETE_URL: &str = "https://sabnzbd.org/not-complete";

/// Where the job's files end up and how they get there.
struct Placement {
    /// Folder files are unpacked and moved into (`_UNPACK_<name>` or the final folder).
    tmp: PathBuf,
    /// The job folder's final location.
    final_dir: PathBuf,
    /// Sorter layout, when a sorter matched.
    layout: Option<SortLayout>,
    /// Files go straight into a shared category folder.
    one_folder: bool,
    /// Marker file created in `tmp`.
    marker: Option<PathBuf>,
}

/// The state machine behind [`crate::PostProcessor::process`].
pub(crate) struct Pipeline<'a> {
    pub(crate) cfg: &'a PostConfig,
    pub(crate) job: &'a PostJob,
    pub(crate) rep: Reporter,
    pub(crate) stages: Stages,
    pub(crate) fail_msg: String,
    pub(crate) all_ok: bool,
    pub(crate) par_error: bool,
    pub(crate) unpack_error: Option<UnpackFail>,
    pub(crate) empty: bool,
    pub(crate) unwanted_failed: bool,
    pub(crate) download_failed: bool,
    pub(crate) flag_repair: bool,
    pub(crate) flag_unpack: bool,
    pub(crate) had_par2: bool,
    /// Files go straight into a category folder shared with other jobs.
    one_folder: bool,
    pub(crate) par2_sets_hint: usize,
    pub(crate) passwords: Vec<String>,
    pub(crate) password_used: Option<String>,
    retry: Option<RetryRequest>,
    new_nzbs: Vec<PathBuf>,
    script_line: Option<String>,
    script_log: Option<String>,
    storage: PathBuf,
    final_files: Vec<PathBuf>,
    final_name: String,
}

/// Run the pipeline for `job`. Blocking.
pub(crate) fn run(
    cfg: &PostConfig,
    job: &PostJob,
    tx: mpsc::Sender<PostProgress>,
    cancel: Arc<AtomicBool>,
) -> PostOutcome {
    let started = Instant::now();
    let mut p = Pipeline::new(cfg, job, Reporter::new(tx, job.nzo_id.clone(), cancel));
    let aborted = p.execute().is_err();
    p.finish(aborted, started.elapsed())
}

impl<'a> Pipeline<'a> {
    fn new(cfg: &'a PostConfig, job: &'a PostJob, rep: Reporter) -> Self {
        Pipeline {
            cfg,
            job,
            rep,
            stages: Stages::default(),
            fail_msg: String::new(),
            all_ok: true,
            par_error: false,
            unpack_error: None,
            empty: false,
            unwanted_failed: false,
            download_failed: false,
            flag_repair: job.pp.repair(),
            flag_unpack: job.pp.unpack(),
            had_par2: false,
            one_folder: false,
            par2_sets_hint: 0,
            passwords: collect_passwords(cfg, job),
            password_used: None,
            retry: None,
            new_nzbs: Vec::new(),
            script_line: None,
            script_log: None,
            storage: job.work_dir.clone(),
            final_files: Vec::new(),
            final_name: job.name.clone(),
        }
    }

    fn fail_download(&mut self, msg: String) {
        self.stages.add(stage::DOWNLOAD, msg.clone());
        self.fail_msg = msg;
        self.all_ok = false;
        self.par_error = true;
        self.unpack_error = Some(UnpackFail::Generic);
    }

    fn execute(&mut self) -> Flow {
        let job = self.job;
        for line in &job.download_log {
            self.stages.add(stage::DOWNLOAD, line.clone());
        }

        if let Some(msg) = &job.download_failure {
            self.fail_msg.clone_from(msg);
            self.all_ok = false;
            self.par_error = true;
            self.unpack_error = Some(UnpackFail::Generic);
            self.download_failed = true;
        } else if job.precheck {
            let msg = format!(
                "Download might fail, only 0.0% of required {:.1}% available - {NOT_COMPLETE_URL}",
                self.cfg.req_completion_rate
            );
            self.fail_download(msg);
            self.empty = true;
        } else if downloaded_nothing(&job.work_dir) {
            self.fail_download(format!(
                "Download failed - Not on your server(s) - {NOT_COMPLETE_URL}"
            ));
            self.empty = true;
            self.flag_repair = false;
            self.flag_unpack = false;
        }
        self.rep.check()?;

        if self.all_ok && self.flag_repair {
            match self.parring()? {
                ParOutcome::Retry(r) => {
                    self.retry = Some(r);
                    return Ok(());
                }
                ParOutcome::Done => {}
            }
            if self.cfg.safe_postproc && self.par_error {
                self.all_ok = false;
            }
        }
        self.rep.check()?;

        self.sanitize_files();
        self.check_missing_articles();

        let mut files: Vec<PathBuf> = Vec::new();
        let mut place: Option<Placement> = None;
        if self.all_ok {
            let p = self.prepare_extraction();
            self.one_folder = p.one_folder;
            if self.unpack_and_move(&p, &mut files)? {
                self.finish_nzb_only(&p, &files);
                self.storage = p.final_dir.clone();
                return Ok(());
            }
            place = Some(p);
        }

        self.deobfuscate_step(&mut files)?;
        self.rep.check()?;
        self.unwanted_step(&mut files, place.as_ref());

        let mut dir = self.job.work_dir.clone();
        if let Some(p) = &place {
            dir = self.rename_folder(p, &mut files);
        }
        self.storage.clone_from(&dir);
        self.rep.check()?;

        if self.cfg.ignore_samples && place.is_some() {
            remove_samples(&files, &dir);
            files.retain(|f| f.exists());
        }

        if self.all_ok
            && let Some(p) = &place
            && let Some(layout) = &p.layout
            && !files.is_empty()
        {
            self.sort_step(layout, &dir, &mut files);
        }
        self.rep.check()?;

        let script_dir = self.storage.clone();
        self.run_user_script(&script_dir, &files)?;

        if self.all_ok && self.storage.is_dir() {
            cleanup_list(&files, &self.storage, &self.cfg.cleanup_list, false);
        }
        files.retain(|f| f.exists());
        self.final_files = files;
        Ok(())
    }

    // ---- early checks -------------------------------------------------------------------

    /// Make every file name in the job folder safe for the file system.
    fn sanitize_files(&self) {
        for path in list_files(&self.job.work_dir) {
            let name = name_of(&path);
            let clean = sanitize_filename(&name, &self.cfg.fs_rules);
            if clean != name && !clean.is_empty() {
                let target = fenzbd_sorting::unique_path(&path.with_file_name(&clean));
                if let Err(e) = fs::rename(&path, &target) {
                    tracing::warn!(file = %path.display(), error = %e, "sanitising name failed");
                }
            }
        }
    }

    /// Articles are missing and nothing can repair them.
    fn check_missing_articles(&mut self) {
        if !(self.all_ok
            && self.job.missing_articles > 0
            && !self.had_par2
            && self.cfg.safe_postproc)
        {
            return;
        }
        if self.flag_unpack && self.cfg.enable_unrar && self.has_rar() {
            // unrar may still be able to recover from recovery records.
            return;
        }
        self.fail_download(format!(
            "Download failed - Not on your server(s) - {NOT_COMPLETE_URL}"
        ));
    }

    fn has_rar(&self) -> bool {
        let det = fenzbd_archive::detect(&list_files(&self.job.work_dir));
        det.sets
            .iter()
            .any(|s| s.kind == fenzbd_archive::ArchiveKind::Rar)
    }

    // ---- extraction ---------------------------------------------------------------------

    fn prepare_extraction(&mut self) -> Placement {
        let cfg = self.cfg;
        let job = self.job;
        let (cat_dir, no_job_folder) = cfg.category_target(&job.category);
        let mut base = cfg.complete_dir.join(cat_dir);
        let mut layout = None;
        if !cfg.sorters.is_empty() {
            let first = |k: &str| job.meta.get(k).and_then(|v| v.first()).map(String::as_str);
            let opts = SortOptions {
                enable_season_sorting: cfg.enable_season_sorting,
            };
            if let Some(sel) = select(&cfg.sorters, Some(&job.category), &job.name, &opts) {
                let l = sel.layout(&JobMeta {
                    proper_name: first("propername"),
                    episode_name: first("episodename"),
                    year: first("year"),
                });
                // Like sabnzbd's `get_complete_directory`, the sort string is relative to the
                // category folder.
                let dir = l.final_dir(&base);
                if l.absolute || dir.starts_with(&cfg.complete_dir) {
                    base = dir;
                    layout = Some(l);
                } else {
                    tracing::warn!(dir = %dir.display(), "sorter target leaves the complete folder, ignoring sorter");
                }
            }
        }
        let one_folder = no_job_folder && layout.is_none();
        if one_folder {
            let _ = fs::create_dir_all(&base);
            return Placement {
                tmp: base.clone(),
                final_dir: base,
                layout,
                one_folder,
                marker: None,
            };
        }
        let name = sanitize_foldername(&job.name, &cfg.fs_rules);
        if cfg.folder_rename {
            // A `_UNPACK_` folder that is still there belongs to an earlier attempt that
            // crashed or was retried (the same job name never unpacks twice at once): clean
            // it so the retry reuses the same names instead of orphaning it behind a `.1`.
            for n in 0..20 {
                let suffix = if n == 0 {
                    String::new()
                } else {
                    format!(".{n}")
                };
                let stale = base.join(format!("_UNPACK_{name}{suffix}"));
                if stale.is_dir() {
                    tracing::warn!(dir = %stale.display(), "removing stale unpack folder");
                    let _ = fs::remove_dir_all(&stale);
                }
            }
        }
        let (final_dir, tmp) = (0..)
            .map(|n| {
                let suffix = if n == 0 {
                    String::new()
                } else {
                    format!(".{n}")
                };
                (
                    base.join(format!("{name}{suffix}")),
                    base.join(format!("_UNPACK_{name}{suffix}")),
                )
            })
            .find(|(f, t)| {
                f.symlink_metadata().is_err()
                    && (!cfg.folder_rename || t.symlink_metadata().is_err())
            })
            .unwrap_or_else(|| (unique_dir(&base.join(&name)), base.join(&name)));
        let tmp = if cfg.folder_rename {
            tmp
        } else {
            final_dir.clone()
        };
        let _ = fs::create_dir_all(&tmp);
        let marker = (!cfg.marker_file.is_empty()).then(|| tmp.join(&cfg.marker_file));
        if let Some(m) = &marker {
            let _ = fs::write(m, b"");
        }
        Placement {
            tmp,
            final_dir,
            layout,
            one_folder,
            marker,
        }
    }

    /// Unpack, then move what is left into the target folder. Returns `true` for an NZB-only
    /// download (the rest of the pipeline is skipped).
    fn unpack_and_move(&mut self, place: &Placement, files: &mut Vec<PathBuf>) -> Flow<bool> {
        let cfg = self.cfg;
        let work = self.job.work_dir.clone();
        if self.flag_unpack {
            let dest = Dest {
                work: work.clone(),
                root: place.tmp.clone(),
                flat: cfg.flat_unpack || place.one_folder,
            };
            let unpacked = self.unpacker(&dest)?;
            self.unpack_error = unpacked.error;
            *files = unpacked.files;
            if self.unpack_error.is_none() {
                self.unwanted_step(files, Some(place));
            }
        }
        if cfg.safe_postproc && self.unpack_error.is_some() {
            self.all_ok = false;
        }
        if self.unwanted_failed {
            self.all_ok = false;
        }

        if self.all_ok {
            self.rep.emit(JobStatus::Moving, "Moving", None);
            for src in list_files(&work) {
                self.rep.check()?;
                let rel = src.strip_prefix(&work).unwrap_or(&src);
                let mut dst = place.tmp.join(rel);
                if !cfg.overwrite_files {
                    dst = fenzbd_sorting::unique_path(&dst);
                }
                self.rep
                    .emit(JobStatus::Moving, format!("Moving {}", name_of(&src)), None);
                if let Err(e) = move_path(&src, &dst) {
                    tracing::warn!(error = %e, "move failed");
                    self.stages.add(
                        stage::UNPACK,
                        format!("Failed moving {} to {}", src.display(), dst.display()),
                    );
                    self.all_ok = false;
                    break;
                }
                files.push(dst);
            }
        }
        if place.one_folder {
            // Shared folder: only touch this job's own files.
            set_file_permissions(files, cfg.permissions);
        } else {
            set_permissions(&place.tmp, cfg.permissions);
        }

        if self.all_ok {
            if let Some(m) = &place.marker {
                let _ = fs::remove_file(m);
            }
            files.retain(|f| f.exists());
            cleanup_list(files, &place.tmp, &cfg.cleanup_list, true);
            files.retain(|f| f.exists());
            if self.flag_repair
                && !files.is_empty()
                && files.iter().all(|f| crate::fsutil::ext_of(f) == "nzb")
            {
                return Ok(true);
            }
            cleanup_list(files, &place.tmp, &cfg.cleanup_list, false);
            files.retain(|f| f.exists());
        }
        Ok(false)
    }

    /// Hand the NZB files of an NZB-only download to the engine. A file that cannot be moved
    /// fails the job (and stays where it is) instead of being lost.
    fn finish_nzb_only(&mut self, place: &Placement, files: &[PathBuf]) {
        let keep = self
            .job
            .work_dir
            .join(fenzbd_nzb::JOB_ADMIN)
            .join("new_nzbs");
        let mut failed = false;
        for f in files {
            let dst = fenzbd_sorting::unique_path(&keep.join(name_of(f)));
            match move_path(f, &dst) {
                Ok(()) => {
                    let label = if files.len() > 1 {
                        format!("{} - {}", self.job.name, name_of(f))
                    } else {
                        self.job.name.clone()
                    };
                    self.stages
                        .add(stage::DOWNLOAD, format!("Sent {label} to queue"));
                    self.new_nzbs.push(dst);
                }
                Err(e) => {
                    tracing::error!(file = %f.display(), error = %e, "handing over NZB failed");
                    failed = true;
                    self.stages.add(
                        stage::DOWNLOAD,
                        format!("Failed moving {} to {}", f.display(), dst.display()),
                    );
                }
            }
        }
        if failed {
            self.fail_msg = "Failed to hand over NZB file to the queue".into();
            self.all_ok = false;
            self.unpack_error = Some(UnpackFail::Generic);
        } else if !place.one_folder {
            remove_empty_tree(&place.tmp);
        }
    }

    /// Delete unwanted files; may fail the job when the user asked to abort on them.
    fn unwanted_step(&mut self, files: &mut Vec<PathBuf>, place: Option<&Placement>) {
        let cfg = self.cfg;
        if cfg.unwanted_extensions.is_empty() && cfg.unwanted_extensions_mode == 0 {
            return;
        }
        if cfg.action_on_unwanted_extensions == 0 || self.job.unwanted_ext_override {
            return;
        }
        let base = place.map_or_else(|| self.job.work_dir.clone(), |p| p.tmp.clone());
        let removed = remove_unwanted(
            files,
            &cfg.unwanted_extensions,
            cfg.unwanted_extensions_mode,
            &base,
        );
        if removed.is_empty() {
            return;
        }
        files.retain(|f| !removed.contains(f));
        self.stages.add(
            stage::UNPACK,
            format!("Removed {} files with unwanted extensions", removed.len()),
        );
        if cfg.action_on_unwanted_extensions == 2 {
            if self.fail_msg.is_empty() {
                self.fail_msg = "Aborted, unwanted extension detected".into();
            }
            self.unwanted_failed = true;
            self.all_ok = false;
        }
    }

    // ---- deobfuscation, folder, sorting ---------------------------------------------------

    fn deobfuscate_step(&mut self, files: &mut [PathBuf]) -> Flow {
        let usable = self.all_ok || (self.unwanted_failed && self.unpack_error.is_none());
        if !usable || files.is_empty() {
            return Ok(());
        }
        if self.job.pp.delete() && self.cfg.process_unpacked_par2 {
            deobf::recover_par2_names(files);
        }
        if self.cfg.deobfuscate_final_filenames {
            deobf::deobfuscate(
                &self.job.name,
                &self.cfg.ext_rename_ignore,
                files,
                &mut self.stages,
            );
        }
        Ok(())
    }

    /// Rename `_UNPACK_<name>` to its final name (or `_FAILED_<name>`), collapsing a lone
    /// sub-folder. Returns the folder the job now lives in.
    fn rename_folder(&mut self, place: &Placement, files: &mut [PathBuf]) -> PathBuf {
        if !self.cfg.folder_rename || place.one_folder || !place.tmp.is_dir() {
            return place.final_dir.clone();
        }
        let target = if self.all_ok {
            place.final_dir.clone()
        } else {
            let failed = name_of(&place.tmp).replacen("_UNPACK_", "_FAILED_", 1);
            unique_dir(&place.tmp.with_file_name(failed))
        };
        let mut from = place.tmp.clone();
        let entries: Vec<_> = fs::read_dir(&from)
            .map(|rd| rd.flatten().collect())
            .unwrap_or_default();
        if let [only] = entries.as_slice() {
            let n = only.file_name().to_string_lossy().to_lowercase();
            if only.path().is_dir() && !["video_ts", "audio_ts", "bdmv"].contains(&n.as_str()) {
                from = only.path();
            }
        }
        match fs::rename(&from, &target) {
            Ok(()) => {
                for f in files.iter_mut() {
                    if let Ok(rel) = f.strip_prefix(&from) {
                        *f = target.join(rel);
                    }
                }
                if from != place.tmp {
                    let _ = fs::remove_dir(&place.tmp);
                }
                target
            }
            Err(e) => {
                tracing::error!(from = %from.display(), to = %target.display(), error = %e, "renaming job folder failed");
                self.stages.add(
                    stage::UNPACK,
                    format!(
                        "Error renaming \"{}\" to \"{}\"",
                        from.display(),
                        target.display()
                    ),
                );
                place.tmp.clone()
            }
        }
    }

    fn sort_step(&mut self, layout: &SortLayout, dir: &Path, files: &mut [PathBuf]) {
        let entries: Vec<FileEntry> = files
            .iter()
            .filter_map(|f| {
                fs::metadata(f)
                    .ok()
                    .map(|m| FileEntry::new(f.clone(), m.len()))
            })
            .collect();
        let plan = plan_sort(layout, dir, &entries, &PlanOptions::default());
        let opts = ApplyOptions {
            overwrite: self.cfg.overwrite_files,
        };
        match apply(&plan, &opts) {
            Ok(applied) => {
                for f in files.iter_mut() {
                    if let Some((_, to)) = applied.moved.iter().find(|(from, _)| from == f) {
                        f.clone_from(to);
                    }
                }
                self.storage = plan.target_dir;
            }
            Err(e) => {
                tracing::error!(error = %e, "sorting failed");
                self.stages.add(stage::UNPACK, "Failed to move files");
                self.fail_msg = "Failed to move files".into();
                self.all_ok = false;
            }
        }
    }

    // ---- user script ----------------------------------------------------------------------

    fn run_user_script(&mut self, complete_dir: &Path, files: &[PathBuf]) -> Flow {
        let Some(name) = self.job.script.as_deref() else {
            return Ok(());
        };
        let Some(script) = resolve_script(self.cfg.script_dir.as_deref(), name) else {
            return Ok(());
        };
        self.rep
            .emit(JobStatus::Running, format!("Running script {name}"), None);
        self.stages
            .replace(stage::SCRIPT, format!("Running user script {name}"));
        let env = self.script_env(complete_dir, files);
        let rep = self.rep.clone();
        let prefix = wrapper_prefix(&self.cfg.nice, &self.cfg.ionice);
        let run = run_script(&script, &prefix, &env, &self.rep, |line| {
            rep.emit(JobStatus::Running, format!("Running script {line}"), None);
        });
        self.rep.check()?;

        let line = last_line(&run.output);
        let summary = if run.code != 0 {
            if line.is_empty() {
                format!("Script exit code is {}", run.code)
            } else {
                format!("Exit({}): {} ", run.code, line)
            }
        } else if line.is_empty() {
            format!("Ran {name}")
        } else {
            line
        };
        self.stages.replace(stage::SCRIPT, summary.clone());
        if self.cfg.script_can_fail && run.code != 0 {
            self.all_ok = false;
            self.fail_msg.clone_from(&summary);
        }
        self.script_log = Some(run.output);
        self.script_line = Some(summary);
        Ok(())
    }

    fn pp_status(&self) -> PpStatus {
        if self.download_failed || self.empty || self.unwanted_failed {
            return PpStatus::DownloadFailed;
        }
        match (self.par_error, self.unpack_error.is_some()) {
            (false, false) => PpStatus::Ok,
            (true, false) => PpStatus::RepairFailed,
            (false, true) => PpStatus::UnpackFailed,
            (true, true) => PpStatus::RepairAndUnpackFailed,
        }
    }

    fn script_env(&self, complete_dir: &Path, files: &[PathBuf]) -> BTreeMap<String, String> {
        let job = self.job;
        let cfg = self.cfg;
        let mut env = BTreeMap::new();
        let mut set = |k: &str, v: String| {
            env.insert(format!("SAB_{k}"), v);
        };
        let flag = |b: bool| u8::from(b).to_string();
        set("BYTES", job.bytes_downloaded.to_string());
        set("BYTES_DOWNLOADED", job.bytes_downloaded.to_string());
        set("BYTES_TRIED", job.bytes_downloaded.to_string());
        set("CAT", job.category.clone());
        set(
            "CORRECT_PASSWORD",
            self.password_used.clone().unwrap_or_default(),
        );
        set("DUPLICATE", flag(false));
        set("DUPLICATE_KEY", String::new());
        set("ENCRYPTED", flag(self.password_used.is_some()));
        set("FAIL_MSG", self.fail_msg.clone());
        set("FILENAME", job.nzb_name.clone());
        set("FINAL_NAME", job.name.clone());
        set("GROUP", String::new());
        set("NZO_ID", job.nzo_id.to_string());
        set("OVERSIZED", flag(false));
        set(
            "PASSWORD",
            job.passwords
                .first()
                .map(|p| p.expose().to_owned())
                .unwrap_or_default(),
        );
        set("PP", job.pp.as_u8().to_string());
        set("PRIORITY", job.priority.as_i8().to_string());
        set("REPAIR", flag(job.pp.repair()));
        set("SCRIPT", job.script.clone().unwrap_or_default());
        set("STATUS", "Running".to_owned());
        set("UNPACK", flag(job.pp.unpack()));
        set("UNWANTED_EXT", flag(self.unwanted_failed));
        set("URL", job.url.clone().unwrap_or_default());

        set("FAILURE_URL", String::new());
        set("COMPLETE_DIR", complete_dir.display().to_string());
        set("PP_STATUS", self.pp_status().code().to_string());
        let secs = job.download_time.as_secs();
        set("DOWNLOAD_TIME", secs.to_string());
        set(
            "AVG_BPS",
            job.bytes_downloaded
                .checked_div(secs)
                .unwrap_or(0)
                .to_string(),
        );
        set("AGE", String::new());
        let orig = job
            .nzb_path
            .clone()
            .filter(|p| p.exists())
            .or_else(|| first_gz(&job.work_dir.join(fenzbd_nzb::JOB_ADMIN)));
        set(
            "ORIG_NZB_GZ",
            orig.map(|p| p.display().to_string()).unwrap_or_default(),
        );
        let mut rel: Vec<String> = files
            .iter()
            .map(|f| {
                f.strip_prefix(complete_dir)
                    .unwrap_or(f)
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        rel.sort();
        set(
            "FILES",
            serde_json::to_string(&rel).unwrap_or_else(|_| "[]".into()),
        );
        set("PROGRAM_DIR", cfg.script_env.program_dir.clone());
        set("API_KEY", cfg.script_env.api_key.clone());
        set("API_URL", cfg.script_env.api_url.clone());
        set(
            "RAR_COMMAND",
            cfg.unrar
                .clone()
                .or_else(find_unrar)
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
        );
        set("7ZIP_COMMAND", String::new());
        set("VERSION", cfg.script_env.version.clone());
        env
    }

    // ---- result ---------------------------------------------------------------------------

    fn finish(mut self, aborted: bool, elapsed: Duration) -> PostOutcome {
        let mut pp_status = self.pp_status();
        let mut ok = self.all_ok && !self.empty && self.retry.is_none() && !aborted;
        if aborted {
            self.fail_msg = "Post-processing was aborted".into();
            pp_status = PpStatus::DownloadFailed;
            ok = false;
        }
        if ok {
            self.fail_msg.clear();
            if self.one_folder {
                // The folder is shared: report the job's only file, never descend into
                // a folder that holds other jobs' files.
                if let [only] = self.final_files.as_slice() {
                    self.storage.clone_from(only);
                }
            } else {
                self.storage = one_file_or_folder(&self.storage);
            }
        }
        let status = if self.retry.is_some() {
            JobStatus::Fetching
        } else if ok {
            JobStatus::Completed
        } else {
            JobStatus::Failed
        };
        PostOutcome {
            nzo_id: self.job.nzo_id.clone(),
            status,
            fail_message: self.fail_msg,
            storage: self.storage,
            stages: self.stages.finish(),
            post_proc_time: elapsed,
            script_line: self.script_line,
            script_log: self.script_log,
            final_name: self.final_name,
            pp_status,
            retry: self.retry,
            new_nzbs: self.new_nzbs,
        }
    }
}

/// Candidate passwords: the job's, then the password file's.
fn collect_passwords(cfg: &PostConfig, job: &PostJob) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |s: &str| {
        let s = s.trim();
        if !s.is_empty() && !out.iter().any(|o| o == s) {
            out.push(s.to_owned());
        }
    };
    for p in &job.passwords {
        push(p.expose());
    }
    if let Some(file) = &cfg.password_file
        && let Ok(text) = fs::read_to_string(file)
    {
        for line in text.lines() {
            push(line);
        }
    }
    out
}

/// Nothing but the admin folder in the job folder.
fn downloaded_nothing(work: &Path) -> bool {
    let Ok(rd) = fs::read_dir(work) else {
        return true;
    };
    rd.flatten()
        .all(|e| is_admin(&e.file_name().to_string_lossy()))
}

fn first_gz(dir: &Path) -> Option<PathBuf> {
    let mut gz: Vec<PathBuf> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "gz"))
        .collect();
    gz.sort();
    gz.into_iter().next()
}
