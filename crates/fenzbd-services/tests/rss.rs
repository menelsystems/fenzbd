#![allow(clippy::unwrap_used, clippy::expect_used)]
//! RSS service end to end: local HTTP feed, in-memory store, recording URL sink.

mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::NaiveDate;
use common::{Resp, TestServer, item, rss_config, rss_doc, wait_for};
use fenzbd_config::{FilterType, PostProc, Priority as CfgPriority, RssFilter};
use fenzbd_core::{NzoId, PostProcessing, Priority};
use fenzbd_services::control::{ControlError, JobOptions};
use fenzbd_services::rss::{ProcessOptions, RssDeps, RssOptions, RssService};
use fenzbd_services::testing::RecordingControl;
use fenzbd_services::urlgrab::UrlSubmit;
use fenzbd_services::{ConfigCell, FakeClock};
use fenzbd_store::model::RssState;
use fenzbd_store::{RssQuery, Store};

#[derive(Default)]
struct Sink {
    added: Mutex<Vec<(String, JobOptions)>>,
    fail: std::sync::atomic::AtomicBool,
}

#[async_trait]
impl UrlSubmit for Sink {
    async fn add_url(&self, url: &str, options: JobOptions) -> Result<NzoId, ControlError> {
        if self.fail.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(ControlError::Unavailable("engine busy".into()));
        }
        let mut a = self.added.lock().unwrap();
        a.push((url.to_owned(), options));
        Ok(NzoId::new(format!("SABnzbd_nzo_{:04}", a.len())))
    }
}

struct Rig {
    server: TestServer,
    store: Store,
    sink: Arc<Sink>,
    control: Arc<RecordingControl>,
    cell: ConfigCell,
    clock: Arc<FakeClock>,
    svc: RssService,
}

async fn rig_with(options: RssOptions) -> Rig {
    let server = TestServer::start().await;
    let cell = ConfigCell::new(rss_config(&server.url("/feed.xml")));
    let store = Store::open_in_memory().unwrap();
    let sink = Arc::new(Sink::default());
    let control = Arc::new(RecordingControl::new());
    let clock = Arc::new(FakeClock::new(
        NaiveDate::from_ymd_opt(2026, 1, 5)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap(),
    ));
    let svc = RssService::new(RssDeps {
        store: store.clone(),
        urls: sink.clone(),
        control: control.clone(),
        config: cell.source(),
        clock: clock.clone(),
        notifier: None,
        options,
    });
    Rig {
        server,
        store,
        sink,
        control,
        cell,
        clock,
        svc,
    }
}

async fn rig() -> Rig {
    rig_with(RssOptions::default()).await
}

fn rows(store: &Store) -> Vec<fenzbd_store::model::RssItem> {
    store
        .rss_items(&RssQuery {
            feed: Some("feed".into()),
            ..RssQuery::default()
        })
        .unwrap()
}

fn find(store: &Store, url: &str) -> fenzbd_store::model::RssItem {
    store.rss_get("feed", url).unwrap().unwrap()
}

const NEWZNAB_ITEM: &str = r#"<item>
<title>SampleSeries.S02E08.1080p.WEB.H265-Hidden</title>
<guid isPermaLink="true">https://example.com/download.php?guid=k3y42</guid>
<link>http://dl.example.test/cdn?t=get&amp;id=k3y42</link>
<pubDate>Wed, 21 May 2025 18:21:01 +0000</pubDate>
<category>TV &gt; HD</category>
<enclosure url="http://dl.example.test/cdn?t=get&amp;id=k3y42" length="1209464000" type="application/x-nzb" />
<newznab:attr name="season" value="S04" /><newznab:attr name="episode" value="E03" />
<newznab:attr name="usenetdate" value="Fri, 13 Apr 2018 05:46:25 +0000" />
</item>"#;

#[tokio::test]
async fn newznab_item_is_parsed_and_stored_without_download_on_first_scan() {
    let r = rig().await;
    r.server.set("/feed.xml", Resp::ok(rss_doc(NEWZNAB_ITEM)));
    let report = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(report.errors, Vec::<String>::new());
    assert!(
        report.downloaded.is_empty(),
        "first scan only stars matches"
    );
    assert!(r.sink.added.lock().unwrap().is_empty());

    let it = find(&r.store, "http://dl.example.test/cdn?t=get&id=k3y42");
    assert_eq!(it.state, RssState::Good);
    assert!(it.initial_scan);
    assert_eq!(it.title, "SampleSeries.S02E08.1080p.WEB.H265-Hidden");
    assert_eq!(
        it.infourl.as_deref(),
        Some("https://example.com/download.php?guid=k3y42")
    );
    assert_eq!(it.category.as_deref(), Some("TV > HD"));
    assert_eq!(it.cat.as_deref(), Some("tv"));
    assert_eq!((it.season, it.episode), (4, 3));
    assert_eq!(it.size, 1_209_464_000);
    assert_eq!(it.age, 1_523_598_385);
    assert_eq!(it.rule, Some(0));

    let list = r.svc.listing("feed").unwrap();
    assert_eq!(list.matched.len(), 1);
    assert_eq!(list.matched[0].skip, "*");
    assert_eq!(list.matched[0].cat, "tv");
    assert_eq!(list.matched[0].size_units, "1.1 G");
    assert_eq!(list.matched[0].baselink, "example.test");
    assert!(list.downloaded.is_empty() && list.unmatched.is_empty());
}

#[tokio::test]
async fn new_items_after_the_first_scan_are_downloaded_with_resolved_options() {
    let r = rig().await;
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item(
            "Old.Release",
            "http://dl/old.nzb",
            None,
            100,
        ))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;

    let doc = format!(
        "{}{}",
        item("Old.Release", "http://dl/old.nzb", None, 100),
        item(
            "Fresh.Series.S01E03",
            "http://dl/new.nzb",
            Some("TV > HD"),
            2048
        )
    );
    r.server.set("/feed.xml", Resp::ok(rss_doc(&doc)));
    let report = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(report.downloaded, ["Fresh.Series.S01E03"]);

    let added = r.sink.added.lock().unwrap().clone();
    assert_eq!(added.len(), 1);
    let (url, opts) = &added[0];
    assert_eq!(url, "http://dl/new.nzb");
    assert_eq!(opts.nzbname.as_deref(), Some("Fresh.Series.S01E03"));
    assert_eq!(opts.cat.as_deref(), Some("tv"));
    assert_eq!(opts.info.rss.as_deref(), Some("feed"));
    assert!(opts.dup_check);
    // a rule decided, so no category-derived priority (sabnzbd quirk); category pp not used
    // because the entry has an indexer category.
    assert_eq!(opts.pp, None);

    let it = find(&r.store, "http://dl/new.nzb");
    assert_eq!(it.state, RssState::Downloaded);
    assert!(it.downloaded_at.is_some());
    assert!(!it.initial_scan);
    // the first scan's item stays starred and is not downloaded later
    let old = find(&r.store, "http://dl/old.nzb");
    assert_eq!((old.state, old.initial_scan), (RssState::Good, true));

    // a third scan does not queue anything again
    let report = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert!(report.downloaded.is_empty());
    assert_eq!(r.sink.added.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn feed_defaults_and_rule_overrides_reach_the_job() {
    let r = rig().await;
    r.cell.update(|c| {
        c.rss[0].cat = "movies".into();
        c.rss[0].pp = PostProc::Unpack;
        c.rss[0].script = "feed.sh".into();
        c.rss[0].priority = CfgPriority::Low;
        c.rss[0].fetch_duplicates = true;
        c.rss[0].filters = vec![
            RssFilter {
                filter_type: FilterType::Reject,
                value: "*sample*".into(),
                ..RssFilter::default()
            },
            RssFilter {
                category: "tv".into(),
                pp: PostProc::Repair,
                script: "rule.sh".into(),
                priority: CfgPriority::Force,
                value: "show*".into(),
                ..RssFilter::default()
            },
            RssFilter::default(),
        ];
    });
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item("seed", "http://dl/seed.nzb", None, 1))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    let doc = [
        item("show.sample.mkv", "http://dl/sample.nzb", None, 10),
        item("Show.S01E01", "http://dl/show.nzb", None, 10),
        item("other.thing", "http://dl/other.nzb", None, 10),
    ]
    .concat();
    r.server.set("/feed.xml", Resp::ok(rss_doc(&doc)));
    let report = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(report.downloaded, ["Show.S01E01", "other.thing"]);

    let added = r.sink.added.lock().unwrap().clone();
    let show = &added
        .iter()
        .find(|(u, _)| u == "http://dl/show.nzb")
        .unwrap()
        .1;
    assert_eq!(show.cat.as_deref(), Some("tv"));
    assert_eq!(show.pp, Some(PostProcessing::Repair));
    assert_eq!(show.script.as_deref(), Some("rule.sh"));
    assert_eq!(show.priority, Some(Priority::Force));
    assert!(
        !show.dup_check,
        "fetch_duplicates turns the duplicate check off"
    );

    let other = &added
        .iter()
        .find(|(u, _)| u == "http://dl/other.nzb")
        .unwrap()
        .1;
    assert_eq!(
        other.cat.as_deref(),
        Some("movies"),
        "feed default category"
    );
    // sabnzbd quirk kept: with no rule category and no indexer category, the category's own
    // pp/script (here inherited from `*`) replace the feed's defaults.
    assert_eq!(other.pp, Some(PostProcessing::Delete));
    assert_eq!(other.script.as_deref(), Some("None"));
    assert_eq!(other.priority, Some(Priority::Low));

    let sample = find(&r.store, "http://dl/sample.nzb");
    assert_eq!((sample.state, sample.rule), (RssState::Bad, Some(0)));
    assert_eq!(r.svc.listing("feed").unwrap().unmatched.len(), 1);
}

#[tokio::test]
async fn special_sites_do_not_set_the_job_name() {
    let r = rig().await;
    r.cell
        .update(|c| c.misc.rss_odd_titles = vec!["dl.example.test/".into()]);
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item(
            "seed",
            "http://dl.example.test/s.nzb",
            None,
            1,
        ))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item(
            "Odd.Title",
            "http://dl.example.test/o.nzb",
            None,
            1,
        ))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    let added = r.sink.added.lock().unwrap().clone();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].1.nzbname, None);
    assert_eq!(r.svc.listing("feed").unwrap().downloaded[0].nzbname, "");
}

#[tokio::test]
async fn preview_and_reevaluate_never_download_and_force_does() {
    let r = rig().await;
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item("A.Release", "http://dl/a.nzb", None, 5))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await; // first scan: starred
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(
            &[
                item("A.Release", "http://dl/a.nzb", None, 5),
                item("B.Release", "http://dl/b.nzb", None, 5),
            ]
            .concat(),
        )),
    );
    let rep = r.svc.process_feed("feed", ProcessOptions::PREVIEW).await;
    assert!(rep.downloaded.is_empty());
    assert_eq!(find(&r.store, "http://dl/b.nzb").state, RssState::Good);

    // Tighten the filters and re-evaluate stored items without network access.
    let hits_before = r.server.hits().len();
    r.cell.update(|c| {
        c.rss[0].filters = vec![
            RssFilter {
                filter_type: FilterType::Reject,
                value: "b.*".into(),
                ..RssFilter::default()
            },
            RssFilter::default(),
        ];
    });
    let rep = r.svc.process_feed("feed", ProcessOptions::REEVALUATE).await;
    assert!(rep.errors.is_empty());
    assert_eq!(r.server.hits().len(), hits_before, "no network access");
    assert_eq!(find(&r.store, "http://dl/b.nzb").state, RssState::Bad);
    assert_eq!(find(&r.store, "http://dl/a.nzb").state, RssState::Good);

    // Forced download queues every match, even starred ones.
    r.cell
        .update(|c| c.rss[0].filters = vec![RssFilter::default()]);
    let rep = r
        .svc
        .process_feed("feed", ProcessOptions::FORCE_DOWNLOAD)
        .await;
    assert_eq!(rep.downloaded.len(), 2);
    assert_eq!(
        find(&r.store, "http://dl/a.nzb").state,
        RssState::Downloaded
    );
    assert_eq!(r.sink.added.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn feed_errors_use_sabnzbds_wording() {
    let r = rig().await;
    let uri = r.server.url("/feed.xml");

    r.server.set("/feed.xml", Resp::status(401));
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(
        rep.errors,
        [format!("Do not have valid authentication for feed {uri}")]
    );

    r.server.set("/feed.xml", Resp::status(503));
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(
        rep.errors,
        [format!(
            "Server side error (server code 503); could not get {uri}"
        )]
    );

    r.server
        .set("/feed.xml", Resp::ok("<html><body>nope</body></html>"));
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert!(
        rep.errors[0].starts_with(&format!("Failed to retrieve RSS from {uri}: ")),
        "{rep:?}"
    );

    r.server.set("/feed.xml", Resp::ok(rss_doc("")));
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(rep.errors, [format!("RSS Feed {uri} was empty")]);

    r.server.set("/feed.xml", Resp::status(404));
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert!(rep.errors[0].contains("404"), "{rep:?}");

    // redirect to a login page
    r.server
        .set("/feed.xml", Resp::status(302).header("location", "/login"));
    r.server.set("/login", Resp::ok("<html>login</html>"));
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(
        rep.errors,
        [format!("Do not have valid authentication for feed {uri}")]
    );

    // unknown feed
    let rep = r.svc.process_feed("nope", ProcessOptions::SCHEDULED).await;
    assert_eq!(rep.errors, ["Incorrect RSS feed description \"nope\""]);

    // nothing was ever stored
    assert!(rows(&r.store).is_empty());
}

#[tokio::test]
async fn unreachable_feed_reports_failure() {
    let r = rig().await;
    let dead = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}/feed.xml", l.local_addr().unwrap())
    };
    r.cell.update(|c| c.rss[0].uri = vec![dead.clone()]);
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(rep.errors.len(), 1);
    assert!(rep.errors[0].starts_with(&format!("Failed to retrieve RSS from {dead}: ")));
}

#[tokio::test]
async fn enclosure_without_nzb_stores_nothing() {
    let r = rig().await;
    let xml = r#"<item><title>T</title><link>http://LINK</link>
<enclosure url="http://img/x.jpg" length="10" type="image/jpeg"/></item>"#;
    r.server.set("/feed.xml", Resp::ok(rss_doc(xml)));
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert!(
        rep.errors.is_empty(),
        "the feed is not empty, its items are just unusable"
    );
    assert!(!r.store.rss_has_feed("feed").unwrap());
}

#[tokio::test]
async fn multiple_uris_dedupe_and_a_failing_uri_blocks_cleanup() {
    let r = rig().await;
    r.cell.update(|c| {
        c.rss[0].uri = vec![
            r.server.url("/a.xml"),
            r.server.url("/b.xml"),
            r.server.url("/dead.xml"),
        ];
    });
    r.server.set(
        "/a.xml",
        Resp::ok(rss_doc(&item(
            "Same.Title",
            "http://dl/one.nzb",
            None,
            1000,
        ))),
    );
    // same title, different URL, size within 5%, and one extra distinct item
    r.server.set(
        "/b.xml",
        Resp::ok(rss_doc(
            &[
                item("Same.Title", "http://dl/two.nzb", None, 1020),
                item("Other.Title", "http://dl/three.nzb", None, 1),
            ]
            .concat(),
        )),
    );
    r.server.set("/dead.xml", Resp::status(500));
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(
        rep.errors.len(),
        1,
        "the failing URI is reported, others still read"
    );
    let urls: Vec<String> = rows(&r.store).into_iter().map(|i| i.url).collect();
    assert!(urls.contains(&"http://dl/one.nzb".to_owned()));
    assert!(urls.contains(&"http://dl/three.nzb".to_owned()));
    assert!(
        !urls.contains(&"http://dl/two.nzb".to_owned()),
        "duplicate across URIs skipped"
    );

    // With an error in the scan nothing expires: remove the item and rescan
    r.server.set(
        "/a.xml",
        Resp::ok(rss_doc(&item("Gone.Soon", "http://dl/new.nzb", None, 1))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(find(&r.store, "http://dl/one.nzb").state, RssState::Good);
}

#[tokio::test]
async fn items_leaving_the_feed_expire_and_old_ones_are_purged() {
    let r = rig().await;
    let both = [
        item("A", "http://dl/a.nzb", None, 1),
        item("B", "http://dl/b.nzb", None, 1),
    ]
    .concat();
    r.server.set("/feed.xml", Resp::ok(rss_doc(&both)));
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item("A", "http://dl/a.nzb", None, 1))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(find(&r.store, "http://dl/b.nzb").state, RssState::Expired);
    assert_eq!(find(&r.store, "http://dl/a.nzb").state, RssState::Good);

    // 8 days later the expired row is purged
    r.clock.set(
        NaiveDate::from_ymd_opt(2026, 1, 13)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap(),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert!(
        r.store
            .rss_get("feed", "http://dl/b.nzb")
            .unwrap()
            .is_none()
    );
    assert!(
        r.store
            .rss_get("feed", "http://dl/a.nzb")
            .unwrap()
            .is_some()
    );
}

#[tokio::test]
async fn download_item_uses_stored_options_and_flags_it() {
    let r = rig().await;
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item(
            "Keep.Me",
            "http://dl/keep.nzb",
            Some("Movies > HD"),
            77,
        ))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    r.svc
        .download_item("feed", "http://dl/keep.nzb")
        .await
        .unwrap();
    let added = r.sink.added.lock().unwrap().clone();
    assert_eq!(added[0].0, "http://dl/keep.nzb");
    assert_eq!(added[0].1.cat.as_deref(), Some("movies"));
    let it = find(&r.store, "http://dl/keep.nzb");
    assert_eq!(it.state, RssState::Downloaded);
    assert!(r.svc.download_item("feed", "http://nope").await.is_err());

    assert_eq!(r.svc.clear_downloaded("feed").unwrap(), 1);
    assert!(r.svc.listing("feed").unwrap().downloaded.is_empty());
    assert_eq!(r.svc.clear_feed("feed").unwrap(), 1);
    assert!(rows(&r.store).is_empty());
}

#[tokio::test]
async fn purge_removed_feeds_keeps_configured_ones() {
    let r = rig().await;
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item("A", "http://dl/a.nzb", None, 1))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    let mut ghost = fenzbd_store::model::RssItem::new("ghost", "http://g", "G", RssState::Good, 1);
    ghost.size = 1;
    r.store.rss_upsert(&ghost).unwrap();
    assert_eq!(r.svc.purge_removed_feeds().unwrap(), 1);
    assert!(r.store.rss_has_feed("feed").unwrap());
    assert!(!r.store.rss_has_feed("ghost").unwrap());
}

#[tokio::test]
async fn run_now_scans_enabled_feeds_via_the_background_task() {
    let r = rig_with(RssOptions {
        initial_delay: Some(Duration::from_secs(3600)),
        feed_gap: Duration::from_millis(1),
    })
    .await;
    r.cell.update(|c| {
        let mut second = c.rss[0].clone();
        second.name = "second".into();
        second.uri = vec![r.server.url("/second.xml")];
        let mut disabled = c.rss[0].clone();
        disabled.name = "disabled".into();
        disabled.enable = false;
        disabled.uri = vec![r.server.url("/disabled.xml")];
        c.rss.push(second);
        c.rss.push(disabled);
    });
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item("A", "http://dl/a.nzb", None, 1))),
    );
    r.server.set(
        "/second.xml",
        Resp::ok(rss_doc(&item("S", "http://dl/s.nzb", None, 1))),
    );
    r.server.set(
        "/disabled.xml",
        Resp::ok(rss_doc(&item("D", "http://dl/d.nzb", None, 1))),
    );

    let task = r.svc.spawn().expect("first spawn");
    assert!(r.svc.spawn().is_none(), "only one loop");
    r.svc.run_now(None);
    wait_for(|| {
        (r.store.rss_has_feed("feed").unwrap() && r.store.rss_has_feed("second").unwrap())
            .then_some(())
    })
    .await;
    assert!(!r.store.rss_has_feed("disabled").unwrap());
    assert!(r.svc.next_run() > 0);

    // a single feed on demand, even a disabled one
    r.svc.run_now(Some("disabled"));
    wait_for(|| r.store.rss_has_feed("disabled").unwrap().then_some(())).await;
    task.stop().await;
}

#[tokio::test]
async fn background_scan_is_skipped_while_paused_all() {
    let r = rig_with(RssOptions {
        initial_delay: Some(Duration::from_secs(3600)),
        feed_gap: Duration::from_millis(1),
    })
    .await;
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item("A", "http://dl/a.nzb", None, 1))),
    );
    r.control.set_paused_all(true);
    let task = r.svc.spawn().unwrap();
    r.svc.run_now(None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(r.server.hits().is_empty());
    r.control.set_paused_all(false);
    r.svc.run_now(None);
    wait_for(|| r.store.rss_has_feed("feed").unwrap().then_some(())).await;
    task.stop().await;
}

#[tokio::test]
async fn rss_scan_schedule_replaces_the_interval() {
    let r = rig_with(RssOptions {
        initial_delay: Some(Duration::from_millis(50)),
        feed_gap: Duration::from_millis(1),
    })
    .await;
    r.cell
        .update(|c| c.misc.schedlines = vec!["1 0 3 * rss_scan".into()]);
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item("A", "http://dl/a.nzb", None, 1))),
    );
    let task = r.svc.spawn().unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert!(r.server.hits().is_empty(), "interval scanning is off");
    assert_eq!(r.svc.next_run(), 0);
    task.stop().await;
}

#[tokio::test]
async fn failed_handover_is_not_marked_downloaded_and_is_retried() {
    use std::sync::atomic::Ordering::SeqCst;
    let r = rig().await;
    r.server.set(
        "/feed.xml",
        Resp::ok(rss_doc(&item("Seed", "http://dl/seed.nzb", None, 1))),
    );
    r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    let doc = [
        item("Seed", "http://dl/seed.nzb", None, 1),
        item("New", "http://dl/new.nzb", None, 1),
    ]
    .concat();
    r.server.set("/feed.xml", Resp::ok(rss_doc(&doc)));
    r.sink.fail.store(true, SeqCst);
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert!(rep.downloaded.is_empty());
    let it = find(&r.store, "http://dl/new.nzb");
    assert_ne!(it.state, RssState::Downloaded);
    assert!(it.downloaded_at.is_none());
    // the next scan tries again and succeeds
    r.sink.fail.store(false, SeqCst);
    let rep = r.svc.process_feed("feed", ProcessOptions::SCHEDULED).await;
    assert_eq!(rep.downloaded, ["New"]);
    assert_eq!(
        find(&r.store, "http://dl/new.nzb").state,
        RssState::Downloaded
    );
}

#[tokio::test]
async fn gzip_feeds_are_decoded_and_oversized_ones_rejected() {
    use std::io::Write;
    let r = rig().await;
    let gz = |s: &str| {
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(s.as_bytes()).unwrap();
        enc.finish().unwrap()
    };
    r.server.set(
        "/feed.xml",
        Resp::ok(gz(&rss_doc(&item("Zipped", "http://dl/z.nzb", None, 1))))
            .header("Content-Encoding", "gzip"),
    );
    let rep = r.svc.process_feed("feed", ProcessOptions::PREVIEW).await;
    assert!(rep.errors.is_empty(), "{rep:?}");
    assert!(
        r.store
            .rss_get("feed", "http://dl/z.nzb")
            .unwrap()
            .is_some()
    );
    assert!(r.server.hits_for("/feed.xml")[0].headers["accept-encoding"].contains("gzip"));

    // 11 MiB of padding is too large, plain and compressed
    let big = rss_doc(&format!(
        "{}<!--{}-->",
        item("Big", "http://dl/b.nzb", None, 1),
        "x".repeat(11 * 1024 * 1024)
    ));
    r.server.set("/feed.xml", Resp::ok(big.clone()));
    let rep = r.svc.process_feed("feed", ProcessOptions::PREVIEW).await;
    assert!(rep.errors[0].contains("too large"), "{rep:?}");
    r.server.set(
        "/feed.xml",
        Resp::ok(gz(&big)).header("Content-Encoding", "gzip"),
    );
    let rep = r.svc.process_feed("feed", ProcessOptions::PREVIEW).await;
    assert!(rep.errors[0].contains("too large"), "{rep:?}");
}
