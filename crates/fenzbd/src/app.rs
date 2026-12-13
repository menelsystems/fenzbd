//! Application wiring: config → store → engine + downloader + post-processor → services →
//! HTTP(S). [`App::start`] does everything `main` needs and returns an [`AppHandle`] that
//! tests drive in-process.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use fenzbd_config::{ConfigStore, PathRoots, ResolvedPaths};
use fenzbd_core::{Event, JobStatus};
use fenzbd_downloader::{Downloader, DownloaderOptions};
use fenzbd_engine::{AddOptions, Engine, EngineDeps, EngineHandle};
use fenzbd_nzb::JOB_ADMIN;
use fenzbd_postproc::PostConfig;
use fenzbd_services::dirscan::{DirScanOptions, DirScanner};
use fenzbd_services::notify::{EndJobReport, Notifier};
use fenzbd_services::rss::{RssDeps, RssOptions, RssService};
use fenzbd_services::scheduler::Scheduler;
use fenzbd_services::urlgrab::{UrlGrabber, UrlGrabberOptions};
use fenzbd_services::{ConfigSource, QueueControl, SystemClock, TaskHandle};
use fenzbd_store::Store;
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use crate::backend::ApiBackend;
use crate::cli::{Options, split_host};
use crate::control::ServicesControl;
use crate::convert;
use crate::glue::{DownloaderGlue, PostGlue};
use crate::logging::{self, LogSettings};
use crate::tls;

/// Why the application stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitReason {
    /// Normal shutdown (signal, `mode=shutdown`, scheduler).
    Shutdown,
    /// Restart requested (`mode=restart`); `repair` for `mode=restart_repair`.
    Restart {
        /// Re-add orphaned jobs on the next start.
        repair: bool,
    },
}

/// The running ancillary services.
pub(crate) struct Services {
    pub(crate) scheduler: Scheduler,
    pub(crate) dirscan: DirScanner,
    pub(crate) rss: RssService,
    pub(crate) grabber: UrlGrabber,
    pub(crate) notifier: Arc<Notifier>,
    tasks: Mutex<Vec<TaskHandle>>,
}

/// State shared by the API backend, the services control and the background tasks.
pub(crate) struct Core {
    pub(crate) engine: EngineHandle,
    pub(crate) store: Store,
    pub(crate) config: Arc<ConfigStore>,
    pub(crate) roots: PathRoots,
    pub(crate) downloader: Arc<DownloaderGlue>,
    pub(crate) post: Arc<PostGlue>,
    pub(crate) services: OnceLock<Services>,
    pub(crate) started: Instant,
    pub(crate) history_rev: AtomicI64,
    pub(crate) paused_all: AtomicBool,
    pub(crate) complete_action: Mutex<Option<String>>,
    pub(crate) log_file: Option<PathBuf>,
    pub(crate) exit: watch::Sender<Option<ExitReason>>,
    /// Per-server speed samples for `/api/v1/speed`.
    pub(crate) speed: Mutex<crate::dashboard::SpeedRing>,
    /// Change notifications for live updates (see `live.rs`).
    pub(crate) changes: tokio::sync::broadcast::Sender<fenzbd_api::backend::Change>,
    /// Woken on every configuration save.
    pub(crate) config_saved: Arc<tokio::sync::Notify>,
}

impl Core {
    pub(crate) fn services(&self) -> Option<&Services> {
        self.services.get()
    }

    pub(crate) fn paths(&self) -> ResolvedPaths {
        self.config.get().resolved_paths(&self.roots)
    }

    pub(crate) fn request_exit(&self, reason: ExitReason) {
        self.exit.send_if_modified(|cur| {
            if cur.is_none() {
                *cur = Some(reason);
                true
            } else {
                false
            }
        });
    }

    pub(crate) fn bump_history(&self) {
        self.history_rev.fetch_add(1, Ordering::Relaxed);
        self.changed(fenzbd_api::backend::Change::HISTORY);
    }

    /// Tells live updates that something changed.
    pub(crate) fn changed(&self, change: fenzbd_api::backend::Change) {
        // No receivers until the first client connects.
        let _ = self.changes.send(change);
    }
}

/// Entry point.
#[derive(Debug)]
pub struct App;

/// A running application.
pub struct AppHandle {
    core: Arc<Core>,
    http_addr: Option<SocketAddr>,
    https_addr: Option<SocketAddr>,
    stop_http: CancellationToken,
    web_tasks: Vec<tokio::task::JoinHandle<()>>,
    background: Vec<tokio::task::JoinHandle<()>>,
    pid_file: Option<PathBuf>,
    exit_rx: watch::Receiver<Option<ExitReason>>,
    options: Options,
}

impl std::fmt::Debug for AppHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppHandle")
            .field("http_addr", &self.http_addr)
            .field("https_addr", &self.https_addr)
            .finish_non_exhaustive()
    }
}

fn resolve_roots(opts: &Options) -> Result<PathRoots> {
    match &opts.config_file {
        Some(arg) => Ok(PathRoots::for_ini(&fenzbd_config::evaluate_ini_path(arg))),
        None => fenzbd_config::default_roots().context("cannot determine the home directory"),
    }
}

/// Applies command line overrides that sabnzbd stores in the ini.
fn apply_cli_overrides(store: &ConfigStore, opts: &Options) -> Result<()> {
    type Edit<'a> = Box<dyn Fn(&mut fenzbd_config::Config) + 'a>;
    let mut edits: Vec<(&str, Edit<'_>)> = Vec::new();
    if let Some(l) = opts.logging {
        edits.push((
            "-l",
            Box::new(move |c| c.logging.log_level = l.clamp(-1, 2)),
        ));
    }
    if let Some(s) = &opts.server {
        let (host, port) = split_host(s);
        edits.push((
            "-s",
            Box::new(move |c| {
                if !host.is_empty() {
                    c.misc.host.clone_from(&host);
                }
                if let Some(p) = port {
                    c.misc.port = i64::from(p);
                }
            }),
        ));
    }
    if let Some(p) = opts.https {
        edits.push((
            "--https",
            Box::new(move |c| {
                c.misc.https_port = p.to_string();
                c.misc.enable_https = true;
            }),
        ));
    }
    if let Some(v) = opts.ipv6_hosting {
        edits.push((
            "--ipv6_hosting",
            Box::new(move |c| c.misc.ipv6_hosting = v != 0),
        ));
    }
    if let Some(v) = opts.inet_exposure {
        edits.push((
            "--inet_exposure",
            Box::new(move |c| c.misc.inet_exposure = v.clamp(0, 5)),
        ));
    }
    if opts.no_login {
        edits.push((
            "--no-login",
            Box::new(|c| {
                c.misc.username.clear();
                c.misc.password = String::new().into();
            }),
        ));
    }
    // One at a time, so a flag that clashes with an environment variable doesn't drop the rest.
    for (flag, edit) in edits {
        match store.update_unlocked(|c| {
            edit(c);
            Ok(())
        }) {
            // Environment variables win over the command line.
            Err(fenzbd_config::Error::SetByEnvironment(var)) => {
                tracing::warn!("{flag} ignored: {var} is set");
            }
            r => r.with_context(|| format!("cannot apply {flag}"))?,
        }
    }
    Ok(())
}

fn bind_ip(host: &str) -> IpAddr {
    let h = host.trim().trim_start_matches('[').trim_end_matches(']');
    match h {
        "" | "0.0.0.0" => IpAddr::V4(Ipv4Addr::UNSPECIFIED),
        "::" => IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        "localhost" => IpAddr::V4(Ipv4Addr::LOCALHOST),
        other => other.parse().unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED)),
    }
}

/// Binds `host:port`; when the port is taken and `fixed` is false, tries `port + 5n` like
/// sabnzbd's `find_free_port` (10 attempts).
async fn bind(host: &str, port: u16, fixed: bool) -> Result<TcpListener> {
    let ip = bind_ip(host);
    let mut candidate = port;
    let mut last_err = None;
    for _ in 0..10 {
        match TcpListener::bind(SocketAddr::new(ip, candidate)).await {
            Ok(l) => return Ok(l),
            Err(e) if port == 0 || fixed || e.kind() != std::io::ErrorKind::AddrInUse => {
                return Err(e).with_context(|| format!("cannot listen on {ip}:{candidate}"));
            }
            Err(e) => {
                last_err = Some(e);
                candidate = candidate.saturating_add(5);
            }
        }
    }
    Err(last_err.map_or_else(|| anyhow::anyhow!("no free port"), anyhow::Error::from))
        .with_context(|| format!("no free port near {port}"))
}

/// Job folders in the incomplete dir that the queue does not know (`--repair`).
fn find_orphans(store: &Store, download_dir: &Path) -> Vec<PathBuf> {
    let known: std::collections::HashSet<PathBuf> = store
        .load_queue()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|j| j.download_path)
        .collect();
    let Ok(entries) = std::fs::read_dir(download_dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && !known.contains(p))
        .filter(|p| p.join(JOB_ADMIN).is_dir())
        .collect()
}

/// The stored NZB of an orphaned job folder.
pub(crate) fn orphan_nzb(dir: &Path) -> Option<(Vec<u8>, String)> {
    let admin = dir.join(JOB_ADMIN);
    let entry = std::fs::read_dir(admin).ok()?.flatten().find(|e| {
        let n = e.file_name().to_string_lossy().to_lowercase();
        n.ends_with(".nzb") || n.ends_with(".nzb.gz")
    })?;
    let name = entry.file_name().to_string_lossy().into_owned();
    std::fs::read(entry.path()).ok().map(|d| (d, name))
}

fn end_job_report(store: &Store, nzo_id: &fenzbd_core::NzoId) -> Option<EndJobReport> {
    let rec = store.history_get(nzo_id).ok()??;
    let script_output = store.history_script_log(nzo_id).unwrap_or_default();
    let ok = rec.status == JobStatus::Completed;
    Some(EndJobReport {
        name: rec.name.clone(),
        cat: rec.category.clone(),
        ok,
        had_errors: !ok || !rec.fail_message.is_empty(),
        path: rec.storage.clone(),
        bytes: rec.downloaded,
        fail_msg: Some(rec.fail_message.clone()).filter(|m| !m.is_empty()),
        stages: rec
            .stage_log
            .iter()
            .map(|s| (s.name.clone(), s.actions.clone()))
            .collect(),
        script: rec.script.clone().unwrap_or_default(),
        script_output,
        script_ret: script_exit_code(&rec),
    })
}

/// The user script's exit code as recorded by post-processing in the `Script` stage
/// (`Exit(N): last line` or `Script exit code is N`; anything else means 0).
fn script_exit_code(rec: &fenzbd_store::HistoryRecord) -> i64 {
    rec.stage_log
        .iter()
        .filter(|s| s.name == "Script")
        .flat_map(|s| s.actions.iter())
        .chain(std::iter::once(&rec.script_line))
        .find_map(|l| {
            let l = l.trim();
            l.strip_prefix("Exit(")
                .and_then(|r| r.split_once(')'))
                .map(|(n, _)| n)
                .or_else(|| l.strip_prefix("Script exit code is "))
                .and_then(|n| n.trim().parse().ok())
        })
        .unwrap_or(0)
}

impl App {
    /// Starts everything. On error nothing keeps running: listeners and the TLS setup are
    /// prepared before the store, engine and services start, and nothing after that can fail.
    ///
    /// # Errors
    /// Config, store, engine or listener failures.
    pub async fn start(opts: Options) -> Result<AppHandle> {
        tls::install_crypto_provider();
        let roots = resolve_roots(&opts)?;
        if let Some(dir) = roots.ini.parent() {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("cannot create {}", dir.display()))?;
        }
        let config = Arc::new(
            ConfigStore::open(roots.ini.clone())
                .with_context(|| format!("cannot load {}", roots.ini.display()))?,
        );
        apply_cli_overrides(&config, &opts)?;
        let cfg = config.get();
        let paths = cfg.resolved_paths(&roots);
        for d in [
            &paths.admin_dir,
            &paths.log_dir,
            &paths.download_dir,
            &paths.complete_dir,
        ] {
            std::fs::create_dir_all(d).with_context(|| format!("cannot create {}", d.display()))?;
        }

        if opts.clean {
            logging::clean(&paths.log_dir);
        }
        let log_file = (!opts.disable_file_log).then(|| paths.log_dir.join(logging::LOG_FILE));
        if !opts.no_logging_setup {
            logging::init(&LogSettings {
                level: cfg.logging.log_level,
                dir: log_file.as_ref().map(|_| paths.log_dir.clone()),
                max_size: u64::try_from(cfg.logging.max_log_size).unwrap_or(5 << 20),
                backups: u32::try_from(cfg.logging.log_backups).unwrap_or(5),
                console: opts.console || !opts.daemon,
            })
            .context("cannot set up logging")?;
        }
        tracing::info!("--------------------------------");
        tracing::info!(
            "fenzbd {} (sabnzbd API {})",
            env!("CARGO_PKG_VERSION"),
            fenzbd_api::COMPAT_VERSION
        );
        tracing::info!("Arguments = {:?}", std::env::args().collect::<Vec<_>>());
        tracing::info!("Read INI file {}", roots.ini.display());
        if opts.daemon && cfg!(not(unix)) {
            tracing::warn!(
                "-d/--daemon is not supported on this platform; running in the foreground"
            );
        }
        if opts.templates.is_some() || opts.template2.is_some() {
            tracing::warn!("-t/--templates is ignored: fenzbd has a single built-in web UI");
        }
        if opts.browser.is_some() {
            tracing::debug!("-b/--browser is ignored");
        }

        // ---- listeners first: a port or TLS problem must fail before anything starts ----
        let host = cfg.misc.host.clone();
        let port = u16::try_from(cfg.misc.port).unwrap_or(8080);
        let https_port: Option<u16> = cfg.misc.https_port.trim().parse().ok();
        let https_only = cfg.misc.enable_https && https_port.is_none();
        let tls_config = if cfg.misc.enable_https {
            let (cert, key, chain) = (
                paths.https_cert.clone(),
                paths.https_key.clone(),
                paths.https_chain.clone(),
            );
            let tc = tokio::task::spawn_blocking(move || {
                tls::ensure_certificate(&cert, &key)?;
                tls::server_config(&cert, &key, chain.as_deref())
            })
            .await
            .context("certificate task failed")?
            .context("HTTPS is enabled but the certificate cannot be used")?;
            Some(tc)
        } else {
            None
        };
        let main_listener = bind(&host, port, cfg.misc.fixed_ports).await?;
        let main_addr = main_listener.local_addr()?;
        let https_listener = match (&tls_config, https_port, https_only) {
            (Some(_), Some(p), false) => Some(bind(&host, p, true).await?),
            _ => None,
        };
        if port != 0 && main_addr.port() != port {
            tracing::warn!("Port {port} is in use; using {}", main_addr.port());
            let p = i64::from(main_addr.port());
            let _ = config.update_unlocked(|c| {
                c.misc.port = p;
                Ok(())
            });
        }

        let db_path = paths.admin_dir.join("fenzbd.db");
        let store = Store::open(&db_path)
            .with_context(|| format!("cannot open database {}", db_path.display()))?;

        let repair_marker = paths.admin_dir.join("repair-all.sab");
        let repair = opts.repair || opts.repair_all || repair_marker.exists();
        let _ = std::fs::remove_file(&repair_marker);
        let orphans = if repair {
            find_orphans(&store, &paths.download_dir)
        } else {
            Vec::new()
        };

        let start_paused = opts.pause || repair;
        let servers = convert::server_specs(&cfg);
        let downloader = Arc::new(DownloaderGlue::default());
        let post = Arc::new(PostGlue::new(PostConfig::from_config(&cfg, &roots)));
        let mut deps = EngineDeps::new(
            store.clone(),
            convert::engine_config(&cfg, &roots, start_paused),
            downloader.clone(),
            post.clone(),
        );
        deps.servers = servers.clone();
        deps.duplicate_key = Some(convert::duplicate_key_fn(cfg.misc.dupes_propercheck));
        let (engine, work) = Engine::start(deps)
            .await
            .context("cannot start the engine")?;
        let dl = Downloader::start(work, servers, DownloaderOptions::default());
        downloader.bind(Arc::new(dl));

        let (exit_tx, exit_rx) = watch::channel(None);
        let core = Arc::new(Core {
            engine: engine.clone(),
            store: store.clone(),
            config: Arc::clone(&config),
            roots: roots.clone(),
            downloader,
            post,
            services: OnceLock::new(),
            started: Instant::now(),
            history_rev: AtomicI64::new(1),
            paused_all: AtomicBool::new(false),
            complete_action: Mutex::new(None),
            log_file,
            exit: exit_tx,
            speed: Mutex::default(),
            changes: tokio::sync::broadcast::channel(crate::live::CAPACITY).0,
            config_saved: Arc::new(tokio::sync::Notify::new()),
        });
        {
            let saved = Arc::clone(&core.config_saved);
            let changes = core.changes.clone();
            config.on_change(move || {
                saved.notify_one();
                let _ = changes.send(fenzbd_api::backend::Change::STATUS);
            });
        }

        // ---- services ------------------------------------------------------------------
        let control: Arc<dyn QueueControl> = Arc::new(ServicesControl::new(&core));
        let source = ConfigSource::from_store(Arc::clone(&config));
        let clock = Arc::new(SystemClock);
        let notifier = Arc::new(Notifier::new(source.clone(), clock.clone()));
        let grabber = UrlGrabber::new(
            Arc::clone(&control),
            source.clone(),
            UrlGrabberOptions {
                notifier: Some(Arc::clone(&notifier)),
                ..UrlGrabberOptions::default()
            },
        );
        let dirscan = DirScanner::new(
            Arc::clone(&control),
            source.clone(),
            DirScanOptions::default(),
        );
        let scheduler = Scheduler::new(Arc::clone(&control), source.clone(), clock.clone());
        {
            let changes = core.changes.clone();
            scheduler.on_pause_change(move || {
                let _ = changes.send(fenzbd_api::backend::Change::STATUS);
            });
        }
        let rss = RssService::new(RssDeps {
            store: store.clone(),
            urls: Arc::new(grabber.clone()),
            control: Arc::clone(&control),
            config: source,
            clock,
            notifier: Some(Arc::clone(&notifier)),
            options: RssOptions::default(),
        });
        let mut tasks = vec![
            scheduler.spawn(),
            dirscan.spawn(),
            notifier.spawn(engine.events()),
        ];
        tasks.extend(grabber.spawn());
        tasks.extend(rss.spawn());
        if !cfg.misc.schedlines.is_empty() {
            scheduler.apply_startup_state(start_paused).await;
        }
        let _ = core.services.set(Services {
            scheduler,
            dirscan,
            rss,
            grabber,
            notifier,
            tasks: Mutex::new(tasks),
        });

        let background = vec![
            tokio::spawn(event_loop(Arc::clone(&core))),
            tokio::spawn(crate::dashboard::sample_speed(Arc::clone(&core))),
            tokio::spawn(crate::live::follow_engine(Arc::clone(&core))),
            tokio::spawn(crate::live::midnight(Arc::clone(&core))),
            tokio::spawn(config_watcher(
                Arc::clone(&core),
                Arc::clone(&cfg),
                start_paused,
            )),
        ];

        // ---- repair: re-add orphans ----------------------------------------------------
        for dir in orphans {
            if let Some((data, name)) = orphan_nzb(&dir) {
                tracing::info!("Repair: re-adding orphaned job {}", dir.display());
                if let Err(e) = engine.add_nzb(data, name, AddOptions::default()).await {
                    tracing::warn!("Repair of {} failed: {e}", dir.display());
                }
            }
        }

        // ---- HTTP(S) -------------------------------------------------------------------
        let backend: Arc<dyn fenzbd_api::Backend> = Arc::new(ApiBackend::new(Arc::clone(&core)));
        let stop_http = CancellationToken::new();
        let mut http_addr = None;
        let mut https_addr = None;
        let mut web_tasks = Vec::new();
        let router = fenzbd_api::router_with_stop(Arc::clone(&backend), stop_http.clone());
        if let (Some(tc), true) = (&tls_config, https_only) {
            https_addr = Some(main_addr);
            web_tasks.push(tokio::spawn(tls::serve_tls(
                main_listener,
                router.clone(),
                tc.clone(),
                stop_http.clone(),
            )));
        } else {
            http_addr = Some(main_addr);
            let stop = stop_http.clone();
            let b = Arc::clone(&backend);
            web_tasks.push(tokio::spawn(async move {
                if let Err(e) =
                    fenzbd_api::serve(main_listener, b, async move { stop.cancelled().await }).await
                {
                    tracing::error!("web server failed: {e}");
                }
            }));
        }
        if let (Some(tc), Some(l)) = (tls_config, https_listener) {
            https_addr = l.local_addr().ok();
            web_tasks.push(tokio::spawn(tls::serve_tls(
                l,
                router,
                tc,
                stop_http.clone(),
            )));
        }
        if let Some(a) = http_addr {
            tracing::info!("Web interface at http://{a}");
        }
        if let Some(a) = https_addr {
            tracing::info!("Web interface at https://{a}");
        }

        // ---- pid file ------------------------------------------------------------------
        let pid_file = opts.pidfile.clone().or_else(|| {
            opts.pid_dir
                .as_ref()
                .map(|d| d.join(format!("sabnzbd-{}.pid", main_addr.port())))
        });
        if let Some(p) = &pid_file
            && let Err(e) = std::fs::write(p, format!("{}\n", std::process::id()))
        {
            tracing::error!("Cannot write PID file {}: {e}", p.display());
        }

        // ---- NZBs from the command line ------------------------------------------------
        for path in &opts.nzbs {
            match std::fs::read(path) {
                Ok(data) => {
                    let name = path.file_name().map_or_else(
                        || "upload.nzb".to_owned(),
                        |n| n.to_string_lossy().into_owned(),
                    );
                    if let Err(e) = engine.add_nzb(data, name, AddOptions::default()).await {
                        tracing::warn!("Cannot add {}: {e}", path.display());
                    }
                }
                Err(e) => tracing::warn!("Cannot read {}: {e}", path.display()),
            }
        }

        Ok(AppHandle {
            core,
            http_addr,
            https_addr,
            stop_http,
            web_tasks,
            background,
            pid_file,
            exit_rx,
            options: opts,
        })
    }
}

/// Reacts to engine events: history revision, end-of-job email.
async fn event_loop(core: Arc<Core>) {
    let mut rx = core.engine.events();
    loop {
        match rx.recv().await {
            Ok(Event::JobFinished { nzo_id, .. }) => {
                core.bump_history();
                let store = core.store.clone();
                let report = tokio::task::spawn_blocking(move || end_job_report(&store, &nzo_id))
                    .await
                    .ok()
                    .flatten();
                if let (Some(report), Some(s)) = (report, core.services()) {
                    let notifier = Arc::clone(&s.notifier);
                    tokio::spawn(async move {
                        let _ = notifier.endjob_mail(&report).await;
                    });
                }
            }
            Ok(Event::PostProcessingStarted { .. } | Event::JobAdded { .. }) => core.bump_history(),
            Ok(Event::QueueFinished) => {
                let action = core
                    .complete_action
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .take();
                if let Some(a) = action {
                    tracing::info!("Queue finished; action {a}");
                    if a == "shutdown_program" {
                        core.request_exit(ExitReason::Shutdown);
                    }
                }
            }
            Ok(_) => {}
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => core.bump_history(),
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        }
    }
}

/// Pushes configuration changes (made through the API) to the engine, downloader,
/// post-processor and scheduler. It wakes when `ConfigStore` publishes a change. `initial` is
/// the configuration the components were started with (a save before the hook was registered
/// is picked up on the first wake). A change that fails to apply is retried after
/// [`CONFIG_RETRY`].
async fn config_watcher(core: Arc<Core>, initial: Arc<fenzbd_config::Config>, start_paused: bool) {
    let mut last = initial;
    // Check once at start too, for a save made before the hook was registered.
    let mut retry = true;
    loop {
        // `notify_one` keeps a permit, so a save between two checks isn't lost.
        if retry {
            tokio::select! {
                () = core.config_saved.notified() => {}
                () = tokio::time::sleep(CONFIG_RETRY) => {}
            }
        } else {
            core.config_saved.notified().await;
        }
        retry = true;
        let cur = core.config.get();
        if Arc::ptr_eq(&cur, &last) {
            retry = false;
            continue;
        }
        tracing::debug!("configuration changed; applying");
        // `start_paused` only matters at engine start; the live paused state belongs to the
        // engine and `set_config` does not touch it.
        if let Err(e) = core
            .engine
            .set_config(convert::engine_config(&cur, &core.roots, start_paused))
            .await
        {
            tracing::warn!("Cannot apply configuration to the engine: {e}");
            continue;
        }
        let servers = convert::server_specs(&cur);
        if servers != convert::server_specs(&last)
            && let Err(e) = core.engine.set_servers(servers).await
        {
            tracing::warn!("Cannot apply the server list: {e}");
            continue;
        }
        core.post
            .set_config(PostConfig::from_config(&cur, &core.roots));
        if cur.misc.schedlines != last.misc.schedlines
            && let Some(s) = core.services()
        {
            s.scheduler.reload();
        }
        last = cur;
        retry = false;
    }
}

/// How soon a configuration change that failed to apply is tried again.
const CONFIG_RETRY: Duration = Duration::from_secs(1);

impl AppHandle {
    /// Address of the plain HTTP listener (`None` when only HTTPS is served).
    #[must_use]
    pub fn http_addr(&self) -> Option<SocketAddr> {
        self.http_addr
    }

    /// Address of the HTTPS listener, if enabled.
    #[must_use]
    pub fn https_addr(&self) -> Option<SocketAddr> {
        self.https_addr
    }

    /// The API key.
    #[must_use]
    pub fn api_key(&self) -> String {
        self.core.config.get().misc.api_key.expose().to_owned()
    }

    /// The engine.
    #[must_use]
    pub fn engine(&self) -> &EngineHandle {
        &self.core.engine
    }

    /// The configuration store.
    #[must_use]
    pub fn config(&self) -> Arc<ConfigStore> {
        Arc::clone(&self.core.config)
    }

    /// The database.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.core.store
    }

    /// The options the app was started with.
    #[must_use]
    pub fn options(&self) -> &Options {
        &self.options
    }

    /// Asks the app to stop (as `mode=shutdown` would).
    pub fn request_exit(&self, reason: ExitReason) {
        self.core.request_exit(reason);
    }

    /// Waits until a shutdown or restart is requested through the API or the scheduler.
    pub async fn wait(&mut self) -> ExitReason {
        loop {
            if let Some(r) = *self.exit_rx.borrow_and_update() {
                return r;
            }
            if self.exit_rx.changed().await.is_err() {
                return ExitReason::Shutdown;
            }
        }
    }

    /// Whether downloads are currently paused (for restart arguments).
    #[must_use]
    pub fn paused(&self) -> bool {
        self.core.engine.snapshot().borrow().paused
    }

    /// Graceful stop: web server, services, engine (persists the queue), downloader.
    ///
    /// # Errors
    /// When the engine fails to persist its state.
    pub async fn stop(mut self) -> Result<()> {
        tracing::info!("Shutting down");
        // Let in-flight responses (e.g. the `mode=shutdown` reply) finish first.
        self.stop_http.cancel();
        for t in self.web_tasks.drain(..) {
            let abort = t.abort_handle();
            if tokio::time::timeout(Duration::from_secs(5), t)
                .await
                .is_err()
            {
                abort.abort();
            }
        }
        if let Some(s) = self.core.services.get() {
            let tasks =
                std::mem::take(&mut *s.tasks.lock().unwrap_or_else(PoisonError::into_inner));
            for t in tasks {
                t.stop().await;
            }
        }
        let engine_result = self.core.engine.shutdown().await;
        if let Some(dl) = self.core.downloader.take() {
            match Arc::try_unwrap(dl) {
                Ok(dl) => dl.shutdown().await,
                Err(dl) => dl.disconnect_all(),
            }
        }
        for t in self.background.drain(..) {
            t.abort();
        }
        if let Some(p) = &self.pid_file {
            let _ = std::fs::remove_file(p);
        }
        tracing::info!("Shutdown finished");
        if let Err(e) = engine_result {
            bail!("engine shutdown failed: {e}");
        }
        Ok(())
    }
}

/// Writes the `repair-all.sab` marker checked at the next start (`mode=restart_repair`).
pub(crate) fn write_repair_marker(core: &Core) {
    let p = core.paths().admin_dir.join("repair-all.sab");
    let _ = std::fs::write(p, b"1");
}

#[cfg(test)]
mod tests {
    use super::*;
    use fenzbd_core::NzoId;
    use fenzbd_store::{HistoryRecord, StageLog};

    #[test]
    fn script_exit_code_from_stage_log() {
        let mut r = HistoryRecord::new(NzoId::new("x"), "x", JobStatus::Completed, 0);
        assert_eq!(script_exit_code(&r), 0);
        r.stage_log = vec![StageLog {
            name: "Script".into(),
            actions: vec!["Exit(3): boom ".into()],
        }];
        assert_eq!(script_exit_code(&r), 3);
        r.stage_log[0].actions = vec!["Script exit code is 127".into()];
        assert_eq!(script_exit_code(&r), 127);
    }
}
