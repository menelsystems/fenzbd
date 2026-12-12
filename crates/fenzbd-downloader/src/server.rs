//! Per-server state and the connection task loop.

use std::collections::HashSet;
use std::future::pending;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fenzbd_core::ArticleKey;
use fenzbd_core::work::{
    ArticleOutcome, ArticleRequest, ArticleResult, FirstArticleInfo, ServerEvent, ServerSpec,
    TlsVerify, WorkSource,
};
use fenzbd_nntp::{
    ArticleError, ConnectOptions, Connection, Error as NntpError, MessageId, RateLimiter, TlsMode,
    Verify,
};
use fenzbd_yenc::Dots;
use md5::{Digest, Md5};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::DownloaderOptions;
use crate::assembler::Assembler;
use crate::limiter::{ServerLimiter, TokenBucket};
use crate::penalty::{Verdict, classify};
use crate::{ServerLiveStats, ServerState};

/// Articles requested per `next_batch` call, in multiples of the pipelining depth.
const BATCH_FACTOR: usize = 4;
/// Penalty for an optional server with too many bad connections (sabnzbd: 10 minutes).
const BAD_CONS_PENALTY: Duration = Duration::from_secs(600);
/// Pause requested when a required server is down (sabnzbd: 5 minutes).
const REQUIRED_RESUME: Duration = Duration::from_secs(300);
/// Largest reconnect backoff, unless the configured base delay is larger.
const MAX_BACKOFF: Duration = Duration::from_secs(60);
/// The first 16 KiB of a file's first article are hashed for par2 matching.
/// Largest file size an article may claim (1 TiB).
const MAX_FILE_SIZE: u64 = 1 << 40;
const MD5_PREFIX: usize = 16 * 1024;

/// State shared by all servers and connection tasks.
pub(crate) struct Shared<W> {
    pub(crate) work: Arc<W>,
    pub(crate) opts: DownloaderOptions,
    pub(crate) assembler: Arc<Assembler>,
    pub(crate) bucket: Arc<TokenBucket>,
    pub(crate) reporter: mpsc::UnboundedSender<ArticleOutcome>,
    pub(crate) total_bytes: Arc<AtomicU64>,
    /// Bumped by `disconnect_all`.
    pub(crate) epoch: watch::Sender<u64>,
}

#[derive(Debug, Default)]
struct Gate {
    /// Server deactivated until the instant, with the reason.
    inactive: Option<(Instant, String)>,
    /// No *new* connections until the instant (existing ones keep working).
    blocked_until: Option<Instant>,
    /// Next successful login must emit `ServerEvent::Active`.
    announce_active: bool,
}

/// Runtime state of one configured server.
#[derive(Debug)]
pub(crate) struct ServerCtx {
    pub(crate) spec: ServerSpec,
    pub(crate) cancel: CancellationToken,
    bytes: Arc<AtomicU64>,
    limiter: Arc<ServerLimiter>,
    active: AtomicUsize,
    /// Established connections currently working on a batch.
    busy: AtomicUsize,
    bad_cons: AtomicU32,
    gate: Mutex<Gate>,
    kick: watch::Sender<u64>,
    /// Number of connection tasks still alive.
    running: AtomicUsize,
    /// Cancelled once every connection task of this server has exited.
    pub(crate) stopped: CancellationToken,
}

impl ServerCtx {
    fn new(spec: ServerSpec, cancel: CancellationToken, limiter: Arc<ServerLimiter>) -> Self {
        Self {
            spec,
            cancel,
            bytes: Arc::clone(&limiter.server_bytes),
            limiter,
            active: AtomicUsize::new(0),
            busy: AtomicUsize::new(0),
            bad_cons: AtomicU32::new(0),
            gate: Mutex::default(),
            kick: watch::channel(0).0,
            running: AtomicUsize::new(0),
            stopped: CancellationToken::new(),
        }
    }

    fn gate(&self) -> std::sync::MutexGuard<'_, Gate> {
        self.gate.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn enabled(&self) -> bool {
        self.spec.connections > 0 && !self.spec.host.is_empty()
    }

    fn inactive_remaining(&self) -> Option<Duration> {
        let mut g = self.gate();
        match &g.inactive {
            Some((until, _)) => {
                let now = Instant::now();
                if *until > now {
                    Some(*until - now)
                } else {
                    g.inactive = None;
                    None
                }
            }
            None => None,
        }
    }

    fn blocked_remaining(&self) -> Option<Duration> {
        let mut g = self.gate();
        let until = g.blocked_until?;
        let now = Instant::now();
        if until > now {
            Some(until - now)
        } else {
            g.blocked_until = None;
            None
        }
    }

    /// Returns true if the server was not inactive before.
    fn set_inactive(&self, wait: Duration, reason: String) -> bool {
        let mut g = self.gate();
        let fresh = g.inactive.is_none();
        g.inactive = Some((Instant::now() + wait, reason));
        g.announce_active = true;
        drop(g);
        self.kick.send_modify(|v| *v += 1);
        fresh
    }

    /// Returns true if connecting was not blocked before. Does not arm the `Active`
    /// announcement: a connection-limit block emits no down event, so there is no recovery to
    /// announce (callers that do emit one also call [`Self::announce_on_recovery`]).
    fn block_connects(&self, wait: Duration) -> bool {
        let mut g = self.gate();
        let fresh = g.blocked_until.is_none_or(|u| u <= Instant::now());
        let until = Instant::now() + wait;
        if g.blocked_until.is_none_or(|u| u < until) {
            g.blocked_until = Some(until);
        }
        fresh
    }

    /// Make the next successful login emit `ServerEvent::Active`.
    fn announce_on_recovery(&self) {
        self.gate().announce_active = true;
    }

    fn take_announce_active(&self) -> bool {
        std::mem::take(&mut self.gate().announce_active)
    }

    pub(crate) fn stats(&self) -> ServerLiveStats {
        let state = if !self.enabled() {
            ServerState::Disabled
        } else if let Some(d) = self.inactive_remaining() {
            let reason = self
                .gate()
                .inactive
                .as_ref()
                .map(|(_, r)| r.clone())
                .unwrap_or_default();
            ServerState::Inactive {
                until: Instant::now() + d,
                reason,
            }
        } else {
            ServerState::Active
        };
        ServerLiveStats {
            idx: self.spec.idx,
            name: self.spec.name.clone(),
            active_connections: self.active.load(Ordering::Relaxed),
            busy_connections: self.busy.load(Ordering::Relaxed),
            bytes_total: self.bytes.load(Ordering::Relaxed),
            state,
        }
    }
}

/// A running server: its context plus connection tasks.
#[derive(Debug)]
pub(crate) struct ServerRuntime {
    pub(crate) ctx: Arc<ServerCtx>,
    pub(crate) tasks: Vec<JoinHandle<()>>,
}

pub(crate) fn spawn_server<W: WorkSource>(
    sh: &Arc<Shared<W>>,
    spec: ServerSpec,
    root: &CancellationToken,
    predecessors: &[CancellationToken],
) -> ServerRuntime {
    let limiter = Arc::new(ServerLimiter {
        bucket: Arc::clone(&sh.bucket),
        server_bytes: Arc::new(AtomicU64::new(0)),
        total_bytes: Arc::clone(&sh.total_bytes),
    });
    let ctx = Arc::new(ServerCtx::new(spec, root.child_token(), limiter));
    let mut tasks = Vec::new();
    if ctx.enabled() {
        if ctx.spec.bind_ip.is_some() {
            tracing::warn!(
                server = %ctx.spec.name,
                "bind_ip is not supported by the NNTP client yet; ignoring"
            );
        }
        ctx.running
            .store(usize::from(ctx.spec.connections), Ordering::SeqCst);
        for _ in 0..ctx.spec.connections {
            let sh = Arc::clone(sh);
            let ctx = Arc::clone(&ctx);
            let preds = predecessors.to_vec();
            tasks.push(tokio::spawn(async move {
                let _exit = ExitGuard(Arc::clone(&ctx));
                // Replacements start only after the servers they replace are fully
                // stopped, so a stale `Cancelled` can never hit a freshly dispatched article.
                for p in &preds {
                    tokio::select! {
                        () = p.cancelled() => {}
                        () = ctx.cancel.cancelled() => return,
                    }
                }
                run_connection(sh, ctx).await;
            }));
        }
    } else {
        ctx.stopped.cancel();
    }
    ServerRuntime { ctx, tasks }
}

struct ExitGuard(Arc<ServerCtx>);

impl Drop for ExitGuard {
    fn drop(&mut self) {
        if self.0.running.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.stopped.cancel();
        }
    }
}

// ---- interruption ------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// Shutdown, or this server was removed/reconfigured.
    Shutdown,
    /// `disconnect_all`.
    Disconnect,
    /// The server was deactivated.
    Gate,
}

struct Signals {
    cancel: CancellationToken,
    epoch: watch::Receiver<u64>,
    kick: watch::Receiver<u64>,
}

async fn changed(rx: &mut watch::Receiver<u64>) {
    if rx.changed().await.is_err() {
        pending::<()>().await;
    }
}

impl Signals {
    async fn interrupted(&mut self) -> Stop {
        tokio::select! {
            () = self.cancel.cancelled() => Stop::Shutdown,
            () = changed(&mut self.epoch) => Stop::Disconnect,
            () = changed(&mut self.kick) => Stop::Gate,
        }
    }

    /// Sleep for `d`; returns the stop reason if interrupted first.
    async fn sleep(&mut self, d: Duration) -> Option<Stop> {
        tokio::select! {
            () = tokio::time::sleep(d) => None,
            stop = self.interrupted() => Some(stop),
        }
    }
}

// ---- connection --------------------------------------------------------------------

/// Marks a connection busy while a batch is processed.
struct Busy<'a>(&'a AtomicUsize);

impl<'a> Busy<'a> {
    fn new(counter: &'a AtomicUsize) -> Self {
        counter.fetch_add(1, Ordering::Relaxed);
        Self(counter)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

struct Live {
    conn: Connection,
    ctx: Arc<ServerCtx>,
}

impl Drop for Live {
    fn drop(&mut self) {
        self.ctx.active.fetch_sub(1, Ordering::Relaxed);
    }
}

fn connect_options(ctx: &ServerCtx) -> ConnectOptions {
    let limiter: Arc<dyn RateLimiter> = Arc::clone(&ctx.limiter) as Arc<dyn RateLimiter>;
    spec_options(&ctx.spec).with_rate_limiter(limiter)
}

/// Connection options for `spec`, without a rate limiter.
pub(crate) fn spec_options(spec: &ServerSpec) -> ConnectOptions {
    let mut o = ConnectOptions::new(spec.host.clone(), spec.port);
    if !spec.timeout.is_zero() {
        o = o.with_timeout(spec.timeout);
    }
    if spec.tls {
        let verify = match spec.tls_verify {
            TlsVerify::None => Verify::None,
            TlsVerify::Minimal => Verify::Medium,
            TlsVerify::Medium | TlsVerify::Strict => Verify::Strict,
        };
        o = o.with_tls(TlsMode::Tls { verify });
    }
    if let Some(user) = spec.username.as_ref().filter(|u| !u.is_empty()) {
        let pass = spec.password.as_ref().map_or("", |p| p.expose());
        o = o.with_credentials(user.expose(), pass);
    }
    o.ciphers.clone_from(&spec.ssl_ciphers);
    o
}

/// Tracks which requests of a batch still owe an outcome. Anything left when it drops (a
/// panic or an early return bug) is reported `ConnectionFailed`, so the engine never loses
/// an article.
struct Batch<'a, W> {
    sh: &'a Shared<W>,
    ctx: &'a ServerCtx,
    pending: Mutex<HashSet<ArticleKey>>,
}

impl<'a, W> Batch<'a, W> {
    fn new(sh: &'a Shared<W>, ctx: &'a ServerCtx, reqs: &[ArticleRequest]) -> Self {
        Self {
            sh,
            ctx,
            pending: Mutex::new(reqs.iter().map(|r| r.key).collect()),
        }
    }

    fn pending(&self) -> std::sync::MutexGuard<'_, HashSet<ArticleKey>> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, key: ArticleKey, result: ArticleResult, wire: u64) {
        let _ = self.sh.reporter.send(ArticleOutcome {
            key,
            server: self.ctx.spec.idx,
            result,
            wire_bytes: wire,
        });
    }

    fn report(&self, req: &ArticleRequest, result: ArticleResult, wire: u64) {
        self.pending().remove(&req.key);
        self.send(req.key, result, wire);
    }

    fn report_all(&self, reqs: &[ArticleRequest], result: &ArticleResult) {
        for r in reqs {
            self.report(r, result.clone(), 0);
        }
    }

    /// The outcome will be reported by a spawned write task.
    fn handed_off(&self, key: ArticleKey) {
        self.pending().remove(&key);
    }
}

impl<W> Drop for Batch<'_, W> {
    fn drop(&mut self) {
        let left: Vec<ArticleKey> = self.pending().drain().collect();
        for key in left {
            self.send(key, ArticleResult::ConnectionFailed, 0);
        }
    }
}

fn deactivate<W: WorkSource>(sh: &Shared<W>, ctx: &ServerCtx, wait: Duration, reason: String) {
    if ctx.set_inactive(wait, reason.clone()) {
        tracing::warn!(server = %ctx.spec.name, %reason, ?wait, "server deactivated");
        sh.work.server_event(
            ctx.spec.idx,
            ServerEvent::Inactive {
                reason,
                retry_after: wait,
            },
        );
    }
}

/// Count a bad connection; deactivates optional servers that fail too often.
fn bad_connection<W: WorkSource>(sh: &Shared<W>, ctx: &ServerCtx) {
    let n = ctx.bad_cons.fetch_add(1, Ordering::Relaxed) + 1;
    let conns = f64::from(ctx.spec.connections.max(1));
    if ctx.spec.optional && f64::from(n) / conns > 0.3 {
        ctx.bad_cons.store(0, Ordering::Relaxed);
        deactivate(sh, ctx, BAD_CONS_PENALTY, "too many bad connections".into());
    }
}

/// Reaction to a failed connect or login. Returns how long this task should back off.
fn on_connect_error<W: WorkSource>(
    sh: &Shared<W>,
    ctx: &ServerCtx,
    err: &NntpError,
    failures: u32,
) -> Duration {
    let spec = &ctx.spec;
    match classify(err) {
        Verdict::Transient => {
            bad_connection(sh, ctx);
            if failures == 1 {
                tracing::warn!(server = %spec.name, error = %err, "connection failed");
                if matches!(err, NntpError::Tls(_)) {
                    sh.work
                        .server_event(spec.idx, ServerEvent::Warning(err.to_string()));
                }
            }
            let shift = failures.saturating_sub(1).min(8);
            let base = sh.opts.reconnect_delay;
            (base * (1u32 << shift)).min(MAX_BACKOFF.max(base))
        }
        Verdict::TooManyConnections { wait, reason } => {
            if spec.optional {
                deactivate(sh, ctx, wait, reason);
            } else if ctx.block_connects(wait) {
                tracing::info!(server = %spec.name, %reason, ?wait, "connection limit reached");
            }
            Duration::ZERO
        }
        Verdict::Block { wait, reason } => {
            if spec.required {
                if ctx.block_connects(REQUIRED_RESUME) {
                    ctx.announce_on_recovery();
                    tracing::warn!(server = %spec.name, %reason, "required server down");
                    sh.work.server_event(
                        spec.idx,
                        ServerEvent::RequiredServerDown {
                            reason,
                            resume_after: REQUIRED_RESUME,
                        },
                    );
                }
            } else {
                deactivate(sh, ctx, wait, reason);
            }
            Duration::ZERO
        }
    }
}

enum BatchEnd {
    /// Batch finished; the connection is still usable.
    Done,
    /// The connection died. `progressed` tells whether anything succeeded first.
    Broken {
        progressed: bool,
    },
    Stopped(Stop),
}

async fn run_connection<W: WorkSource>(sh: Arc<Shared<W>>, ctx: Arc<ServerCtx>) {
    let idx = ctx.spec.idx;
    let mut sig = Signals {
        cancel: ctx.cancel.clone(),
        epoch: sh.epoch.subscribe(),
        kick: ctx.kick.subscribe(),
    };
    let max = usize::from(ctx.spec.pipelining.max(1)) * BATCH_FACTOR;
    let mut conn: Option<Live> = None;
    let mut failures: u32 = 0;
    // Start of the current idle period (spurious `wait_for_work` wakeups must not reset it).
    let mut idle_since = Instant::now();

    loop {
        if ctx.cancel.is_cancelled() {
            break;
        }
        let wait = ctx.inactive_remaining().or_else(|| {
            if conn.is_none() {
                ctx.blocked_remaining()
            } else {
                None
            }
        });
        if let Some(d) = wait {
            if ctx.inactive_remaining().is_some() {
                conn = None;
            }
            if sig.sleep(d).await == Some(Stop::Shutdown) {
                break;
            }
            continue;
        }

        // Dropping `next_batch` on shutdown is acceptable: the engine is going away too.
        let batch = tokio::select! {
            b = sh.work.next_batch(idx, max) => b,
            () = ctx.cancel.cancelled() => break,
        };
        if batch.is_empty() {
            let has_conn = conn.is_some();
            let idle = sh.opts.idle_disconnect.saturating_sub(idle_since.elapsed());
            tokio::select! {
                () = sh.work.wait_for_work() => {}
                stop = sig.interrupted() => match stop {
                    Stop::Shutdown => break,
                    Stop::Disconnect => conn = None,
                    Stop::Gate => {}
                },
                () = async move {
                    if has_conn { tokio::time::sleep(idle).await } else { pending::<()>().await }
                } => conn = None,
            }
            continue;
        }

        // Signals raised while `next_batch` was running concern the previous state, not
        // this batch (an idle connection, in contrast, must still honour them).
        sig.epoch.borrow_and_update();
        sig.kick.borrow_and_update();
        idle_since = Instant::now();
        let guard = Batch::new(&sh, &ctx, &batch);
        if ctx.inactive_remaining().is_some() {
            guard.report_all(&batch, &ArticleResult::Cancelled);
            conn = None;
            continue;
        }
        if conn.is_none() {
            let opts = connect_options(&ctx);
            let attempt = tokio::select! {
                r = Connection::connect(&opts) => Ok(r),
                stop = sig.interrupted() => Err(stop),
            };
            match attempt {
                Err(stop) => {
                    guard.report_all(&batch, &ArticleResult::Cancelled);
                    if stop == Stop::Shutdown {
                        break;
                    }
                    continue;
                }
                Ok(Err(e)) => {
                    // Nothing was sent: the articles are not at fault.
                    guard.report_all(&batch, &ArticleResult::Cancelled);
                    failures += 1;
                    let backoff = on_connect_error(&sh, &ctx, &e, failures);
                    if !backoff.is_zero() && sig.sleep(backoff).await == Some(Stop::Shutdown) {
                        break;
                    }
                    continue;
                }
                Ok(Ok(c)) => {
                    failures = 0;
                    ctx.active.fetch_add(1, Ordering::Relaxed);
                    conn = Some(Live {
                        conn: c,
                        ctx: Arc::clone(&ctx),
                    });
                    if ctx.take_announce_active() {
                        sh.work.server_event(idx, ServerEvent::Active);
                    }
                }
            }
        }

        let Some(live) = conn.as_mut() else { continue };
        let busy = Busy::new(&ctx.busy);
        let ended = process_batch(&sh, &ctx, &mut sig, live, &guard, batch).await;
        drop(busy);
        match ended {
            BatchEnd::Done => {}
            BatchEnd::Stopped(Stop::Shutdown) => break,
            BatchEnd::Stopped(Stop::Disconnect | Stop::Gate) => conn = None,
            BatchEnd::Broken { progressed } => {
                conn = None;
                failures = if progressed { 1 } else { failures + 1 };
                bad_connection(&sh, &ctx);
                let shift = failures.saturating_sub(1).min(8);
                let base = sh.opts.reconnect_delay;
                let backoff = (base * (1u32 << shift)).min(MAX_BACKOFF.max(base));
                if sig.sleep(backoff).await == Some(Stop::Shutdown) {
                    break;
                }
            }
        }
    }
}

enum Handled {
    Reported,
    Stopped(Stop),
}

async fn process_batch<W: WorkSource>(
    sh: &Arc<Shared<W>>,
    ctx: &Arc<ServerCtx>,
    sig: &mut Signals,
    live: &mut Live,
    b: &Batch<'_, W>,
    batch: Vec<ArticleRequest>,
) -> BatchEnd {
    let (stats, bodies): (Vec<_>, Vec<_>) = batch.into_iter().partition(|r| r.stat_only);
    let mut progressed = false;
    let fail = |reqs: &[ArticleRequest], rest: &[ArticleRequest]| {
        b.report_all(reqs, &ArticleResult::ConnectionFailed);
        b.report_all(rest, &ArticleResult::ConnectionFailed);
    };

    for (i, req) in stats.iter().enumerate() {
        let Ok(id) = MessageId::new(&*req.message_id) else {
            b.report(req, ArticleResult::Undecodable, 0);
            continue;
        };
        let r = tokio::select! {
            r = live.conn.stat(&id) => Ok(r),
            stop = sig.interrupted() => Err(stop),
        };
        match r {
            Err(stop) => {
                b.report_all(&stats[i..], &ArticleResult::Cancelled);
                b.report_all(&bodies, &ArticleResult::Cancelled);
                return BatchEnd::Stopped(stop);
            }
            Ok(Ok(())) => {
                progressed = true;
                ctx.bad_cons.store(0, Ordering::Relaxed);
                b.report(req, ArticleResult::Exists, 0);
            }
            Ok(Err(ArticleError::NotFound)) => {
                progressed = true;
                ctx.bad_cons.store(0, Ordering::Relaxed);
                b.report(req, ArticleResult::NotFound, 0);
            }
            Ok(Err(_)) => {
                fail(&stats[i..], &bodies);
                return BatchEnd::Broken { progressed };
            }
        }
    }

    let mut valid: Vec<(ArticleRequest, MessageId)> = Vec::with_capacity(bodies.len());
    for req in bodies {
        match MessageId::new(&*req.message_id) {
            Ok(id) => valid.push((req, id)),
            Err(_) => b.report(&req, ArticleResult::Undecodable, 0),
        }
    }
    if valid.is_empty() {
        return BatchEnd::Done;
    }
    let reqs: Vec<ArticleRequest> = valid.iter().map(|(r, _)| r.clone()).collect();
    let ids: Vec<MessageId> = valid.into_iter().map(|(_, id)| id).collect();
    let depth = usize::from(ctx.spec.pipelining.max(1));
    let mut pipe = live.conn.body_pipelined(ids, depth);
    let mut i = 0;
    loop {
        let step = tokio::select! {
            r = pipe.next() => Ok(r),
            stop = sig.interrupted() => Err(stop),
        };
        let result = match step {
            Err(stop) => {
                drop(pipe);
                b.report_all(&reqs[i..], &ArticleResult::Cancelled);
                return BatchEnd::Stopped(stop);
            }
            Ok(None) => break,
            Ok(Some((_, result))) => result,
        };
        let Some(req) = reqs.get(i) else { break };
        i += 1;
        match result {
            Ok(body) => match handle_body(sh, ctx, b, sig, req, body.as_bytes()).await {
                Handled::Reported => progressed = true,
                Handled::Stopped(stop) => {
                    drop(pipe);
                    b.report_all(&reqs[i - 1..], &ArticleResult::Cancelled);
                    return BatchEnd::Stopped(stop);
                }
            },
            Err(ArticleError::NotFound) => {
                progressed = true;
                ctx.bad_cons.store(0, Ordering::Relaxed);
                b.report(req, ArticleResult::NotFound, 0);
            }
            Err(e) if e.is_connection_fatal() || matches!(e, ArticleError::AuthRequired { .. }) => {
                drop(pipe);
                b.report_all(&reqs[i - 1..], &ArticleResult::ConnectionFailed);
                return BatchEnd::Broken { progressed };
            }
            Err(_) => b.report(req, ArticleResult::ConnectionFailed, 0),
        }
    }
    drop(pipe);
    if i < reqs.len() {
        b.report_all(&reqs[i..], &ArticleResult::ConnectionFailed);
        return BatchEnd::Broken { progressed };
    }
    BatchEnd::Done
}

/// Decode one body, queue its write and arrange for the outcome to be reported when the
/// write finished.
async fn handle_body<W: WorkSource>(
    sh: &Arc<Shared<W>>,
    ctx: &Arc<ServerCtx>,
    b: &Batch<'_, W>,
    sig: &mut Signals,
    req: &ArticleRequest,
    body: &[u8],
) -> Handled {
    // Wire bytes are attributed per article as the received body size; pipelined reads
    // make exact per-article socket accounting meaningless. Exact totals are per server.
    let wire = body.len() as u64;
    let mut data = Vec::with_capacity(body.len());
    let info = match fenzbd_yenc::decode_into(body, Dots::Stuffed, &mut data) {
        Ok(info) => info,
        Err(e) => {
            tracing::debug!(message_id = %req.message_id, error = %e, "undecodable article");
            b.report(req, ArticleResult::Undecodable, wire);
            return Handled::Reported;
        }
    };
    // The article chooses its own offset; never trust it beyond what the NZB and the
    // yEnc header agree on. No size, an absurd size, or a range past the end of the file
    // is unusable (sabnzbd drops out-of-range parts too).
    let offset = info.offset();
    let bound = match (info.header.size, req.target.expected_size) {
        (Some(s), Some(e)) => Some(s.min(e)),
        (Some(s), None) => Some(s),
        (None, _) => None,
    };
    let in_range = bound.is_some_and(|bound| {
        bound <= MAX_FILE_SIZE
            && offset
                .checked_add(data.len() as u64)
                .is_some_and(|end| end <= bound)
    });
    if !in_range {
        tracing::debug!(message_id = %req.message_id, offset, "article range outside file");
        b.report(req, ArticleResult::Undecodable, wire);
        return Handled::Reported;
    }
    ctx.bad_cons.store(0, Ordering::Relaxed);

    let first = req.first_of_file.then(|| {
        let mut h = Md5::new();
        h.update(&data[..data.len().min(MD5_PREFIX)]);
        Box::new(FirstArticleInfo {
            encoded_name: Some(info.header.name.clone()).filter(|n| !n.is_empty()),
            file_size: info.header.size,
            md5_16k: Some(h.finalize().into()),
        })
    });
    let crc_ok = match info.verification() {
        fenzbd_yenc::Verification::Match => true,
        fenzbd_yenc::Verification::Mismatch { .. } => false,
        // No CRC to compare: fine unless the article was visibly damaged.
        fenzbd_yenc::Verification::Missing => !info.is_damaged(),
    };
    let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
    let crc32 = info.crc32;

    let permit = tokio::select! {
        p = sh.assembler.acquire(data.len()) => match p {
            Ok(p) => p,
            Err(_) => return Handled::Stopped(Stop::Shutdown),
        },
        stop = sig.interrupted() => return Handled::Stopped(stop),
    };

    let asm = Arc::clone(&sh.assembler);
    let reporter = sh.reporter.clone();
    let target = Arc::clone(&req.target);
    let key = req.key;
    let server = ctx.spec.idx;
    b.handed_off(key);
    tokio::spawn(async move {
        let res = asm.write(target.part_path.clone(), offset, data).await;
        let result = match res {
            Ok(()) => ArticleResult::Written {
                offset,
                len,
                crc_ok,
                crc32,
                first,
            },
            Err(e) => ArticleResult::WriteFailed {
                reason: e.reason,
                disk_full: e.disk_full,
            },
        };
        let _ = reporter.send(ArticleOutcome {
            key,
            server,
            result,
            wire_bytes: wire,
        });
        // Only now free the budget: `Downloader::shutdown` waits for all permits, so the
        // outcome is guaranteed to be queued before the reporter is closed.
        drop(permit);
    });
    Handled::Reported
}
