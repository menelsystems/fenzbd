//! The `/api` call table (`mode` + `name` -> access level) and the handlers behind it.
//!
//! [`CALLS`] mirrors sabnzbd's `_api_table` (`docs/spec/api.md` section 1.2 and 4); the
//! `contract` integration test checks that every entry has a handler and a response-shape test.

use std::collections::BTreeMap;
use std::path::Path;

use fenzbd_config::Secret;
use fenzbd_core::{NzoId, PostProcessing, Priority};
use fenzbd_store::{HistoryQuery, JobStatus, PurgeScope};

use crate::backend::{
    AddRequest, AddSource, ApiError, JobSelector, MoveAction, NotifyKind, SortField, SpeedLimit,
    SwitchTarget,
};
use crate::browse;
use crate::format::to_units;
use crate::params::{Params, UploadContent, comma_list};
use crate::server::ApiState;
use crate::value::{Map, Value};
use crate::views::{self, QueueFilter};

/// One entry of the call table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallSpec {
    /// `mode` parameter.
    pub mode: &'static str,
    /// `name` parameter (`""` = the mode's default entry).
    pub name: &'static str,
    /// Required access level (1 nzb, 2 api, 3 full api, 4 web ui).
    pub level: u8,
    /// Refused while `config_lock` is on.
    pub config_locked: bool,
}

const fn c(mode: &'static str, name: &'static str, level: u8) -> CallSpec {
    CallSpec {
        mode,
        name,
        level,
        config_locked: false,
    }
}

const fn locked(mode: &'static str, name: &'static str, level: u8) -> CallSpec {
    CallSpec {
        mode,
        name,
        level,
        config_locked: true,
    }
}

/// Every API call, keyed on `(mode, name)`.
pub const CALLS: &[CallSpec] = &[
    c("server_stats", "", 2),
    c("get_config", "", 3),
    locked("set_config", "", 3),
    locked("set_config_default", "", 3),
    locked("del_config", "", 3),
    c("translate", "", 2),
    c("addfile", "", 1),
    c("retry", "", 2),
    c("cancel_pp", "", 2),
    c("addlocalfile", "", 1),
    c("switch", "", 2),
    c("change_cat", "", 2),
    c("change_script", "", 2),
    c("change_opts", "", 2),
    c("fullstatus", "", 2),
    c("get_files", "", 2),
    c("move_nzf_bulk", "", 2),
    c("addurl", "", 1),
    c("pause", "", 2),
    c("resume", "", 2),
    c("shutdown", "", 3),
    c("warnings", "", 2),
    c("showlog", "", 3),
    c("scriptlog", "", 2),
    c("sessions", "", 3),
    c("sessions", "delete", 3),
    c("sessions", "delete_all", 3),
    c("get_cats", "", 2),
    c("get_scripts", "", 2),
    c("version", "", 1),
    c("auth", "", 1),
    c("restart", "", 3),
    c("restart_repair", "", 3),
    c("disconnect", "", 2),
    c("gc_stats", "", 3),
    c("eval_sort", "", 3),
    c("watched_now", "", 2),
    c("resume_pp", "", 2),
    c("pause_pp", "", 2),
    c("rss_now", "", 2),
    c("nzbsearch", "", 3),
    c("nzbsearch", "caps", 2),
    c("browse", "", 3),
    c("retry_all", "", 2),
    c("reset_quota", "", 3),
    c("test_email", "", 3),
    c("test_windows", "", 3),
    c("test_notif", "", 3),
    c("test_osd", "", 3),
    c("test_pushover", "", 3),
    c("test_pushbullet", "", 3),
    c("test_apprise", "", 3),
    c("test_prowl", "", 3),
    c("test_nscript", "", 3),
    c("queue", "", 2),
    c("queue", "delete", 2),
    c("queue", "delete_nzf", 2),
    c("queue", "rename", 2),
    c("queue", "change_complete_action", 2),
    c("queue", "purge", 2),
    c("queue", "pause", 2),
    c("queue", "resume", 2),
    c("queue", "priority", 2),
    c("queue", "sort", 2),
    c("history", "", 2),
    c("history", "delete", 2),
    c("history", "mark_as_completed", 2),
    c("status", "", 2),
    c("status", "unblock_server", 2),
    c("status", "delete_orphan", 2),
    c("status", "delete_all_orphan", 2),
    c("status", "add_orphan", 2),
    c("status", "add_all_orphan", 2),
    locked("config", "", 2),
    locked("config", "speedlimit", 2),
    locked("config", "set_pause", 2),
    locked("config", "set_apikey", 3),
    locked("config", "set_nzbkey", 3),
    locked("config", "regenerate_certs", 3),
    locked("config", "test_server", 3),
    locked("config", "test_indexer", 3),
    locked("config", "create_backup", 3),
    locked("config", "purge_log_files", 3),
];

/// The fallback for unknown modes: most restrictive level.
pub const UNDEFINED: CallSpec = c("", "", 4);

/// `_api_lookup`: exact `(mode, name)`, else the mode's default entry, else [`UNDEFINED`].
pub fn resolve(mode: &str, name: &str) -> CallSpec {
    CALLS
        .iter()
        .find(|s| s.mode == mode && s.name == name)
        .or_else(|| CALLS.iter().find(|s| s.mode == mode && s.name.is_empty()))
        .copied()
        .unwrap_or(UNDEFINED)
}

/// Result of a handler, before rendering as JSON or XML.
#[derive(Debug, Clone)]
pub(crate) enum Reply {
    /// `{"status": true}`.
    Ok,
    /// `{"status": false, "error": msg}`.
    Err(String),
    /// `{keyword: data}`; with an empty keyword and container data, the data is the top level.
    Data { keyword: &'static str, data: Value },
    /// A `text/plain` body (script log).
    Plain(String),
    /// The log download.
    Download(Vec<u8>),
}

fn ok() -> Reply {
    Reply::Ok
}

fn err(m: impl Into<String>) -> Reply {
    Reply::Err(m.into())
}

fn kw(keyword: &'static str, data: impl Into<Value>) -> Reply {
    Reply::Data {
        keyword,
        data: data.into(),
    }
}

fn top(data: impl Into<Value>) -> Reply {
    kw("", data)
}

const NO_VALUE: &str = "expects one parameter";
const NO_VALUE2: &str = "expects two parameters";
const INT_VALUE: &str = "expects integer value";
const NO_ITEM: &str = "item does not exist";
const NOT_IMPLEMENTED: &str = "not implemented";
const NO_FILE: &str = "no file given";
const NO_PATH: &str = "file does not exist";
const NO_SUCH_CONFIG: &str = "Config item does not exist";
/// Message when `config_lock` is on.
pub(crate) const CONFIG_LOCKED: &str = "Configuration locked";

fn ids(v: Option<&str>) -> Vec<NzoId> {
    comma_list(v).into_iter().map(NzoId::new).collect()
}

fn id_strings(ids: &[NzoId]) -> Vec<String> {
    ids.iter().map(|i| i.as_str().to_owned()).collect()
}

/// sabnzbd's `is_none`: empty or `none`.
fn is_none(v: &str) -> bool {
    v.is_empty() || v.eq_ignore_ascii_case("none")
}

fn status_ids(ok: bool, ids: &[NzoId]) -> Reply {
    top(Map::new()
        .with("status", ok)
        .with("nzo_ids", id_strings(ids)))
}

fn store_err(e: impl std::fmt::Display) -> Reply {
    err(e.to_string())
}

fn cfg_err(e: &fenzbd_config::Error) -> Reply {
    use fenzbd_config::Error as E;
    match e {
        E::Locked => err(CONFIG_LOCKED),
        E::UnknownItem => err(NO_SUCH_CONFIG),
        E::NotImplemented => err(NOT_IMPLEMENTED),
        other => err(other.to_string()),
    }
}

/// Runs a synchronous store call off the async executor.
async fn blocking<T: Send + 'static>(
    s: &ApiState,
    f: impl FnOnce(&fenzbd_store::Store) -> fenzbd_store::Result<T> + Send + 'static,
) -> Result<T, ApiError> {
    crate::backend::run_store(s.backend.store(), f).await
}

/// Runs a (synchronous, file-writing) config operation on the blocking pool.
async fn config_blocking<T: Send + 'static>(
    s: &ApiState,
    f: impl FnOnce(&fenzbd_config::ConfigStore) -> T + Send + 'static,
) -> Result<T, Reply> {
    let cfg = s.backend.config();
    tokio::task::spawn_blocking(move || f(&cfg))
        .await
        .map_err(|e| err(e.to_string()))
}

/// Dispatches one call. The caller has already done access and key checks and the
/// `config_locked` refusal.
pub(crate) async fn dispatch(s: &ApiState, spec: CallSpec, p: &Params) -> Reply {
    let b = &s.backend;
    let value = p.get("value").unwrap_or("");
    let name = p.get("name").unwrap_or("");
    match (spec.mode, spec.name) {
        // ---- queue --------------------------------------------------------------------
        ("queue", "") => queue_default(s, p).await,
        ("queue", "delete") => {
            let removed = if value.eq_ignore_ascii_case("all") {
                b.queue_delete(
                    JobSelector::All {
                        search: p.get_nonempty("search").map(str::to_owned),
                    },
                    false,
                )
                .await
            } else {
                let list = ids(Some(value));
                if list.is_empty() {
                    return err(NO_VALUE);
                }
                b.queue_delete(JobSelector::Ids(list), p.flag("del_files"))
                    .await
            };
            status_ids(!removed.is_empty(), &removed)
        }
        ("queue", "delete_nzf") => {
            let nzf_ids = comma_list(p.get("value2"));
            if value.is_empty() || nzf_ids.is_empty() {
                return err(NO_VALUE2);
            }
            let removed = b.queue_delete_files(&NzoId::new(value), &nzf_ids).await;
            top(Map::new()
                .with("status", !removed.is_empty())
                .with("nzf_ids", removed))
        }
        ("queue", "rename") => {
            let (Some(new), true) = (p.get_nonempty("value2"), !value.is_empty()) else {
                return err(NO_VALUE2);
            };
            let done = b
                .queue_rename(&NzoId::new(value), new, p.get_nonempty("value3"))
                .await;
            top(Map::new().with("status", done))
        }
        ("queue", "change_complete_action") => {
            let action = matches!(
                value,
                "shutdown_pc" | "hibernate_pc" | "standby_pc" | "shutdown_program"
            )
            .then(|| value.to_owned());
            b.set_complete_action(action).await;
            ok()
        }
        ("queue", "purge") => {
            let removed = b
                .queue_delete(
                    JobSelector::All {
                        search: p.get_nonempty("search").map(str::to_owned),
                    },
                    false,
                )
                .await;
            status_ids(!removed.is_empty(), &removed)
        }
        ("queue", op @ ("pause" | "resume")) => {
            let list = ids(Some(value));
            if !list.is_empty() {
                b.queue_set_paused(&list, op == "pause").await;
            }
            status_ids(!list.is_empty(), &list)
        }
        ("queue", "priority") => {
            let list = ids(Some(value));
            let Some(prio) = p.get_nonempty("value2") else {
                return err(NO_VALUE2);
            };
            if list.is_empty() {
                return err(NO_VALUE2);
            }
            let Ok(n) = prio.trim().parse::<i64>() else {
                return err(INT_VALUE);
            };
            let priority = i8::try_from(n)
                .ok()
                .and_then(Priority::from_i8)
                .unwrap_or(Priority::Normal);
            let mut pos = None;
            for id in &list {
                pos = b.queue_priority(id, priority).await.or(pos);
            }
            match pos {
                Some(pos) => kw("position", pos),
                None => ok(),
            }
        }
        ("queue", "sort") => {
            let Some(sort) = p.get_nonempty("sort") else {
                return err(NO_VALUE2);
            };
            let field = match sort.to_ascii_lowercase().as_str() {
                "name" => Some(SortField::Name),
                "size" | "bytes" => Some(SortField::Size),
                "avg_age" => Some(SortField::AvgAge),
                "remaining" | "remaining_bytes" => Some(SortField::Remaining),
                _ => None,
            };
            if let Some(field) = field {
                let desc = p.get("dir").is_some_and(|d| d.eq_ignore_ascii_case("desc"));
                b.queue_sort(field, desc).await;
            }
            ok()
        }

        // ---- history ------------------------------------------------------------------
        ("history", "") => history_default(s, p).await,
        ("history", "delete") => history_delete(s, p, value).await,
        ("history", "mark_as_completed") => {
            let list = ids(Some(value));
            if list.is_empty() {
                return err(NO_VALUE);
            }
            let l = list.clone();
            let paths = blocking(s, move |st| {
                let mut paths = Vec::new();
                for id in &l {
                    if let Some(r) = st.history_get(id)?
                        && !r.path.is_empty()
                    {
                        paths.push(std::path::PathBuf::from(&r.path));
                    }
                }
                Ok(paths)
            })
            .await;
            let paths = match paths {
                Ok(p) => p,
                Err(e) => return store_err(e),
            };
            for id in &list {
                if let Err(e) = b.history_mark_completed(id).await {
                    return store_err(e);
                }
            }
            b.remove_paths(paths).await;
            ok()
        }

        // ---- status -------------------------------------------------------------------
        ("fullstatus" | "status", "") => {
            let skip = p.flag("skip_dashboard");
            let info = b.status(p.flag("calculate_performance"), skip).await;
            kw("status", views::build_status(&info, &b.version(), skip))
        }
        ("status", "unblock_server") => {
            b.unblock_server(value).await;
            ok()
        }
        ("status", op @ ("delete_orphan" | "add_orphan")) => {
            if value.is_empty() || !safe_relative(value) {
                return err(NO_ITEM);
            }
            let done = if op == "delete_orphan" {
                b.delete_orphan(value).await
            } else {
                b.add_orphan(value).await
            };
            if done { ok() } else { err(NO_ITEM) }
        }
        ("status", "delete_all_orphan") => {
            b.delete_all_orphans().await;
            ok()
        }
        ("status", "add_all_orphan") => {
            b.add_all_orphans().await;
            ok()
        }

        // ---- adding -------------------------------------------------------------------
        ("addurl", _) => {
            if name.is_empty() {
                return err(NO_VALUE);
            }
            if !name.to_ascii_lowercase().starts_with("http") {
                return add_reply(&[]);
            }
            let req = add_request(p, AddSource::Url(name.to_owned()));
            add_reply(&b.add(req).await)
        }
        ("addfile", _) => {
            let Some(up) = p.file("name").or_else(|| p.file("nzbfile")) else {
                return err(NO_VALUE);
            };
            let source = match &up.content {
                UploadContent::Memory(data) => AddSource::File {
                    filename: up.filename.clone(),
                    data: data.clone(),
                },
                UploadContent::Spooled(file) => AddSource::Spooled {
                    filename: up.filename.clone(),
                    file: file.clone(),
                },
            };
            let req = add_request(p, source);
            add_reply(&b.add(req).await)
        }
        ("addlocalfile", _) => {
            if name.is_empty() {
                return err(NO_VALUE);
            }
            let path = Path::new(name);
            if !path.exists() {
                return err(NO_PATH);
            }
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if !matches!(ext.as_str(), "zip" | "rar" | "7z" | "nzb" | "gz" | "bz2") {
                return err(NO_FILE);
            }
            let req = add_request(p, AddSource::LocalFile(path.to_path_buf()));
            add_reply(&b.add(req).await)
        }

        // ---- job operations -----------------------------------------------------------
        ("retry", _) => {
            if value.is_empty() {
                return err(NO_ITEM);
            }
            let upload = match p.file("name").or_else(|| p.file("nzbfile")) {
                Some(u) => match u.bytes() {
                    Ok(data) => Some((u.filename.clone(), data)),
                    Err(e) => return err(e.to_string()),
                },
                None => None,
            };
            let pw = p.get_nonempty("password").map(str::to_owned);
            match b.retry(&NzoId::new(value), upload, pw).await {
                Some(id) => top(Map::new().with("status", true).with("nzo_id", id.as_str())),
                None => err(NO_ITEM),
            }
        }
        ("retry_all", _) => {
            let res: Vec<Value> = b
                .retry_all()
                .await
                .into_iter()
                .map(|r| r.map_or(Value::Null, |id| Value::Str(id.into())))
                .collect();
            kw("status", Value::List(res))
        }
        ("cancel_pp", _) => {
            let list = ids(Some(value));
            if !list.is_empty() && b.cancel_pp(&list).await {
                status_ids(true, &list)
            } else {
                err(NO_ITEM)
            }
        }
        ("switch", _) => {
            let v2 = p.get_nonempty("value2");
            let (false, Some(v2)) = (value.is_empty(), v2) else {
                return err(NO_VALUE2);
            };
            let target = v2
                .parse::<usize>()
                .map_or_else(|_| SwitchTarget::Job(NzoId::new(v2)), SwitchTarget::Index);
            let (pos, prio) = b
                .queue_switch(&NzoId::new(value), target)
                .await
                .unwrap_or((-1, 0));
            kw(
                "result",
                Map::new()
                    .with("position", pos)
                    .with("priority", i64::from(prio)),
            )
        }
        ("change_cat", _) => {
            let list = ids(Some(value));
            let Some(cat) = p.get_nonempty("value2") else {
                return err(NO_VALUE);
            };
            if list.is_empty() {
                return err(NO_VALUE);
            }
            let cat = (!is_none(cat)).then(|| cat.to_owned());
            kw("status", b.change_category(&list, cat).await > 0)
        }
        ("change_script", _) => {
            let list = ids(Some(value));
            let Some(script) = p.get_nonempty("value2") else {
                return err(NO_VALUE);
            };
            if list.is_empty() {
                return err(NO_VALUE);
            }
            let script = (!is_none(script)).then(|| script.to_owned());
            kw("status", b.change_script(&list, script).await)
        }
        ("change_opts", _) => {
            let list = ids(Some(value));
            match p.get_nonempty("value2") {
                Some(pp) if !list.is_empty() && pp.bytes().all(|c| c.is_ascii_digit()) => {
                    let level = pp.parse::<i64>().unwrap_or(3);
                    kw(
                        "status",
                        b.change_opts(&list, PostProcessing::from_level(level))
                            .await
                            > 0,
                    )
                }
                _ => err(NO_ITEM),
            }
        }
        ("get_files", _) => {
            let Some(v) = p.get_nonempty("value") else {
                return err(NO_VALUE);
            };
            let now = b.now();
            let rows: Vec<Value> = b
                .job_files(&NzoId::new(v))
                .await
                .unwrap_or_default()
                .iter()
                .map(|f| views::file_row_at(f, now))
                .collect();
            kw("files", Value::List(rows))
        }
        ("move_nzf_bulk", _) => {
            let nzf_ids = comma_list(p.get("nzf_ids"));
            let size = usize::try_from(p.int("size", 0)).ok().filter(|n| *n > 0);
            if value.is_empty() || nzf_ids.is_empty() {
                return err(NO_VALUE);
            }
            let action = match name.to_ascii_lowercase().as_str() {
                "top" => MoveAction::Top,
                "bottom" => MoveAction::Bottom,
                "up" if size.is_some() => MoveAction::Up,
                "down" if size.is_some() => MoveAction::Down,
                _ => return err(NO_VALUE),
            };
            b.move_files(action, &NzoId::new(value), &nzf_ids, size)
                .await;
            top(Map::new().with("status", true).with("nzf_ids", nzf_ids))
        }

        // ---- global control -----------------------------------------------------------
        ("pause", _) => {
            b.pause().await;
            ok()
        }
        ("resume", _) => {
            b.resume().await;
            ok()
        }
        ("pause_pp", _) => {
            b.pause_pp().await;
            ok()
        }
        ("resume_pp", _) => {
            b.resume_pp().await;
            ok()
        }
        ("watched_now", _) => {
            b.watched_now().await;
            ok()
        }
        ("rss_now", _) => {
            b.rss_now().await;
            ok()
        }
        ("disconnect", _) => {
            b.disconnect().await;
            ok()
        }
        ("reset_quota", _) => {
            b.reset_quota().await;
            ok()
        }
        ("shutdown", _) => {
            b.shutdown().await;
            ok()
        }
        ("restart", _) => {
            b.restart(false).await;
            ok()
        }
        ("restart_repair", _) => {
            b.restart(true).await;
            ok()
        }
        ("warnings", _) => match name {
            "" | "show" => kw(
                "warnings",
                Value::List(b.warnings().await.iter().map(views::warning_row).collect()),
            ),
            "clear" => {
                b.clear_warnings().await;
                ok()
            }
            _ => err(NOT_IMPLEMENTED),
        },

        // ---- info ---------------------------------------------------------------------
        ("version", _) => kw("version", b.version()),
        ("auth", _) => {
            let cfg = b.config().get();
            let key = p.get("key").unwrap_or("");
            let auth = if key.is_empty() || crate::auth::ct_eq(key, cfg.misc.api_key.expose()) {
                "apikey"
            } else if crate::auth::ct_eq(key, cfg.misc.nzb_key.expose()) {
                "nzbkey"
            } else {
                "badkey"
            };
            kw("auth", auth)
        }
        ("get_cats", _) => {
            let cfg = b.config().get();
            let cats: Vec<String> = cfg
                .categories_sorted()
                .iter()
                .map(|c| c.name.clone())
                .collect();
            kw("categories", cats)
        }
        ("get_scripts", _) => {
            let mut scripts = b.scripts().await;
            scripts.retain(|s| s != "None");
            scripts.sort_by_key(|s| s.to_lowercase());
            scripts.insert(0, "None".to_owned());
            kw("scripts", scripts)
        }
        ("server_stats", _) => server_stats(s).await,
        ("translate", _) => kw("value", b.translate(value).await),
        ("gc_stats", _) => kw("value", b.gc_stats().await),
        ("eval_sort", _) => {
            let (sort, job) = (p.get_nonempty("sort_string"), p.get_nonempty("job_name"));
            let (Some(sort), Some(job)) = (sort, job) else {
                return err(NOT_IMPLEMENTED);
            };
            match b
                .eval_sort(sort, job, p.get("multipart_label").unwrap_or(""))
                .await
            {
                Some(path) => kw("result", path),
                None => err(NOT_IMPLEMENTED),
            }
        }
        ("browse", _) => kw(
            "paths",
            browse::browse_value(
                name,
                p.flag("compact"),
                p.flag("show_hidden_folders"),
                p.flag("show_files"),
            ),
        ),
        ("showlog", _) => Reply::Download(b.log_file().await),
        ("scriptlog", _) => {
            let Some(v) = p.get_nonempty("value") else {
                return err(NO_VALUE);
            };
            let id = NzoId::new(v);
            match blocking(s, move |st| st.history_script_log(&id)).await {
                Ok(text) => Reply::Plain(text),
                Err(e) => store_err(e),
            }
        }
        ("sessions", "") => kw(
            "sessions",
            Value::List(
                s.sessions
                    .list()
                    .into_iter()
                    .map(|i| {
                        Value::Map(
                            Map::new()
                                .with("id", i.id)
                                .with("created", i.created)
                                .with("last_seen", i.last_seen)
                                .with("expires", i.expires)
                                .with("ip", i.ip)
                                .with("user_agent", i.user_agent),
                        )
                    })
                    .collect(),
            ),
        ),
        ("sessions", "delete") => {
            let Some(v) = p.get_nonempty("value") else {
                return err(NO_VALUE);
            };
            if s.sessions.delete(v) {
                ok()
            } else {
                err(NO_ITEM)
            }
        }
        ("sessions", "delete_all") => {
            s.sessions.delete_all();
            ok()
        }
        ("nzbsearch", "") => {
            let query = p.get("search").unwrap_or("").trim().to_owned();
            match b.nzb_search(&query, p.get("cat").unwrap_or("")).await {
                Ok(r) => kw(
                    "nzbsearch",
                    Map::new()
                        .with("query", r.query)
                        .with(
                            "results",
                            Value::List(r.results.into_iter().map(Value::from).collect()),
                        )
                        .with("total", r.total)
                        .with("total_available", r.total_available),
                ),
                Err(e) => err(e.0),
            }
        }
        ("nzbsearch", "caps") => {
            let (cats, indexers) = b.nzb_search_caps().await;
            kw(
                "nzbsearch",
                Map::new()
                    .with("categories", cats)
                    .with("indexers", indexers),
            )
        }
        (
            "test_email" | "test_windows" | "test_notif" | "test_osd" | "test_pushover"
            | "test_pushbullet" | "test_apprise" | "test_prowl" | "test_nscript",
            _,
        ) => {
            let kind = [
                NotifyKind::Email,
                NotifyKind::Windows,
                NotifyKind::Notif,
                NotifyKind::Osd,
                NotifyKind::Pushover,
                NotifyKind::Pushbullet,
                NotifyKind::Apprise,
                NotifyKind::Prowl,
                NotifyKind::Nscript,
            ]
            .into_iter()
            .find(|k| k.mode() == spec.mode);
            match kind {
                Some(k) => match b.test_notification(k).await {
                    Ok(()) => ok(),
                    Err(m) if m.is_empty() => ok(),
                    Err(m) => err(m),
                },
                None => err(NOT_IMPLEMENTED),
            }
        }

        // ---- config -------------------------------------------------------------------
        ("get_config", _) => {
            let json = b
                .config()
                .get_config(p.get_nonempty("section"), p.get_nonempty("keyword"));
            kw("config", Value::from(json))
        }
        ("set_config", _) => {
            let section = p.get("section").unwrap_or("");
            let keyword = p.get_nonempty("keyword");
            let map = flat_params(p);
            let (sec, kwd) = (section.to_owned(), keyword.map(str::to_owned));
            let res =
                match config_blocking(s, move |c| c.set_config(&sec, kwd.as_deref(), &map)).await {
                    Ok(r) => r,
                    Err(e) => return e,
                };
            match res {
                Ok(json) => kw("config", Value::from(json)),
                Err(e) => cfg_err(&e),
            }
        }
        ("set_config_default", _) => {
            let kws: Vec<String> = p.get_all("keyword").to_vec();
            let res = match config_blocking(s, move |c| {
                c.set_config_default(kws.iter().map(String::as_str))
            })
            .await
            {
                Ok(r) => r,
                Err(e) => return e,
            };
            match res {
                Ok(()) => ok(),
                Err(e) => cfg_err(&e),
            }
        }
        ("del_config", _) => {
            let (sec, kwd) = (
                p.get("section").unwrap_or("").to_owned(),
                p.get("keyword").unwrap_or("").to_owned(),
            );
            let res = match config_blocking(s, move |c| c.del_config(&sec, &kwd)).await {
                Ok(r) => r,
                Err(e) => return e,
            };
            match res {
                Ok(()) => ok(),
                Err(e) => cfg_err(&e),
            }
        }
        ("config", "speedlimit") => {
            b.set_speed_limit(parse_speed(value)).await;
            ok()
        }
        ("config", "set_pause") => {
            b.pause_for(p.int("value", 0)).await;
            ok()
        }
        ("config", op @ ("set_apikey" | "set_nzbkey")) => {
            let key = crate::auth::random_key();
            let k = key.clone();
            let res = match config_blocking(s, move |c| {
                c.update(move |cfg| {
                    if op == "set_apikey" {
                        cfg.misc.api_key = Secret::new(k);
                    } else {
                        cfg.misc.nzb_key = Secret::new(k);
                    }
                    Ok(())
                })
            })
            .await
            {
                Ok(r) => r,
                Err(e) => return e,
            };
            match res {
                Ok(()) => kw(
                    if op == "set_apikey" {
                        "apikey"
                    } else {
                        "nzbkey"
                    },
                    key,
                ),
                Err(e) => cfg_err(&e),
            }
        }
        ("config", "regenerate_certs") => kw("value", b.regenerate_certs().await),
        ("config", "create_backup") => {
            let (result, message) = b.create_backup().await;
            kw(
                "value",
                Map::new().with("result", result).with("message", message),
            )
        }
        ("config", "purge_log_files") => {
            b.purge_log_files().await;
            ok()
        }
        ("config", "test_server") => {
            let mut params = p.clone();
            let host = p.get("host").unwrap_or("");
            let msg = if host.is_empty() {
                Some("The hostname is not set.")
            } else if p.int("connections", 0) < 1 {
                Some("There are no connections set. Please set at least one connection.")
            } else {
                None
            };
            if let Some(m) = msg {
                return test_result(false, m);
            }
            let pw = p.get("password").unwrap_or("");
            if !pw.is_empty() && pw.bytes().all(|c| c == b'*') {
                // masked: use the stored password of the named server, if any
                let cfg = b.config().get();
                let stored = p
                    .get("server")
                    .and_then(|n| cfg.server(n))
                    .map(|sv| sv.password.expose().to_owned());
                match stored {
                    Some(real) => params.set("password", real),
                    None => {
                        return test_result(false, "Password masked in ******, please re-enter");
                    }
                }
            }
            let r = b.test_server(&params).await;
            test_result(r.result, &r.message)
        }
        ("config", "test_indexer") => {
            let r = b.test_indexer(p).await;
            test_result(r.result, &r.message)
        }
        // `mode=config` without a known name, and every unknown mode.
        _ => err(NOT_IMPLEMENTED),
    }
}

fn test_result(result: bool, message: &str) -> Reply {
    kw(
        "value",
        Map::new().with("result", result).with("message", message),
    )
}

/// Rejects absolute paths and `..` components in orphan folder names.
fn safe_relative(v: &str) -> bool {
    let p = Path::new(v);
    !p.is_absolute()
        && p.components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
}

fn flat_params(p: &Params) -> BTreeMap<String, String> {
    // Only `value`, `name` and item fields matter to the config layer; hand over every
    // single-valued parameter and let it pick.
    p.keys()
        .filter_map(|k| p.get(k).map(|v| (k.to_owned(), v.to_owned())))
        .collect()
}

fn add_reply(ids: &[NzoId]) -> Reply {
    status_ids(!ids.is_empty(), ids)
}

fn add_request(p: &Params, source: AddSource) -> AddRequest {
    AddRequest {
        source,
        nzbname: p.get_nonempty("nzbname").map(str::to_owned),
        password: p.get_nonempty("password").map(str::to_owned),
        category: p
            .get_nonempty("cat")
            .filter(|c| !c.eq_ignore_ascii_case("none"))
            .map(str::to_owned),
        script: p
            .get_nonempty("script")
            .filter(|c| !c.eq_ignore_ascii_case("default"))
            .map(str::to_owned),
        pp: p.get("pp").and_then(PostProcessing::from_api),
        priority: Priority::from_api_lenient(p.get("priority").unwrap_or("")),
    }
}

/// `config&name=speedlimit` value: `50`/`50%` percent, `500K`/`2M`/`1048576` bytes.
pub(crate) fn parse_speed(v: &str) -> SpeedLimit {
    let v = v.trim();
    if v.is_empty() || v == "0" {
        return SpeedLimit::Unlimited;
    }
    if let Some(n) = v.strip_suffix('%') {
        return n.trim().parse::<u32>().map_or(SpeedLimit::Unlimited, |n| {
            if n == 0 {
                SpeedLimit::Unlimited
            } else {
                SpeedLimit::Percent(n.min(100))
            }
        });
    }
    if let Ok(n) = v.parse::<u64>() {
        return if n <= 100 {
            SpeedLimit::Percent(u32::try_from(n).unwrap_or(100))
        } else {
            SpeedLimit::Bytes(n)
        };
    }
    let (num, mult) = match v.chars().last().map(|c| c.to_ascii_uppercase()) {
        Some('K') => (&v[..v.len() - 1], 1024.0),
        Some('M') => (&v[..v.len() - 1], 1024.0 * 1024.0),
        Some('G') => (&v[..v.len() - 1], 1024.0 * 1024.0 * 1024.0),
        _ => return SpeedLimit::Unlimited,
    };
    num.trim()
        .parse::<f64>()
        .map_or(SpeedLimit::Unlimited, |n| {
            let bytes = (n * mult) as u64;
            if bytes == 0 {
                SpeedLimit::Unlimited
            } else {
                SpeedLimit::Bytes(bytes)
            }
        })
}

async fn queue_default(s: &ApiState, p: &Params) -> Reply {
    let snap = s.backend.queue().await;
    let cats = comma_list(p.get_nonempty("cat").or_else(|| p.get_nonempty("category")));
    let f = QueueFilter {
        start: usize::try_from(p.int("start", 0)).unwrap_or(0),
        limit: usize::try_from(p.int("limit", 0)).unwrap_or(0),
        search: p.get_nonempty("search").map(str::to_owned),
        categories: cats,
        priorities: comma_list(p.get("priority")),
        statuses: comma_list(p.get("status")),
        nzo_ids: comma_list(p.get("nzo_ids")),
    };
    kw(
        "queue",
        views::build_queue(&snap, &f, &s.backend.version(), s.backend.now()),
    )
}

async fn server_stats(s: &ApiState) -> Reply {
    let periods = s.backend.periods();
    let summary = match blocking(s, move |st| st.server_stats(&periods)).await {
        Ok(v) => v,
        Err(e) => return store_err(e),
    };
    let cfg = s.backend.config().get();
    let mut servers = Map::new();
    for sv in &cfg.servers {
        let st = summary.servers.get(&sv.name).cloned().unwrap_or_default();
        let dayvals = |m: &BTreeMap<String, u64>| {
            Value::Map(Map(m
                .iter()
                .map(|(k, v)| (k.clone(), Value::from(*v)))
                .collect()))
        };
        servers.insert(
            sv.name.clone(),
            Map::new()
                .with("total", st.total)
                .with("month", st.month)
                .with("week", st.week)
                .with("day", st.day)
                .with("daily", dayvals(&st.daily))
                .with("articles_tried", dayvals(&st.articles_tried))
                .with("articles_failed", dayvals(&st.articles_failed)),
        );
    }
    top(Map::new()
        .with("total", summary.total)
        .with("month", summary.month)
        .with("week", summary.week)
        .with("day", summary.day)
        .with("servers", servers))
}

async fn history_default(s: &ApiState, p: &Params) -> Reply {
    let b = &s.backend;
    let revision = b.history_revision().await;
    if p.get("last_history_update").is_some() && p.int("last_history_update", 0) == revision {
        return kw("history", false);
    }
    let cfg = b.config().get();
    let start = usize::try_from(p.int("start", 0)).unwrap_or(0);
    let mut limit = usize::try_from(p.int("limit", 0)).unwrap_or(0);
    if limit == 0 {
        limit = usize::try_from(cfg.misc.history_limit).unwrap_or(0);
    }
    let failed_only = p.flag("failed_only");
    let categories = comma_list(p.get_nonempty("cat").or_else(|| p.get_nonempty("category")));
    let statuses: Vec<JobStatus> = comma_list(p.get("status"))
        .iter()
        .filter_map(|s| s.parse().ok())
        .collect();
    let search = p.get_nonempty("search").map(str::to_owned);
    let nzo_ids = ids(p.get("nzo_ids"));
    let archive = p.int("archive", 0) != 0;

    // Jobs still in post-processing come first (not when browsing the archive).
    let pp_all: Vec<_> = if archive {
        Vec::new()
    } else {
        b.postproc_items()
            .await
            .into_iter()
            .filter(|i| {
                let r = &i.record;
                let cat = r.category.clone().unwrap_or_else(|| "*".into());
                search
                    .as_ref()
                    .is_none_or(|q| r.name.to_lowercase().contains(&q.to_lowercase()))
                    && (categories.is_empty()
                        || categories
                            .iter()
                            .any(|c| *c == cat || (c == "Default" && cat == "*")))
                    && (failed_only && r.status == JobStatus::Failed
                        || !failed_only && (statuses.is_empty() || statuses.contains(&r.status)))
                    && (nzo_ids.is_empty() || nzo_ids.contains(&r.nzo_id))
            })
            .collect()
    };
    let pp_size = pp_all.len();
    let unlimited = limit == 0;
    let (pp_page, db_limit) = if start > pp_size {
        (Vec::new(), limit)
    } else if unlimited {
        (pp_all[start..].to_vec(), 0)
    } else {
        let end = (start + limit).min(pp_size);
        let page = pp_all[start..end].to_vec();
        let remaining = limit.saturating_sub(page.len());
        (page, remaining)
    };
    let db_start = start.saturating_sub(pp_size);
    let query = HistoryQuery {
        start: db_start,
        limit: Some(if unlimited { 0 } else { db_limit.max(1) }),
        search,
        categories,
        statuses,
        failed_only,
        nzo_ids,
        archive,
    };
    let want_rows = unlimited || db_limit > 0;
    let (rows, total) = match blocking(s, move |st| st.history(&query)).await {
        Ok(v) => v,
        Err(e) => return store_err(e),
    };
    let rows = if want_rows { rows } else { Vec::new() };

    let pp_ids: Vec<&NzoId> = pp_page.iter().map(|i| &i.record.nzo_id).collect();
    let mut slots: Vec<Value> = pp_page
        .iter()
        .map(|i| views::history_slot(&i.record, Some(i), false))
        .collect();
    for r in rows.iter().filter(|r| !pp_ids.contains(&&r.nzo_id)) {
        let retry_possible = !r.path.is_empty() && Path::new(&r.path).is_dir();
        slots.push(views::history_slot(r, None, retry_possible));
    }

    let periods = b.periods();
    let sums = match blocking(s, move |st| st.server_stats(&periods)).await {
        Ok(v) => v,
        Err(e) => return store_err(e),
    };
    let unit = |n: u64| to_units(n as f64, "");
    kw(
        "history",
        Map::new()
            .with("total_size", unit(sums.total))
            .with("month_size", unit(sums.month))
            .with("week_size", unit(sums.week))
            .with("day_size", unit(sums.day))
            .with("slots", Value::List(slots))
            .with("ppslots", pp_size)
            .with("noofslots", total + pp_size)
            .with("last_history_update", revision)
            .with("version", b.version()),
    )
}

async fn history_delete(s: &ApiState, p: &Params, value: &str) -> Reply {
    let b = &s.backend;
    let archive = p.get("archive") != Some("0");
    let del_files = p.flag("del_files");
    let search = p.get_nonempty("search").map(str::to_owned);
    let special = value.to_ascii_lowercase();
    if matches!(special.as_str(), "all" | "failed" | "completed") {
        let mut paths = Vec::new();
        if (special == "all" || special == "failed") && del_files {
            let q = search.clone();
            match blocking(s, move |st| st.history_failed_paths(q.as_deref())).await {
                Ok(v) => paths = v.into_iter().map(std::path::PathBuf::from).collect(),
                Err(e) => return store_err(e),
            }
        }
        let purge_failed = special == "all" || special == "failed";
        if purge_failed
            && let Err(e) = b
                .history_purge(PurgeScope::Failed, search.clone(), archive)
                .await
        {
            return store_err(e);
        }
        let purge_completed = special == "all" || special == "completed";
        if purge_completed
            && let Err(e) = b
                .history_purge(PurgeScope::Completed, search, archive)
                .await
        {
            return store_err(e);
        }
        b.remove_paths(paths).await;
        return ok();
    }
    let list = ids(Some(value));
    if list.is_empty() {
        return err(NO_VALUE);
    }
    // Jobs still in post-processing are always deleted permanently.
    let in_pp: Vec<NzoId> = b
        .postproc_items()
        .await
        .into_iter()
        .map(|i| i.record.nzo_id)
        .filter(|id| list.contains(id))
        .collect();
    if !in_pp.is_empty() {
        b.cancel_pp(&in_pp).await;
    }
    let rest: Vec<NzoId> = list.into_iter().filter(|i| !in_pp.contains(i)).collect();
    let r2 = rest.clone();
    let paths = blocking(s, move |st| {
        let mut paths = Vec::new();
        for id in &r2 {
            if del_files
                && let Some(r) = st.history_get(id)?
                && !r.path.is_empty()
            {
                paths.push(std::path::PathBuf::from(r.path));
            }
        }
        Ok(paths)
    })
    .await;
    let paths = match paths {
        Ok(p) => p,
        Err(e) => return store_err(e),
    };
    if let Err(e) = b.history_remove(&rest, archive).await {
        return store_err(e);
    }
    b.remove_paths(paths).await;
    ok()
}

/// Renders a reply as `(content_type, body)` for `output=xml` or JSON.
pub(crate) fn render(reply: &Reply, xml: bool) -> (&'static str, String) {
    let (keyword, value): (&str, Value) = match reply {
        Reply::Ok => ("result", Value::Map(Map::new().with("status", true))),
        Reply::Err(m) => (
            "result",
            Value::Map(Map::new().with("status", false).with("error", m.as_str())),
        ),
        Reply::Data { keyword, data } => {
            if xml {
                (
                    if keyword.is_empty() {
                        "result"
                    } else {
                        keyword
                    },
                    data.clone(),
                )
            } else if keyword.is_empty() && data.is_container() {
                ("", data.clone())
            } else {
                (keyword, Value::Map(Map::new().with(*keyword, data.clone())))
            }
        }
        // Raw replies never go through `render`; the server handles them directly.
        Reply::Plain(_) | Reply::Download(_) => {
            return ("text/plain; charset=utf-8", String::new());
        }
    };
    if xml {
        ("text/xml; charset=utf-8", value.to_xml(keyword))
    } else {
        ("application/json; charset=utf-8", value.to_json())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_unique_keys() {
        for (i, a) in CALLS.iter().enumerate() {
            for b in &CALLS[i + 1..] {
                assert!(!(a.mode == b.mode && a.name == b.name), "{a:?}");
            }
        }
    }

    #[test]
    fn resolve_falls_back() {
        assert_eq!(resolve("queue", "woooops").name, "");
        assert_eq!(resolve("queue", "delete").name, "delete");
        assert_eq!(resolve("nope", "").level, 4);
        assert_eq!(resolve("", "").level, 4);
        assert!(resolve("config", "").config_locked);
        // `sessions&name=weird` falls back to the level-3 list entry
        assert_eq!(resolve("sessions", "weird").level, 3);
    }

    #[test]
    fn speed_parsing() {
        assert_eq!(parse_speed(""), SpeedLimit::Unlimited);
        assert_eq!(parse_speed("0"), SpeedLimit::Unlimited);
        assert_eq!(parse_speed("50"), SpeedLimit::Percent(50));
        assert_eq!(parse_speed("50%"), SpeedLimit::Percent(50));
        assert_eq!(parse_speed("500K"), SpeedLimit::Bytes(512_000));
        assert_eq!(parse_speed("2M"), SpeedLimit::Bytes(2 * 1024 * 1024));
        assert_eq!(parse_speed("1048576"), SpeedLimit::Bytes(1_048_576));
        assert_eq!(parse_speed("1.5M"), SpeedLimit::Bytes(1_572_864));
    }

    #[test]
    fn render_rules() {
        let (_, j) = render(&Reply::Ok, false);
        assert_eq!(j, r#"{"status":true}"#);
        let (_, x) = render(&Reply::Err("bad".into()), true);
        assert!(x.contains("<result><status>False</status>\n<error>bad</error>\n</result>"));
        let (_, j) = render(&kw("position", 0), false);
        assert_eq!(j, r#"{"position":0}"#);
        let (_, j) = render(&top(Map::new().with("status", true)), false);
        assert_eq!(j, r#"{"status":true}"#);
        let (_, j) = render(&kw("history", false), false);
        assert_eq!(j, r#"{"history":false}"#);
    }
}
