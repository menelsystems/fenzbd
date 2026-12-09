//! Integration tests for the store.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Instant;

use fenzbd_store::*;

fn set(idx: &[u16]) -> ServerSet {
    idx.iter().map(|&i| fenzbd_core::ServerIdx(i)).collect()
}

fn mem() -> Store {
    Store::open_in_memory().unwrap()
}

fn job_with_files(name: &str, files: usize, arts: u32) -> JobRecord {
    let mut j = JobRecord::new(name, 1_700_000_000);
    for f in 0..files {
        let articles = (1..=arts)
            .map(|n| ArticleRecord::new(n, format!("{name}-{f}-{n}@x"), 1000))
            .collect();
        let mut fr = FileRecord::new(format!("{name}.part{f}.rar"), articles);
        fr.subject = format!("subj {f}");
        j.files.push(fr);
    }
    j.bytes = j.files.iter().map(|f| f.bytes).sum();
    j
}

fn hist(id: &str, name: &str, status: JobStatus, completed: i64) -> HistoryRecord {
    let mut h = HistoryRecord::new(NzoId::new(id), name, status, completed);
    h.bytes = 1000;
    h
}

// ---- migrations / open -------------------------------------------------------------------

#[test]
fn migrations_from_empty_and_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sub/fenzbd.db");
    {
        let s = Store::open(&path).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        s.kv_set("a", "b").unwrap();
    }
    let s = Store::open(&path).unwrap();
    assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
    assert_eq!(s.kv_get("a").unwrap().as_deref(), Some("b"));
}

#[test]
fn newer_schema_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.db");
    drop(Store::open(&path).unwrap());
    ::rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(&format!("PRAGMA user_version = {}", SCHEMA_VERSION + 5))
        .unwrap();
    assert!(matches!(
        Store::open(&path),
        Err(Error::UnsupportedSchema { .. })
    ));
}

// ---- queue ----------------------------------------------------------------------------------

#[test]
fn insert_and_load_roundtrip() {
    let s = mem();
    let mut j = job_with_files("Job.A", 2, 3);
    j.password = Some("pw".into());
    j.category = Some("tv".into());
    j.priority = Priority::High;
    j.pp = PostProcessing::Unpack;
    j.meta.insert("title".into(), vec!["T".into()]);
    j.extra = serde_json::json!({"labels": ["DUPLICATE"]});
    j.nzb = Some(b"<nzb/>".to_vec());
    j.files[0].is_par2 = true;
    j.files[0].par2_set = Some("set".into());
    j.files[0].par2_vol = Some(7);
    let ids = s.insert_job(&j, InsertAt::Bottom).unwrap();
    assert_eq!(ids.len(), 2);

    let q = s.load_queue().unwrap();
    assert_eq!(q.len(), 1);
    let got = &q[0];
    assert_eq!(got.nzo_id, j.nzo_id);
    assert_eq!(got.password.as_deref(), Some("pw"));
    assert_eq!(got.priority, Priority::High);
    assert_eq!(got.pp, PostProcessing::Unpack);
    assert_eq!(got.meta["title"], vec!["T".to_string()]);
    assert_eq!(got.extra["labels"][0], "DUPLICATE");
    assert!(got.nzb.is_none());
    assert_eq!(
        s.job_nzb(&j.nzo_id).unwrap().as_deref(),
        Some(&b"<nzb/>"[..])
    );
    assert_eq!(got.files.len(), 2);
    assert_eq!(got.files[0].id, ids[0]);
    assert!(got.files[0].is_par2);
    assert_eq!(got.files[0].par2_vol, Some(7));
    assert_eq!(got.files[0].articles.len(), 3);
    assert_eq!(got.files[0].articles[1].message_id, "Job.A-0-2@x");
    assert_eq!(got.files[0].bytes, 3000);
    assert_eq!(s.get_job(&j.nzo_id).unwrap().unwrap(), *got);
    assert!(s.get_job(&NzoId::new("nope")).unwrap().is_none());
}

#[test]
fn article_progress_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("q.db");
    let j = job_with_files("J", 2, 4);
    let ids;
    {
        let s = Store::open(&path).unwrap();
        ids = s.insert_job(&j, InsertAt::Bottom).unwrap();
        s.mark_articles_done(&[
            ArticleRef {
                file: ids[0],
                number: 1,
            },
            ArticleRef {
                file: ids[0],
                number: 2,
            },
        ])
        .unwrap();
        s.mark_articles_state(
            &[ArticleRef {
                file: ids[1],
                number: 4,
            }],
            ArticleState::Failed,
        )
        .unwrap();
        let key = |file: FileId, number| ArticleRef { file, number };
        s.record_tried_servers(&[
            (key(ids[1], 1), set(&[0, 5, 63, 64, 127, 500])), // 500 is dropped with a warning
            (key(ids[1], 2), ServerSet::new()),
        ])
        .unwrap();
        s.apply_progress(&ProgressBatch {
            articles: vec![],
            files: vec![(ids[0], 2000)],
            jobs: vec![JobProgress {
                nzo_id: j.nzo_id.clone(),
                bytes_downloaded: 2000,
                bytes_tried: 3000,
                bytes_missing: 1000,
            }],
        })
        .unwrap();
    }
    let s = Store::open(&path).unwrap();
    let q = s.load_queue().unwrap();
    let job = &q[0];
    assert_eq!(job.bytes_downloaded, 2000);
    assert_eq!(job.bytes_missing, 1000);
    assert_eq!(job.files[0].bytes_left, 2000);
    let nums: Vec<u32> = job.files[0].articles.iter().map(|a| a.number).collect();
    assert_eq!(nums, vec![3, 4]);
    let nums: Vec<u32> = job.files[1].articles.iter().map(|a| a.number).collect();
    assert_eq!(nums, vec![1, 2, 3, 4]); // failed #4 is loaded, with its state
    assert_eq!(job.files[1].articles[3].state, ArticleState::Failed);
    assert_eq!(job.files[1].articles[0].state, ArticleState::Pending);
    let a1 = &job.files[1].articles[0];
    assert_eq!(a1.tried_servers, set(&[0, 5, 63, 64, 127]));
    assert!(job.files[1].articles[1].tried_servers.is_empty());
    assert_eq!(s.article_counts(&j.nzo_id).unwrap(), (5, 2, 1));

    s.reset_tried_servers(&j.nzo_id).unwrap();
    assert!(
        s.load_queue().unwrap()[0].files[1].articles[0]
            .tried_servers
            .is_empty()
    );
}

#[test]
fn finish_file_drops_articles() {
    let s = mem();
    let j = job_with_files("J", 1, 5);
    let ids = s.insert_job(&j, InsertAt::Bottom).unwrap();
    s.finish_file(ids[0], Some(0xDEADBEEF), Some(&[1, 2, 3]))
        .unwrap();
    let f = &s.load_queue().unwrap()[0].files[0];
    assert_eq!(f.state, FileState::Done);
    assert_eq!(f.crc32, Some(0xDEADBEEF));
    assert_eq!(f.md5_16k.as_deref(), Some(&[1u8, 2, 3][..]));
    assert_eq!(f.bytes_left, 0);
    assert!(f.articles.is_empty());
    assert_eq!(s.article_counts(&j.nzo_id).unwrap(), (0, 0, 0));
}

#[test]
fn update_and_remove_job_cascades() {
    let s = mem();
    let mut j = job_with_files("J", 2, 2);
    s.insert_job(&j, InsertAt::Bottom).unwrap();
    j.status = JobStatus::Paused;
    j.name = "Renamed".into();
    j.download_path = Some("/tmp/inc/Renamed".into());
    assert!(s.update_job(&j).unwrap());
    let got = s.get_job(&j.nzo_id).unwrap().unwrap();
    assert_eq!(got.status, JobStatus::Paused);
    assert_eq!(got.name, "Renamed");
    assert_eq!(
        got.download_path.as_deref(),
        Some(std::path::Path::new("/tmp/inc/Renamed"))
    );
    assert!(s.set_job_status(&j.nzo_id, JobStatus::Queued).unwrap());

    let mut f = got.files[0].clone();
    f.filename = "new.rar".into();
    f.filename_checked = true;
    f.obfuscated_name = Some("abc".into());
    assert!(s.update_file(&f).unwrap());
    let f2 = &s.get_job(&j.nzo_id).unwrap().unwrap().files[0];
    assert_eq!(f2.filename, "new.rar");
    assert!(f2.filename_checked);

    assert!(s.remove_job(&j.nzo_id).unwrap());
    assert!(!s.remove_job(&j.nzo_id).unwrap());
    assert!(s.load_queue().unwrap().is_empty());
    assert_eq!(s.article_counts(&j.nzo_id).unwrap(), (0, 0, 0));
    // cascade: no orphan files/articles left behind
    let j2 = job_with_files("K", 1, 1);
    s.insert_job(&j2, InsertAt::Bottom).unwrap();
    assert_eq!(s.article_counts(&j2.nzo_id).unwrap().0, 1);
}

#[test]
fn add_files_and_file_order() {
    let s = mem();
    let j = job_with_files("J", 3, 1);
    let ids = s.insert_job(&j, InsertAt::Bottom).unwrap();
    let extra = job_with_files("X", 1, 2).files;
    let new_ids = s.add_files(&j.nzo_id, &extra).unwrap();
    s.set_file_order(&j.nzo_id, &[ids[2], new_ids[0], FileId(9999)])
        .unwrap();
    let order: Vec<FileId> = s
        .get_job(&j.nzo_id)
        .unwrap()
        .unwrap()
        .files
        .iter()
        .map(|f| f.id)
        .collect();
    assert_eq!(order, vec![ids[2], new_ids[0], ids[0], ids[1]]);
}

fn names(s: &Store) -> Vec<String> {
    s.job_order()
        .unwrap()
        .iter()
        .map(|i| s.get_job(i).unwrap().unwrap().name)
        .collect()
}

#[test]
fn ordering_insert_move_swap() {
    let s = mem();
    let mk = |n: &str, p: Priority| {
        let mut j = job_with_files(n, 0, 0);
        j.priority = p;
        j
    };
    let (a, b, c, d) = (
        mk("a", Priority::Normal),
        mk("b", Priority::Low),
        mk("c", Priority::High),
        mk("d", Priority::Normal),
    );
    s.insert_job(&a, InsertAt::Bottom).unwrap();
    s.insert_job(&b, InsertAt::Bottom).unwrap();
    s.insert_job(&c, InsertAt::Top).unwrap();
    s.insert_job(&d, InsertAt::Index(1)).unwrap();
    assert_eq!(names(&s), ["c", "d", "a", "b"]);

    assert_eq!(s.move_job(&b.nzo_id, 0).unwrap(), Some(0));
    assert_eq!(names(&s), ["b", "c", "d", "a"]);
    assert_eq!(s.move_job(&b.nzo_id, 99).unwrap(), Some(3));
    assert_eq!(names(&s), ["c", "d", "a", "b"]);
    assert_eq!(s.move_job(&NzoId::new("zzz"), 0).unwrap(), None);

    assert!(s.swap_jobs(&c.nzo_id, &b.nzo_id).unwrap());
    assert_eq!(names(&s), ["b", "d", "a", "c"]);
    assert!(!s.swap_jobs(&c.nzo_id, &NzoId::new("zzz")).unwrap());

    // priority: c(High) first; then b(Low)? no: Normal d,a keep relative order, Low last.
    s.sort_jobs_by_priority().unwrap();
    assert_eq!(names(&s), ["c", "d", "a", "b"]);

    // removal leaves a consistent order; inserting at bottom still goes last
    s.remove_job(&d.nzo_id).unwrap();
    s.insert_job(&mk("e", Priority::Normal), InsertAt::Bottom)
        .unwrap();
    assert_eq!(names(&s), ["c", "a", "b", "e"]);
    assert_eq!(s.job_count().unwrap(), 4);
}

#[test]
fn bulk_insert_100k_articles_is_fast() {
    let s = mem();
    let j = job_with_files("Big", 100, 1000); // 100k articles
    let t = Instant::now();
    s.insert_job(&j, InsertAt::Bottom).unwrap();
    let ins = t.elapsed();
    assert!(ins.as_secs_f64() < 2.0, "insert took {ins:?}");

    let t = Instant::now();
    let q = s.load_queue().unwrap();
    let load = t.elapsed();
    assert_eq!(
        q[0].files.iter().map(|f| f.articles.len()).sum::<usize>(),
        100_000
    );
    assert!(load.as_secs_f64() < 2.0, "load took {load:?}");

    // batched completion
    let keys: Vec<ArticleRef> = q[0].files[..50]
        .iter()
        .flat_map(|f| {
            f.articles.iter().map(|a| ArticleRef {
                file: f.id,
                number: a.number,
            })
        })
        .collect();
    let t = Instant::now();
    s.mark_articles_done(&keys).unwrap();
    assert!(t.elapsed().as_secs_f64() < 2.0);
    assert_eq!(s.article_counts(&j.nzo_id).unwrap(), (50_000, 50_000, 0));
}

#[test]
fn failed_insert_rolls_back_everything() {
    let s = mem();
    s.insert_job(&job_with_files("Keep", 1, 2), InsertAt::Bottom)
        .unwrap();
    let mut bad = job_with_files("Bad", 2, 3);
    // Duplicate article number in the second file violates the primary key mid-insert.
    bad.files[1].articles[2].number = 1;
    assert!(s.insert_job(&bad, InsertAt::Top).is_err());
    assert_eq!(names(&s), ["Keep"]);
    assert!(s.get_job(&bad.nzo_id).unwrap().is_none());
    // The position shift of the Top insert was rolled back too.
    let q = s.load_queue().unwrap();
    assert_eq!(q.len(), 1);
    // Store still usable afterwards.
    s.insert_job(&job_with_files("After", 1, 1), InsertAt::Bottom)
        .unwrap();
    assert_eq!(names(&s), ["Keep", "After"]);
}

#[test]
fn finish_job_is_atomic_move_to_history() {
    let s = mem();
    let j = job_with_files("J", 1, 2);
    s.insert_job(&j, InsertAt::Bottom).unwrap();
    let h = hist(j.nzo_id.as_str(), "J", JobStatus::Completed, 10);
    s.finish_job(&j.nzo_id, &h).unwrap();
    assert!(s.get_job(&j.nzo_id).unwrap().is_none());
    assert_eq!(s.history_get(&j.nzo_id).unwrap().unwrap().name, "J");
}

// ---- history --------------------------------------------------------------------------------

#[test]
fn convert_search_semantics() {
    assert_eq!(convert_search(None), "%%");
    assert_eq!(convert_search(Some("")), "%%");
    assert_eq!(convert_search(Some("abc")), "%abc%");
    assert_eq!(convert_search(Some("a b*c")), "%a%b%c%");
    assert_eq!(convert_search(Some("^abc")), "abc%");
    assert_eq!(convert_search(Some("abc$")), "%abc");
    assert_eq!(convert_search(Some("^a^bc$")), "abc$%"); // `^` wins; all `^` removed, `$` kept
}

fn seeded_history() -> Store {
    let s = mem();
    let mut a = hist("n1", "Show.S01E01.720p", JobStatus::Completed, 100);
    a.category = Some("tv".into());
    let mut b = hist("n2", "Show.S01E02.720p", JobStatus::Failed, 200);
    b.category = Some("tv".into());
    b.path = "/inc/b".into();
    let mut c = hist("n3", "Movie.2020.1080p", JobStatus::Completed, 300);
    c.category = Some("*".into());
    let mut d = hist("n4", "Old.Thing", JobStatus::Completed, 50);
    d.archive = true;
    for h in [&a, &b, &c, &d] {
        s.history_add(h).unwrap();
    }
    s
}

#[test]
fn history_listing_and_filters() {
    let s = seeded_history();
    let (rows, total) = s.history(&HistoryQuery::default()).unwrap();
    assert_eq!(total, 3);
    let ids: Vec<_> = rows.iter().map(|r| r.nzo_id.as_str()).collect();
    assert_eq!(ids, ["n3", "n2", "n1"]); // newest first, archived hidden

    let (rows, total) = s
        .history(&HistoryQuery {
            start: 1,
            limit: Some(1),
            ..Default::default()
        })
        .unwrap();
    assert_eq!((rows.len(), total), (1, 3));
    assert_eq!(rows[0].nzo_id.as_str(), "n2");
    // limit 0 = unlimited
    assert_eq!(
        s.history(&HistoryQuery {
            limit: Some(0),
            ..Default::default()
        })
        .unwrap()
        .0
        .len(),
        3
    );

    let q = |f: &dyn Fn(&mut HistoryQuery)| {
        let mut q = HistoryQuery::default();
        f(&mut q);
        let (r, t) = s.history(&q).unwrap();
        (
            r.iter().map(|x| x.nzo_id.to_string()).collect::<Vec<_>>(),
            t,
        )
    };
    assert_eq!(q(&|q| q.search = Some("show".into())).1, 2);
    assert_eq!(q(&|q| q.search = Some("^movie".into())).0, ["n3"]);
    assert_eq!(q(&|q| q.search = Some("720p$".into())).1, 2);
    assert_eq!(q(&|q| q.search = Some("s01e01 720p".into())).0, ["n1"]);
    assert_eq!(q(&|q| q.search = Some("movie*1080".into())).0, ["n3"]);
    assert_eq!(q(&|q| q.search = Some("^1080".into())).1, 0);
    assert_eq!(q(&|q| q.categories = vec!["tv".into()]).1, 2);
    assert_eq!(q(&|q| q.categories = vec!["Default".into()]).0, ["n3"]);
    assert_eq!(
        q(&|q| q.categories = vec!["tv".into(), "Default".into()]).1,
        3
    );
    assert_eq!(q(&|q| q.failed_only = true).0, ["n2"]);
    assert_eq!(q(&|q| q.statuses = vec![JobStatus::Completed]).1, 2);
    // failed_only overrides statuses
    assert_eq!(
        q(&|q| {
            q.failed_only = true;
            q.statuses = vec![JobStatus::Completed];
        })
        .0,
        ["n2"]
    );
    assert_eq!(
        q(&|q| q.nzo_ids = vec![NzoId::new("n1"), NzoId::new("n3")]).1,
        2
    );
    assert_eq!(q(&|q| q.archive = true).0, ["n4"]);
    // LIKE is case-insensitive for ASCII, `_` is a wildcard like in sabnzbd
    assert_eq!(q(&|q| q.search = Some("SHOW.S01E0_".into())).1, 2);
}

#[test]
fn history_roundtrips_all_fields() {
    let s = mem();
    let mut h = hist("n1", "N", JobStatus::Failed, 5);
    h.nzb_name = "N.nzb".into();
    h.category = Some("c".into());
    h.pp = PostProcessing::Repair;
    h.script = Some("s.sh".into());
    h.report = "future".into();
    h.url = Some("http://x".into());
    h.storage = "/done/N".into();
    h.path = "/inc/N".into();
    h.script_line = "ok".into();
    h.download_time = 12;
    h.postproc_time = 34;
    h.stage_log = vec![
        StageLog {
            name: "Script".into(),
            actions: vec!["a".into()],
        },
        StageLog {
            name: "Download".into(),
            actions: vec!["b".into(), "c".into()],
        },
    ];
    h.downloaded = 777;
    h.fail_message = "boom".into();
    h.url_info = "info".into();
    h.bytes = 888;
    h.md5sum = Some("abc".into());
    h.password = Some("pw".into());
    h.duplicate_key = Some("show/1/2".into());
    h.time_added = 4;
    s.history_add(&h).unwrap();
    let got = s.history_get(&NzoId::new("n1")).unwrap().unwrap();
    assert_eq!(got, h);
    assert_eq!(got.sorted_stage_log()[0].name, "Download");
    // replace on same nzo_id
    h.status = JobStatus::Completed;
    s.history_add(&h).unwrap();
    assert_eq!(s.history(&HistoryQuery::default()).unwrap().1, 1);
    assert_eq!(
        s.history_get(&NzoId::new("n1")).unwrap().unwrap().status,
        JobStatus::Completed
    );
}

#[test]
fn stage_log_text_format() {
    let mut h = hist("n", "n", JobStatus::Completed, 1);
    h.stage_log = vec![
        StageLog {
            name: "Download".into(),
            actions: vec!["a".into(), "b".into()],
        },
        StageLog {
            name: "Repair".into(),
            actions: vec!["c".into()],
        },
    ];
    let t = h.stage_log_text();
    assert_eq!(t, "Download:::a;b\r\nRepair:::c");
    assert_eq!(HistoryRecord::parse_stage_log_text(&t), h.stage_log);
    // malformed entries (wrong number of ":::" parts) are skipped
    let parsed = HistoryRecord::parse_stage_log_text("bad\r\nx:::y:::z\r\nOk:::1");
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].name, "Ok");
}

#[test]
fn history_delete_archive_purge() {
    let s = seeded_history();
    // archive specific
    assert_eq!(
        s.history_archive(&[NzoId::new("n1"), NzoId::new("nope")])
            .unwrap(),
        1
    );
    assert_eq!(s.history(&HistoryQuery::default()).unwrap().1, 2);
    assert_eq!(
        s.history(&HistoryQuery {
            archive: true,
            ..Default::default()
        })
        .unwrap()
        .1,
        2
    );
    // delete specific
    assert_eq!(s.history_delete(&[NzoId::new("n4")]).unwrap(), 1);
    assert!(s.history_get(&NzoId::new("n4")).unwrap().is_none());

    // failed paths for file deletion
    assert_eq!(
        s.history_failed_paths(None).unwrap(),
        vec!["/inc/b".to_string()]
    );
    assert!(s.history_failed_paths(Some("^movie")).unwrap().is_empty());

    // purge failed (archive): only Failed rows, only visible ones
    assert_eq!(s.history_purge(PurgeScope::Failed, None, true).unwrap(), 1);
    let (rows, total) = s.history(&HistoryQuery::default()).unwrap();
    assert_eq!((rows.len(), total), (1, 1));
    assert_eq!(rows[0].nzo_id.as_str(), "n3");

    // purge completed with search that matches nothing
    assert_eq!(
        s.history_purge(PurgeScope::Completed, Some("zzz"), false)
            .unwrap(),
        0
    );
    // hard delete completed (includes archived rows, like sabnzbd's DELETE)
    assert_eq!(
        s.history_purge(PurgeScope::Completed, None, false).unwrap(),
        2
    );
    // `All` touches Failed + Completed only
    let s = seeded_history();
    let mut other = hist("n9", "Weird", JobStatus::Queued, 1);
    other.status = JobStatus::Extracting;
    s.history_add(&other).unwrap();
    s.history_purge(PurgeScope::All, None, false).unwrap();
    let (rows, _) = s.history(&HistoryQuery::default()).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].nzo_id.as_str(), "n9");
}

#[test]
fn history_mark_completed_retryable_duplicates() {
    let s = seeded_history();
    let mut fut = hist("n5", "Fut", JobStatus::Failed, 400);
    fut.report = "future".into();
    s.history_add(&fut).unwrap();
    let ids: Vec<_> = s
        .history_retryable()
        .unwrap()
        .iter()
        .map(|r| r.nzo_id.to_string())
        .collect();
    assert_eq!(ids, ["n5", "n2"]);
    assert!(s.history_mark_completed(&NzoId::new("n2")).unwrap());
    assert_eq!(
        s.history_get(&NzoId::new("n2")).unwrap().unwrap().status,
        JobStatus::Completed
    );
    assert!(!s.history_mark_completed(&NzoId::new("zz")).unwrap());

    let mut d = hist("n6", "Dup", JobStatus::Completed, 5);
    d.duplicate_key = Some("k1".into());
    d.md5sum = Some("m1".into());
    s.history_add(&d).unwrap();
    let mut f = hist("n7", "FailedDup", JobStatus::Failed, 5);
    f.duplicate_key = Some("k2".into());
    f.md5sum = Some("m2".into());
    s.history_add(&f).unwrap();
    assert!(s.history_has_duplicate_key("k1").unwrap());
    assert!(!s.history_has_duplicate_key("k2").unwrap()); // failed jobs do not count
    assert!(!s.history_has_duplicate_key("none").unwrap());
    assert!(s.history_has_name_or_md5("dup", None).unwrap()); // NOCASE
    assert!(s.history_has_name_or_md5("other", Some("m1")).unwrap());
    assert!(!s.history_has_name_or_md5("faileddup", Some("m2")).unwrap());
    assert!(!s.history_has_name_or_md5("other", None).unwrap());
}

#[test]
fn script_log_compression() {
    let s = seeded_history();
    let id = NzoId::new("n1");
    assert_eq!(s.history_script_log(&id).unwrap(), "");
    let log = "line one\nline two ünïcode\n".repeat(100);
    s.history_set_script_log(&id, &log).unwrap();
    assert_eq!(s.history_script_log(&id).unwrap(), log);
    assert_eq!(s.history_script_log(&NzoId::new("missing")).unwrap(), "");
}

fn ids_visible(s: &Store) -> Vec<String> {
    s.history(&HistoryQuery::default())
        .unwrap()
        .0
        .iter()
        .map(|r| r.nzo_id.to_string())
        .collect()
}

fn retention_store() -> Store {
    let s = mem();
    for (i, st) in [
        ("c1", JobStatus::Completed),
        ("c2", JobStatus::Completed),
        ("c3", JobStatus::Completed),
        ("f1", JobStatus::Failed),
    ]
    .iter()
    .enumerate()
    {
        s.history_add(&hist(st.0, st.0, st.1, 1000 + i as i64 * 86_400))
            .unwrap();
    }
    s
}

#[test]
fn retention_rules() {
    let now = 1000 + 3 * 86_400;
    let s = retention_store();
    assert_eq!(
        s.history_apply_retention(Retention::KeepAll, now).unwrap(),
        0
    );

    assert_eq!(
        s.history_apply_retention(
            Retention::Number {
                keep: 2,
                archive: true
            },
            now
        )
        .unwrap(),
        1
    );
    assert_eq!(ids_visible(&s), ["f1", "c3", "c2"]);
    assert_eq!(
        s.history(&HistoryQuery {
            archive: true,
            ..Default::default()
        })
        .unwrap()
        .0[0]
            .nzo_id
            .as_str(),
        "c1"
    );

    let s = retention_store();
    assert_eq!(
        s.history_apply_retention(
            Retention::Number {
                keep: 1,
                archive: false
            },
            now
        )
        .unwrap(),
        2
    );
    assert_eq!(ids_visible(&s), ["f1", "c3"]);

    // days: c1 is 3 days old, c2 2 days, c3 1 day
    let s = retention_store();
    assert_eq!(
        s.history_apply_retention(
            Retention::Days {
                days: 2,
                archive: false
            },
            now
        )
        .unwrap(),
        1
    );
    assert_eq!(ids_visible(&s), ["f1", "c3", "c2"]);
    let s = retention_store();
    assert_eq!(
        s.history_apply_retention(
            Retention::Days {
                days: 1,
                archive: true
            },
            now
        )
        .unwrap(),
        2
    );
    assert_eq!(ids_visible(&s), ["f1", "c3"]);

    let s = retention_store();
    assert_eq!(
        s.history_apply_retention(Retention::AllCompleted { archive: true }, now)
            .unwrap(),
        3
    );
    assert_eq!(ids_visible(&s), ["f1"]); // failed never purged
    assert_eq!(
        s.history_apply_retention(Retention::AllCompleted { archive: false }, now)
            .unwrap(),
        3
    );
    assert_eq!(
        s.history(&HistoryQuery {
            archive: true,
            ..Default::default()
        })
        .unwrap()
        .1,
        0
    );
}

#[test]
fn history_sizes() {
    let s = mem();
    for (id, t, b) in [("a", 100, 10u64), ("b", 200, 20), ("c", 300, 30)] {
        let mut h = hist(id, id, JobStatus::Completed, t);
        h.bytes = b;
        s.history_add(&h).unwrap();
    }
    let sz = s.history_sizes(250, 150).unwrap();
    assert_eq!((sz.total, sz.month, sz.week), (60, 50, 30));
    assert_eq!(mem().history_sizes(0, 0).unwrap(), HistorySizes::default());
}

#[test]
fn history_done_since_counts_by_status_and_repair() {
    let s = mem();
    let mut repaired = hist("a", "a", JobStatus::Completed, 200);
    repaired.stage_log = vec![StageLog {
        name: "Repair".into(),
        actions: vec!["[x] Repaired in 2s (4 blocks)".into()],
    }];
    s.history_add(&repaired).unwrap();
    s.history_add(&hist("b", "b", JobStatus::Completed, 300))
        .unwrap();
    s.history_add(&hist("c", "c", JobStatus::Failed, 250))
        .unwrap();
    s.history_add(&hist("d", "d", JobStatus::Completed, 50))
        .unwrap();
    let c = s.history_done_since(100).unwrap();
    assert_eq!((c.completed, c.failed, c.repaired), (2, 1, 1));
    assert_eq!(s.history_done_since(1000).unwrap(), DoneCounts::default());
}

// ---- RSS ------------------------------------------------------------------------------------

fn item(feed: &str, url: &str, state: RssState, seen: i64) -> RssItem {
    let mut i = RssItem::new(feed, url, format!("title {url}"), state, seen);
    i.size = 1000;
    i
}

#[test]
fn rss_upsert_get_preserves_download_time() {
    let s = mem();
    assert!(!s.rss_has_feed("f").unwrap());
    let mut a = item("f", "u1", RssState::Good, 10);
    a.pp = Some(2);
    a.priority = Some(-1);
    a.initial_scan = true;
    a.infourl = Some("http://i".into());
    s.rss_upsert(&a).unwrap();
    assert!(s.rss_has_feed("f").unwrap());
    assert_eq!(s.rss_get("f", "u1").unwrap().unwrap(), a);
    assert!(s.rss_flag_downloaded("f", "u1", 50).unwrap());
    // re-upsert with state Good and no downloaded_at keeps the timestamp
    a.state = RssState::Downloaded;
    s.rss_upsert(&a).unwrap();
    let got = s.rss_get("f", "u1").unwrap().unwrap();
    assert_eq!(got.downloaded_at, Some(50));
    assert_eq!(got.state, RssState::Downloaded);
    assert!(!s.rss_flag_downloaded("f", "zz", 1).unwrap());
    assert!(s.rss_get("f", "zz").unwrap().is_none());
}

#[test]
fn rss_listing_filters_and_order() {
    let s = mem();
    let mut d = item("f", "d", RssState::Downloaded, 1);
    d.downloaded_at = Some(100);
    let mut g1 = item("f", "g1", RssState::Good, 1);
    g1.age = 500;
    let mut g2 = item("f", "g2", RssState::Good, 1);
    g2.age = 900;
    let other = item("other", "o", RssState::Bad, 1);
    for i in [&d, &g1, &g2, &other] {
        s.rss_upsert(i).unwrap();
    }
    let urls = |q: RssQuery| -> Vec<String> {
        s.rss_items(&q)
            .unwrap()
            .iter()
            .map(|i| i.url.clone())
            .collect()
    };
    assert_eq!(
        urls(RssQuery {
            feed: Some("f".into()),
            ..Default::default()
        }),
        ["d", "g2", "g1"]
    );
    assert_eq!(
        urls(RssQuery {
            states: vec![RssState::Good],
            ..Default::default()
        }),
        ["g2", "g1"]
    );
    assert_eq!(
        urls(RssQuery {
            search: Some("^title g1".into()),
            ..Default::default()
        }),
        ["g1"]
    );
    assert_eq!(
        urls(RssQuery {
            states: vec![RssState::Bad, RssState::Downloaded],
            ..Default::default()
        })
        .len(),
        2
    );

    assert_eq!(s.rss_clear_downloaded("f", 999).unwrap(), 1);
    assert_eq!(
        urls(RssQuery {
            feed: Some("f".into()),
            ..Default::default()
        }),
        ["g2", "g1"]
    );
    assert_eq!(
        urls(RssQuery {
            archived: true,
            ..Default::default()
        }),
        ["d"]
    );
}

#[test]
fn rss_remove_obsolete_and_purge() {
    let s = mem();
    let day = 86_400;
    let now = 100 * day;
    for it in [
        item("f", "keep", RssState::Good, now - 3 * day),
        item("f", "gone_g", RssState::Good, now - day),
        item("f", "gone_b_old", RssState::Bad, now - 8 * day),
        item("f", "dl_old", RssState::Downloaded, now - 9 * day),
        item("f", "dl_recent", RssState::Downloaded, now - day),
        item("g", "other_feed", RssState::Good, 1),
    ] {
        s.rss_upsert(&it).unwrap();
    }
    let purged = s
        .rss_remove_obsolete("f", &["keep".to_owned(), "dl_recent".to_owned()], now)
        .unwrap();
    // gone_b_old: B -> X then purged (seen 8d ago); dl_old: D, not in feed, seen 9d -> purged
    assert_eq!(purged, 2);
    assert_eq!(s.rss_get("f", "keep").unwrap().unwrap().seen_at, now);
    assert_eq!(
        s.rss_get("f", "gone_g").unwrap().unwrap().state,
        RssState::Expired
    );
    assert!(s.rss_get("f", "gone_b_old").unwrap().is_none());
    assert!(s.rss_get("f", "dl_old").unwrap().is_none());
    assert_eq!(
        s.rss_get("f", "dl_recent").unwrap().unwrap().state,
        RssState::Downloaded
    );
    assert!(s.rss_get("g", "other_feed").unwrap().is_some());
}

#[test]
fn rss_duplicates_rename_clear_purge_feeds() {
    let s = mem();
    let mut a = item("f1", "u1", RssState::Good, 1);
    a.title = "Same".into();
    a.size = 1000;
    s.rss_upsert(&a).unwrap();
    assert!(!s.rss_is_duplicate("Same", "u1", 1000).unwrap()); // same url
    assert!(s.rss_is_duplicate("Same", "u2", 1040).unwrap()); // within 5%
    assert!(!s.rss_is_duplicate("Same", "u2", 1200).unwrap());
    assert!(!s.rss_is_duplicate("Different", "u2", 1000).unwrap());

    s.rss_upsert(&item("new", "x", RssState::Good, 1)).unwrap();
    s.rss_rename_feed("f1", "new").unwrap(); // replaces conflicting rows of "new"
    assert!(s.rss_get("new", "x").unwrap().is_none());
    assert!(s.rss_get("new", "u1").unwrap().is_some());
    assert!(!s.rss_has_feed("f1").unwrap());

    s.rss_upsert(&item("a", "1", RssState::Good, 1)).unwrap();
    s.rss_upsert(&item("b", "1", RssState::Good, 1)).unwrap();
    assert_eq!(s.rss_purge_removed_feeds(&["a".to_owned()]).unwrap(), 2); // "new" and "b"
    assert!(s.rss_has_feed("a").unwrap());
    assert_eq!(s.rss_clear_feed("a").unwrap(), 1);
}

// ---- stats ----------------------------------------------------------------------------------

fn delta(server: &str, day: &str, bytes: u64, tried: u64, failed: u64) -> StatDelta {
    StatDelta {
        server: server.into(),
        day: day.into(),
        bytes,
        tried,
        failed,
    }
}

#[test]
fn stats_accumulate_and_periods() {
    let s = mem();
    s.stats_add(&[
        delta("A", "2026-11-30", 100, 10, 1),
        delta("A", "2026-12-01", 200, 20, 2),
        delta("A", "2026-12-07", 300, 30, 3),
        delta("B", "2026-12-07", 50, 5, 5),
    ])
    .unwrap();
    s.stats_add(&[delta("A", "2026-12-07", 7, 1, 0)]).unwrap(); // accumulates

    let p = Periods {
        today: "2026-12-07".into(),
        week_start: "2026-12-07".into(),
        month_start: "2026-12-01".into(),
    };
    let st = s.server_stats(&p).unwrap();
    assert_eq!((st.total, st.month, st.week, st.day), (657, 557, 357, 357));
    let a = &st.servers["A"];
    assert_eq!((a.total, a.month, a.week, a.day), (607, 507, 307, 307));
    assert_eq!(a.daily["2026-12-07"], 307);
    assert_eq!(a.articles_tried["2026-12-07"], 31);
    assert_eq!(a.articles_failed["2026-11-30"], 1);
    assert_eq!(st.servers["B"].day, 50);
    assert_eq!(s.server_total_bytes("A").unwrap(), 607);
    assert_eq!(s.server_total_bytes("nope").unwrap(), 0);

    s.stats_rename_server("B", "A").unwrap();
    assert_eq!(s.server_total_bytes("A").unwrap(), 657);
    assert_eq!(s.stats_clear_server("A").unwrap(), 3);
    assert_eq!(s.server_stats(&p).unwrap(), StatsSummary::default());
}

#[test]
fn quota_state_roundtrip() {
    let s = mem();
    assert!(s.quota_state().unwrap().is_none());
    let q = QuotaState {
        quota: 1 << 40,
        left: -5,
        reset_at: 123,
        notified: 90,
    };
    s.set_quota_state(&q).unwrap();
    assert_eq!(s.quota_state().unwrap().unwrap(), q);
}

// ---- kv -------------------------------------------------------------------------------------

#[test]
fn kv_typed_helpers() {
    let s = mem();
    assert_eq!(s.kv_get("k").unwrap(), None);
    s.kv_set("k", "v").unwrap();
    s.kv_set("k", "v2").unwrap();
    assert_eq!(s.kv_get("k").unwrap().as_deref(), Some("v2"));
    assert_eq!(s.kv_get_i64("k").unwrap(), None);
    s.kv_set_i64("n", -42).unwrap();
    assert_eq!(s.kv_get_i64("n").unwrap(), Some(-42));
    s.kv_set_bool("b", true).unwrap();
    assert_eq!(s.kv_get_bool("b").unwrap(), Some(true));
    s.kv_set_bool("b", false).unwrap();
    assert_eq!(s.kv_get_bool("b").unwrap(), Some(false));
    assert_eq!(s.kv_get_bool("zz").unwrap(), None);
    s.kv_set_json("j", &vec![1, 2, 3]).unwrap();
    assert_eq!(s.kv_get_json::<Vec<i32>>("j").unwrap(), Some(vec![1, 2, 3]));
    assert!(s.kv_get_json::<Vec<i32>>("k").is_err());
    assert_eq!(s.kv_incr("c").unwrap(), 1);
    assert_eq!(s.kv_incr("c").unwrap(), 2);
    assert!(s.kv_delete("c").unwrap());
    assert!(!s.kv_delete("c").unwrap());
    assert_eq!(
        s.kv_incr(fenzbd_store::kv::keys::HISTORY_UPDATED).unwrap(),
        1
    );
}

// ---- concurrency ----------------------------------------------------------------------------

#[test]
fn concurrent_reads_during_write() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path().join("c.db")).unwrap();
    s.history_add(&hist("seed", "seed", JobStatus::Completed, 1))
        .unwrap();

    let writer = {
        let s = s.clone();
        std::thread::spawn(move || {
            for i in 0..20 {
                let j = job_with_files(&format!("W{i}"), 5, 500);
                s.insert_job(&j, InsertAt::Bottom).unwrap();
            }
        })
    };
    let readers: Vec<_> = (0..3)
        .map(|_| {
            let s = s.clone();
            std::thread::spawn(move || {
                for _ in 0..50 {
                    let (rows, total) = s.history(&HistoryQuery::default()).unwrap();
                    assert_eq!((rows.len(), total), (1, 1));
                    // queue reads see only whole jobs (transaction atomicity)
                    for j in s.load_queue().unwrap() {
                        assert_eq!(j.files.len(), 5);
                        assert!(j.files.iter().all(|f| f.articles.len() == 500));
                    }
                }
            })
        })
        .collect();
    writer.join().unwrap();
    for r in readers {
        r.join().unwrap();
    }
    assert_eq!(s.job_count().unwrap(), 20);
}

// ---- enums ----------------------------------------------------------------------------------

#[test]
fn nzo_id_generation_and_stage_order() {
    let a = new_nzo_id();
    let b = new_nzo_id();
    assert_ne!(a, b);
    assert!(a.as_str().starts_with("SABnzbd_nzo_") && a.as_str().len() == 12 + 8);
    assert!(StageLog::stage_order("Script") < StageLog::stage_order("whatever"));
}

// ---- review follow-ups ----------------------------------------------------------------------

#[test]
fn insert_at_index_after_removal_stays_dense() {
    let s = mem();
    let mk = |n: &str| job_with_files(n, 0, 0);
    let (a, b, c) = (mk("a"), mk("b"), mk("c"));
    for j in [&a, &b, &c] {
        s.insert_job(j, InsertAt::Bottom).unwrap();
    }
    s.remove_job(&b.nzo_id).unwrap(); // leaves a position gap
    s.insert_job(&mk("x"), InsertAt::Index(1)).unwrap();
    assert_eq!(names(&s), ["a", "x", "c"]);
    s.remove_job(&a.nzo_id).unwrap();
    s.insert_job(&mk("y"), InsertAt::Index(0)).unwrap();
    s.insert_job(&mk("z"), InsertAt::Index(99)).unwrap();
    assert_eq!(names(&s), ["y", "x", "c", "z"]);
}

#[test]
fn get_job_scopes_to_one_of_many_jobs() {
    let s = mem();
    let a = job_with_files("A", 2, 3);
    let b = job_with_files("B", 1, 5);
    let ids_b = s.insert_job(&b, InsertAt::Bottom).unwrap();
    s.insert_job(&a, InsertAt::Bottom).unwrap();
    s.mark_articles_state(
        &[ArticleRef {
            file: ids_b[0],
            number: 2,
        }],
        ArticleState::Failed,
    )
    .unwrap();
    let got = s.get_job(&a.nzo_id).unwrap().unwrap();
    assert_eq!(got.files.len(), 2);
    assert!(got.files.iter().all(|f| f.articles.len() == 3));
    let got = s.get_job(&b.nzo_id).unwrap().unwrap();
    assert_eq!(got.files.len(), 1);
    assert_eq!(got.files[0].articles.len(), 5);
    assert_eq!(got.files[0].articles[1].state, ArticleState::Failed);
}

#[test]
fn bad_status_row_does_not_block_load() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.db");
    let j = job_with_files("J", 1, 1);
    {
        let s = Store::open(&path).unwrap();
        s.insert_job(&j, InsertAt::Bottom).unwrap();
    }
    ::rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch("UPDATE jobs SET status='Bogus', priority=42")
        .unwrap();
    let q = Store::open(&path).unwrap().load_queue().unwrap();
    assert_eq!(q[0].status, JobStatus::Paused);
    assert_eq!(q[0].priority, Priority::Normal);
}

#[test]
fn reopen_without_checkpoint_recovers_wal() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("w.db");
    let s = Store::open(&path).unwrap();
    s.insert_job(&job_with_files("J", 1, 10), InsertAt::Bottom)
        .unwrap();
    s.kv_set("k", "v").unwrap();
    // Snapshot the files as a crash would leave them: db + WAL, no checkpoint, store still open.
    let copy = dir.path().join("copy");
    std::fs::create_dir(&copy).unwrap();
    for entry in std::fs::read_dir(dir.path()).unwrap().flatten() {
        if entry.file_type().unwrap().is_file() {
            std::fs::copy(entry.path(), copy.join(entry.file_name())).unwrap();
        }
    }
    let r = Store::open(copy.join("w.db")).unwrap();
    assert_eq!(r.load_queue().unwrap()[0].files[0].articles.len(), 10);
    assert_eq!(r.kv_get("k").unwrap().as_deref(), Some("v"));
}

#[test]
fn concurrent_reader_sees_consistent_progress_while_writer_runs() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open(dir.path().join("p.db")).unwrap();
    let j = job_with_files("J", 1, 2000);
    let ids = s.insert_job(&j, InsertAt::Bottom).unwrap();
    let w = {
        let s = s.clone();
        std::thread::spawn(move || {
            for chunk in 0..20u32 {
                let keys: Vec<ArticleRef> = (1..=100)
                    .map(|n| ArticleRef {
                        file: ids[0],
                        number: chunk * 100 + n,
                    })
                    .collect();
                s.mark_articles_done(&keys).unwrap();
            }
        })
    };
    let mut last = 0;
    while !w.is_finished() {
        let (pending, done, failed) = s.article_counts(&j.nzo_id).unwrap();
        assert_eq!(pending + done + failed, 2000);
        assert!(done >= last && done % 100 == 0, "batches are atomic");
        last = done;
    }
    w.join().unwrap();
    assert_eq!(s.article_counts(&j.nzo_id).unwrap(), (0, 2000, 0));
}

#[test]
fn history_search_edge_cases() {
    let s = mem();
    for (i, n) in ["a.b", "100%_done", "x y", "", "^caret", "dollar$"]
        .iter()
        .enumerate()
    {
        s.history_add(&hist(&format!("n{i}"), n, JobStatus::Completed, i as i64))
            .unwrap();
    }
    let count = |q: &str| {
        s.history(&HistoryQuery {
            search: Some(q.into()),
            ..Default::default()
        })
        .unwrap()
        .1
    };
    assert_eq!(count(""), 6);
    assert_eq!(count("*"), 6);
    assert_eq!(count("x*y"), 1);
    assert_eq!(count("x  y"), 1);
    assert_eq!(count("%"), 6); // a user-typed % stays a wildcard, as in sabnzbd
    assert_eq!(count("^"), 6); // lone caret -> "%" prefix match
    assert_eq!(count("$"), 6);
    assert_eq!(count("^a"), 1);
    assert_eq!(count("one$"), 1); // "100%_done"
    assert_eq!(count("A.B"), 1); // ASCII case-insensitive
}

#[test]
fn history_handles_huge_id_lists() {
    let s = seeded_history();
    let ids: Vec<NzoId> = (0..50_000)
        .map(|i| NzoId::new(format!("id{i}")))
        .chain([NzoId::new("n1")])
        .collect();
    let (rows, total) = s
        .history(&HistoryQuery {
            nzo_ids: ids,
            ..Default::default()
        })
        .unwrap();
    assert_eq!((rows.len(), total), (1, 1));
}

#[test]
fn purge_failed_returns_paths_atomically() {
    let s = seeded_history();
    let mut f2 = hist("n8", "Show.Other", JobStatus::Failed, 500);
    f2.path = "/inc/f2".into();
    s.history_add(&f2).unwrap();
    s.history_add(&hist("n9", "NoPath", JobStatus::Failed, 501))
        .unwrap();
    let mut paths = s.history_purge_failed(Some("^show"), true).unwrap();
    paths.sort();
    assert_eq!(paths, ["/inc/b", "/inc/f2"]);
    let failed = |archive| {
        s.history(&HistoryQuery {
            failed_only: true,
            archive,
            ..Default::default()
        })
        .unwrap()
        .1
    };
    assert_eq!((failed(false), failed(true)), (1, 2));
    // delete mode also covers archived rows
    let paths = s.history_purge_failed(None, false).unwrap();
    assert_eq!(paths.len(), 2);
    assert_eq!((failed(false), failed(true)), (0, 0));
}

#[test]
fn many_servers_roundtrip() {
    let s = mem();
    let mut j = job_with_files("J", 1, 1);
    j.files[0].articles[0].tried_servers = set(&[0, 1, 64, 100, 127]);
    s.insert_job(&j, InsertAt::Bottom).unwrap();
    let got = s.load_queue().unwrap();
    assert_eq!(
        got[0].files[0].articles[0].tried_servers,
        set(&[0, 1, 64, 100, 127])
    );
}
