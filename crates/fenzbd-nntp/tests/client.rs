//! Client against the in-process mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use fenzbd_nntp::mock::{MockServer, MockServerBuilder, dot_stuff_into};
use fenzbd_nntp::{
    ArticleError, AuthError, ConnectOptions, Connection, Error, MessageId, RateLimiter, TlsMode,
    Verify,
};

fn id(s: &str) -> MessageId {
    MessageId::new(s).unwrap()
}

fn stuffed(raw: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    dot_stuff_into(raw, &mut v);
    v
}

async fn connect(server: &MockServer) -> Connection {
    Connection::connect(&server.options()).await.unwrap()
}

/// Body with every dot edge case: leading dot lines, a lone ".", "..", and a final line.
const TRICKY: &[u8] = b".\r\n..\r\n.leading\r\nmiddle . dot\r\n\r\n.\r\nend\r\n";

async fn wait_active(server: &MockServer, n: usize) {
    for _ in 0..200 {
        if server.stats().active_connections == n {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("active connections never reached {n}: {:?}", server.stats());
}

fn plain() -> MockServerBuilder {
    MockServer::builder()
}

#[tokio::test]
async fn body_keeps_dot_stuffing_and_strips_terminator() {
    let server = plain()
        .article("t@x", TRICKY)
        .article("plain@x", &b"hello\r\nworld"[..])
        .build()
        .await;
    let mut c = connect(&server).await;
    let body = c.body(&id("t@x")).await.unwrap();
    assert_eq!(body.as_bytes(), &stuffed(TRICKY)[..]);
    assert!(
        body.starts_with(b"..\r\n"),
        "first line '.' arrives stuffed"
    );
    // Missing trailing CRLF in storage is added by the server; the client keeps it.
    let body = c.body(&id("<plain@x>")).await.unwrap();
    assert_eq!(&body[..], b"hello\r\nworld\r\n");
    assert!(!c.is_broken());
    assert_eq!(server.stats().articles_served, 2);
}

#[tokio::test]
async fn empty_body() {
    let server = plain()
        .article("e@x", Vec::new())
        .article("n@x", &b"next\r\n"[..])
        .build()
        .await;
    let mut c = connect(&server).await;
    assert!(c.body(&id("e@x")).await.unwrap().is_empty());
    assert_eq!(&c.body(&id("n@x")).await.unwrap()[..], b"next\r\n");
}

#[tokio::test]
async fn large_body_roundtrip() {
    let mut raw = Vec::new();
    for i in 0..60_000 {
        raw.extend_from_slice(format!(".line {i} {}\r\n", "x".repeat(i % 13)).as_bytes());
    }
    let server = plain().article("big@x", raw.clone()).build().await;
    let mut c = connect(&server).await;
    let body = c.body(&id("big@x")).await.unwrap();
    assert_eq!(body.as_bytes(), &stuffed(&raw)[..]);
}

#[tokio::test]
async fn missing_article_keeps_connection_usable() {
    let server = plain()
        .article("a@x", &b"data\r\n"[..])
        .missing("m@x")
        .build()
        .await;
    let mut c = connect(&server).await;
    assert!(matches!(
        c.body(&id("m@x")).await,
        Err(ArticleError::NotFound)
    ));
    assert!(matches!(
        c.body(&id("unknown@x")).await,
        Err(ArticleError::NotFound)
    ));
    assert!(!c.is_broken());
    assert_eq!(&c.body(&id("a@x")).await.unwrap()[..], b"data\r\n");
}

#[tokio::test]
async fn stat() {
    let server = plain().article("a@x", &b"data\r\n"[..]).build().await;
    let mut c = connect(&server).await;
    c.stat(&id("a@x")).await.unwrap();
    assert!(matches!(
        c.stat(&id("nope@x")).await,
        Err(ArticleError::NotFound)
    ));
    // STAT downloads nothing.
    assert_eq!(server.stats().articles_served, 0);
    assert_eq!(server.stats().count("stat"), 2);
    assert!(!c.is_broken());
}

#[tokio::test]
async fn auth_success() {
    let server = plain()
        .article("a@x", &b"d\r\n"[..])
        .auth("bob", "secret")
        .build()
        .await;
    let opts = server.options().with_credentials("bob", "secret");
    let mut c = Connection::connect(&opts).await.unwrap();
    assert_eq!(&c.body(&id("a@x")).await.unwrap()[..], b"d\r\n");
    assert_eq!(server.stats().count("AUTHINFO"), 2);
}

#[tokio::test]
async fn auth_failure_is_typed() {
    let server = plain().auth("bob", "secret").build().await;
    let opts = server.options().with_credentials("bob", "wrong");
    let err = Connection::connect(&opts).await.unwrap_err();
    assert!(
        matches!(err, Error::Auth(AuthError::Rejected { code: 481, .. })),
        "{err:?}"
    );
    assert!(!err.is_transient());
}

#[tokio::test]
async fn auth_required_but_no_credentials() {
    let server = plain()
        .article("a@x", &b"d\r\n"[..])
        .auth("bob", "secret")
        .build()
        .await;
    let mut c = connect(&server).await; // connects fine, anonymous
    let err = c.body(&id("a@x")).await.unwrap_err();
    assert!(matches!(err, ArticleError::AuthRequired { .. }), "{err:?}");
    assert!(!err.is_connection_fatal());
    assert!(!c.is_broken());
    assert!(matches!(
        c.stat(&id("a@x")).await,
        Err(ArticleError::AuthRequired { .. })
    ));
}

#[tokio::test]
async fn credentials_with_newline_are_refused() {
    let server = plain().build().await;
    let opts = server.options().with_credentials("bob\r\nQUIT", "x");
    assert!(matches!(
        Connection::connect(&opts).await,
        Err(Error::Protocol(_))
    ));
}

#[tokio::test]
async fn group_command_and_option() {
    let server = plain().groups(["alt.binaries.test"]).build().await;
    let mut c = connect(&server).await;
    let info = c.group("alt.binaries.test").await.unwrap();
    assert_eq!((info.count, info.low, info.high), (1000, 1, 1000));
    assert!(matches!(
        c.group("no.such").await,
        Err(ArticleError::NoSuchGroup)
    ));
    assert!(!c.is_broken());

    let opts = server.options().with_group("alt.binaries.test");
    Connection::connect(&opts).await.unwrap();
    assert_eq!(server.stats().count("GROUP"), 3);
    let opts = server.options().with_group("no.such");
    let err = Connection::connect(&opts).await.unwrap_err();
    assert!(matches!(err, Error::Rejected { code: 411, .. }), "{err:?}");
}

#[tokio::test]
async fn too_many_connections() {
    let server = plain().max_connections(1).build().await;
    let c1 = connect(&server).await;
    let err = Connection::connect(&server.options()).await.unwrap_err();
    assert!(
        matches!(err, Error::TooManyConnections { code: 502, .. }),
        "{err:?}"
    );
    assert!(err.is_transient());
    let st = server.stats();
    assert_eq!(
        (
            st.active_connections,
            st.rejected_connections,
            st.total_connections
        ),
        (1, 1, 2)
    );
    c1.quit().await;
    wait_active(&server, 0).await;
    Connection::connect(&server.options()).await.unwrap();
}

#[tokio::test]
async fn greeting_timeout() {
    let server = plain().greeting_delay(Duration::from_secs(3)).build().await;
    let opts = server.options().with_timeout(Duration::from_millis(150));
    let start = Instant::now();
    let err = Connection::connect(&opts).await.unwrap_err();
    assert!(matches!(err, Error::Timeout), "{err:?}");
    assert!(start.elapsed() < Duration::from_secs(2));
}

#[tokio::test]
async fn read_timeout_breaks_connection() {
    let server = plain()
        .article("a@x", &b"d\r\n"[..])
        .latency(Duration::from_secs(3))
        .build()
        .await;
    let opts = server.options().with_timeout(Duration::from_millis(150));
    let mut c = Connection::connect(&opts).await.unwrap();
    let err = c.body(&id("a@x")).await.unwrap_err();
    assert!(
        matches!(err, ArticleError::Connection(Error::Timeout)),
        "{err:?}"
    );
    assert!(err.is_connection_fatal());
    assert!(c.is_broken());
    // Everything afterwards fails fast.
    let err = c.stat(&id("a@x")).await.unwrap_err();
    assert!(matches!(err, ArticleError::Connection(Error::Broken)));
}

#[tokio::test]
async fn connection_dropped_mid_body() {
    let raw = vec![b'x'; 3000];
    let server = plain().article("a@x", raw).fail_after(500).build().await;
    let mut c = connect(&server).await;
    let err = c.body(&id("a@x")).await.unwrap_err();
    assert!(
        matches!(err, ArticleError::Connection(Error::Closed | Error::Io(_))),
        "{err:?}"
    );
    assert!(c.is_broken());
    assert!(matches!(
        c.body(&id("a@x")).await,
        Err(ArticleError::Connection(Error::Broken))
    ));
}

#[tokio::test]
async fn connect_refused_is_io_error() {
    let server = plain().build().await;
    let opts = server.options();
    drop(server);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let err = Connection::connect(&opts).await.unwrap_err();
    assert!(matches!(err, Error::Io(_)), "{err:?}");
}

#[tokio::test]
async fn terminator_split_across_reads() {
    let server_body: &[u8] = TRICKY;
    for chunk in [1usize, 2, 3, 4, 5, 7] {
        let server = plain()
            .article("t@x", server_body)
            .write_chunk(chunk)
            .build()
            .await;
        let mut c = connect(&server).await;
        for _ in 0..2 {
            let body = c.body(&id("t@x")).await.unwrap();
            assert_eq!(body.as_bytes(), &stuffed(server_body)[..], "chunk {chunk}");
        }
        // empty body edge with tiny chunks as well
        server.insert_article("e@x", Vec::new());
        assert!(
            c.body(&id("e@x")).await.unwrap().is_empty(),
            "chunk {chunk}"
        );
    }
}

#[tokio::test]
async fn pipelining_preserves_order_for_depth_1_and_8() {
    let mut b = plain().latency(Duration::from_millis(2));
    let mut ids = Vec::new();
    for i in 0..40 {
        let name = format!("art{i}@x");
        if i % 7 == 3 {
            b = b.missing(&name);
        } else {
            b = b.article(
                &name,
                format!("body number {i}\r\n.dot {i}\r\n").into_bytes(),
            );
        }
        ids.push(id(&name));
    }
    let server = b.build().await;

    for depth in [1usize, 8] {
        let mut c = connect(&server).await;
        let mut pipe = c.body_pipelined(ids.clone(), depth);
        let mut seen = Vec::new();
        while let Some((got, result)) = pipe.next().await {
            let i: usize = got.as_str()[3..got.as_str().find('@').unwrap()]
                .parse()
                .unwrap();
            if i % 7 == 3 {
                assert!(matches!(result, Err(ArticleError::NotFound)), "{got}");
            } else {
                let expect = stuffed(format!("body number {i}\r\n.dot {i}\r\n").as_bytes());
                assert_eq!(result.unwrap().as_bytes(), &expect[..], "{got}");
            }
            seen.push(got);
        }
        drop(pipe);
        assert_eq!(seen, ids, "depth {depth}");
        assert!(!c.is_broken());
        // connection still usable afterwards
        c.stat(&ids[0]).await.unwrap();
    }
}

#[tokio::test]
async fn pipelining_actually_overlaps_requests() {
    let mut b = plain().latency(Duration::from_millis(5));
    let mut ids = Vec::new();
    for i in 0..16 {
        b = b.article(format!("p{i}@x"), vec![b'a'; 100]);
        ids.push(id(&format!("p{i}@x")));
    }
    let server = b.build().await;

    let mut c = connect(&server).await;
    let mut pipe = c.body_pipelined(ids.clone(), 1);
    while pipe.next().await.is_some() {}
    drop(pipe);
    assert_eq!(server.stats().max_pipeline_batch, 1);

    let mut c2 = connect(&server).await;
    let mut pipe = c2.body_pipelined(ids, 8);
    while pipe.next().await.is_some() {}
    drop(pipe);
    assert!(
        server.stats().max_pipeline_batch >= 2,
        "{:?}",
        server.stats()
    );
}

#[tokio::test]
async fn pipeline_depth_is_clamped() {
    let server = plain().article("a@x", &b"d\r\n"[..]).build().await;
    let mut c = connect(&server).await;
    let mut pipe = c.body_pipelined([id("a@x"), id("a@x")], 0);
    assert!(pipe.next().await.unwrap().1.is_ok());
    assert!(pipe.next().await.unwrap().1.is_ok());
    assert!(pipe.next().await.is_none());
}

#[tokio::test]
async fn dropping_pipeline_with_inflight_breaks_connection_finish_does_not() {
    let server = plain()
        .article("a@x", &b"d\r\n"[..])
        .latency(Duration::from_millis(1))
        .build()
        .await;
    let ids = vec![id("a@x"); 5];

    let mut c = connect(&server).await;
    let mut pipe = c.body_pipelined(ids.clone(), 4);
    pipe.next().await.unwrap().1.unwrap();
    drop(pipe);
    assert!(c.is_broken());

    let mut c = connect(&server).await;
    let mut pipe = c.body_pipelined(ids, 4);
    pipe.next().await.unwrap().1.unwrap();
    pipe.finish().await;
    assert!(!c.is_broken());
    c.stat(&id("a@x")).await.unwrap();
}

#[tokio::test]
async fn pipeline_connection_failure_reports_and_returns_unsent() {
    let server = plain()
        .article("a@x", vec![b'z'; 400])
        .fail_after(1000)
        .build()
        .await;
    let ids: Vec<MessageId> = (0..12).map(|_| id("a@x")).collect();
    let mut c = connect(&server).await;
    let mut pipe = c.body_pipelined(ids, 3);
    let (mut ok, mut failed) = (0, 0);
    while let Some((_, r)) = pipe.next().await {
        match r {
            Ok(_) => ok += 1,
            Err(ArticleError::Connection(_)) => failed += 1,
            Err(e) => panic!("{e:?}"),
        }
    }
    assert!((1..12).contains(&ok), "ok={ok}");
    assert!(failed >= 1);
    let unsent = pipe.into_unsent();
    assert_eq!(
        ok + failed + unsent.len(),
        12,
        "ok={ok} failed={failed} unsent={}",
        unsent.len()
    );
    assert!(c.is_broken());
}

#[tokio::test]
async fn byte_counter_matches_bytes_on_the_wire() {
    let server = plain().article("a@x", vec![b'q'; 5000]).build().await;
    let shared = Arc::new(AtomicU64::new(0));
    let opts = server.options().with_byte_counter(shared.clone());
    let mut c = Connection::connect(&opts).await.unwrap();
    c.body(&id("a@x")).await.unwrap();
    c.stat(&id("a@x")).await.unwrap();
    assert_eq!(shared.load(Ordering::Relaxed), server.stats().bytes_sent);
    assert_eq!(c.bytes_received(), server.stats().bytes_sent);
    assert!(Arc::ptr_eq(&c.byte_counter(), &shared));

    // Own counter when none supplied.
    let c2 = connect(&server).await;
    assert!(c2.bytes_received() > 0);
}

#[derive(Debug, Default)]
struct CountingLimiter {
    calls: AtomicU64,
    bytes: AtomicU64,
}
impl RateLimiter for CountingLimiter {
    fn consume(&self, bytes: usize) -> Duration {
        self.calls.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(bytes as u64, Ordering::Relaxed);
        Duration::from_millis(20)
    }
}

#[tokio::test]
async fn rate_limiter_is_consulted_and_pauses() {
    let server = plain().article("a@x", vec![b'q'; 100]).build().await;
    let limiter = Arc::new(CountingLimiter::default());
    let opts = server.options().with_rate_limiter(limiter.clone());
    let start = Instant::now();
    let mut c = Connection::connect(&opts).await.unwrap(); // greeting read
    c.body(&id("a@x")).await.unwrap(); // status + body
    assert!(limiter.calls.load(Ordering::Relaxed) >= 2);
    assert_eq!(limiter.bytes.load(Ordering::Relaxed), c.bytes_received());
    assert!(start.elapsed() >= Duration::from_millis(40));
}

#[tokio::test]
async fn quit_is_clean() {
    let server = plain().build().await;
    let c = connect(&server).await;
    c.quit().await;
    wait_active(&server, 0).await;
    assert_eq!(server.stats().count("QUIT"), 1);
}

#[tokio::test]
async fn server_drop_shuts_down_connections() {
    let server = plain().article("a@x", &b"d\r\n"[..]).build().await;
    let mut c = connect(&server).await;
    drop(server);
    tokio::time::sleep(Duration::from_millis(50)).await;
    let err = c.body(&id("a@x")).await.unwrap_err();
    assert!(matches!(err, ArticleError::Connection(_)), "{err:?}");
    assert!(c.is_broken());
}

// ---- TLS ----

#[tokio::test]
async fn tls_with_verification_disabled() {
    let server = plain().article("a@x", TRICKY).tls().build().await;
    let opts = server.options();
    assert_eq!(
        opts.tls,
        TlsMode::Tls {
            verify: Verify::None
        }
    );
    let mut c = Connection::connect(&opts).await.unwrap();
    assert_eq!(
        c.body(&id("a@x")).await.unwrap().as_bytes(),
        &stuffed(TRICKY)[..]
    );
}

#[tokio::test]
async fn tls_strict_rejects_unknown_cert_and_accepts_trusted_one() {
    let server = plain().article("a@x", &b"d\r\n"[..]).tls().build().await;
    let strict = server.options().with_tls(TlsMode::Tls {
        verify: Verify::Strict,
    });
    let err = Connection::connect(&strict).await.unwrap_err();
    assert!(matches!(err, Error::Tls(_)), "{err:?}");

    let trusted = strict.with_extra_root(server.certificate().unwrap());
    let mut c = Connection::connect(&trusted).await.unwrap();
    c.body(&id("a@x")).await.unwrap();
}

#[tokio::test]
async fn tls_hostname_mismatch_strict_vs_medium() {
    let server = plain().tls_names(["other.example"]).build().await;
    let cert = server.certificate().unwrap();

    let strict = server
        .options()
        .with_tls(TlsMode::Tls {
            verify: Verify::Strict,
        })
        .with_extra_root(cert.clone());
    assert!(matches!(
        Connection::connect(&strict).await,
        Err(Error::Tls(_))
    ));

    let medium = server
        .options()
        .with_tls(TlsMode::Tls {
            verify: Verify::Medium,
        })
        .with_extra_root(cert);
    Connection::connect(&medium).await.unwrap();

    // Medium still verifies the chain: untrusted cert is rejected.
    let medium_untrusted = server.options().with_tls(TlsMode::Tls {
        verify: Verify::Medium,
    });
    assert!(matches!(
        Connection::connect(&medium_untrusted).await,
        Err(Error::Tls(_))
    ));
}

#[tokio::test]
async fn tls_server_name_by_hostname() {
    // Cert names include "localhost": strict verification by name works.
    let server = plain().tls().build().await;
    let mut opts = ConnectOptions::new("localhost", server.addr().port())
        .with_tls(TlsMode::Tls {
            verify: Verify::Strict,
        })
        .with_extra_root(server.certificate().unwrap())
        .with_ip(fenzbd_nntp::IpPreference::V4Only);
    opts.timeout = Duration::from_secs(5);
    Connection::connect(&opts).await.unwrap();
}

#[tokio::test]
async fn plain_client_against_tls_server_fails_cleanly() {
    let server = plain().tls().build().await;
    let opts = server
        .options()
        .with_tls(TlsMode::None)
        .with_timeout(Duration::from_millis(300));
    assert!(Connection::connect(&opts).await.is_err());
}

// ---- cancellation, limits, deadlines ----

#[tokio::test]
async fn cancelled_body_marks_connection_broken() {
    let server = plain()
        .article("a@x", &b"d\r\n"[..])
        .latency(Duration::from_millis(400))
        .build()
        .await;
    let mut c = connect(&server).await;
    let r = tokio::time::timeout(Duration::from_millis(50), c.body(&id("a@x"))).await;
    assert!(r.is_err(), "expected the outer timeout to fire");
    assert!(c.is_broken());
    assert!(matches!(
        c.stat(&id("a@x")).await,
        Err(ArticleError::Connection(Error::Broken))
    ));
}

#[tokio::test]
async fn cancelled_stat_and_group_mark_connection_broken() {
    let server = plain()
        .article("a@x", &b"d\r\n"[..])
        .latency(Duration::from_millis(400))
        .build()
        .await;
    let mut c = connect(&server).await;
    let _ = tokio::time::timeout(Duration::from_millis(50), c.stat(&id("a@x"))).await;
    assert!(c.is_broken());
    let mut c = connect(&server).await;
    let _ = tokio::time::timeout(Duration::from_millis(50), c.group("g")).await;
    assert!(c.is_broken());
}

#[tokio::test]
async fn cancelled_pipeline_next_marks_connection_broken() {
    let server = plain()
        .article("a@x", &b"d\r\n"[..])
        .latency(Duration::from_millis(400))
        .build()
        .await;
    let mut c = connect(&server).await;
    {
        let mut pipe = c.body_pipelined(vec![id("a@x"); 4], 4);
        let r = tokio::time::timeout(Duration::from_millis(50), pipe.next()).await;
        assert!(r.is_err());
    }
    assert!(c.is_broken());
}

#[tokio::test]
async fn completed_commands_leave_connection_healthy() {
    let server = plain().article("a@x", &b"d\r\n"[..]).build().await;
    let mut c = connect(&server).await;
    c.body(&id("a@x")).await.unwrap();
    let _ = c.body(&id("zz@x")).await;
    c.stat(&id("a@x")).await.unwrap();
    assert!(!c.is_broken());
}

#[tokio::test]
async fn max_body_size_is_enforced() {
    let server = plain()
        .article("big@x", vec![b'x'; 200_000])
        .article("ok@x", vec![b'x'; 100])
        .build()
        .await;
    let opts = server.options().with_max_body_size(10_000);
    let mut c = Connection::connect(&opts).await.unwrap();
    c.body(&id("ok@x")).await.unwrap();
    let err = c.body(&id("big@x")).await.unwrap_err();
    assert!(
        matches!(err, ArticleError::Connection(Error::Protocol(_))),
        "{err:?}"
    );
    assert!(c.is_broken());
}

#[tokio::test]
async fn article_deadline_applies_even_if_data_trickles() {
    // 1-byte writes with a pause each keep the per-read timeout satisfied.
    let server = plain()
        .article("slow@x", vec![b'x'; 5000])
        .write_chunk(1)
        .build()
        .await;
    let opts = server
        .options()
        .with_article_timeout(Duration::from_millis(200));
    let mut c = Connection::connect(&opts).await.unwrap();
    let start = Instant::now();
    let err = c.body(&id("slow@x")).await.unwrap_err();
    assert!(
        matches!(err, ArticleError::Connection(Error::Timeout)),
        "{err:?}"
    );
    assert!(start.elapsed() < Duration::from_secs(3));
    assert!(c.is_broken());
}

#[tokio::test]
async fn unexpected_reply_codes_are_protocol_errors() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (client, mut srv) = tokio::io::duplex(4096);
    tokio::spawn(async move {
        srv.write_all(b"200 hi\r\n").await.unwrap();
        let mut buf = [0u8; 256];
        loop {
            if srv.read(&mut buf).await.unwrap_or(0) == 0 {
                return;
            }
            srv.write_all(b"100 help text follows\r\n").await.unwrap();
        }
    });
    let opts = ConnectOptions::new("unused", 0).with_timeout(Duration::from_secs(2));
    let mut c = Connection::establish(client, &opts).await.unwrap();
    let err = c.stat(&id("a@x")).await.unwrap_err();
    assert!(
        matches!(err, ArticleError::Connection(Error::Protocol(_))),
        "{err:?}"
    );
    assert!(c.is_broken());
}

#[tokio::test]
async fn bare_lf_in_stored_body_is_normalised_by_mock() {
    let server = plain()
        .article("a@x", &b"one\ntwo\r\nthree\n"[..])
        .build()
        .await;
    let mut c = connect(&server).await;
    assert_eq!(
        &c.body(&id("a@x")).await.unwrap()[..],
        b"one\r\ntwo\r\nthree\r\n"
    );
}
