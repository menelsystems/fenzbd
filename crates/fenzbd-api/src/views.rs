//! Builders turning backend data into the exact response objects of `docs/spec/api.md`:
//! queue, history, status, header and file listings.

use fenzbd_core::{JobStatus, Priority};
use fenzbd_store::HistoryRecord;

use crate::backend::{
    Header, JobFile, PostprocItem, QueueJob, QueueSnapshot, StatusInfo, WarningEntry,
};
use crate::format::{
    GIB, avg_age, calc_age, calc_timeleft, mb_str, pause_int, percentage, to_units, units_u64,
};
use crate::value::{Map, Value};

/// `build_header`: the fields shared by `queue` and `status`.
pub(crate) fn header_into(m: &mut Map, h: &Header, version: &str) {
    m.insert("version", version);
    m.insert("paused", h.paused);
    m.insert("pause_int", pause_int(h.pause_remaining_secs));
    m.insert("paused_all", h.paused_all);
    m.insert("diskspace1", format!("{:.2}", h.download_disk.free_gib));
    m.insert("diskspace2", format!("{:.2}", h.complete_disk.free_gib));
    m.insert(
        "diskspace1_norm",
        to_units(h.download_disk.free_gib * GIB, ""),
    );
    m.insert(
        "diskspace2_norm",
        to_units(h.complete_disk.free_gib * GIB, ""),
    );
    m.insert(
        "diskspacetotal1",
        format!("{:.2}", h.download_disk.total_gib),
    );
    m.insert(
        "diskspacetotal2",
        format!("{:.2}", h.complete_disk.total_gib),
    );
    m.insert("speedlimit", h.speedlimit_pct.to_string());
    m.insert("speedlimit_abs", h.speedlimit_abs.to_string());
    m.insert("have_warnings", h.have_warnings.to_string());
    m.insert("finishaction", h.finish_action.clone());
    m.insert("quota", units_u64(h.quota, "B"));
    m.insert("have_quota", h.quota > 0);
    m.insert("left_quota", to_units(h.quota_left as f64, "B"));
    m.insert("cache_art", h.cache_articles.to_string());
    m.insert("cache_size", units_u64(h.cache_bytes, "B"));
}

/// Filters of `mode=queue`.
#[derive(Debug, Default, Clone)]
pub(crate) struct QueueFilter {
    /// Offset.
    pub start: usize,
    /// Page size (0 = all).
    pub limit: usize,
    /// Name substring (case-insensitive).
    pub search: Option<String>,
    /// Stored category values.
    pub categories: Vec<String>,
    /// Priority integers as text.
    pub priorities: Vec<String>,
    /// Status names.
    pub statuses: Vec<String>,
    /// Job ids.
    pub nzo_ids: Vec<String>,
}

fn counted(job: &QueueJob) -> bool {
    !matches!(job.status, JobStatus::Paused | JobStatus::Checking)
        || job.priority == Priority::Force
}

fn matches_filter(job: &QueueJob, f: &QueueFilter) -> bool {
    if let Some(s) = &f.search
        && !s.is_empty()
        && !job.name.to_lowercase().contains(&s.to_lowercase())
    {
        return false;
    }
    if !f.categories.is_empty()
        && !job
            .category
            .as_ref()
            .is_some_and(|c| f.categories.contains(c))
    {
        return false;
    }
    if !f.priorities.is_empty() && !f.priorities.contains(&job.priority.as_i8().to_string()) {
        return false;
    }
    if !f.statuses.is_empty() {
        let by_status = f
            .statuses
            .iter()
            .any(|s| s.eq_ignore_ascii_case(job.status.as_str()));
        let by_propagating = job.propagating
            && f.statuses
                .iter()
                .any(|s| s.eq_ignore_ascii_case("Propagating"));
        if !by_status && !by_propagating {
            return false;
        }
    }
    f.nzo_ids.is_empty() || f.nzo_ids.iter().any(|i| i == job.nzo_id.as_str())
}

/// The `queue` object of `mode=queue`.
pub(crate) fn build_queue(snap: &QueueSnapshot, f: &QueueFilter, version: &str, now: i64) -> Value {
    let h = &snap.header;
    let mut total_bytes = 0u64;
    let mut left_bytes = 0u64;
    let mut left_previous_page = 0u64;
    let mut queue_fullsize = 0usize;
    let mut matched = 0usize;
    let mut page: Vec<&QueueJob> = Vec::new();
    for job in &snap.jobs {
        if counted(job) {
            total_bytes += job.bytes;
            left_bytes += job.bytes_left;
            queue_fullsize += 1;
            if matched < f.start {
                left_previous_page += job.bytes_left;
            }
        }
        if !matches_filter(job, f) {
            continue;
        }
        if f.limit == 0 || (f.start <= matched && matched < f.start + f.limit) {
            page.push(job);
        }
        matched += 1;
    }
    if f.search.as_deref().is_none_or(str::is_empty) && f.nzo_ids.is_empty() {
        matched = snap.jobs.len();
    }

    let bps = snap.bps as f64;
    let mut m = Map::new();
    header_into(&mut m, h, version);
    m.insert("kbpersec", format!("{:.2}", bps / 1024.0));
    m.insert("speed", to_units(bps, ""));
    m.insert("mbleft", mb_str(left_bytes));
    m.insert("mb", mb_str(total_bytes));
    m.insert("sizeleft", units_u64(left_bytes, "B"));
    m.insert("size", units_u64(total_bytes, "B"));
    m.insert("noofslots_total", queue_fullsize);
    let status = if h.paused {
        "Paused"
    } else if snap.bps > 0 {
        "Downloading"
    } else {
        "Idle"
    };
    m.insert("status", status);
    m.insert("timeleft", calc_timeleft(left_bytes as f64, bps));
    m.insert("noofslots", matched);
    m.insert("start", f.start);
    m.insert("limit", f.limit);
    m.insert("finish", f.start + f.limit);

    let mut running = left_previous_page;
    let mut slots = Vec::with_capacity(page.len());
    for (i, job) in page.iter().enumerate() {
        slots.push(queue_slot(job, f.start + i, h, snap.bps, &mut running, now));
    }
    m.insert("slots", Value::List(slots));
    Value::Map(m)
}

fn queue_slot(
    job: &QueueJob,
    index: usize,
    h: &Header,
    bps: u64,
    running: &mut u64,
    now: i64,
) -> Value {
    let status = if !h.paused
        && !matches!(
            job.status,
            JobStatus::Paused | JobStatus::Fetching | JobStatus::Grabbing
        ) {
        if job.propagating {
            JobStatus::Propagating
        } else if job.status == JobStatus::Checking {
            JobStatus::Checking
        } else {
            JobStatus::Downloading
        }
    } else if job.status == JobStatus::Deleted || job.priority == Priority::Force {
        JobStatus::Downloading
    } else {
        job.status
    };
    let timeleft = if (h.paused
        || job.propagating
        || !matches!(
            job.status,
            JobStatus::Downloading | JobStatus::Fetching | JobStatus::Queued
        ))
        && job.priority != Priority::Force
    {
        "0:00:00".to_owned()
    } else {
        *running += job.bytes_left;
        calc_timeleft(*running as f64, bps as f64)
    };
    let priority: Value = job
        .priority
        .queue_slot_label()
        .map_or(Value::Int(0), Into::into);
    Value::Map(
        Map::new()
            .with("index", index)
            .with("nzo_id", job.nzo_id.as_str())
            .with("unpackopts", job.pp.as_u8().to_string())
            .with("priority", priority)
            .with(
                "script",
                job.script.clone().unwrap_or_else(|| "None".into()),
            )
            .with("filename", job.name.as_str())
            .with("labels", job.labels.clone())
            .with("password", job.password.clone().unwrap_or_default())
            .with("cat", job.category.clone().unwrap_or_else(|| "None".into()))
            .with("mbleft", mb_str(job.bytes_left))
            .with("mb", mb_str(job.bytes))
            .with("size", units_u64(job.bytes, "B"))
            .with("sizeleft", units_u64(job.bytes_left, "B"))
            .with("percentage", percentage(job.bytes, job.bytes_left))
            .with("mbmissing", mb_str(job.bytes_missing))
            .with("direct_unpack", job.direct_unpack.clone())
            .with("status", status.as_str())
            .with("timeleft", timeleft)
            .with("avg_age", avg_age(job.avg_date, now))
            .with("time_added", job.time_added),
    )
}

/// One history slot (`database.py` fetch + `unpack_history_info`).
pub(crate) fn history_slot(
    r: &HistoryRecord,
    pp: Option<&PostprocItem>,
    retry_possible: bool,
) -> Value {
    let status = r.status.as_str();
    let retry = (r.status == JobStatus::Failed && retry_possible) || r.report == "future";
    let stage_log: Vec<Value> = r
        .sorted_stage_log()
        .into_iter()
        .map(|s| Value::Map(Map::new().with("name", s.name).with("actions", s.actions)))
        .collect();
    Value::Map(
        Map::new()
            .with("completed", r.completed)
            .with("name", r.name.as_str())
            .with("nzb_name", r.nzb_name.as_str())
            .with("category", r.category.clone().unwrap_or_else(|| "*".into()))
            .with("pp", r.pp.short_label())
            .with("script", r.script.clone().unwrap_or_default())
            .with("report", r.report.as_str())
            .with("url", r.url.clone().unwrap_or_default())
            .with("status", status)
            .with("nzo_id", r.nzo_id.as_str())
            .with("storage", r.storage.as_str())
            .with("path", r.path.as_str())
            .with("script_line", r.script_line.as_str())
            .with("download_time", r.download_time)
            .with("postproc_time", r.postproc_time)
            .with("stage_log", Value::List(stage_log))
            .with("downloaded", r.downloaded)
            .with("fail_message", r.fail_message.as_str())
            .with("url_info", r.url_info.as_str())
            .with("bytes", r.bytes)
            .with("md5sum", r.md5sum.clone().unwrap_or_default())
            .with("password", r.password.clone().unwrap_or_default())
            .with("duplicate_key", r.duplicate_key.clone())
            .with("archive", r.archive)
            .with("time_added", r.time_added)
            .with("size", units_u64(r.bytes, "B"))
            .with(
                "action_line",
                pp.map(|p| p.action_line.clone()).unwrap_or_default(),
            )
            .with("loaded", pp.is_some_and(|p| p.active))
            .with("retry", retry),
    )
}

/// A `get_files` row.
pub(crate) fn file_row(f: &JobFile) -> Value {
    let mut m = Map::new().with("filename", f.filename.as_str());
    if let Some(set) = &f.set {
        m.insert("set", set.as_str());
    }
    m.insert("mbleft", mb_str(f.bytes_left));
    m.insert("mb", mb_str(f.bytes));
    m.insert("bytes", format!("{:.2}", f.bytes as f64));
    // calc_age needs the current time; callers pass `age_secs` via `file_row_at`.
    Value::Map(m)
}

/// A `get_files` row with the age computed relative to `now`.
pub(crate) fn file_row_at(f: &JobFile, now: i64) -> Value {
    let mut v = file_row(f);
    if let Value::Map(m) = &mut v {
        m.insert("age", calc_age(now - f.date));
        m.insert("nzf_id", f.nzf_id.as_str());
        m.insert("status", f.status);
    }
    v
}

/// A warning object.
pub(crate) fn warning_row(w: &WarningEntry) -> Value {
    Value::Map(
        Map::new()
            .with("type", w.kind.as_str())
            .with("text", w.text.as_str())
            .with("time", w.time)
            .with("origin", w.origin.as_str()),
    )
}

/// The `status` object of `fullstatus` / `status`.
pub(crate) fn build_status(s: &StatusInfo, version: &str, skip_dashboard: bool) -> Value {
    let mut m = Map::new();
    header_into(&mut m, &s.header, version);
    m.insert("logfile", s.logfile.as_str());
    m.insert("weblogfile", s.weblogfile.as_str());
    m.insert("webdir", s.webdir.as_str());
    m.insert("loglevel", s.loglevel.as_str());
    m.insert("folders", s.orphan_folders.clone());
    m.insert("configfn", s.configfn.as_str());
    m.insert(
        "warnings",
        Value::List(s.warnings.iter().map(warning_row).collect()),
    );
    m.insert("uptime", s.uptime.as_str());
    m.insert("color_scheme", s.color_scheme.as_str());
    m.insert("confighelpuri", s.confighelpuri.as_str());
    m.insert("pid", s.pid);
    m.insert("active_lang", s.active_lang.as_str());
    m.insert("rtl", s.rtl);
    m.insert("my_lcldata", s.my_lcldata.as_str());
    m.insert("my_home", s.my_home.as_str());
    m.insert("url_base", s.url_base.as_str());
    m.insert("windows", s.windows);
    m.insert("macos", s.macos);
    m.insert("power_options", s.power_options);
    m.insert("pp_pause_event", s.pp_pause_event);
    m.insert("new_release", s.new_release.as_str());
    m.insert("new_rel_url", s.new_rel_url.as_str());
    m.insert("cache_buster", s.cache_buster.as_str());
    m.insert("delayed_assembler", s.delayed_assembler);
    m.insert("loadavg", s.loadavg.as_str());
    m.insert("pystone", s.pystone);
    m.insert("downloaddir", s.downloaddir.as_str());
    m.insert("downloaddirspeed", s.downloaddirspeed);
    m.insert("completedir", s.completedir.as_str());
    m.insert("completedirspeed", s.completedirspeed);
    m.insert("internetbandwidth", s.internetbandwidth);
    if !skip_dashboard {
        m.insert("active_socks5_proxy", s.active_socks5_proxy.as_str());
        m.insert("localipv4", s.localipv4.as_str());
        m.insert("publicipv4", s.publicipv4.as_str());
        m.insert("ipv6", s.ipv6.as_str());
        m.insert("dnslookup", s.dnslookup.as_str());
    }
    let servers: Vec<Value> = s
        .servers
        .iter()
        .map(|sv| {
            let conns: Vec<Value> = sv
                .connections
                .iter()
                .map(|c| {
                    Value::Map(
                        Map::new()
                            .with("thrdnum", c.thread_num)
                            .with("art_name", c.art_name.as_str())
                            .with("nzf_name", c.nzf_name.as_str())
                            .with("nzo_name", c.nzo_name.as_str()),
                    )
                })
                .collect();
            Value::Map(
                Map::new()
                    .with("servername", sv.name.as_str())
                    .with("serveractive", sv.active)
                    .with("serveractiveconn", sv.active_connections)
                    .with("servertotalconn", sv.total_connections)
                    .with("serverconnections", Value::List(conns))
                    .with("serverssl", sv.ssl)
                    .with("serversslinfo", sv.ssl_info.as_str())
                    .with("serveripaddress", sv.ip_address.clone())
                    .with("servercanonname", sv.canon_name.clone())
                    .with("serverwarning", sv.warning.as_str())
                    .with("servererror", sv.error.as_str())
                    .with("serverpriority", sv.priority)
                    .with("serveroptional", sv.optional)
                    .with("serverbps", units_u64(sv.bps, "")),
            )
        })
        .collect();
    m.insert("servers", Value::List(servers));
    Value::Map(m)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fenzbd_core::{NzoId, PostProcessing};

    fn job(id: &str, status: JobStatus, bytes: u64, left: u64) -> QueueJob {
        QueueJob {
            nzo_id: NzoId::new(id),
            name: format!("Job {id}"),
            priority: Priority::Normal,
            script: None,
            pp: PostProcessing::Delete,
            labels: vec![],
            password: None,
            category: Some("*".into()),
            bytes,
            bytes_left: left,
            bytes_missing: 0,
            direct_unpack: None,
            status,
            avg_date: 0,
            time_added: 1,
            propagating: false,
        }
    }

    #[test]
    fn paging_and_totals() {
        let snap = QueueSnapshot {
            header: Header::default(),
            bps: 1024,
            jobs: vec![
                job("a", JobStatus::Downloading, 2 << 20, 1 << 20),
                job("b", JobStatus::Paused, 4 << 20, 4 << 20),
                job("c", JobStatus::Queued, 2 << 20, 2 << 20),
            ],
        };
        let q = build_queue(
            &snap,
            &QueueFilter {
                start: 1,
                limit: 1,
                ..Default::default()
            },
            "4.5.0",
            0,
        );
        assert_eq!(q.get("noofslots_total"), Some(&Value::Int(2)));
        assert_eq!(q.get("noofslots"), Some(&Value::Int(3)));
        assert_eq!(q.get("mb").and_then(Value::as_str), Some("4.00"));
        assert_eq!(q.get("finish"), Some(&Value::Int(2)));
        let slots = q.get("slots").and_then(Value::as_list).unwrap();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].get("nzo_id").and_then(Value::as_str), Some("b"));
        // paused job: raw status kept, no time left
        assert_eq!(
            slots[0].get("status").and_then(Value::as_str),
            Some("Paused")
        );
        assert_eq!(
            slots[0].get("timeleft").and_then(Value::as_str),
            Some("0:00:00")
        );
    }

    #[test]
    fn odd_priority_is_int_zero() {
        let mut j = job("a", JobStatus::Queued, 1, 1);
        j.priority = Priority::Stop;
        let mut running = 0;
        let s = queue_slot(&j, 0, &Header::default(), 0, &mut running, 0);
        assert_eq!(s.get("priority"), Some(&Value::Int(0)));
    }

    #[test]
    fn filters() {
        let mut j = job("a", JobStatus::Queued, 1, 1);
        j.propagating = true;
        let f = QueueFilter {
            statuses: vec!["Propagating".into()],
            ..Default::default()
        };
        assert!(matches_filter(&j, &f));
        let f = QueueFilter {
            search: Some("JOB".into()),
            categories: vec!["tv".into()],
            ..Default::default()
        };
        assert!(!matches_filter(&j, &f));
    }
}
