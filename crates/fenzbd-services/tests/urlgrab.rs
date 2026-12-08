#![allow(clippy::unwrap_used, clippy::expect_used)]
//! URL grabber against a local HTTP server and a recording engine.

mod common;

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use common::{Resp, TestServer, rss_config, wait_for};
use fenzbd_core::NzoId;
use fenzbd_services::control::{ControlError, JobOptions, PendingUrl, UrlJobState};
use fenzbd_services::notify::Notifier;
use fenzbd_services::testing::{Call, RecordingControl};
use fenzbd_services::urlgrab::{Timings, UrlGrabber, UrlGrabberOptions, UrlSubmit};
use fenzbd_services::{ConfigCell, SystemClock};

const NZB: &str = r#"<?xml version="1.0"?><nzb xmlns="http://www.newzbin.com/DTD/2003/nzb"><file subject="x"/></nzb>"#;

fn fast() -> Timings {
    Timings {
        retry_base: Duration::from_millis(20),
        incomplete_wait: Duration::from_millis(40),
        unknown_type_wait: Duration::from_millis(20),
        paused_poll: Duration::from_millis(20),
    }
}

struct Rig {
    server: TestServer,
    control: Arc<RecordingControl>,
    cell: ConfigCell,
    grabber: UrlGrabber,
    _task: fenzbd_services::TaskHandle,
}

async fn rig_with(
    max_retries: i64,
    notifier: Option<Arc<Notifier>>,
    cell: Option<ConfigCell>,
) -> Rig {
    let server = TestServer::start().await;
    let cell = cell.unwrap_or_else(|| {
        let mut cfg = rss_config("http://unused/");
        cfg.misc.max_url_retries = max_retries;
        ConfigCell::new(cfg)
    });
    cell.update(|c| c.misc.max_url_retries = max_retries);
    let control = Arc::new(RecordingControl::new());
    let grabber = UrlGrabber::new(
        control.clone(),
        cell.source(),
        UrlGrabberOptions {
            notifier,
            timings: fast(),
        },
    );
    let task = grabber.spawn().expect("spawn");
    assert!(grabber.spawn().is_none());
    Rig {
        server,
        control,
        cell,
        grabber,
        _task: task,
    }
}

async fn rig() -> Rig {
    rig_with(10, None, None).await
}

impl Rig {
    async fn add(&self, path: &str) -> NzoId {
        self.grabber
            .add_url(
                &self.server.url(path),
                JobOptions {
                    dup_check: true,
                    ..JobOptions::default()
                },
            )
            .await
            .unwrap()
    }

    async fn fulfilled(&self) -> (NzoId, fenzbd_services::control::FetchedNzb) {
        wait_for(|| {
            self.control.calls().into_iter().find_map(|c| match c {
                Call::Fulfil(id, n) => Some((id, n)),
                _ => None,
            })
        })
        .await
    }

    async fn failed(&self) -> (NzoId, String) {
        wait_for(|| {
            self.control.calls().into_iter().find_map(|c| match c {
                Call::FailUrl(id, m) => Some((id, m)),
                _ => None,
            })
        })
        .await
    }
}

#[tokio::test]
async fn fetches_and_hands_over_the_nzb() {
    let r = rig().await;
    r.server.set("/get/my.nzb", Resp::ok(NZB));
    let id = r.add("/get/my.nzb").await;
    let (fid, nzb) = r.fulfilled().await;
    assert_eq!(fid, id);
    assert_eq!(nzb.filename, "my.nzb");
    assert_eq!(nzb.data, Bytes::from(NZB));
    assert_eq!(nzb.url, r.server.url("/get/my.nzb"));
    assert!(nzb.options.dup_check);
    // a placeholder was created first
    assert!(
        matches!(&r.control.calls()[0], Call::AddUrl(u, _) if u == &r.server.url("/get/my.nzb"))
    );
    // request headers
    let hit = &r.server.hits_for("/get/my.nzb")[0];
    assert!(hit.headers["user-agent"].starts_with("SABnzbd/"));
    assert_eq!(hit.headers["accept-encoding"], "gzip");
}

#[tokio::test]
async fn dnzb_headers_fill_job_info() {
    let r = rig().await;
    r.cell.update(|c| {
        c.categories.push(fenzbd_config::Category {
            name: "tv".into(),
            newzbin: vec!["TV > *".into()],
            ..fenzbd_config::Category::default()
        });
    });
    r.server.set(
        "/dl?id=1",
        Resp::ok(NZB)
            .header("X-DNZB-Name", "Proper Release Name")
            .header("X-DNZB-Category", "TV > HD")
            .header("X-DNZB-MoreInfo", "http://info")
            .header("X-DNZB-ProperName", "Proper")
            .header("X-DNZB-EpisodeName", "Ep")
            .header("X-DNZB-Year", "2020")
            .header("X-DNZB-Failure", "")
            .header("X-DNZB-Details", "details")
            .header("X-DNZB-Password", "secret"),
    );
    r.add("/dl?id=1").await;
    let (_, nzb) = r.fulfilled().await;
    assert_eq!(nzb.filename, "Proper Release Name.nzb");
    let o = &nzb.options;
    assert_eq!(o.cat.as_deref(), Some("tv"));
    assert_eq!(o.info.more_info.as_deref(), Some("http://info"));
    assert_eq!(o.info.propername.as_deref(), Some("Proper"));
    assert_eq!(o.info.episodename.as_deref(), Some("Ep"));
    assert_eq!(o.info.year.as_deref(), Some("2020"));
    assert_eq!(o.info.failure, None, "empty header values are skipped");
    assert_eq!(o.info.details.as_deref(), Some("details"));
    assert_eq!(o.password.as_deref(), Some("secret"));
}

#[tokio::test]
async fn indexer_category_header_does_not_override_an_explicit_category() {
    let r = rig().await;
    r.cell.update(|c| {
        c.categories.push(fenzbd_config::Category {
            name: "tv".into(),
            newzbin: vec!["TV > *".into()],
            ..fenzbd_config::Category::default()
        });
    });
    r.server
        .set("/a.nzb", Resp::ok(NZB).header("category_id", "TV > HD"));
    r.grabber
        .add_url(
            &r.server.url("/a.nzb"),
            JobOptions {
                cat: Some("movies".into()),
                ..JobOptions::default()
            },
        )
        .await
        .unwrap();
    let (_, nzb) = r.fulfilled().await;
    assert_eq!(nzb.options.cat.as_deref(), Some("movies"));
}

#[tokio::test]
async fn content_disposition_names_the_file_unless_dnzb_name_did() {
    let r = rig().await;
    r.server.set(
        "/x",
        Resp::ok(NZB).header(
            "Content-Disposition",
            "attachment; filename=\"From Header.nzb\"",
        ),
    );
    r.add("/x").await;
    assert_eq!(r.fulfilled().await.1.filename, "From Header.nzb");

    let r = rig().await;
    r.server.set(
        "/y",
        Resp::ok(NZB)
            .header(
                "Content-Disposition",
                "attachment; filename=\"ignored.nzb\"",
            )
            .header("X-DNZB-Name", "winner.nzb"),
    );
    r.add("/y").await;
    assert_eq!(r.fulfilled().await.1.filename, "winner.nzb");
}

#[tokio::test]
async fn filename_derivation_from_url_and_body() {
    // no extension but the body is an NZB -> .nzb appended
    let r = rig().await;
    r.server.set("/getnzb/abc123", Resp::ok(NZB));
    r.add("/getnzb/abc123").await;
    assert_eq!(r.fulfilled().await.1.filename, "abc123.nzb");

    // percent-encoded URL names are decoded
    let r = rig().await;
    r.server.set("/a%20b.nzb", Resp::ok(NZB));
    r.add("/a%20b.nzb").await;
    assert_eq!(r.fulfilled().await.1.filename, "a b.nzb");

    // archives keep their extension
    let r = rig().await;
    r.server
        .set("/pack.zip", Resp::ok(b"PK\x03\x04zipbytes".to_vec()));
    r.add("/pack.zip").await;
    let (_, n) = r.fulfilled().await;
    assert_eq!(n.filename, "pack.zip");

    // a redirect to a better name is used when the original has no valid extension
    let r = rig().await;
    r.server.set(
        "/redir",
        Resp::status(302).header("location", "/final/Better.Name.nzb"),
    );
    r.server.set("/final/Better.Name.nzb", Resp::ok(NZB));
    r.add("/redir").await;
    assert_eq!(r.fulfilled().await.1.filename, "Better.Name.nzb");

    // X-DNZB-Name containing the whole URL: take the text after &nzbname=
    let r = rig().await;
    r.server.set(
        "/n",
        Resp::ok(NZB).header("X-DNZB-Name", "http://x/get?id=1&nzbname=Real.Name"),
    );
    r.add("/n").await;
    assert_eq!(r.fulfilled().await.1.filename, "Real.Name.nzb");
}

#[tokio::test]
async fn gzip_content_encoding_is_undone_and_broken_gzip_used_as_is() {
    let r = rig().await;
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    enc.write_all(NZB.as_bytes()).unwrap();
    r.server.set(
        "/z.nzb",
        Resp::ok(enc.finish().unwrap()).header("Content-Encoding", "gzip"),
    );
    r.add("/z.nzb").await;
    assert_eq!(r.fulfilled().await.1.data, Bytes::from(NZB));

    let r = rig().await;
    r.server
        .set("/bad.nzb", Resp::ok(NZB).header("Content-Encoding", "gzip"));
    r.add("/bad.nzb").await;
    assert_eq!(
        r.fulfilled().await.1.data,
        Bytes::from(NZB),
        "failure only logged"
    );
}

#[tokio::test]
async fn url_credentials_become_basic_auth_when_complete() {
    let r = rig().await;
    r.server.set("/secure.nzb", Resp::ok(NZB));
    let url = format!("http://user:p%40ss@{}/secure.nzb", r.server.addr);
    r.grabber
        .add_url(&url, JobOptions::default())
        .await
        .unwrap();
    r.fulfilled().await;
    let hit = &r.server.hits_for("/secure.nzb")[0];
    // base64("user:p@ss")
    assert_eq!(hit.headers["authorization"], "Basic dXNlcjpwQHNz");

    let r = rig().await;
    r.server.set("/open.nzb", Resp::ok(NZB));
    let url = format!("http://onlyuser@{}/open.nzb", r.server.addr);
    r.grabber
        .add_url(&url, JobOptions::default())
        .await
        .unwrap();
    r.fulfilled().await;
    assert!(
        !r.server.hits_for("/open.nzb")[0]
            .headers
            .contains_key("authorization")
    );
}

#[tokio::test]
async fn permanent_http_errors_fail_at_once() {
    let r = rig().await;
    r.server.set("/u", Resp::status(401));
    let id = r.add("/u").await;
    assert_eq!(r.failed().await, (id, "Unauthorized access".to_owned()));
    assert_eq!(r.server.hits_for("/u").len(), 1, "no retry");

    let r = rig().await;
    // unknown routes answer 404
    let id = r.add("/missing.nzb").await;
    assert_eq!(r.failed().await, (id, "File not on server".to_owned()));
}

#[tokio::test]
async fn server_errors_retry_with_backoff_then_succeed() {
    let r = rig().await;
    r.server.set_seq(
        "/flaky.nzb",
        vec![Resp::status(500), Resp::status(502), Resp::ok(NZB)],
    );
    r.add("/flaky.nzb").await;
    r.fulfilled().await;
    assert_eq!(r.server.hits_for("/flaky.nzb").len(), 3);
    assert!(
        r.control
            .calls()
            .iter()
            .all(|c| !matches!(c, Call::FailUrl(..)))
    );
}

#[tokio::test]
async fn gives_up_after_max_retries() {
    let r = rig_with(2, None, None).await;
    r.server.set("/down.nzb", Resp::status(500));
    let id = r.add("/down.nzb").await;
    assert_eq!(r.failed().await, (id, "Maximum retries".to_owned()));
    assert_eq!(
        r.server.hits_for("/down.nzb").len(),
        3,
        "first try plus two retries"
    );
}

#[tokio::test]
async fn retry_after_header_is_honoured_and_not_counted_as_failure() {
    let r = rig_with(1, None, None).await;
    r.server.set_seq(
        "/limited.nzb",
        vec![Resp::status(429).header("Retry-After", "1"), Resp::ok(NZB)],
    );
    r.add("/limited.nzb").await;
    let start = std::time::Instant::now();
    r.fulfilled().await;
    assert!(
        start.elapsed() >= Duration::from_millis(900),
        "waited for Retry-After"
    );
}

#[tokio::test]
async fn unknown_file_types_retry_and_html_pages_fail_fast() {
    let r = rig_with(2, None, None).await;
    r.server
        .set("/blob", Resp::ok(b"\x00\x01\x02binary".to_vec()));
    let id = r.add("/blob").await;
    assert_eq!(r.failed().await, (id, "Maximum retries".to_owned()));
    assert_eq!(r.server.hits_for("/blob").len(), 3);

    let r = rig().await;
    r.server.set(
        "/login",
        Resp::ok("<!DOCTYPE html><html><body>Please log in</body></html>"),
    );
    let id = r.add("/login").await;
    assert_eq!(r.failed().await, (id, "Unusable NZB file".to_owned()));
    assert_eq!(r.server.hits_for("/login").len(), 1);
}

#[tokio::test]
async fn engine_verdicts_map_to_retry_fail_or_discard() {
    // incomplete NZB: retried after incomplete_wait
    let r = rig().await;
    r.server.set("/inc.nzb", Resp::ok(NZB));
    r.control
        .push_fulfil_result(Err(ControlError::Retry("incomplete".into())));
    r.add("/inc.nzb").await;
    wait_for(|| {
        (r.control
            .calls()
            .iter()
            .filter(|c| matches!(c, Call::Fulfil(..)))
            .count()
            == 2)
            .then_some(())
    })
    .await;
    assert_eq!(r.server.hits_for("/inc.nzb").len(), 2);

    // empty archive
    let r = rig().await;
    r.server.set("/empty.zip", Resp::ok(b"PK".to_vec()));
    r.control.push_fulfil_result(Err(ControlError::NoFiles));
    let id = r.add("/empty.zip").await;
    assert_eq!(
        r.failed().await,
        (id, "Empty NZB file empty.zip".to_owned())
    );

    // pre-queue rejection: silently dropped, never failed
    let r = rig().await;
    r.server.set("/rej.nzb", Resp::ok(NZB));
    r.control.push_fulfil_result(Err(ControlError::Rejected));
    r.add("/rej.nzb").await;
    r.fulfilled().await;
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        r.control
            .calls()
            .iter()
            .all(|c| !matches!(c, Call::FailUrl(..)))
    );
    assert_eq!(r.server.hits_for("/rej.nzb").len(), 1);

    // hard failure carries the engine's message
    let r = rig().await;
    r.server.set("/bad.nzb", Resp::ok(NZB));
    r.control
        .push_fulfil_result(Err(ControlError::Failed("Unusable NZB file".into())));
    let id = r.add("/bad.nzb").await;
    assert_eq!(r.failed().await, (id, "Unusable NZB file".to_owned()));
}

#[tokio::test]
async fn paused_jobs_wait_and_removed_jobs_are_dropped() {
    let r = rig().await;
    r.server.set("/p.nzb", Resp::ok(NZB));
    // Create the placeholder ourselves so we can script its state before the worker looks.
    let paused = NzoId::new("SABnzbd_nzo_paused");
    r.control.set_url_state(&paused, UrlJobState::Paused);
    r.control.set_pending(vec![]);
    // feed it through the public API by pre-registering a pending job on a fresh grabber
    let control = Arc::new(RecordingControl::new());
    control.set_url_state(&paused, UrlJobState::Paused);
    control.set_pending(vec![PendingUrl {
        id: paused.clone(),
        url: r.server.url("/p.nzb"),
        options: JobOptions::default(),
    }]);
    let grabber = UrlGrabber::new(
        control.clone(),
        r.cell.source(),
        UrlGrabberOptions {
            notifier: None,
            timings: fast(),
        },
    );
    let _task = grabber.spawn().unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(r.server.hits().is_empty(), "paused job is not fetched");
    control.set_url_state(&paused, UrlJobState::Active);
    wait_for(|| {
        control
            .calls()
            .iter()
            .any(|c| matches!(c, Call::Fulfil(..)))
            .then_some(())
    })
    .await;
    assert_eq!(r.server.hits_for("/p.nzb").len(), 1);

    // removed job
    let gone = NzoId::new("SABnzbd_nzo_gone");
    let control = Arc::new(RecordingControl::new());
    control.set_url_state(&gone, UrlJobState::Gone);
    control.set_pending(vec![PendingUrl {
        id: gone,
        url: r.server.url("/p.nzb"),
        options: JobOptions::default(),
    }]);
    let grabber = UrlGrabber::new(
        control.clone(),
        r.cell.source(),
        UrlGrabberOptions {
            notifier: None,
            timings: fast(),
        },
    );
    let _task2 = grabber.spawn().unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert_eq!(
        r.server.hits_for("/p.nzb").len(),
        1,
        "no new request for a removed job"
    );
    assert!(control.calls().is_empty());
}

#[tokio::test]
async fn non_http_urls_are_refused() {
    let r = rig().await;
    for bad in ["ftp://x/y.nzb", "file:///etc/passwd", "y.nzb"] {
        let e = r
            .grabber
            .add_url(bad, JobOptions::default())
            .await
            .unwrap_err();
        assert_eq!(e, ControlError::NoFiles, "{bad}");
    }
    assert!(r.control.calls().is_empty());
}

#[tokio::test]
async fn failures_notify_through_the_notifier() {
    let hook = TestServer::start().await;
    hook.set("/hook", Resp::ok("ok"));
    let mut cfg = rss_config("http://unused/");
    cfg.apprise.apprise_enable = true;
    cfg.apprise.apprise_urls = fenzbd_config::Secret::new(format!("json://{}/hook", hook.addr));
    let cell = ConfigCell::new(cfg);
    let notifier = Arc::new(Notifier::new(cell.source(), Arc::new(SystemClock)));
    let r = rig_with(10, Some(notifier), Some(cell)).await;
    let id = r.add("/nothing-here.nzb").await;
    assert_eq!(r.failed().await.0, id);
    let hits = wait_for(|| {
        let h = hook.hits_for("/hook");
        (!h.is_empty()).then_some(h)
    })
    .await;
    assert_eq!(hits.len(), 1);
}

#[tokio::test]
async fn decompression_bombs_fail_instead_of_truncating() {
    let r = rig().await;
    // 65 MiB of zeros compresses to ~65 KiB
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let chunk = vec![0u8; 1024 * 1024];
    for _ in 0..65 {
        enc.write_all(&chunk).unwrap();
    }
    let gz = enc.finish().unwrap();
    assert!(gz.len() < 1024 * 1024);
    r.server
        .set("/bomb.nzb", Resp::ok(gz).header("Content-Encoding", "gzip"));
    let id = r.add("/bomb.nzb").await;
    assert_eq!(r.failed().await, (id, "NZB file too large".to_owned()));
    assert!(
        r.control
            .calls()
            .iter()
            .all(|c| !matches!(c, Call::Fulfil(..)))
    );
    assert_eq!(r.server.hits_for("/bomb.nzb").len(), 1, "not retried");
}
