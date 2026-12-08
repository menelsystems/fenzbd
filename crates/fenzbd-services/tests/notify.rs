#![allow(clippy::unwrap_used, clippy::expect_used)]
//! Notifications: routing rules, push services against a local server, SMTP against a sink.

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use chrono::NaiveDate;
use common::smtp::{SmtpSink, smtp_sink};
use common::{Resp, TestServer, wait_for};
use fenzbd_config::Config;
use fenzbd_core::{Event, JobStatus, NzoId};
use fenzbd_services::notify::{EndJobReport, Endpoints, Notifier, NotifyKind, TestKind};
use fenzbd_services::{ConfigCell, FakeClock};
use tokio::sync::broadcast;

struct Rig {
    server: TestServer,
    cell: ConfigCell,
    clock: Arc<FakeClock>,
    notifier: Arc<Notifier>,
}

async fn rig(setup: impl FnOnce(&mut Config, &TestServer)) -> Rig {
    let server = TestServer::start().await;
    for p in ["/prowl", "/pushover", "/pushbullet", "/hook", "/notify/tok"] {
        server.set(p, Resp::ok("ok"));
    }
    let mut cfg = Config::default();
    setup(&mut cfg, &server);
    let cell = ConfigCell::new(cfg);
    let clock = Arc::new(FakeClock::new(
        NaiveDate::from_ymd_opt(2026, 1, 5)
            .unwrap()
            .and_hms_opt(12, 0, 0)
            .unwrap(),
    ));
    let notifier = Arc::new(
        Notifier::with_endpoints(
            cell.source(),
            clock.clone(),
            Endpoints {
                prowl: server.url("/prowl"),
                pushover: server.url("/pushover"),
                pushbullet: server.url("/pushbullet"),
            },
        )
        .danger_allow_plaintext_smtp_auth(),
    );
    Rig {
        server,
        cell,
        clock,
        notifier,
    }
}

fn finished(status: JobStatus, cat: &str) -> Event {
    Event::JobFinished {
        nzo_id: NzoId::new("SABnzbd_nzo_x"),
        name: "My.Job".into(),
        category: cat.into(),
        status,
        fail_message: String::new(),
    }
}

fn query(path: &str) -> BTreeMap<String, String> {
    url::form_urlencoded::parse(path.split_once('?').map_or("", |(_, q)| q).as_bytes())
        .into_owned()
        .collect()
}

fn form(body: &[u8]) -> BTreeMap<String, String> {
    url::form_urlencoded::parse(body).into_owned().collect()
}

#[tokio::test]
async fn prowl_follows_priority_thresholds() {
    let r = rig(|c, _| {
        c.prowl.prowl_enable = true;
        c.prowl.prowl_apikey = "KEY".into();
    })
    .await;
    // complete: default prio 0 -> sent
    r.notifier
        .handle_event(&finished(JobStatus::Completed, "tv"))
        .await;
    // failed prio 1 -> sent with priority 1
    r.notifier
        .handle_event(&finished(JobStatus::Failed, "tv"))
        .await;
    // startup is -3 -> not sent
    r.notifier.handle_event(&Event::Startup).await;
    let hits = r.server.hits();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].method, "GET");
    let q = query(&hits[0].path);
    assert_eq!(q["apikey"], "KEY");
    assert_eq!(q["application"], "SABnzbd");
    assert_eq!(q["event"], "Job finished");
    assert_eq!(q["description"], "My.Job");
    assert_eq!(q["priority"], "0");
    let q = query(&hits[1].path);
    assert_eq!(
        (q["event"].as_str(), q["priority"].as_str()),
        ("Job failed", "1")
    );
}

#[tokio::test]
async fn pushover_priorities_and_emergency_fields() {
    let r = rig(|c, _| {
        c.pushover.pushover_enable = true;
        c.pushover.pushover_token = "TOK".into();
        c.pushover.pushover_userkey = "USER".into();
        c.pushover.pushover_device = "phone".into();
        c.pushover.pushover_prio_disk_full = 2;
        c.pushover.pushover_emergency_retry = 30;
        c.pushover.pushover_emergency_expire = 600;
    })
    .await;
    r.notifier
        .handle_event(&finished(JobStatus::Completed, ""))
        .await;
    r.notifier.handle_event(&Event::DiskFull).await;
    r.notifier.handle_event(&Event::Startup).await; // -3: off
    r.notifier.handle_event(&Event::QueueFinished).await; // -3: off
    let hits = r.server.hits();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].method, "POST");
    assert_eq!(
        hits[0].headers["content-type"],
        "application/x-www-form-urlencoded"
    );
    let f = form(&hits[0].body);
    assert_eq!(f["token"], "TOK");
    assert_eq!(f["user"], "USER");
    assert_eq!(f["device"], "phone");
    assert_eq!(f["title"], "Job finished");
    assert_eq!(f["message"], "My.Job");
    assert_eq!(f["priority"], "-1");
    assert!(!f.contains_key("retry"));
    let f = form(&hits[1].body);
    assert_eq!(f["priority"], "2");
    assert_eq!((f["retry"].as_str(), f["expire"].as_str()), ("30", "600"));
}

#[tokio::test]
async fn pushbullet_uses_boolean_class_options() {
    let r = rig(|c, _| {
        c.pushbullet.pushbullet_enable = true;
        c.pushbullet.pushbullet_apikey = "PB".into();
        c.pushbullet.pushbullet_device = "dev1".into();
    })
    .await;
    r.notifier
        .handle_event(&finished(JobStatus::Completed, ""))
        .await;
    r.notifier
        .handle_event(&Event::JobAdded {
            nzo_id: NzoId::new("x"),
            name: "n".into(),
            category: String::new(),
        })
        .await; // download: false by default
    let hits = r.server.hits();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].headers["authorization"], "Bearer PB");
    let body: serde_json::Value = serde_json::from_slice(&hits[0].body).unwrap();
    assert_eq!(body["type"], "note");
    assert_eq!(body["device"], "dev1");
    assert_eq!(body["title"], "SABnzbd: Job finished");
    assert_eq!(body["body"], "My.Job");
}

#[tokio::test]
async fn category_filter_applies_per_notifier() {
    let r = rig(|c, _| {
        c.pushover.pushover_enable = true;
        c.pushover.pushover_token = "T".into();
        c.pushover.pushover_userkey = "U".into();
        c.pushover.pushover_cats = vec!["tv".into()];
    })
    .await;
    r.notifier
        .handle_event(&finished(JobStatus::Completed, "movies"))
        .await;
    assert!(r.server.hits().is_empty());
    r.notifier
        .handle_event(&finished(JobStatus::Completed, "tv"))
        .await;
    assert_eq!(r.server.hits().len(), 1);
    // events without a category always pass
    r.notifier.handle_event(&Event::DiskFull).await;
    assert_eq!(r.server.hits().len(), 2);
}

#[tokio::test]
async fn disabled_or_unconfigured_notifiers_stay_quiet() {
    let r = rig(|c, _| {
        c.prowl.prowl_apikey = "KEY".into(); // not enabled
        c.pushover.pushover_enable = true; // no token
        c.pushbullet.pushbullet_enable = true; // no key
        c.nscript.nscript_enable = true; // no script
    })
    .await;
    r.notifier
        .handle_event(&finished(JobStatus::Completed, ""))
        .await;
    assert!(r.server.hits().is_empty());
}

#[tokio::test]
async fn apprise_targets_and_per_type_enables() {
    let r = rig(|c, s| {
        c.apprise.apprise_enable = true;
        c.apprise.apprise_urls = format!("json://{}/hook\napprise://{}/tok", s.addr, s.addr).into();
    })
    .await;
    // startup is disabled by default
    r.notifier.handle_event(&Event::Startup).await;
    assert!(r.server.hits().is_empty());

    r.notifier
        .handle_event(&finished(JobStatus::Completed, ""))
        .await;
    let hits = r.server.hits();
    assert_eq!(hits.len(), 2);
    let json: serde_json::Value = serde_json::from_slice(&hits[0].body).unwrap();
    assert_eq!(hits[0].path, "/hook");
    assert_eq!(json["version"], "1.0");
    assert_eq!(json["title"], "Download Completed");
    assert_eq!(json["message"], "My.Job");
    assert_eq!(json["type"], "success");
    let api: serde_json::Value = serde_json::from_slice(&hits[1].body).unwrap();
    assert_eq!(hits[1].path, "/notify/tok");
    assert_eq!(api["body"], "My.Job");
    assert_eq!(api["format"], "text");
    assert_eq!(api["type"], "success");

    // failures map to the failure type
    r.notifier
        .handle_event(&finished(JobStatus::Failed, ""))
        .await;
    let last: serde_json::Value =
        serde_json::from_slice(&r.server.hits().last().unwrap().body).unwrap();
    assert_eq!(last["type"], "failure");
}

#[tokio::test]
async fn apprise_target_override_wins_over_the_global_list() {
    let r = rig(|c, s| {
        c.apprise.apprise_enable = true;
        c.apprise.apprise_urls = format!("json://{}/hook", s.addr).into();
        c.apprise.apprise_target_other = format!("json://{}/other", s.addr);
    })
    .await;
    r.server.set("/other", Resp::ok("ok"));
    r.notifier.notify(NotifyKind::Other, "t", "m", None).await;
    let hits = r.server.hits();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].path, "/other");

    // enabling a normally-off type
    r.cell
        .update(|c| c.apprise.apprise_target_startup_enable = true);
    r.notifier.handle_event(&Event::Startup).await;
    assert_eq!(r.server.hits().last().unwrap().path, "/hook");

    // type enabled but no URLs anywhere: nothing happens, no panic
    r.cell.update(|c| {
        c.apprise.apprise_urls = "".into();
        c.apprise.apprise_target_other = String::new();
    });
    let before = r.server.hits().len();
    r.notifier.notify(NotifyKind::Other, "t", "m", None).await;
    assert_eq!(r.server.hits().len(), before);
}

#[tokio::test]
async fn warnings_and_errors_are_deduplicated_for_a_minute() {
    let r = rig(|c, s| {
        c.apprise.apprise_enable = true;
        c.apprise.apprise_urls = format!("json://{}/hook", s.addr).into();
        c.apprise.apprise_target_warning_enable = true;
        c.apprise.apprise_target_error_enable = true;
    })
    .await;
    let w = Event::Warning("disk is slow".into());
    r.notifier.handle_event(&w).await;
    r.notifier.handle_event(&w).await;
    assert_eq!(r.server.hits().len(), 1);
    r.notifier
        .handle_event(&Event::Error("disk is slow".into()))
        .await;
    assert_eq!(r.server.hits().len(), 2, "different kind, own window");
    r.notifier
        .handle_event(&Event::Warning("other text".into()))
        .await;
    assert_eq!(r.server.hits().len(), 3);
    r.clock.set(
        NaiveDate::from_ymd_opt(2026, 1, 5)
            .unwrap()
            .and_hms_opt(12, 1, 1)
            .unwrap(),
    );
    r.notifier.handle_event(&w).await;
    assert_eq!(r.server.hits().len(), 4, "window expired");
}

#[tokio::test]
async fn event_loop_reads_the_broadcast_channel() {
    let r = rig(|c, _| {
        c.prowl.prowl_enable = true;
        c.prowl.prowl_apikey = "K".into();
    })
    .await;
    let (tx, rx) = broadcast::channel(16);
    let task = r.notifier.spawn(rx);
    tx.send(finished(JobStatus::Completed, "tv")).unwrap();
    wait_for(|| (!r.server.hits().is_empty()).then_some(())).await;
    task.stop().await;
}

#[cfg(unix)]
mod script {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn install(dir: &std::path::Path, body: &str) {
        let p = dir.join("notify.sh");
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[tokio::test]
    async fn script_gets_the_notification_in_its_environment() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.txt");
        install(
            dir.path(),
            &format!(
                "echo \"$SAB_NOTIFICATION_TYPE|$SAB_NOTIFICATION_TITLE|$SAB_NOTIFICATION_MESSAGE|$SAB_NOTIFICATION_PARAMETERS|$SAB_VERSION\" > {}",
                out.display()
            ),
        );
        let r = rig(|c, _| {
            c.misc.script_dir = dir.path().to_path_buf();
            c.nscript.nscript_enable = true;
            c.nscript.nscript_script = "notify.sh".into();
            c.nscript.nscript_parameters = "-x".into();
        })
        .await;
        r.notifier
            .handle_event(&finished(JobStatus::Completed, ""))
            .await;
        let text = wait_for(|| std::fs::read_to_string(&out).ok()).await;
        assert!(
            text.starts_with("complete|SABnzbd: Job finished|My.Job|-x|"),
            "{text}"
        );
    }

    #[tokio::test]
    async fn script_failures_are_reported_by_the_test_mode() {
        let dir = tempfile::tempdir().unwrap();
        install(dir.path(), "echo oops; exit 3");
        let r = rig(|c, _| {
            c.misc.script_dir = dir.path().to_path_buf();
        })
        .await;
        let mut ov = BTreeMap::new();
        ov.insert("nscript_script".to_owned(), "notify.sh".to_owned());
        let e = r.notifier.test(TestKind::Nscript, &ov).await.unwrap_err();
        assert_eq!(
            e.to_string(),
            "Script returned exit code 3 and output \"oops\n\""
        );

        install(dir.path(), "exit 0");
        assert_eq!(r.notifier.test(TestKind::Nscript, &ov).await.unwrap(), "");

        ov.insert("nscript_script".to_owned(), "missing.sh".to_owned());
        let e = r.notifier.test(TestKind::Nscript, &ov).await.unwrap_err();
        assert!(e.to_string().contains("does not exist"));
        ov.insert("nscript_script".to_owned(), "../evil.sh".to_owned());
        assert!(r.notifier.test(TestKind::Nscript, &ov).await.is_err());
    }
}

#[tokio::test]
async fn test_modes_force_one_notifier_with_posted_settings() {
    let r = rig(|_, _| {}).await;
    let ov = |pairs: &[(&str, &str)]| -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    };

    // missing data
    for kind in [
        TestKind::Prowl,
        TestKind::Pushover,
        TestKind::Pushbullet,
        TestKind::Apprise,
        TestKind::Nscript,
    ] {
        let e = r.notifier.test(kind, &ov(&[])).await.unwrap_err();
        assert_eq!(
            e.to_string(),
            "Cannot send, missing required data",
            "{kind:?}"
        );
    }

    // prowl: forced with priority 0 even though nothing is enabled
    assert_eq!(
        r.notifier
            .test(TestKind::Prowl, &ov(&[("prowl_apikey", "PK")]))
            .await
            .unwrap(),
        ""
    );
    let q = query(&r.server.hits().last().unwrap().path);
    assert_eq!(
        (
            q["apikey"].as_str(),
            q["priority"].as_str(),
            q["description"].as_str()
        ),
        ("PK", "0", "Test Notification")
    );

    // pushover: forced priority 1, needs token and user
    assert!(
        r.notifier
            .test(TestKind::Pushover, &ov(&[("pushover_token", "T")]))
            .await
            .is_err()
    );
    r.notifier
        .test(
            TestKind::Pushover,
            &ov(&[("pushover_token", "T"), ("pushover_userkey", "U")]),
        )
        .await
        .unwrap();
    let f = form(&r.server.hits().last().unwrap().body);
    assert_eq!(
        (f["priority"].as_str(), f["message"].as_str()),
        ("1", "Test Notification")
    );

    // pushbullet
    r.notifier
        .test(TestKind::Pushbullet, &ov(&[("pushbullet_apikey", "B")]))
        .await
        .unwrap();
    assert_eq!(r.server.hits().last().unwrap().path, "/pushbullet");

    // apprise: posted URLs, one of them unsupported -> error but the good one was still sent
    let urls = format!("json://{}/hook, pbul://creds", r.server.addr);
    let e = r
        .notifier
        .test(TestKind::Apprise, &ov(&[("apprise_urls", &urls)]))
        .await
        .unwrap_err();
    assert_eq!(
        e.to_string(),
        "Failed to send one or more Apprise Notifications"
    );
    assert_eq!(r.server.hits().last().unwrap().path, "/hook");

    // an unreachable push service reports the failure text
    let broken = Notifier::with_endpoints(
        r.cell.source(),
        r.clock.clone(),
        Endpoints {
            prowl: "http://127.0.0.1:1/prowl".into(),
            ..Endpoints::default()
        },
    );
    let e = broken
        .test(TestKind::Prowl, &ov(&[("prowl_apikey", "PK")]))
        .await
        .unwrap_err();
    assert_eq!(e.to_string(), "Failed to send Prowl message");

    // desktop notifiers are accepted
    for k in [
        TestKind::Windows,
        TestKind::NotificationCenter,
        TestKind::Osd,
    ] {
        assert_eq!(r.notifier.test(k, &ov(&[])).await.unwrap(), "");
    }
}

// ---- email -------------------------------------------------------------------------------

fn email_cfg(sink: &SmtpSink) -> impl FnOnce(&mut Config, &TestServer) + '_ {
    move |c, _| {
        c.misc.email_server = sink.server();
        c.misc.email_from = "sab@example.com".into();
        c.misc.email_to = vec!["alice@example.com".into(), "bob@example.com".into()];
    }
}

fn decode_subject(raw: &str) -> String {
    use base64::Engine as _;
    match raw
        .strip_prefix("=?utf-8?b?")
        .and_then(|s| s.strip_suffix("?="))
    {
        Some(b) => {
            String::from_utf8(base64::engine::general_purpose::STANDARD.decode(b).unwrap()).unwrap()
        }
        None => raw.to_owned(),
    }
}

#[tokio::test]
async fn smtp_dialogue_and_default_template_for_the_test_mail() {
    let sink = smtp_sink(None).await;
    let r = rig(email_cfg(&sink)).await;
    let mut ov = BTreeMap::new();
    ov.insert("email_to".to_owned(), "carol@example.com".to_owned());
    let res = r.notifier.test(TestKind::Email, &ov).await.unwrap();
    assert_eq!(res, "Email succeeded");

    let mails = sink.mails();
    assert_eq!(mails.len(), 1, "only the override recipient");
    let m = &mails[0];
    assert_eq!(m.from, "sab@example.com");
    assert_eq!(m.rcpt, ["carol@example.com"]);
    assert_eq!(m.header("To").unwrap(), "carol@example.com");
    assert_eq!(m.header("From").unwrap(), "sab@example.com");
    assert_eq!(
        decode_subject(&m.header("Subject").unwrap()),
        "SABnzbd has completed job I had a d\u{e9}ja vu"
    );
    assert_eq!(m.header("X-priority").unwrap(), "5");
    assert_eq!(m.header("Date").unwrap(), "Mon, 5 Jan 2026 12:00:00 +0000");
    assert_eq!(m.header("MIME-Version").unwrap(), "1.0");
    let body = m.body();
    assert!(body.starts_with("Hi,\r\n"), "{body:?}");
    assert!(
        body.contains("SABnzbd has downloaded \"I had a d\u{e9}ja vu\""),
        "{body}"
    );
    assert!(body.contains("Downloaded 123.0 MB"), "{body}");
    assert!(body.contains("Stage Download"), "{body}");
    assert!(body.contains("Download all ok"), "{body}");
    assert!(
        body.contains("Output from user script \"my_script\" (Exit code = 0):"),
        "{body}"
    );
    assert!(body.contains("Line 1\r\nLine 2"), "{body}");
    assert!(body.trim_end().ends_with("Enjoy!"), "{body}");
}

#[tokio::test]
async fn smtp_one_mail_per_recipient_and_auth() {
    let sink = smtp_sink(Some(("user", "secret"))).await;
    let r = rig(|c, s| {
        email_cfg(&sink)(c, s);
        c.misc.email_account = "user".into();
        c.misc.email_pwd = "secret".into();
    })
    .await;
    r.notifier
        .badfetch_mail("File not on server", "http://x/y.nzb")
        .await;
    let mails = sink.mails();
    assert_eq!(mails.len(), 2);
    assert_eq!(mails[0].rcpt, ["alice@example.com"]);
    assert_eq!(mails[1].rcpt, ["bob@example.com"]);
    assert_eq!(mails[0].auth, Some(("user".into(), "secret".into())));
    assert_eq!(
        mails[0].header("Subject").unwrap(),
        "SABnzbd failed to fetch an NZB"
    );
    let body = mails[0].body();
    assert!(
        body.contains("retrieve the NZB from http://x/y.nzb."),
        "{body}"
    );
    assert!(
        body.contains("The error message was: File not on server"),
        "{body}"
    );
}

#[tokio::test]
async fn smtp_failures_have_sabnzbds_messages() {
    // wrong password
    let sink = smtp_sink(Some(("user", "secret"))).await;
    let r = rig(|c, s| {
        email_cfg(&sink)(c, s);
        c.misc.email_account = "user".into();
        c.misc.email_pwd = "wrong".into();
    })
    .await;
    let e = r
        .notifier
        .test(TestKind::Email, &BTreeMap::new())
        .await
        .unwrap_err();
    assert_eq!(e.to_string(), "Failed to authenticate to mail server");
    assert!(sink.mails().is_empty());

    // password shown as stars in the test form means "use the stored one"
    let mut ov = BTreeMap::new();
    ov.insert("email_pwd".to_owned(), "******".to_owned());
    r.cell.update(|c| c.misc.email_pwd = "secret".into());
    assert_eq!(
        r.notifier.test(TestKind::Email, &ov).await.unwrap(),
        "Email succeeded"
    );

    // nothing listening
    let dead = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().to_string()
    };
    let mut ov = BTreeMap::new();
    ov.insert("email_server".to_owned(), dead);
    let e = r.notifier.test(TestKind::Email, &ov).await.unwrap_err();
    assert_eq!(e.to_string(), "Failed to connect to mail server");

    // missing settings
    let r = rig(|c, _| {
        c.misc.email_server = "127.0.0.1:1".into();
    })
    .await;
    let e = r
        .notifier
        .test(TestKind::Email, &BTreeMap::new())
        .await
        .unwrap_err();
    assert_eq!(e.to_string(), "No recipients given, no email sent");
    let mut ov = BTreeMap::new();
    ov.insert("email_to".to_owned(), "a@b.c".to_owned());
    let e = r.notifier.test(TestKind::Email, &ov).await.unwrap_err();
    assert_eq!(
        e.to_string(),
        "Cannot send, missing required data",
        "no sender configured"
    );
}

fn report(ok: bool, had_errors: bool, cat: &str) -> EndJobReport {
    EndJobReport {
        name: "Job.Name".into(),
        cat: Some(cat.into()),
        ok,
        had_errors,
        path: "/complete/Job.Name".into(),
        bytes: 5 * 1024 * 1024 * 1024,
        fail_msg: (!ok).then(|| "Unpacking failed, archive is damaged".into()),
        stages: vec![(
            "Repair".into(),
            vec!["Quick Check OK<br/>All files ok".into()],
        )],
        script: String::new(),
        script_output: String::new(),
        script_ret: 0,
    }
}

#[tokio::test]
async fn endjob_mail_honours_the_mode_and_category_filter() {
    let sink = smtp_sink(None).await;
    let r = rig(email_cfg(&sink)).await;
    r.cell
        .update(|c| c.misc.email_to = vec!["alice@example.com".into()]);

    // off
    assert!(
        r.notifier
            .endjob_mail(&report(true, false, "tv"))
            .await
            .is_none()
    );
    // always
    r.cell.update(|c| c.misc.email_endjob = 1);
    assert_eq!(
        r.notifier
            .endjob_mail(&report(true, false, "tv"))
            .await
            .as_deref(),
        Some("Email succeeded")
    );
    // only errors
    r.cell.update(|c| c.misc.email_endjob = 2);
    assert!(
        r.notifier
            .endjob_mail(&report(true, false, "tv"))
            .await
            .is_none()
    );
    assert!(
        r.notifier
            .endjob_mail(&report(true, true, "tv"))
            .await
            .is_some()
    );
    assert!(
        r.notifier
            .endjob_mail(&report(false, false, "tv"))
            .await
            .is_some()
    );
    // category filter
    r.cell.update(|c| c.misc.email_cats = vec!["movies".into()]);
    assert!(
        r.notifier
            .endjob_mail(&report(false, true, "tv"))
            .await
            .is_none()
    );
    assert!(
        r.notifier
            .endjob_mail(&report(false, true, "movies"))
            .await
            .is_some()
    );

    let mails = sink.mails();
    assert_eq!(mails.len(), 4);
    let failed = mails.last().unwrap();
    assert_eq!(
        failed.header("Subject").unwrap(),
        "SABnzbd has failed job Job.Name"
    );
    let body = failed.body();
    assert!(
        body.contains("SABnzbd has failed to download \"Job.Name\""),
        "{body}"
    );
    assert!(body.contains("Downloaded 5.0 GB"), "{body}");
    assert!(
        body.contains("Stage Failed"),
        "failure shown as first stage: {body}"
    );
    assert!(body.contains("Unpacking failed, archive is damaged"));
    assert!(body.contains("Quick Check OK"));
    assert!(body.contains("All files ok"), "<br/> is split into lines");
    assert!(body.trim_end().ends_with("Sorry!"));
}

#[tokio::test]
async fn rss_and_diskfull_mails() {
    let sink = smtp_sink(None).await;
    let r = rig(email_cfg(&sink)).await;
    r.notifier
        .rss_mail("My Feed", &["Title.One".into(), "Title.Two".into()])
        .await;
    let m = &sink.mails()[0];
    assert_eq!(
        m.header("Subject").unwrap(),
        "SABnzbd has added 2 jobs to the queue"
    );
    let body = m.body();
    assert!(
        body.contains("They are from RSS feed \"My Feed\"."),
        "{body}"
    );
    assert!(body.contains("Title.One") && body.contains("Title.Two"));

    // disk full: only with email_full
    sink.mails.lock().unwrap().clear();
    r.notifier.handle_event(&Event::DiskFull).await;
    assert!(sink.mails().is_empty());
    r.cell.update(|c| c.misc.email_full = true);
    r.notifier.handle_event(&Event::DiskFull).await;
    let mails = sink.mails();
    assert_eq!(mails.len(), 2);
    assert_eq!(
        mails[0].header("Subject").unwrap(),
        "SABnzbd reports Disk Full"
    );
    assert_eq!(
        mails[0].header("To").unwrap(),
        "alice@example.com, bob@example.com"
    );
    assert!(mails[0].body().contains("the disk is almost full"));
}

#[tokio::test]
async fn custom_template_directory_replaces_the_builtin_templates() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("badfetch-custom.tmpl"),
        "To: $to\nFrom: $from\nSubject: Custom failure for $url\n\nMessage: $msg\n<!--#if $msg == \"x\" #-->\nexactly x\n<!--#end if#-->\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("rss-custom.tmpl"),
        "To: $to\nSubject: rss\n\nbody\n",
    )
    .unwrap();
    let sink = smtp_sink(None).await;
    let r = rig(|c, s| {
        email_cfg(&sink)(c, s);
        c.misc.email_to = vec!["alice@example.com".into()];
        c.misc.email_dir = dir.path().to_path_buf();
    })
    .await;
    r.notifier.badfetch_mail("x", "http://u").await;
    let m = &sink.mails()[0];
    assert_eq!(m.header("Subject").unwrap(), "Custom failure for http://u");
    assert!(m.body().contains("Message: x\r\nexactly x"), "{}", m.body());
    assert!(m.header("X-priority").is_none());

    // a missing template for a prefix sends nothing
    sink.mails.lock().unwrap().clear();
    std::fs::remove_file(dir.path().join("rss-custom.tmpl")).unwrap();
    r.notifier.rss_mail("f", &["t".into()]).await;
    assert!(sink.mails().is_empty());
    tokio::time::sleep(Duration::from_millis(10)).await;
}

#[tokio::test]
async fn line_breaks_in_values_cannot_inject_headers() {
    let sink = smtp_sink(None).await;
    let r = rig(email_cfg(&sink)).await;
    r.cell.update(|c| {
        c.misc.email_endjob = 1;
        c.misc.email_to = vec!["alice@example.com".into()];
    });
    let mut rep = report(true, false, "tv");
    rep.name = "Job\r\nBcc: evil@example.com\n\nInjected body".into();
    rep.script = "s".into();
    rep.script_output = "line1\r\nline2".into();
    r.notifier.endjob_mail(&rep).await.unwrap();
    let m = &sink.mails()[0];
    assert!(m.header("Bcc").is_none(), "{}", m.data);
    let subject = m.header("Subject").unwrap();
    assert!(subject.contains("Job Bcc: evil@example.com"), "{subject}");
    let body = m.body();
    assert!(
        body.contains("line1\r\nline2"),
        "multi-line values survive in the body: {body}"
    );
    assert_eq!(m.data.matches("Subject:").count(), 1);
}

#[tokio::test]
async fn credentials_are_never_sent_over_plaintext() {
    let sink = smtp_sink(Some(("user", "secret"))).await;
    let r = rig(|c, s| {
        email_cfg(&sink)(c, s);
        c.misc.email_account = "user".into();
        c.misc.email_pwd = "secret".into();
    })
    .await;
    // a strict notifier (no test hook): the sink offers no STARTTLS, so nothing is sent
    let strict = Notifier::new(r.cell.source(), r.clock.clone());
    let e = strict
        .test(TestKind::Email, &BTreeMap::new())
        .await
        .unwrap_err();
    assert_eq!(e.to_string(), "Failed to initiate TLS connection");
    assert!(sink.mails().is_empty());
    // without credentials, plain delivery is still fine
    r.cell.update(|c| {
        c.misc.email_account = String::new();
        c.misc.email_pwd = "".into();
    });
    assert_eq!(
        strict
            .test(TestKind::Email, &BTreeMap::new())
            .await
            .unwrap(),
        "Email succeeded"
    );
}
