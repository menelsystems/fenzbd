//! Integration tests: the downloader against `fenzbd-nntp`'s mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fenzbd_core::work::{
    ArticleOutcome, ArticleRequest, ArticleResult, FileTarget, ServerEvent, ServerSpec, TlsVerify,
    WorkSource,
};
use fenzbd_core::{ArticleKey, JobKey, Secret, ServerIdx};
use fenzbd_downloader::{Downloader, DownloaderOptions, ServerState};
use fenzbd_nntp::mock::MockServer;
use fenzbd_yenc::{EncodeOptions, encode_part};
use md5::{Digest, Md5};

// ---- test WorkSource -----------------------------------------------------------------

struct Item {
    req: ArticleRequest,
    tried: HashSet<ServerIdx>,
    inflight: bool,
    done: bool,
}

type Eligible = Box<dyn Fn(ServerIdx, &HashSet<ServerIdx>) -> bool + Send + Sync>;

struct TestWork {
    items: Mutex<Vec<Item>>,
    outcomes: Mutex<Vec<ArticleOutcome>>,
    events: Mutex<Vec<(ServerIdx, ServerEvent)>>,
    eligible: Eligible,
}

impl TestWork {
    fn new() -> Arc<Self> {
        Self::with_eligible(Box::new(|_, _| true))
    }

    fn with_eligible(eligible: Eligible) -> Arc<Self> {
        Arc::new(Self {
            items: Mutex::default(),
            outcomes: Mutex::default(),
            events: Mutex::default(),
            eligible,
        })
    }

    fn push(&self, reqs: impl IntoIterator<Item = ArticleRequest>) {
        let mut items = self.items.lock().unwrap();
        for req in reqs {
            items.push(Item {
                req,
                tried: HashSet::new(),
                inflight: false,
                done: false,
            });
        }
    }

    fn outcomes(&self) -> Vec<ArticleOutcome> {
        self.outcomes.lock().unwrap().clone()
    }

    fn events(&self) -> Vec<(ServerIdx, ServerEvent)> {
        self.events.lock().unwrap().clone()
    }

    fn all_done(&self) -> bool {
        self.items.lock().unwrap().iter().all(|i| i.done)
    }
}

impl WorkSource for TestWork {
    async fn next_batch(&self, server: ServerIdx, max: usize) -> Vec<ArticleRequest> {
        let mut items = self.items.lock().unwrap();
        let mut out = Vec::new();
        for it in items.iter_mut() {
            if out.len() >= max {
                break;
            }
            if !it.done
                && !it.inflight
                && !it.tried.contains(&server)
                && (self.eligible)(server, &it.tried)
            {
                it.inflight = true;
                out.push(it.req.clone());
            }
        }
        out
    }

    fn report(&self, outcomes: Vec<ArticleOutcome>) {
        let mut items = self.items.lock().unwrap();
        for o in &outcomes {
            if let Some(it) = items.iter_mut().find(|i| i.req.key == o.key) {
                it.inflight = false;
                match &o.result {
                    ArticleResult::NotFound | ArticleResult::Undecodable => {
                        it.tried.insert(o.server);
                    }
                    ArticleResult::ConnectionFailed | ArticleResult::Cancelled => {}
                    _ => it.done = true,
                }
            }
        }
        drop(items);
        self.outcomes.lock().unwrap().extend(outcomes);
    }

    fn server_event(&self, server: ServerIdx, event: ServerEvent) {
        self.events.lock().unwrap().push((server, event));
    }

    async fn wait_for_work(&self) {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// ---- fixtures ------------------------------------------------------------------------

fn pseudo(n: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    (0..n)
        .map(|_| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 33) as u8
        })
        .collect()
}

/// A multipart file split into `parts` articles of `part_len` bytes.
struct Fixture {
    data: Vec<u8>,
    target: Arc<FileTarget>,
    ids: Vec<String>,
    bodies: Vec<Vec<u8>>,
    reqs: Vec<ArticleRequest>,
}

fn fixture(dir: &Path, file: u32, parts: usize, part_len: usize) -> Fixture {
    let data = pseudo(parts * part_len, u64::from(file) + 7);
    let target = Arc::new(FileTarget {
        job: JobKey(1),
        file,
        part_path: dir.join("__ADMIN__").join(format!("{file}.part")),
        expected_size: Some(data.len() as u64),
    });
    let (mut ids, mut bodies, mut reqs) = (vec![], vec![], vec![]);
    for p in 0..parts {
        let chunk = &data[p * part_len..(p + 1) * part_len];
        let opts = EncodeOptions::new(format!("file{file}.bin")).part(
            u32::try_from(p + 1).unwrap(),
            u32::try_from(parts).unwrap(),
            (p * part_len) as u64,
            data.len() as u64,
        );
        let id = format!("f{file}p{p}@test");
        ids.push(id.clone());
        bodies.push(encode_part(chunk, &opts));
        reqs.push(request(
            &id,
            &target,
            file,
            u32::try_from(p).unwrap(),
            p == 0,
        ));
    }
    Fixture {
        data,
        target,
        ids,
        bodies,
        reqs,
    }
}

fn request(
    id: &str,
    target: &Arc<FileTarget>,
    file: u32,
    index: u32,
    first: bool,
) -> ArticleRequest {
    ArticleRequest {
        key: ArticleKey {
            job: JobKey(1),
            file,
            index,
        },
        message_id: id.into(),
        nzb_bytes: 0,
        target: Arc::clone(target),
        first_of_file: first,
        stat_only: false,
    }
}

async fn mock_with(fx: &Fixture) -> MockServer {
    let mut b = MockServer::builder();
    for (id, body) in fx.ids.iter().zip(&fx.bodies) {
        b = b.article(id, body.clone());
    }
    b.build().await
}

fn spec(idx: u16, server: &MockServer) -> ServerSpec {
    spec_port(idx, server.addr().port())
}

fn spec_port(idx: u16, port: u16) -> ServerSpec {
    ServerSpec {
        idx: ServerIdx(idx),
        name: format!("srv{idx}"),
        display_name: format!("Server {idx}"),
        host: "127.0.0.1".into(),
        port,
        tls: false,
        tls_verify: TlsVerify::None,
        username: None,
        password: None,
        connections: 2,
        priority: u8::try_from(idx).unwrap(),
        timeout: Duration::from_secs(5),
        pipelining: 2,
        retention: None,
        ssl_ciphers: None,
        required: false,
        optional: false,
        bind_ip: None,
    }
}

fn fast_opts() -> DownloaderOptions {
    DownloaderOptions {
        reconnect_delay: Duration::from_millis(10),
        report_interval: Duration::from_millis(10),
        ..DownloaderOptions::default()
    }
}

async fn wait_for(what: &str, mut cond: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn written(o: &ArticleOutcome) -> bool {
    matches!(o.result, ArticleResult::Written { .. })
}

fn read(p: &PathBuf) -> Vec<u8> {
    std::fs::read(p).unwrap()
}

// ---- tests ---------------------------------------------------------------------------

#[tokio::test]
async fn downloads_multi_article_file_and_closes_it() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 8, 20_000);
    let server = mock_with(&fx).await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let dl = Downloader::start(Arc::clone(&work), vec![spec(0, &server)], fast_opts());

    wait_for("all articles", || work.all_done()).await;
    let outcomes = work.outcomes();
    assert_eq!(outcomes.len(), 8);
    assert!(outcomes.iter().all(|o| written(o) && o.wire_bytes > 0));
    for o in &outcomes {
        let ArticleResult::Written {
            offset,
            len,
            crc_ok,
            ..
        } = &o.result
        else {
            unreachable!()
        };
        assert_eq!(*len, 20_000);
        assert_eq!(*offset, u64::from(o.key.index) * 20_000);
        assert!(crc_ok);
    }

    dl.close_file(&fx.target).await.unwrap();
    assert_eq!(read(&fx.target.part_path), fx.data);
    // Closing a file that does not exist is fine.
    let ghost = FileTarget {
        part_path: dir.path().join("nope.part"),
        ..(*fx.target).clone()
    };
    dl.close_file(&ghost).await.unwrap();

    let stats = dl.server_stats();
    assert_eq!(stats.len(), 1);
    assert!(stats[0].bytes_total >= fx.data.len() as u64);
    assert_eq!(stats[0].state, ServerState::Active);
    dl.shutdown().await;
}

#[tokio::test]
async fn first_article_info() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 3, 3, 20_000);
    let small = fixture(dir.path(), 4, 2, 5_000);
    let mut b = MockServer::builder();
    for f in [&fx, &small] {
        for (id, body) in f.ids.iter().zip(&f.bodies) {
            b = b.article(id, body.clone());
        }
    }
    let server = b.build().await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    work.push(small.reqs.clone());
    let dl = Downloader::start(Arc::clone(&work), vec![spec(0, &server)], fast_opts());
    wait_for("all articles", || work.all_done()).await;

    let first_of = |file: u32| -> Box<fenzbd_core::work::FirstArticleInfo> {
        let outcomes = work.outcomes();
        let o = outcomes
            .iter()
            .find(|o| o.key.file == file && o.key.index == 0)
            .unwrap();
        let ArticleResult::Written { first, .. } = &o.result else {
            panic!("not written")
        };
        first.clone().expect("first info")
    };
    let md5 = |d: &[u8]| -> [u8; 16] { Md5::digest(d).into() };

    let f = first_of(3);
    assert_eq!(f.encoded_name.as_deref(), Some("file3.bin"));
    assert_eq!(f.file_size, Some(60_000));
    assert_eq!(f.md5_16k, Some(md5(&fx.data[..16_384])));

    // First article shorter than 16 KiB: hash what is there.
    let s = first_of(4);
    assert_eq!(s.file_size, Some(10_000));
    assert_eq!(s.md5_16k, Some(md5(&small.data[..5_000])));

    // Non-first articles carry no info.
    for o in work.outcomes().iter().filter(|o| o.key.index > 0) {
        let ArticleResult::Written { first, .. } = &o.result else {
            panic!()
        };
        assert!(first.is_none());
    }
    dl.shutdown().await;
}

#[tokio::test]
async fn not_found_is_reported_per_server_then_next_server_serves() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 4, 10_000);
    // Server A lacks article 2.
    let mut a = MockServer::builder();
    for (i, (id, body)) in fx.ids.iter().zip(&fx.bodies).enumerate() {
        a = if i == 2 {
            a.missing(id)
        } else {
            a.article(id, body.clone())
        };
    }
    let a = a.build().await;
    let b = mock_with(&fx).await;
    // B (idx 1) only gets articles that A (idx 0) already failed.
    let work = TestWork::with_eligible(Box::new(|s, tried| {
        s == ServerIdx(0) || tried.contains(&ServerIdx(0))
    }));
    work.push(fx.reqs.clone());
    let dl = Downloader::start(
        Arc::clone(&work),
        vec![spec(0, &a), spec(1, &b)],
        fast_opts(),
    );
    wait_for("all articles", || work.all_done()).await;

    let outcomes = work.outcomes();
    let missing: Vec<_> = outcomes
        .iter()
        .filter(|o| o.result == ArticleResult::NotFound)
        .collect();
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].key.index, 2);
    assert_eq!(missing[0].server, ServerIdx(0));
    let served: Vec<_> = outcomes
        .iter()
        .filter(|o| o.server == ServerIdx(1))
        .collect();
    assert_eq!(served.len(), 1);
    assert!(written(served[0]));
    dl.close_file(&fx.target).await.unwrap();
    assert_eq!(read(&fx.target.part_path), fx.data);
    dl.shutdown().await;
}

#[tokio::test]
async fn connection_dropped_mid_body_reconnects_and_succeeds() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 6, 3_000);
    let mut b = MockServer::builder().fail_after(5_000);
    for (id, body) in fx.ids.iter().zip(&fx.bodies) {
        b = b.article(id, body.clone());
    }
    let server = b.build().await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let mut sp = spec(0, &server);
    sp.connections = 1;
    let dl = Downloader::start(Arc::clone(&work), vec![sp], fast_opts());
    wait_for("all articles", || work.all_done()).await;

    let outcomes = work.outcomes();
    assert!(
        outcomes
            .iter()
            .any(|o| o.result == ArticleResult::ConnectionFailed),
        "expected at least one ConnectionFailed"
    );
    assert!(server.stats().total_connections > 1);
    dl.close_file(&fx.target).await.unwrap();
    assert_eq!(read(&fx.target.part_path), fx.data);
    dl.shutdown().await;
}

#[tokio::test]
async fn bad_credentials_deactivate_server_for_ten_minutes() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 2, 1_000);
    let server = MockServer::builder()
        .auth("user", "right")
        .article(&fx.ids[0], fx.bodies[0].clone())
        .article(&fx.ids[1], fx.bodies[1].clone())
        .build()
        .await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let mut sp = spec(0, &server);
    sp.username = Some(Secret::new("user"));
    sp.password = Some(Secret::new("wrong"));
    let dl = Downloader::start(Arc::clone(&work), vec![sp], fast_opts());

    wait_for("inactive event", || !work.events().is_empty()).await;
    let events = work.events();
    assert_eq!(events.len(), 1, "{events:?}");
    let (idx, ev) = &events[0];
    assert_eq!(*idx, ServerIdx(0));
    let ServerEvent::Inactive {
        reason,
        retry_after,
    } = ev
    else {
        panic!("{ev:?}")
    };
    assert_eq!(*retry_after, Duration::from_secs(600));
    assert!(!reason.contains("wrong"));

    let stats = dl.server_stats();
    assert!(matches!(stats[0].state, ServerState::Inactive { .. }));
    assert_eq!(stats[0].active_connections, 0);
    // Nothing was written and nothing is marked missing.
    assert!(
        work.outcomes()
            .iter()
            .all(|o| o.result == ArticleResult::Cancelled)
    );
    dl.shutdown().await;
}

#[tokio::test]
async fn required_server_login_failure_asks_engine_to_pause() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 1, 1_000);
    let server = MockServer::builder()
        .auth("user", "right")
        .article(&fx.ids[0], fx.bodies[0].clone())
        .build()
        .await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let mut sp = spec(0, &server);
    sp.username = Some(Secret::new("user"));
    sp.password = Some(Secret::new("wrong"));
    sp.required = true;
    let dl = Downloader::start(Arc::clone(&work), vec![sp], fast_opts());
    wait_for("event", || !work.events().is_empty()).await;
    assert!(matches!(
        work.events()[0].1,
        ServerEvent::RequiredServerDown { resume_after, .. } if resume_after == Duration::from_secs(300)
    ));
    // Required servers stay "active" for dispatch purposes.
    assert_eq!(dl.server_stats()[0].state, ServerState::Active);
    dl.shutdown().await;
}

#[tokio::test]
async fn too_many_connections_keeps_server_active() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 24, 2_000);
    let mut b = MockServer::builder().max_connections(1);
    for (id, body) in fx.ids.iter().zip(&fx.bodies) {
        b = b.article(id, body.clone());
    }
    let server = b.build().await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let mut sp = spec(0, &server);
    sp.connections = 3;
    sp.pipelining = 1; // small batches so every connection task gets work
    let dl = Downloader::start(Arc::clone(&work), vec![sp], fast_opts());
    wait_for("all articles", || work.all_done()).await;

    assert!(server.stats().rejected_connections >= 1);
    assert!(
        work.events().is_empty(),
        "no server event expected: {:?}",
        work.events()
    );
    assert_eq!(dl.server_stats()[0].state, ServerState::Active);
    dl.close_file(&fx.target).await.unwrap();
    assert_eq!(read(&fx.target.part_path), fx.data);
    dl.shutdown().await;
}

#[tokio::test]
async fn too_many_connections_deactivates_optional_server() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 1, 1_000);
    let server = MockServer::builder().max_connections(0).build().await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let mut sp = spec(0, &server);
    sp.optional = true;
    let dl = Downloader::start(Arc::clone(&work), vec![sp], fast_opts());
    wait_for("event", || !work.events().is_empty()).await;
    assert!(matches!(
        &work.events()[0].1,
        ServerEvent::Inactive { retry_after, .. } if *retry_after == Duration::from_secs(600)
    ));
    dl.shutdown().await;
}

#[tokio::test]
async fn speed_limit_is_honoured() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 12, 50_000);
    let server = mock_with(&fx).await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let dl = Downloader::start(Arc::clone(&work), vec![spec(0, &server)], fast_opts());
    dl.set_speed_limit(Some(400_000));
    let start = Instant::now();
    wait_for("all articles", || work.all_done()).await;
    let took = start.elapsed();
    // ~620 KB at 400 KB/s is ~1.5 s; stay tolerant in both directions.
    assert!(took >= Duration::from_millis(1_000), "too fast: {took:?}");
    assert!(took < Duration::from_secs(8), "too slow: {took:?}");
    assert!(dl.speed() <= 600_000, "speed {}", dl.speed());
    dl.close_file(&fx.target).await.unwrap();
    assert_eq!(read(&fx.target.part_path), fx.data);
    dl.shutdown().await;
}

#[tokio::test]
async fn undecodable_and_crc_mismatch_and_stat() {
    let dir = tempfile::tempdir().unwrap();
    let target = Arc::new(FileTarget {
        job: JobKey(1),
        file: 0,
        part_path: dir.path().join("x.part"),
        expected_size: None,
    });
    // Letters only: no yEnc escapes, so flipping a data byte is safe.
    let raw: Vec<u8> = (0..2_000).map(|i| b'A' + (i % 26) as u8).collect();
    let mut bad = encode_part(&raw, &EncodeOptions::new("c.bin"));
    let pos = bad.iter().position(|b| *b == b'\n').unwrap() + 11;
    bad[pos] = if bad[pos] == b'A' { b'B' } else { b'A' };
    let good = encode_part(&raw, &EncodeOptions::new("g.bin"));
    let server = MockServer::builder()
        .article("garbage@t", &b"this is not yenc\r\nat all\r\n"[..])
        .article("badcrc@t", bad)
        .article("good@t", good)
        .missing("gone@t")
        .build()
        .await;
    let work = TestWork::new();
    let mut stat_gone = request("gone@t", &target, 0, 3, false);
    stat_gone.stat_only = true;
    let mut stat_good = request("good@t", &target, 0, 4, false);
    stat_good.stat_only = true;
    work.push([
        request("garbage@t", &target, 0, 0, false),
        request("badcrc@t", &target, 0, 1, false),
        request("good@t", &target, 0, 2, false),
        stat_gone,
        stat_good,
    ]);
    let dl = Downloader::start(Arc::clone(&work), vec![spec(0, &server)], fast_opts());
    // Undecodable/NotFound are retried only on other servers, so wait for 5 outcomes.
    wait_for("outcomes", || work.outcomes().len() >= 5).await;
    let by_index: HashMap<u32, ArticleResult> = work
        .outcomes()
        .into_iter()
        .map(|o| (o.key.index, o.result))
        .collect();
    assert_eq!(by_index[&0], ArticleResult::Undecodable);
    assert!(matches!(
        by_index[&1],
        ArticleResult::Written {
            crc_ok: false,
            len: 2_000,
            ..
        }
    ));
    assert!(matches!(
        by_index[&2],
        ArticleResult::Written { crc_ok: true, .. }
    ));
    assert_eq!(by_index[&3], ArticleResult::NotFound);
    assert_eq!(by_index[&4], ArticleResult::Exists);
    dl.shutdown().await;
}

#[tokio::test]
async fn write_failure_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, b"i am a file").unwrap();
    let mut fx = fixture(dir.path(), 0, 1, 1_000);
    let target = Arc::new(FileTarget {
        part_path: blocker.join("sub").join("0.part"),
        ..(*fx.target).clone()
    });
    fx.reqs[0].target = target;
    let server = mock_with(&fx).await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let dl = Downloader::start(Arc::clone(&work), vec![spec(0, &server)], fast_opts());
    wait_for("outcome", || !work.outcomes().is_empty()).await;
    assert!(matches!(
        work.outcomes()[0].result,
        ArticleResult::WriteFailed {
            disk_full: false,
            ..
        }
    ));
    dl.shutdown().await;
}

#[tokio::test]
async fn shutdown_cancels_in_flight_articles() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 8, 2_000);
    let mut b = MockServer::builder().latency(Duration::from_millis(600));
    for (id, body) in fx.ids.iter().zip(&fx.bodies) {
        b = b.article(id, body.clone());
    }
    let server = b.build().await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let mut sp = spec(0, &server);
    sp.connections = 1;
    let dl = Downloader::start(Arc::clone(&work), vec![sp], fast_opts());
    wait_for("connection", || {
        dl.server_stats()[0].active_connections == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let t = Instant::now();
    dl.shutdown().await;
    assert!(t.elapsed() < Duration::from_secs(3));

    let outcomes = work.outcomes();
    assert!(!outcomes.is_empty());
    assert!(
        outcomes
            .iter()
            .all(|o| o.result == ArticleResult::Cancelled)
    );
    // The whole batch (4 x pipelining depth) was reported, not just the answered part.
    assert_eq!(outcomes.len(), 8);
}

#[tokio::test]
async fn reconfigure_keeps_unchanged_servers() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 4, 5_000);
    let server = mock_with(&fx).await;
    let work = TestWork::new();
    work.push(fx.reqs[..2].iter().cloned());
    let mut sp = spec(0, &server);
    sp.connections = 1;
    let dl = Downloader::start(Arc::clone(&work), vec![], fast_opts());
    assert!(dl.server_stats().is_empty());

    dl.reconfigure(vec![sp.clone()]);
    wait_for("first half", || work.outcomes().len() == 2).await;
    assert_eq!(server.stats().total_connections, 1);

    // Identical spec: connection survives.
    dl.reconfigure(vec![sp.clone()]);
    work.push(fx.reqs[2..].iter().cloned());
    wait_for("second half", || work.all_done()).await;
    assert_eq!(server.stats().total_connections, 1);
    dl.close_file(&fx.target).await.unwrap();
    assert_eq!(read(&fx.target.part_path), fx.data);

    // Changed spec: restarted (new connection) ; disabled server is listed as Disabled.
    let mut changed = sp.clone();
    changed.pipelining = 4;
    let mut disabled = spec(1, &server);
    disabled.connections = 0;
    dl.reconfigure(vec![changed, disabled]);
    let stats = dl.server_stats();
    assert_eq!(stats.len(), 2);
    assert_eq!(stats[1].state, ServerState::Disabled);
    dl.reconfigure(vec![]);
    assert!(dl.server_stats().is_empty());
    dl.shutdown().await;
}

#[tokio::test]
async fn disconnect_all_and_idle_disconnect() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 2, 2_000);
    let server = mock_with(&fx).await;
    let work = TestWork::new();
    work.push(fx.reqs[..1].iter().cloned());
    let mut sp = spec(0, &server);
    sp.connections = 1;
    let dl = Downloader::start(Arc::clone(&work), vec![sp], fast_opts());
    wait_for("first", || work.all_done()).await;
    assert_eq!(dl.server_stats()[0].active_connections, 1);

    dl.disconnect_all();
    wait_for("disconnect", || {
        dl.server_stats()[0].active_connections == 0
    })
    .await;

    work.push(fx.reqs[1..].iter().cloned());
    wait_for("second", || work.all_done()).await;
    assert_eq!(server.stats().total_connections, 2);
    dl.shutdown().await;

    // Idle timeout closes connections by itself.
    let work = TestWork::new();
    work.push(fx.reqs[..1].iter().cloned());
    let opts = DownloaderOptions {
        idle_disconnect: Duration::from_millis(150),
        ..fast_opts()
    };
    let mut sp = spec(0, &server);
    sp.connections = 1;
    let dl = Downloader::start(Arc::clone(&work), vec![sp], opts);
    wait_for("first", || work.all_done()).await;
    wait_for("idle disconnect", || {
        dl.server_stats()[0].active_connections == 0
    })
    .await;
    dl.shutdown().await;
}

#[tokio::test]
async fn tls_server() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 3, 4_000);
    let mut b = MockServer::builder().tls();
    for (id, body) in fx.ids.iter().zip(&fx.bodies) {
        b = b.article(id, body.clone());
    }
    let server = b.build().await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let mut sp = spec(0, &server);
    sp.tls = true;
    sp.tls_verify = TlsVerify::None;
    let dl = Downloader::start(Arc::clone(&work), vec![sp], fast_opts());
    wait_for("all articles", || work.all_done()).await;
    dl.close_file(&fx.target).await.unwrap();
    assert_eq!(read(&fx.target.part_path), fx.data);
    dl.shutdown().await;
}

#[tokio::test]
async fn hostile_part_ranges_are_rejected_and_nothing_is_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h.part");
    let target = |expected| {
        Arc::new(FileTarget {
            job: JobKey(1),
            file: 0,
            part_path: path.clone(),
            expected_size: expected,
        })
    };
    let data = vec![b'x'; 1_000];
    let art = |begin: u64, size: u64| {
        encode_part(&data, &EncodeOptions::new("h.bin").part(1, 2, begin, size))
    };
    let server = MockServer::builder()
        // range ends past the claimed size
        .article("past@t", art(10_000, 10_500))
        // absurd size and offset (above the 1 TiB cap)
        .article("huge@t", art(1 << 62, (1 << 62) + 1_000))
        // consistent with its own header but beyond what the NZB says
        .article("nzb@t", art(4_500, 100_000))
        // fine
        .article("ok@t", art(0, 1_000))
        .build()
        .await;
    let work = TestWork::new();
    work.push([
        request("past@t", &target(None), 0, 0, false),
        request("huge@t", &target(None), 0, 1, false),
        request("nzb@t", &target(Some(5_000)), 0, 2, false),
    ]);
    let dl = Downloader::start(Arc::clone(&work), vec![spec(0, &server)], fast_opts());
    wait_for("outcomes", || work.outcomes().len() >= 3).await;
    for o in work.outcomes() {
        assert_eq!(o.result, ArticleResult::Undecodable, "{:?}", o.key);
    }
    assert!(!path.exists(), "hostile articles must not touch the file");

    // And a sane one still works, also with an `expected_size`.
    work.push([request("ok@t", &target(Some(1_000)), 0, 3, false)]);
    wait_for("ok", || work.outcomes().len() >= 4).await;
    assert!(matches!(
        work.outcomes()[3].result,
        ArticleResult::Written {
            offset: 0,
            len: 1_000,
            ..
        }
    ));
    dl.shutdown().await;
}

#[tokio::test]
async fn reconfigure_waits_for_old_server_before_replacement_starts() {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 8, 2_000);
    let mut b = MockServer::builder().latency(Duration::from_millis(300));
    for (id, body) in fx.ids.iter().zip(&fx.bodies) {
        b = b.article(id, body.clone());
    }
    let server = b.build().await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let mut sp = spec(0, &server);
    sp.connections = 1;
    let dl = Downloader::start(Arc::clone(&work), vec![sp.clone()], fast_opts());
    wait_for("connection", || {
        dl.server_stats()[0].active_connections == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(50)).await;
    sp.pipelining = 3;
    dl.reconfigure(vec![sp]);
    wait_for("all articles", || work.all_done()).await;

    // Every outcome of the old server (Cancelled) precedes any outcome of the new one.
    let outcomes = work.outcomes();
    let first_written = outcomes.iter().position(written).unwrap();
    assert!(
        outcomes[..first_written]
            .iter()
            .all(|o| o.result == ArticleResult::Cancelled)
    );
    assert!(
        outcomes[first_written..]
            .iter()
            .all(|o| o.result != ArticleResult::Cancelled)
    );
    dl.close_file(&fx.target).await.unwrap();
    assert_eq!(read(&fx.target.part_path), fx.data);
    dl.shutdown().await;
}

// ---- login failures through a scripted raw server -------------------------------------

/// Accepts connections, sends `greeting`, and (for a 200 greeting) answers `AUTHINFO` with
/// 381 then `pass_reply`.
async fn raw_server(greeting: &'static str, pass_reply: &'static str) -> u16 {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let (rd, mut wr) = sock.into_split();
                let _ = wr.write_all(format!("{greeting}\r\n").as_bytes()).await;
                if !greeting.starts_with("200") {
                    return;
                }
                let mut lines = BufReader::new(rd).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let reply = if line.starts_with("AUTHINFO USER") {
                        "381 password please"
                    } else if line.starts_with("AUTHINFO PASS") {
                        pass_reply
                    } else {
                        "500 what"
                    };
                    let _ = wr.write_all(format!("{reply}\r\n").as_bytes()).await;
                }
            });
        }
    });
    port
}

async fn login_events(
    greeting: &'static str,
    pass_reply: &'static str,
    optional: bool,
) -> (Vec<(ServerIdx, ServerEvent)>, ServerState) {
    let dir = tempfile::tempdir().unwrap();
    let fx = fixture(dir.path(), 0, 1, 1_000);
    let port = raw_server(greeting, pass_reply).await;
    let work = TestWork::new();
    work.push(fx.reqs.clone());
    let mut sp = spec_port(0, port);
    sp.username = Some(Secret::new("u"));
    sp.password = Some(Secret::new("p"));
    sp.optional = optional;
    sp.connections = 1;
    let dl = Downloader::start(Arc::clone(&work), vec![sp], fast_opts());
    // Wait until the first attempt has been answered (batch cancelled).
    wait_for("first attempt", || !work.outcomes().is_empty()).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let state = dl.server_stats()[0].state.clone();
    let events = work.events();
    dl.shutdown().await;
    (events, state)
}

fn inactive_for(events: &[(ServerIdx, ServerEvent)]) -> Option<Duration> {
    match events.first() {
        Some((_, ServerEvent::Inactive { retry_after, .. })) => Some(*retry_after),
        _ => None,
    }
}

#[tokio::test]
async fn nntp_too_many_and_simultaneous_ip_map_to_penalties() {
    let ten = Some(Duration::from_secs(600));
    // 400 greeting "too many": connection limit, not a fault.
    let (ev, st) = login_events("400 Too many connections", "", false).await;
    assert!(ev.is_empty(), "{ev:?}");
    assert_eq!(st, ServerState::Active);
    // ... but an optional server is deactivated.
    let (ev, _) = login_events("400 Too many connections", "", true).await;
    assert_eq!(inactive_for(&ev), ten);
    // 481 "too many connections" at AUTHINFO PASS is also a connection limit.
    let (ev, st) = login_events("200 hi", "481 too many connections", false).await;
    assert!(ev.is_empty(), "{ev:?}");
    assert_eq!(st, ServerState::Active);
    // 482 "simultaneous IP" blocks the server for 10 minutes.
    let (ev, st) = login_events("200 hi", "482 Simultaneous IP detected", false).await;
    assert_eq!(inactive_for(&ev), ten);
    assert!(matches!(st, ServerState::Inactive { .. }));
    // 502 "simultaneous IP" greeting as well.
    let (ev, _) = login_events("502 simultaneous ip", "", false).await;
    assert_eq!(inactive_for(&ev), ten);
    // Plain 481: bad credentials, 10 minutes.
    let (ev, _) = login_events("200 hi", "481 nope", false).await;
    assert_eq!(inactive_for(&ev), ten);
}
