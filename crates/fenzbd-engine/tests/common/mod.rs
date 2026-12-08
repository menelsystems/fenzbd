//! Test harness: a fake downloader driven by hand through `EngineWork`, a fake
//! post-processor, and NZB/fixture builders.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::{HashMap, VecDeque};
use std::io::{Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fenzbd_core::post::{PostJob, PostOutcome, PostProgress, PpStatus};
use fenzbd_core::work::{
    ArticleOutcome, ArticleRequest, ArticleResult, FileTarget, FirstArticleInfo, ServerSpec,
    TlsVerify, WorkSource,
};
use fenzbd_core::{Event, JobStatus, ServerIdx};
use fenzbd_engine::{
    BoxFuture, CancellationToken, DownloaderControl, Engine, EngineConfig, EngineDeps,
    EngineHandle, EngineWork, ManualClock, PostProcessor, QueueSnapshot,
};
use fenzbd_store::Store;
use md5::{Digest, Md5};
use tokio::sync::{broadcast, mpsc};

pub(crate) const NOW: i64 = 1_700_000_000;

#[derive(Default)]
pub(crate) struct FakeDownloader {
    pub closed: Mutex<Vec<FileTarget>>,
    pub disconnects: Mutex<u32>,
    pub limit: Mutex<Option<u64>>,
    pub servers: Mutex<Vec<ServerSpec>>,
}

impl DownloaderControl for FakeDownloader {
    fn set_speed_limit(&self, limit: Option<u64>) {
        *self.limit.lock().unwrap() = limit;
    }
    fn reconfigure(&self, servers: Vec<ServerSpec>) {
        *self.servers.lock().unwrap() = servers;
    }
    fn close_file<'a>(&'a self, target: &'a FileTarget) -> BoxFuture<'a, std::io::Result<()>> {
        self.closed.lock().unwrap().push(target.clone());
        Box::pin(async { Ok(()) })
    }
    fn disconnect_all(&self) {
        *self.disconnects.lock().unwrap() += 1;
    }
    fn speed(&self) -> u64 {
        0
    }
}

type Responder = Box<dyn FnOnce(&PostJob) -> PostOutcome + Send>;

pub(crate) struct FakePost {
    pub jobs: mpsc::UnboundedSender<PostJob>,
    pub responses: Mutex<VecDeque<Responder>>,
}

pub(crate) fn completed(job: &PostJob) -> PostOutcome {
    PostOutcome {
        nzo_id: job.nzo_id.clone(),
        status: if job.download_failure.is_some() {
            JobStatus::Failed
        } else {
            JobStatus::Completed
        },
        fail_message: job.download_failure.clone().unwrap_or_default(),
        storage: job.work_dir.clone(),
        stages: Vec::new(),
        post_proc_time: Duration::from_secs(1),
        script_line: None,
        script_log: None,
        final_name: job.name.clone(),
        pp_status: PpStatus::Ok,
        retry: None,
        new_nzbs: Vec::new(),
    }
}

impl PostProcessor for FakePost {
    fn process(
        &self,
        job: PostJob,
        _progress: mpsc::Sender<PostProgress>,
        _cancel: CancellationToken,
    ) -> BoxFuture<'_, PostOutcome> {
        let responder = self.responses.lock().unwrap().pop_front();
        let outcome = match responder {
            Some(r) => r(&job),
            None => completed(&job),
        };
        let _ = self.jobs.send(job);
        Box::pin(async move { outcome })
    }
}

/// One file of a test NZB.
#[derive(Clone)]
pub(crate) struct FileSpec {
    pub subject_name: String,
    pub data: Vec<u8>,
    pub seg: usize,
    /// Name to report in the yEnc header (defaults to the subject name).
    pub yenc_name: Option<String>,
}

impl FileSpec {
    pub(crate) fn new(name: &str, len: usize, seg: usize) -> Self {
        let seed = name
            .bytes()
            .fold(7u8, |a, b| a.wrapping_mul(31).wrapping_add(b));
        let data = (0..len)
            .map(|i| seed.wrapping_add((i % 251) as u8))
            .collect();
        Self {
            subject_name: name.into(),
            data,
            seg,
            yenc_name: None,
        }
    }

    pub(crate) fn with_data(name: &str, data: Vec<u8>, seg: usize) -> Self {
        Self {
            subject_name: name.into(),
            data,
            seg,
            yenc_name: None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct ArticleData {
    pub file: Arc<FileSpec>,
    pub offset: usize,
    pub len: usize,
}

/// Message-id → data registry shared by every NZB built through a harness.
#[derive(Default, Clone)]
pub(crate) struct Registry(pub Arc<Mutex<HashMap<String, ArticleData>>>);

impl Registry {
    pub(crate) fn nzb(&self, tag: &str, files: &[FileSpec]) -> Vec<u8> {
        let mut xml = String::from(
            "<?xml version=\"1.0\"?>\n<nzb xmlns=\"http://www.newzbin.com/DTD/2003/nzb\">\n",
        );
        let mut reg = self.0.lock().unwrap();
        for (fi, f) in files.iter().enumerate() {
            let f = Arc::new(f.clone());
            let n = f.data.len().div_ceil(f.seg).max(1);
            xml.push_str(&format!(
                "<file poster=\"p\" date=\"{}\" subject=\"&quot;{}&quot; yEnc (1/{n})\"><groups><group>alt.binaries.test</group></groups><segments>\n",
                NOW - 3600,
                f.subject_name
            ));
            for s in 0..n {
                let id = format!("{tag}.f{fi}.s{s}@test");
                let offset = s * f.seg;
                let len = f.seg.min(f.data.len() - offset);
                xml.push_str(&format!(
                    "<segment bytes=\"{}\" number=\"{}\">{id}</segment>\n",
                    len + 100,
                    s + 1
                ));
                reg.insert(
                    id,
                    ArticleData {
                        file: Arc::clone(&f),
                        offset,
                        len,
                    },
                );
            }
            xml.push_str("</segments></file>\n");
        }
        xml.push_str("</nzb>\n");
        xml.into_bytes()
    }
}

/// What the fake server does with a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reply {
    Ok,
    NotFound,
    ConnFail,
    BadCrc,
    Cancel,
    /// STAT success (pre-check).
    Exists,
    /// Reports a successful write without writing anything (simulates a lost part file).
    Phantom,
}

pub(crate) fn spec(idx: u16, priority: u8) -> ServerSpec {
    ServerSpec {
        idx: ServerIdx(idx),
        name: format!("server{idx}"),
        display_name: format!("Server {idx}"),
        host: "localhost".into(),
        port: 119,
        tls: false,
        tls_verify: TlsVerify::Strict,
        username: None,
        password: None,
        connections: 4,
        priority,
        timeout: Duration::from_secs(30),
        pipelining: 2,
        retention: None,
        ssl_ciphers: None,
        required: false,
        optional: false,
        bind_ip: None,
    }
}

pub(crate) struct Harness {
    pub engine: EngineHandle,
    pub work: Arc<EngineWork>,
    pub dl: Arc<FakeDownloader>,
    pub post_jobs: mpsc::UnboundedReceiver<PostJob>,
    pub post: Arc<FakePost>,
    pub dir: Arc<tempfile::TempDir>,
    pub store: Store,
    pub clock: ManualClock,
    pub events: broadcast::Receiver<Event>,
    pub registry: Registry,
    pub config: EngineConfig,
}

pub(crate) fn base_config(dir: &std::path::Path) -> EngineConfig {
    EngineConfig {
        incomplete_dir: dir.join("incomplete"),
        complete_dir: dir.join("complete"),
        admin_dir: dir.join("admin"),
        ..EngineConfig::default()
    }
}

impl Harness {
    pub(crate) async fn start(
        configure: impl FnOnce(&mut EngineConfig),
        servers: Vec<ServerSpec>,
    ) -> Self {
        let dir = Arc::new(tempfile::tempdir().unwrap());
        let mut config = base_config(dir.path());
        configure(&mut config);
        Self::start_in(dir, config, servers, Registry::default()).await
    }

    pub(crate) async fn start_in(
        dir: Arc<tempfile::TempDir>,
        config: EngineConfig,
        servers: Vec<ServerSpec>,
        registry: Registry,
    ) -> Self {
        let store = Store::open(dir.path().join("fenzbd.db")).unwrap();
        let dl = Arc::new(FakeDownloader::default());
        let (tx, post_jobs) = mpsc::unbounded_channel();
        let post = Arc::new(FakePost {
            jobs: tx,
            responses: Mutex::new(VecDeque::new()),
        });
        let clock = ManualClock::new(NOW);
        let mut deps = EngineDeps::new(store.clone(), config.clone(), dl.clone(), post.clone());
        deps.clock = Arc::new(clock.clone());
        deps.servers = servers;
        let (engine, work) = Engine::start(deps).await.unwrap();
        let events = engine.events();
        Self {
            engine,
            work,
            dl,
            post_jobs,
            post,
            dir,
            store,
            clock,
            events,
            registry,
            config,
        }
    }

    pub(crate) async fn add(&self, tag: &str, files: &[FileSpec]) -> fenzbd_core::NzoId {
        let nzb = self.registry.nzb(tag, files);
        let ids = self
            .engine
            .add_nzb(nzb, format!("{tag}.nzb"), Default::default())
            .await
            .unwrap();
        ids[0].clone()
    }

    /// One batch for `server`; every request answered by `reply`. Returns the requests.
    pub(crate) async fn round(
        &self,
        server: u16,
        max: usize,
        reply: impl Fn(&ArticleRequest) -> Reply,
    ) -> Vec<ArticleRequest> {
        let reqs = self.work.next_batch(ServerIdx(server), max).await;
        let outcomes: Vec<ArticleOutcome> = reqs
            .iter()
            .map(|r| self.answer(server, r, reply(r)))
            .collect();
        self.work.report(outcomes);
        reqs
    }

    /// Serves until `server` gets no more work. Returns the number of requests served.
    pub(crate) async fn drain(
        &self,
        server: u16,
        reply: impl Fn(&ArticleRequest) -> Reply,
    ) -> usize {
        let mut n = 0;
        loop {
            let reqs = self.round(server, 50, &reply).await;
            if reqs.is_empty() {
                return n;
            }
            n += reqs.len();
        }
    }

    pub(crate) fn answer(&self, server: u16, r: &ArticleRequest, reply: Reply) -> ArticleOutcome {
        let data = self
            .registry
            .0
            .lock()
            .unwrap()
            .get(r.message_id.as_ref())
            .cloned()
            .expect("known article");
        let result = match reply {
            Reply::NotFound => ArticleResult::NotFound,
            Reply::ConnFail => ArticleResult::ConnectionFailed,
            Reply::Cancel => ArticleResult::Cancelled,
            Reply::Exists => ArticleResult::Exists,
            Reply::Phantom => ArticleResult::Written {
                offset: data.offset as u64,
                len: data.len as u32,
                crc_ok: true,
                crc32: 0,
                first: None,
            },
            Reply::Ok | Reply::BadCrc => {
                let chunk = &data.file.data[data.offset..data.offset + data.len];
                if let Some(parent) = r.target.part_path.parent() {
                    std::fs::create_dir_all(parent).unwrap();
                }
                let mut f = std::fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&r.target.part_path)
                    .unwrap();
                f.seek(SeekFrom::Start(data.offset as u64)).unwrap();
                f.write_all(chunk).unwrap();
                let first = r.first_of_file.then(|| {
                    let head = &data.file.data[..data.file.data.len().min(16 * 1024)];
                    let md5: [u8; 16] = Md5::digest(head).into();
                    Box::new(FirstArticleInfo {
                        encoded_name: Some(
                            data.file
                                .yenc_name
                                .clone()
                                .unwrap_or_else(|| data.file.subject_name.clone()),
                        ),
                        file_size: Some(data.file.data.len() as u64),
                        md5_16k: Some(md5),
                    })
                });
                ArticleResult::Written {
                    offset: data.offset as u64,
                    len: data.len as u32,
                    crc_ok: reply == Reply::Ok,
                    crc32: crc32fast::hash(chunk),
                    first,
                }
            }
        };
        ArticleOutcome {
            key: r.key,
            server: ServerIdx(server),
            result,
            wire_bytes: data.len as u64 + 100,
        }
    }

    pub(crate) async fn next_post_job(&mut self) -> PostJob {
        tokio::time::timeout(Duration::from_secs(10), self.post_jobs.recv())
            .await
            .expect("post job in time")
            .expect("channel open")
    }

    /// Keeps serving `server` (work may appear later, e.g. par2 volumes promoted when a
    /// damaged file finishes) until a job reaches post-processing.
    pub(crate) async fn serve_until_post(
        &mut self,
        server: u16,
        reply: impl Fn(&ArticleRequest) -> Reply,
    ) -> PostJob {
        for _ in 0..100 {
            self.drain(server, &reply).await;
            if let Ok(Some(job)) =
                tokio::time::timeout(Duration::from_millis(100), self.post_jobs.recv()).await
            {
                return job;
            }
        }
        panic!("no post job");
    }

    pub(crate) async fn wait_event(&mut self, pred: impl Fn(&Event) -> bool) -> Event {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                match self.events.recv().await {
                    Ok(e) if pred(&e) => return e,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {}
                    Err(e) => panic!("events closed: {e}"),
                }
            }
        })
        .await
        .expect("event in time")
    }

    pub(crate) async fn snapshot_where(
        &self,
        pred: impl Fn(&QueueSnapshot) -> bool,
    ) -> Arc<QueueSnapshot> {
        let mut rx = self.engine.snapshot();
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let s = rx.borrow_and_update().clone();
                if pred(&s) {
                    return s;
                }
                rx.changed().await.unwrap();
            }
        })
        .await
        .expect("snapshot in time")
    }

    pub(crate) fn work_dir(&self, job: &PostJob) -> PathBuf {
        job.work_dir.clone()
    }
}
