//! Contract tests: every `/api` mode in `docs/spec/api.md` has a table entry here asserting the
//! JSON shape (field names and value types) and the XML rendering, run against `FakeBackend`.
//! `every_call_has_a_contract_case` fails when a mode lacks a case, and
//! `call_table_matches_spec` cross-checks the call table against the spec text.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::redundant_clone,
    clippy::needless_pass_by_value
)]

mod common;

use axum::http::StatusCode;
use common::{Harness, Req};
use fenzbd_api::Backend as _;
use fenzbd_api::modes::CALLS;
use serde_json::{Value, json};

// ---- JSON shape checking --------------------------------------------------------------------

/// Leaves: "s" string, "i" integer, "b" bool, "n" null, "s|n" nullable string.
/// `[elem]` = non-empty array whose elements all match. Objects must have exactly the given keys;
/// a key ending in `?` is optional; the single key `"*"` means a non-empty map of arbitrary keys
/// whose values all match. The open leaves "o" (any object), "a" (any array) and "?" (anything)
/// are rejected unless the case is on the explicit `open` allowlist.
fn check_shape(shape: &Value, actual: &Value, path: &str, open: bool) {
    match shape {
        Value::String(t) => {
            let ok = match t.as_str() {
                "s" => actual.is_string(),
                "i" => actual.is_i64() || actual.is_u64(),
                "b" => actual.is_boolean(),
                "n" => actual.is_null(),
                "s|n" => actual.is_string() || actual.is_null(),
                "o" | "a" | "?" => {
                    assert!(open, "{path}: open shape leaf `{t}` is not allowed here");
                    match t.as_str() {
                        "o" => actual.is_object(),
                        "a" => actual.is_array(),
                        _ => true,
                    }
                }
                other => panic!("bad shape leaf {other}"),
            };
            assert!(ok, "{path}: expected {t}, got {actual}");
        }
        Value::Array(elem) => {
            let arr = actual
                .as_array()
                .unwrap_or_else(|| panic!("{path}: expected array, got {actual}"));
            assert!(
                !arr.is_empty(),
                "{path}: fixture must produce a non-empty array"
            );
            for (i, a) in arr.iter().enumerate() {
                check_shape(&elem[0], a, &format!("{path}[{i}]"), open);
            }
        }
        Value::Object(m) => {
            let obj = actual
                .as_object()
                .unwrap_or_else(|| panic!("{path}: expected object, got {actual}"));
            if let Some(each) = m.get("*") {
                assert!(
                    !obj.is_empty(),
                    "{path}: fixture must produce a non-empty map"
                );
                for (k, v) in obj {
                    check_shape(each, v, &format!("{path}.{k}"), open);
                }
                return;
            }
            let required: Vec<&str> = m
                .keys()
                .map(String::as_str)
                .filter(|k| !k.ends_with('?'))
                .collect();
            let optional: Vec<&str> = m
                .keys()
                .map(String::as_str)
                .filter(|k| k.ends_with('?'))
                .map(|k| k.trim_end_matches('?'))
                .collect();
            for k in &required {
                assert!(obj.contains_key(*k), "{path}: missing key {k}");
            }
            for k in obj.keys() {
                assert!(
                    required.contains(&k.as_str()) || optional.contains(&k.as_str()),
                    "{path}: unexpected key {k}"
                );
            }
            for (k, v) in obj {
                let shape_key = if m.contains_key(k) {
                    k.clone()
                } else {
                    format!("{k}?")
                };
                check_shape(&m[&shape_key], v, &format!("{path}.{k}"), open);
            }
        }
        _ => panic!("bad shape"),
    }
}

// ---- format validators (no regex dependency) -------------------------------------------------------

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// `"%.2f"`: digits, a dot, exactly two decimals.
fn is_mb(s: &str) -> bool {
    s.split_once('.')
        .is_some_and(|(a, b)| digits(a) && digits(b) && b.len() == 2)
}

/// `to_units`: `123`, `12 K`, `1.5 M`, `1.2 GB`, with an optional leading `-`.
fn is_size(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let (num, unit) = s.split_once(' ').unwrap_or((s, ""));
    let num_ok = match num.split_once('.') {
        Some((a, b)) => digits(a) && digits(b) && b.len() == 1 && !unit.is_empty(),
        None => digits(num),
    };
    let unit_ok = unit.is_empty()
        || (unit.len() <= 2
            && "KMGTP".contains(&unit[..1])
            && (unit.len() == 1 || unit.ends_with('B')))
        || unit == "B";
    num_ok && unit_ok
}

/// `H:MM:SS` or `D:HH:MM:SS`.
fn is_timeleft(s: &str) -> bool {
    let parts: Vec<&str> = s.split(':').collect();
    (parts.len() == 3 || parts.len() == 4)
        && digits(parts[0])
        && parts[1..].iter().all(|p| digits(p) && p.len() == 2)
}

/// Integer 0..=100 as text.
fn is_pct(s: &str) -> bool {
    digits(s) && s.parse::<u32>().is_ok_and(|n| n <= 100)
}

/// `3d`, `5h`, `10m` or `-`.
fn is_age(s: &str) -> bool {
    s == "-" || (s.len() > 1 && digits(&s[..s.len() - 1]) && "dhm".contains(&s[s.len() - 1..]))
}

fn is_pause_int(s: &str) -> bool {
    s == "0"
        || s.trim_start_matches('-')
            .split_once(':')
            .is_some_and(|(m, sec)| digits(m) && sec.len() == 2 && digits(sec))
}

fn fmt_ok(v: &Value, key: &str, f: fn(&str) -> bool, path: &str) {
    let s = v[key]
        .as_str()
        .unwrap_or_else(|| panic!("{path}.{key}: not a string"));
    assert!(f(s), "{path}.{key}: bad format {s:?}");
}

fn check_header_formats(v: &Value, path: &str) {
    for k in [
        "diskspace1",
        "diskspace2",
        "diskspacetotal1",
        "diskspacetotal2",
    ] {
        fmt_ok(v, k, is_mb, path);
    }
    for k in [
        "diskspace1_norm",
        "diskspace2_norm",
        "quota",
        "left_quota",
        "cache_size",
    ] {
        fmt_ok(v, k, is_size, path);
    }
    fmt_ok(v, "pause_int", is_pause_int, path);
    for k in ["speedlimit", "speedlimit_abs", "have_warnings", "cache_art"] {
        fmt_ok(v, k, digits, path);
    }
}

/// Format checks for the responses that carry sizes, times and percentages.
fn check_formats(mode: &str, name: &str, j: &Value) {
    if !name.is_empty() {
        return;
    }
    match mode {
        "queue" => {
            let q = &j["queue"];
            check_header_formats(q, "queue");
            fmt_ok(q, "kbpersec", is_mb, "queue");
            fmt_ok(q, "speed", is_size, "queue");
            for k in ["mb", "mbleft"] {
                fmt_ok(q, k, is_mb, "queue");
            }
            for k in ["size", "sizeleft"] {
                fmt_ok(q, k, is_size, "queue");
            }
            fmt_ok(q, "timeleft", is_timeleft, "queue");
            for s in q["slots"].as_array().unwrap() {
                for k in ["mb", "mbleft", "mbmissing"] {
                    fmt_ok(s, k, is_mb, "slot");
                }
                for k in ["size", "sizeleft"] {
                    fmt_ok(s, k, is_size, "slot");
                }
                fmt_ok(s, "percentage", is_pct, "slot");
                fmt_ok(s, "timeleft", is_timeleft, "slot");
                fmt_ok(s, "avg_age", is_age, "slot");
            }
        }
        "history" => {
            let h = &j["history"];
            for k in ["total_size", "month_size", "week_size", "day_size"] {
                fmt_ok(h, k, is_size, "history");
            }
            for s in h["slots"].as_array().unwrap() {
                fmt_ok(s, "size", is_size, "history slot");
            }
        }
        "status" | "fullstatus" => {
            let st = &j["status"];
            check_header_formats(st, "status");
            for s in st["servers"].as_array().unwrap() {
                fmt_ok(s, "serverbps", is_size, "server");
            }
        }
        "get_files" => {
            for f in j["files"].as_array().unwrap() {
                for k in ["mb", "mbleft", "bytes"] {
                    fmt_ok(f, k, is_mb, "file");
                }
                fmt_ok(f, "age", is_age, "file");
            }
        }
        _ => {}
    }
}

#[test]
fn format_validators_are_sane() {
    assert!(is_mb("1.00") && !is_mb("1.0") && !is_mb("1"));
    assert!(
        is_size("0")
            && is_size("0 B")
            && is_size("512 K")
            && is_size("1.5 M")
            && is_size("1.2 GB")
            && is_size("-2 KB")
    );
    assert!(!is_size("1.5") && !is_size("1.55 M") && !is_size("5 X"));
    assert!(is_timeleft("0:05:12") && is_timeleft("1:02:03:04") && !is_timeleft("0:5:12"));
    assert!(is_pct("0") && is_pct("100") && !is_pct("101") && !is_pct("5%"));
    assert!(is_age("3d") && is_age("-") && !is_age("3x"));
    assert!(
        is_pause_int("0") && is_pause_int("2:05") && is_pause_int("-0:05") && !is_pause_int("2:5")
    );
}

// ---- tiny XML parser + independent expectation ----------------------------------------------------

#[derive(Debug, Default)]
struct Node {
    name: String,
    text: String,
    children: Vec<Node>,
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn parse_xml(doc: &str) -> Node {
    let body = doc
        .strip_prefix("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n")
        .expect("xml header");
    let mut stack: Vec<Node> = vec![Node::default()];
    let mut rest = body;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("</") {
            let end = r.find('>').unwrap();
            let name = &r[..end];
            let node = stack.pop().unwrap();
            assert_eq!(node.name, name, "mismatched close tag");
            stack.last_mut().unwrap().children.push(node);
            rest = &r[end + 1..];
        } else if let Some(r) = rest.strip_prefix('<') {
            let end = r.find('>').unwrap();
            stack.push(Node {
                name: r[..end].to_owned(),
                ..Node::default()
            });
            rest = &r[end + 1..];
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            let text = &rest[..end];
            if !text.trim_matches('\n').is_empty() || stack.last().unwrap().children.is_empty() {
                stack
                    .last_mut()
                    .unwrap()
                    .text
                    .push_str(&unescape(text.trim_matches('\n')));
            }
            rest = &rest[end..];
        }
    }
    assert_eq!(stack.len(), 1, "unclosed tags");
    stack.pop().unwrap().children.pop().expect("root element")
}

fn item_name(parent: &str, default: &'static str) -> String {
    match parent {
        "categories" => "category",
        "servers" => "server",
        "rss" => "feed",
        "indexers" => "indexer",
        "scripts" => "script",
        "warnings" => "warning",
        "files" => "file",
        "jobs" => "job",
        _ => default,
    }
    .to_owned()
}

/// Asserts that XML node `n` renders JSON value `v` per spec section 2.1.
fn xml_matches(v: &Value, n: &Node, path: &str, lenient: bool) {
    match v {
        Value::Object(m) => {
            let names: Vec<&str> = n.children.iter().map(|c| c.name.as_str()).collect();
            let keys: Vec<&str> = m.keys().map(String::as_str).collect();
            assert_eq!(names, keys, "{path}: child tags");
            for (c, k) in n.children.iter().zip(m.keys()) {
                xml_matches(&m[k], c, &format!("{path}/{k}"), lenient);
            }
        }
        Value::Array(a) => {
            assert_eq!(n.children.len(), a.len(), "{path}: item count");
            for (c, item) in n.children.iter().zip(a) {
                let want = match item {
                    Value::Object(_) => item_name(&n.name, "slot"),
                    Value::Array(_) => item_name(&n.name, "list"),
                    _ => item_name(&n.name, "item"),
                };
                assert_eq!(c.name, want, "{path}: item tag");
                xml_matches(item, c, &format!("{path}/{want}"), lenient);
            }
        }
        Value::Null => assert_eq!(n.text, "", "{path}"),
        Value::Bool(b) => assert_eq!(n.text, if *b { "True" } else { "False" }, "{path}"),
        Value::Number(x) => assert_eq!(n.text, x.to_string(), "{path}"),
        Value::String(s) => {
            if !lenient {
                assert_eq!(&n.text, s, "{path}");
            }
        }
    }
}

// ---- case table -------------------------------------------------------------------------------------

const A: &str = "SABnzbd_nzo_aaaa0001";

struct Case {
    mode: &'static str,
    name: &'static str,
    query: String,
    shape: Value,
    /// `Some(tag)`: JSON is `{tag: X}` and the XML root is `<tag>` rendering X.
    /// `None`: JSON is the top level and the XML root is `<result>`.
    xml_root: Option<&'static str>,
    /// Multipart upload (field, file name) sent as a POST body.
    upload: Option<(&'static str, &'static str)>,
    /// Setup run against each fresh harness before the call.
    prelude: Option<Prelude>,
    /// On the explicit allowlist of cases whose payload is genuinely open-ended (see `OPEN`).
    open: bool,
}

type Prelude =
    for<'a> fn(&'a Harness) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>>;

/// The only cases allowed to use the open shape leaves "o" / "a" / "?":
/// - `get_config`: the config tree has dozens of sections and hundreds of options whose set
///   follows `fenzbd-config`; `config_roundtrip` and `get_config_sections` check its content.
const OPEN: &[(&str, &str)] = &[("get_config", "")];

fn case(
    mode: &'static str,
    name: &'static str,
    query: &str,
    shape: Value,
    root: Option<&'static str>,
) -> Case {
    Case {
        mode,
        name,
        query: query.to_owned(),
        shape,
        xml_root: root,
        upload: None,
        prelude: None,
        open: OPEN.contains(&(mode, name)),
    }
}

impl Case {
    fn upload(mut self, field: &'static str, filename: &'static str) -> Self {
        self.upload = Some((field, filename));
        self
    }
    fn prelude(mut self, p: Prelude) -> Self {
        self.prelude = Some(p);
        self
    }
}

fn prelude_server_stats(
    h: &Harness,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + '_>> {
    Box::pin(async move {
        h.api_json("mode=set_config&section=servers&name=news.example.com&host=news.example.com&connections=4")
            .await;
        h.fake
            .store()
            .stats_add(&[fenzbd_store::StatDelta {
                server: "news.example.com".into(),
                day: "2023-11-14".into(),
                bytes: 1000,
                tried: 3,
                failed: 1,
            }])
            .unwrap();
    })
}

fn prelude_login(h: &Harness) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + '_>> {
    Box::pin(async move {
        h.fake.configure(|c| {
            c.misc.username = "alice".into();
            c.misc.password = "s3cret".into();
        });
        let r = h
            .send(Req::post_form("/login", "username=alice&password=s3cret"))
            .await;
        assert_eq!(r.status, StatusCode::FOUND);
    })
}

/// A fresh harness with the case's prelude applied.
async fn fresh(c: &Case) -> Harness {
    let h = Harness::new();
    if let Some(p) = c.prelude {
        p(&h).await;
    }
    h
}

/// Runs the case's request (GET, or multipart POST for uploads) with the given output format.
async fn run_case(h: &Harness, c: &Case, output: &str) -> common::Resp {
    match c.upload {
        None => h.api(&format!("{}&output={output}", c.query)).await,
        Some((field, filename)) => {
            let (ct, body) = common::multipart(&[], &[(field, filename, b"<nzb/>")]);
            let mut r = Req::get(format!(
                "/api?{}&output={output}&apikey={}",
                c.query,
                h.fake.api_key()
            ));
            r.method = axum::http::Method::POST;
            r.headers.push(("content-type".into(), ct));
            r.body = body;
            h.send(r).await
        }
    }
}

fn okc(mode: &'static str, name: &'static str, query: &str) -> Case {
    case(mode, name, query, json!({"status": "b"}), None)
}

fn queue_slot() -> Value {
    json!({
        "index": "i", "nzo_id": "s", "unpackopts": "s", "priority": "s", "script": "s",
        "filename": "s", "labels": ["s"], "password": "s", "cat": "s", "mbleft": "s", "mb": "s",
        "size": "s", "sizeleft": "s", "percentage": "s", "mbmissing": "s", "direct_unpack": "s|n",
        "status": "s", "timeleft": "s", "avg_age": "s", "time_added": "i"
    })
}

fn header_keys() -> Value {
    json!({
        "version": "s", "paused": "b", "pause_int": "s", "paused_all": "b", "diskspace1": "s",
        "diskspace2": "s", "diskspace1_norm": "s", "diskspace2_norm": "s", "diskspacetotal1": "s",
        "diskspacetotal2": "s", "speedlimit": "s", "speedlimit_abs": "s", "have_warnings": "s",
        "finishaction": "s|n", "quota": "s", "have_quota": "b", "left_quota": "s",
        "cache_art": "s", "cache_size": "s"
    })
}

fn merge(a: &Value, b: &Value) -> Value {
    let mut m = a.as_object().unwrap().clone();
    m.extend(b.as_object().unwrap().clone());
    Value::Object(m)
}

fn server_row() -> Value {
    json!({
        "servername": "s", "serveractive": "b", "serveractiveconn": "i", "servertotalconn": "i",
        "serverconnections": [{"thrdnum": "i", "art_name": "s", "nzf_name": "s", "nzo_name": "s"}],
        "serverssl": "b", "serversslinfo": "s", "serveripaddress": "s|n", "servercanonname": "s|n",
        "serverwarning": "s", "servererror": "s", "serverpriority": "i", "serveroptional": "b",
        "serverbps": "s"
    })
}

fn status_shape() -> Value {
    merge(
        &header_keys(),
        &json!({
            "logfile": "s", "weblogfile": "s", "webdir": "s", "loglevel": "s", "folders": ["s"],
            "configfn": "s",
            "warnings": [{"type": "s", "text": "s", "time": "i", "origin": "s"}],
            "uptime": "s", "color_scheme": "s", "confighelpuri": "s", "pid": "i", "active_lang": "s",
            "rtl": "b", "my_lcldata": "s", "my_home": "s", "url_base": "s", "windows": "b",
            "macos": "b", "power_options": "b", "pp_pause_event": "b", "new_release": "s",
            "new_rel_url": "s", "cache_buster": "s", "delayed_assembler": "i", "loadavg": "s",
            "pystone": "i", "downloaddir": "s", "downloaddirspeed": "i", "completedir": "s",
            "completedirspeed": "i", "internetbandwidth": "i", "active_socks5_proxy": "s",
            "localipv4": "s", "publicipv4": "s", "ipv6": "s", "dnslookup": "s",
            "servers": [server_row()]
        }),
    )
}

fn file_row() -> Value {
    json!({"filename": "s", "set?": "s", "mbleft": "s", "mb": "s", "bytes": "s", "age": "s",
           "nzf_id": "s", "status": "s"})
}

fn history_slot() -> Value {
    json!({
        "completed": "i", "name": "s", "nzb_name": "s", "category": "s", "pp": "s", "script": "s",
        "report": "s", "url": "s", "status": "s", "nzo_id": "s", "storage": "s", "path": "s",
        "script_line": "s", "download_time": "i", "postproc_time": "i",
        "stage_log": [{"name": "s", "actions": ["s"]}], "downloaded": "i", "fail_message": "s",
        "url_info": "s", "bytes": "i", "md5sum": "s", "password": "s", "duplicate_key": "s|n",
        "archive": "b", "time_added": "i", "size": "s", "action_line": "s", "loaded": "b",
        "retry": "b"
    })
}

#[rustfmt::skip]
fn cases() -> Vec<Case> {
    let ok_status = json!({"status": "b"});
    let ids = json!({"status": "b", "nzo_ids": ["s"]});
    let value_obj = json!({"result": "b", "message": "s"});
    vec![
        case("server_stats", "", "mode=server_stats",
            json!({"total": "i", "month": "i", "week": "i", "day": "i", "servers": {"*": {
                "total": "i", "month": "i", "week": "i", "day": "i", "daily": {"*": "i"},
                "articles_tried": {"*": "i"}, "articles_failed": {"*": "i"}}}}), None)
            .prelude(prelude_server_stats),
        case("get_config", "", "mode=get_config", json!({"config": "o"}), Some("config")),
        case("set_config", "", "mode=set_config&section=misc&keyword=language&value=nl",
            json!({"config": {"misc": {"language": "s"}}}), Some("config")),
        okc("set_config_default", "", "mode=set_config_default&keyword=language"),
        okc("del_config", "", "mode=del_config&section=categories&keyword=nope"),
        case("translate", "", "mode=translate&value=abc", json!({"value": "s"}), Some("value")),
        case("addfile", "", "mode=addfile&cat=tv", ids.clone(), None).upload("name", "a.nzb"),
        case("retry", "", "mode=retry&value=SABnzbd_nzo_failed01",
            json!({"status": "b", "nzo_id": "s"}), None),
        case("cancel_pp", "", "mode=cancel_pp&value=SABnzbd_nzo_pp000001", ids.clone(), None),
        case("addlocalfile", "", "mode=addlocalfile&name={NZB}", ids.clone(), None),
        case("switch", "", &format!("mode=switch&value={A}&value2=1"),
            json!({"result": {"position": "i", "priority": "i"}}), Some("result")),
        case("change_cat", "", &format!("mode=change_cat&value={A}&value2=movies"),
            json!({"status": "b"}), Some("status")),
        case("change_script", "", &format!("mode=change_script&value={A}&value2=notify.py"),
            json!({"status": "b"}), Some("status")),
        case("change_opts", "", &format!("mode=change_opts&value={A}&value2=2"),
            json!({"status": "b"}), Some("status")),
        case("fullstatus", "", "mode=fullstatus", json!({"status": status_shape()}), Some("status")),
        case("get_files", "", &format!("mode=get_files&value={A}"),
            json!({"files": [file_row()]}), Some("files")),
        case("move_nzf_bulk", "", &format!("mode=move_nzf_bulk&name=top&value={A}&nzf_ids=x,y"),
            json!({"status": "b", "nzf_ids": ["s"]}), None),
        case("addurl", "", "mode=addurl&name=http://example.com/a.nzb", ids.clone(), None),
        okc("pause", "", "mode=pause"),
        okc("resume", "", "mode=resume"),
        okc("shutdown", "", "mode=shutdown"),
        case("warnings", "", "mode=warnings",
            json!({"warnings": [{"type": "s", "text": "s", "time": "i", "origin": "s"}]}), Some("warnings")),
        case("showlog", "", "mode=showlog", json!("n"), None),
        case("scriptlog", "", "mode=scriptlog&value=SABnzbd_nzo_done0001", json!("n"), None),
        case("sessions", "", "mode=sessions",
            json!({"sessions": [{"id": "s", "created": "i", "last_seen": "i", "expires": "i",
                                 "ip": "s", "user_agent": "s"}]}), Some("sessions"))
            .prelude(prelude_login),
        case("sessions", "delete", "mode=sessions&name=delete&value=0123456789abcdef",
            json!({"status": "b", "error": "s"}), None),
        okc("sessions", "delete_all", "mode=sessions&name=delete_all"),
        case("get_cats", "", "mode=get_cats", json!({"categories": ["s"]}), Some("categories")),
        case("get_scripts", "", "mode=get_scripts", json!({"scripts": ["s"]}), Some("scripts")),
        case("version", "", "mode=version", json!({"version": "s"}), Some("version")),
        case("auth", "", "mode=auth&key=x", json!({"auth": "s"}), Some("auth")),
        okc("restart", "", "mode=restart"),
        okc("restart_repair", "", "mode=restart_repair"),
        okc("disconnect", "", "mode=disconnect"),
        case("gc_stats", "", "mode=gc_stats", json!({"value": ["s"]}), Some("value")),
        case("eval_sort", "", "mode=eval_sort&sort_string=%25t&job_name=Job",
            json!({"result": "s"}), Some("result")),
        okc("watched_now", "", "mode=watched_now"),
        okc("resume_pp", "", "mode=resume_pp"),
        okc("pause_pp", "", "mode=pause_pp"),
        okc("rss_now", "", "mode=rss_now"),
        case("nzbsearch", "", "mode=nzbsearch&search=x",
            json!({"nzbsearch": {"query": "s", "results": [{"title": "s", "age": "s"}],
                                 "total": "i", "total_available": "i"}}), Some("nzbsearch")),
        case("nzbsearch", "caps", "mode=nzbsearch&name=caps",
            json!({"nzbsearch": {"categories": ["s"], "indexers": ["s"]}}), Some("nzbsearch")),
        case("browse", "", "mode=browse&name={TMP}",
            json!({"paths": [{"name": "s", "path": "s", "dir": "b"}]}), Some("paths")),
        case("retry_all", "", "mode=retry_all", json!({"status": ["s|n"]}), Some("status")),
        okc("reset_quota", "", "mode=reset_quota"),
        okc("test_email", "", "mode=test_email"),
        okc("test_windows", "", "mode=test_windows"),
        okc("test_notif", "", "mode=test_notif"),
        okc("test_osd", "", "mode=test_osd"),
        okc("test_pushover", "", "mode=test_pushover"),
        okc("test_pushbullet", "", "mode=test_pushbullet"),
        okc("test_apprise", "", "mode=test_apprise"),
        case("test_prowl", "", "mode=test_prowl", json!({"status": "b", "error": "s"}), None),
        okc("test_nscript", "", "mode=test_nscript"),
        case("queue", "", "mode=queue",
            json!({"queue": merge(&header_keys(), &json!({
                "kbpersec": "s", "speed": "s", "mbleft": "s", "mb": "s", "sizeleft": "s", "size": "s",
                "noofslots_total": "i", "status": "s", "timeleft": "s", "noofslots": "i",
                "start": "i", "limit": "i", "finish": "i", "slots": [queue_slot()]}))}),
            Some("queue")),
        case("queue", "delete", &format!("mode=queue&name=delete&value={A}"), ids.clone(), None),
        case("queue", "delete_nzf", &format!("mode=queue&name=delete_nzf&value={A}&value2=x"),
            json!({"status": "b", "nzf_ids": ["s"]}), None),
        case("queue", "rename", &format!("mode=queue&name=rename&value={A}&value2=New"), ok_status.clone(), None),
        okc("queue", "change_complete_action", "mode=queue&name=change_complete_action&value=shutdown_pc"),
        case("queue", "purge", "mode=queue&name=purge", ids.clone(), None),
        case("queue", "pause", &format!("mode=queue&name=pause&value={A}"), ids.clone(), None),
        case("queue", "resume", &format!("mode=queue&name=resume&value={A}"), ids.clone(), None),
        case("queue", "priority", &format!("mode=queue&name=priority&value={A}&value2=2"),
            json!({"position": "i"}), Some("position")),
        okc("queue", "sort", "mode=queue&name=sort&sort=name&dir=asc"),
        case("history", "", "mode=history",
            json!({"history": {
                "total_size": "s", "month_size": "s", "week_size": "s", "day_size": "s",
                "slots": [history_slot()], "ppslots": "i", "noofslots": "i",
                "last_history_update": "i", "version": "s"}}),
            Some("history")),
        okc("history", "delete", "mode=history&name=delete&value=SABnzbd_nzo_done0001"),
        okc("history", "mark_as_completed", "mode=history&name=mark_as_completed&value=SABnzbd_nzo_done0001"),
        case("status", "", "mode=status", json!({"status": status_shape()}), Some("status")),
        okc("status", "unblock_server", "mode=status&name=unblock_server&value=s"),
        okc("status", "delete_orphan", "mode=status&name=delete_orphan&value=orphan1"),
        okc("status", "delete_all_orphan", "mode=status&name=delete_all_orphan"),
        okc("status", "add_orphan", "mode=status&name=add_orphan&value=orphan1"),
        okc("status", "add_all_orphan", "mode=status&name=add_all_orphan"),
        case("config", "", "mode=config", json!({"status": "b", "error": "s"}), None),
        okc("config", "speedlimit", "mode=config&name=speedlimit&value=50"),
        okc("config", "set_pause", "mode=config&name=set_pause&value=5"),
        case("config", "set_apikey", "mode=config&name=set_apikey", json!({"apikey": "s"}), Some("apikey")),
        case("config", "set_nzbkey", "mode=config&name=set_nzbkey", json!({"nzbkey": "s"}), Some("nzbkey")),
        case("config", "regenerate_certs", "mode=config&name=regenerate_certs", json!({"value": "b"}), Some("value")),
        case("config", "test_server", "mode=config&name=test_server&host=h&connections=2",
            json!({"value": value_obj.clone()}), Some("value")),
        case("config", "test_indexer", "mode=config&name=test_indexer&host=h",
            json!({"value": value_obj.clone()}), Some("value")),
        case("config", "create_backup", "mode=config&name=create_backup",
            json!({"value": value_obj}), Some("value")),
        okc("config", "purge_log_files", "mode=config&name=purge_log_files"),
    ]
}

/// Cases that are not JSON/XML reports.
fn is_raw(c: &Case) -> bool {
    matches!(c.mode, "showlog" | "scriptlog")
}

#[tokio::test]
async fn every_call_has_a_contract_case() {
    let cs = cases();
    for spec in CALLS {
        assert!(
            cs.iter()
                .any(|c| c.mode == spec.mode && c.name == spec.name),
            "no contract case for mode={} name={}",
            spec.mode,
            spec.name
        );
    }
    for c in &cs {
        assert!(
            CALLS.iter().any(|s| s.mode == c.mode && s.name == c.name),
            "case for unknown call {}/{}",
            c.mode,
            c.name
        );
    }
}

#[tokio::test]
async fn json_shapes_for_every_call() {
    for c in cases() {
        if is_raw(&c) {
            continue;
        }
        let h = fresh(&c).await;
        let r = run_case(&h, &c, "json").await;
        assert_eq!(
            r.status,
            StatusCode::OK,
            "{}/{}: {}",
            c.mode,
            c.name,
            r.body
        );
        assert!(
            r.header("content-type").starts_with("application/json"),
            "{}",
            c.mode
        );
        assert_eq!(r.header("cache-control"), "no-store");
        assert_eq!(r.header("pragma"), "no-cache");
        assert_eq!(r.header("access-control-allow-origin"), "*");
        let j = r.json();
        if !(c.mode == "config" && c.name.is_empty()) {
            assert_ne!(
                j.get("error").and_then(Value::as_str),
                Some("not implemented"),
                "{}/{} hit the undefined handler",
                c.mode,
                c.name
            );
        }
        check_shape(&c.shape, &j, &format!("{}/{}", c.mode, c.name), c.open);
        check_formats(c.mode, c.name, &j);
    }
}

#[tokio::test]
async fn xml_rendering_for_every_call() {
    for c in cases() {
        if is_raw(&c) {
            continue;
        }
        let h = fresh(&c).await;
        let jh = Harness::new();
        let (ak, nk) = (h.fake.api_key(), h.fake.nzb_key());
        jh.fake.configure(|c| {
            c.misc.api_key = fenzbd_config::Secret::new(ak);
            c.misc.nzb_key = fenzbd_config::Secret::new(nk);
        });
        if let Some(p) = c.prelude {
            p(&jh).await;
        }
        let json = run_case(&jh, &c, "json").await.json();
        let r = run_case(&h, &c, "xml").await;
        assert_eq!(r.status, StatusCode::OK, "{}/{}", c.mode, c.name);
        assert!(
            r.header("content-type").starts_with("text/xml"),
            "{}",
            c.mode
        );
        assert!(
            r.body.ends_with("\n\n")
                || r.body.ends_with("</result>\n\n")
                || r.body.ends_with(">\n\n")
        );
        let root = parse_xml(&r.body);
        let label = format!("{}/{}", c.mode, c.name);
        let lenient = matches!(c.name, "set_apikey" | "set_nzbkey")
            || matches!(c.mode, "browse" | "sessions");
        match c.xml_root {
            Some(tag) => {
                assert_eq!(root.name, tag, "{label}: root tag");
                xml_matches(&json[tag], &root, &label, lenient);
            }
            None => {
                assert_eq!(root.name, "result", "{label}: root tag");
                xml_matches(&json, &root, &label, lenient);
            }
        }
    }
}

#[tokio::test]
async fn raw_modes() {
    let h = Harness::new();
    let r = h.api("mode=showlog").await;
    assert_eq!(r.status, StatusCode::OK);
    assert!(
        r.header("content-type")
            .starts_with("application/x-download")
    );
    assert_eq!(
        r.header("content-disposition"),
        "attachment;filename=\"sabnzbd.log\""
    );
    assert!(r.body.contains("log line 1"));
    let r = h.api("mode=scriptlog&value=SABnzbd_nzo_done0001").await;
    assert!(r.header("content-type").starts_with("text/plain"));
    let j = h.api_json("mode=scriptlog").await;
    assert_eq!(
        j,
        json!({"status": false, "error": "expects one parameter"})
    );
}

#[tokio::test]
async fn call_table_matches_spec() {
    let spec = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/spec/api.md"
    ))
    .expect("spec");
    let mut tokens = std::collections::BTreeSet::new();
    let mut in_table = false;
    for line in spec.lines() {
        if line.starts_with("- Level table:") {
            in_table = true;
            continue;
        }
        if in_table {
            if !line.trim_start().starts_with("- ") || line.trim_start().starts_with("- 4:") {
                break;
            }
            for t in line
                .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .filter(|t| !t.is_empty() && !t.chars().all(|c| c.is_ascii_digit()))
            {
                tokens.insert(t.to_owned());
            }
        }
    }
    assert!(tokens.len() > 60, "failed to parse the spec level table");
    let known: std::collections::BTreeSet<String> = CALLS
        .iter()
        .flat_map(|s| [s.mode.to_owned(), s.name.to_owned()])
        .chain(["all", "names", "no", "name", "empty"].map(str::to_owned))
        .collect();
    for t in tokens.iter().filter(|t| *t != "delete") {
        assert!(
            known.contains(t),
            "spec mentions `{t}` which is not in the call table"
        );
    }
    // ... and every mode in the table is in the spec.
    for s in CALLS {
        assert!(
            tokens.contains(s.mode),
            "{} missing from spec table",
            s.mode
        );
        if !s.name.is_empty() && matches!(s.mode, "config" | "nzbsearch") {
            assert!(
                tokens.contains(s.name),
                "{} missing from spec table",
                s.name
            );
        }
    }
    // levels
    for (mode, name, level) in [
        ("addurl", "", 1),
        ("queue", "", 2),
        ("get_config", "", 3),
        ("config", "set_apikey", 3),
        ("nzbsearch", "caps", 2),
    ] {
        assert_eq!(fenzbd_api::modes::resolve(mode, name).level, level);
    }
}

// ---- detailed value-format checks ------------------------------------------------------------------

#[tokio::test]
async fn queue_values() {
    let h = Harness::new();
    let q = &h.api_json("mode=queue").await["queue"];
    assert_eq!(q["version"], "4.5.0");
    assert_eq!(q["paused"], false);
    assert_eq!(q["pause_int"], "0");
    assert_eq!(q["diskspace1"], "120.50");
    assert_eq!(q["diskspace1_norm"], "120.5 G");
    assert_eq!(q["speedlimit"], "50");
    assert_eq!(q["speedlimit_abs"], "1048576");
    assert_eq!(q["have_warnings"], "1");
    assert_eq!(q["finishaction"], Value::Null);
    assert_eq!(q["kbpersec"], "1536.00");
    assert_eq!(q["speed"], "1.5 M");
    assert_eq!(q["mb"], "15.00");
    assert_eq!(q["mbleft"], "9.00");
    assert_eq!(q["size"], "15.0 MB");
    assert_eq!(q["sizeleft"], "9.0 MB");
    assert_eq!(q["status"], "Downloading");
    assert_eq!(q["timeleft"], "0:00:06");
    assert_eq!(q["noofslots"], 2);
    assert_eq!(q["noofslots_total"], 2);
    let s = &q["slots"][0];
    assert_eq!(s["nzo_id"], A);
    assert_eq!(s["priority"], "Normal");
    assert_eq!(s["unpackopts"], "3");
    assert_eq!(s["script"], "None");
    assert_eq!(s["cat"], "*");
    assert_eq!(s["percentage"], "60");
    assert_eq!(s["avg_age"], "3d");
    assert_eq!(s["status"], "Downloading");
    assert_eq!(s["size"], "10.0 MB");
    assert_eq!(s["labels"], json!(["DUPLICATE"]));
    // paging / filters
    let q = &h.api_json("mode=queue&start=1&limit=1").await["queue"];
    assert_eq!(q["slots"].as_array().unwrap().len(), 1);
    assert_eq!(q["slots"][0]["index"], 1);
    assert_eq!(q["finish"], 2);
    let q = &h.api_json("mode=queue&search=second").await["queue"];
    assert_eq!(q["noofslots"], 1);
    let q = &h.api_json("mode=queue&name=woooooops").await["queue"];
    assert!(q["slots"].is_array());
    // paused queue
    h.api_json("mode=pause").await;
    let q = &h.api_json("mode=queue").await["queue"];
    assert_eq!(q["paused"], true);
    assert_eq!(q["status"], "Paused");
}

#[tokio::test]
async fn queue_xml_matches_spec_example() {
    let h = Harness::with(|f| {
        f.with_state(|s| s.queue.jobs.clear());
        f.with_state(|s| s.queue.bps = 0);
    });
    let r = h.api("mode=queue&output=xml").await;
    assert!(r.body.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\" ?>\n<queue><version>4.5.0</version>\n<paused>False</paused>\n"));
    assert!(r.body.contains("<status>Idle</status>\n<timeleft>0:00:00</timeleft>\n<noofslots>0</noofslots>\n<start>0</start>\n<limit>0</limit>\n<finish>0</finish>\n<slots></slots>\n</queue>\n\n"));
    assert!(r.body.contains("<finishaction></finishaction>"));
    assert!(
        r.body
            .contains("<sizeleft>0 B</sizeleft>\n<size>0 B</size>\n")
    );
}

#[tokio::test]
async fn history_values() {
    let h = Harness::new();
    let hist = &h.api_json("mode=history").await["history"];
    // post-processing items come first
    assert_eq!(hist["ppslots"], 1);
    assert_eq!(hist["noofslots"], 2);
    assert_eq!(hist["last_history_update"], 7);
    let pp = &hist["slots"][0];
    assert_eq!(pp["name"], "Unpacking.Release");
    assert_eq!(pp["status"], "Extracting");
    assert_eq!(pp["action_line"], "Unpacking 3/5");
    assert_eq!(pp["loaded"], true);
    let done = &hist["slots"][1];
    assert_eq!(done["nzo_id"], "SABnzbd_nzo_done0001");
    assert_eq!(done["category"], "movies");
    assert_eq!(done["pp"], "");
    assert_eq!(done["size"], "3.0 MB");
    assert_eq!(done["stage_log"][0]["name"], "Download");
    assert_eq!(done["retry"], false);
    // unchanged marker
    let j = h.api_json("mode=history&last_history_update=7").await;
    assert_eq!(j, json!({"history": false}));
    // filters
    let j = h.api_json("mode=history&failed_only=1").await;
    assert_eq!(j["history"]["slots"].as_array().unwrap().len(), 0);
    let j = h.api_json("mode=history&search=Finished&limit=5").await;
    assert_eq!(j["history"]["slots"].as_array().unwrap().len(), 1);
    // delete archives by default, archive=0 deletes
    h.api_json("mode=history&name=delete&value=SABnzbd_nzo_done0001")
        .await;
    let j = h.api_json("mode=history").await;
    assert_eq!(j["history"]["slots"].as_array().unwrap().len(), 1);
    let j = h.api_json("mode=history&archive=1").await;
    assert_eq!(j["history"]["slots"].as_array().unwrap().len(), 1);
    h.api_json("mode=history&name=delete&value=SABnzbd_nzo_done0001&archive=0")
        .await;
    let j = h.api_json("mode=history&archive=1").await;
    assert_eq!(j["history"]["slots"].as_array().unwrap().len(), 0);
    let j = h.api_json("mode=history&name=delete").await;
    assert_eq!(
        j,
        json!({"status": false, "error": "expects one parameter"})
    );
}

#[tokio::test]
async fn status_has_every_spec_field() {
    let h = Harness::new();
    let s = &h.api_json("mode=fullstatus").await["status"];
    let keys: Vec<&str> = s.as_object().unwrap().keys().map(String::as_str).collect();
    for k in [
        "version",
        "paused",
        "pause_int",
        "paused_all",
        "diskspace1",
        "diskspace2",
        "diskspacetotal1",
        "diskspacetotal2",
        "speedlimit",
        "speedlimit_abs",
        "have_warnings",
        "finishaction",
        "quota",
        "have_quota",
        "left_quota",
        "cache_art",
        "cache_size",
        "logfile",
        "weblogfile",
        "webdir",
        "loglevel",
        "folders",
        "configfn",
        "warnings",
        "uptime",
        "color_scheme",
        "confighelpuri",
        "pid",
        "active_lang",
        "rtl",
        "my_lcldata",
        "my_home",
        "url_base",
        "windows",
        "macos",
        "power_options",
        "pp_pause_event",
        "new_release",
        "new_rel_url",
        "cache_buster",
        "delayed_assembler",
        "loadavg",
        "pystone",
        "downloaddir",
        "downloaddirspeed",
        "completedir",
        "completedirspeed",
        "internetbandwidth",
        "active_socks5_proxy",
        "localipv4",
        "publicipv4",
        "ipv6",
        "dnslookup",
        "servers",
    ] {
        assert!(keys.contains(&k), "status lacks {k}");
    }
    let srv = &s["servers"][0];
    let skeys: Vec<&str> = srv
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        skeys,
        [
            "servername",
            "serveractive",
            "serveractiveconn",
            "servertotalconn",
            "serverconnections",
            "serverssl",
            "serversslinfo",
            "serveripaddress",
            "servercanonname",
            "serverwarning",
            "servererror",
            "serverpriority",
            "serveroptional",
            "serverbps"
        ]
    );
    assert_eq!(srv["servercanonname"], Value::Null);
    assert_eq!(srv["serverbps"], "1.0 M");
    let s = &h.api_json("mode=status&skip_dashboard=1").await["status"];
    assert!(s.get("localipv4").is_none());
}

#[tokio::test]
async fn files_and_misc_values() {
    let h = Harness::new();
    let f = h.api_json(&format!("mode=get_files&value={A}")).await;
    let f0 = &f["files"][0];
    assert_eq!(f0["status"], "finished");
    assert_eq!(f0["bytes"], "1048576.00");
    assert_eq!(f0["age"], "2h");
    assert_eq!(f0["mb"], "1.00");
    assert_eq!(f["files"][1]["set"], "b");
    assert_eq!(
        h.api_json("mode=get_files&value=nope").await,
        json!({"files": []})
    );
    assert_eq!(
        h.api_json("mode=get_files").await,
        json!({"status": false, "error": "expects one parameter"})
    );
    assert_eq!(
        h.api_json("mode=get_scripts").await,
        json!({"scripts": ["None", "Another.sh", "notify.py"]})
    );
    assert_eq!(
        h.api_json("mode=get_cats").await,
        json!({"categories": ["*", "movies", "tv", "audio", "software"]})
    );
    assert_eq!(
        h.api_json("mode=version").await,
        json!({"version": "4.5.0"})
    );
    assert_eq!(
        h.api_json("mode=warnings&name=clear").await,
        json!({"status": true})
    );
    assert_eq!(h.api_json("mode=warnings").await, json!({"warnings": []}));
    assert_eq!(
        h.api_json("mode=warnings&name=bogus").await["error"],
        "not implemented"
    );
    assert_eq!(
        h.api_json("mode=nosuchmode").await,
        json!({"status": false, "error": "not implemented"})
    );
    assert_eq!(h.api_json("mode=").await["error"], "not implemented");
    assert_eq!(
        h.api_json("mode=config&name=bogus").await["error"],
        "not implemented"
    );
}

#[tokio::test]
async fn error_messages() {
    let h = Harness::new();
    let e = |v: Value| v["error"].as_str().unwrap_or("").to_owned();
    assert_eq!(
        e(h.api_json("mode=queue&name=delete").await),
        "expects one parameter"
    );
    assert_eq!(
        e(h.api_json("mode=queue&name=delete_nzf&value=a").await),
        "expects two parameters"
    );
    assert_eq!(
        e(h.api_json("mode=queue&name=rename&value=a").await),
        "expects two parameters"
    );
    assert_eq!(
        e(h.api_json("mode=queue&name=priority&value=a&value2=x")
            .await),
        "expects integer value"
    );
    assert_eq!(
        e(h.api_json("mode=queue&name=priority&value=a").await),
        "expects two parameters"
    );
    assert_eq!(
        e(h.api_json("mode=queue&name=sort").await),
        "expects two parameters"
    );
    assert_eq!(
        e(h.api_json("mode=switch&value=a").await),
        "expects two parameters"
    );
    assert_eq!(
        e(h.api_json("mode=change_cat&value=a").await),
        "expects one parameter"
    );
    assert_eq!(
        e(h.api_json("mode=change_opts&value=a&value2=-1").await),
        "item does not exist"
    );
    assert_eq!(
        e(h.api_json("mode=retry&value=nope").await),
        "item does not exist"
    );
    assert_eq!(
        e(h.api_json("mode=cancel_pp&value=nope").await),
        "item does not exist"
    );
    assert_eq!(e(h.api_json("mode=addurl").await), "expects one parameter");
    assert_eq!(e(h.api_json("mode=addfile").await), "expects one parameter");
    assert_eq!(
        e(h.api_json("mode=addlocalfile").await),
        "expects one parameter"
    );
    assert_eq!(
        e(h.api_json("mode=addlocalfile&name=/definitely/missing.nzb")
            .await),
        "file does not exist"
    );
    assert_eq!(
        e(h.api_json("mode=addlocalfile&name={TMP}").await),
        "no file given"
    );
    assert_eq!(e(h.api_json("mode=eval_sort").await), "not implemented");
    assert_eq!(e(h.api_json("mode=get_config&section=misc").await), "");
    assert_eq!(
        e(h.api_json("mode=set_config&section=nope&keyword=x&value=1")
            .await),
        "Config item does not exist"
    );
    assert_eq!(
        e(h.api_json("mode=del_config&section=misc&keyword=x").await),
        "not implemented"
    );
    assert_eq!(
        e(h.api_json("mode=sessions&name=delete").await),
        "expects one parameter"
    );
    assert_eq!(
        e(h.api_json("mode=status&name=delete_orphan&value=../etc")
            .await),
        "item does not exist"
    );
    assert_eq!(
        h.api_json("mode=config&name=test_server&host=&connections=1")
            .await["value"]["message"],
        "The hostname is not set."
    );
    assert_eq!(
        h.api_json("mode=config&name=test_server&host=h&connections=0")
            .await["value"]["message"],
        "There are no connections set. Please set at least one connection."
    );
    assert_eq!(
        h.api_json("mode=config&name=test_server&host=h&connections=1&password=*****")
            .await["value"]["message"],
        "Password masked in ******, please re-enter"
    );
}

#[tokio::test]
async fn job_operations_reach_the_backend() {
    let h = Harness::new();
    h.api_json(&format!("mode=queue&name=delete&value={A}&del_files=1"))
        .await;
    h.api_json("mode=config&name=speedlimit&value=2M").await;
    h.api_json("mode=config&name=set_pause&value=5").await;
    h.api_json(&format!("mode=queue&name=priority&value={A}&value2=-100"))
        .await;
    h.api_json("mode=queue&name=sort&sort=avg_age&dir=desc")
        .await;
    h.api_json(&format!(
        "mode=switch&value={A}&value2=SABnzbd_nzo_bbbb0002"
    ))
    .await;
    h.api_json("mode=history&name=delete&value=failed&del_files=1")
        .await;
    h.api_json("mode=addurl&name=http://x/y.nzb&cat=tv&pp=2&priority=1&nzbname=N&script=default")
        .await;
    let calls = h.fake.calls().join("\n");
    assert!(
        calls.contains(&format!("queue_delete({A},files=true)")),
        "{calls}"
    );
    assert!(calls.contains("set_speed_limit(Bytes(2097152))"));
    assert!(calls.contains("pause_for(5)"));
    assert!(calls.contains(&format!("queue_priority({A},-100)")));
    assert!(calls.contains("queue_sort(AvgAge,true)"));
    assert!(calls.contains("queue_switch"));
    assert!(calls.contains("add(url:http://x/y.nzb,nzbname=Some(\"N\"),cat=Some(\"tv\"),script=None,pp=Some(Unpack),prio=1)"), "{calls}");
    let j = h.api_json("mode=addurl&name=ftp://x/y").await;
    assert_eq!(j, json!({"status": false, "nzo_ids": []}));
    let j = h
        .api_json(&format!("mode=queue&name=priority&value={A}&value2=-4"))
        .await;
    assert_eq!(j, json!({"status": true}));
}

#[tokio::test]
async fn config_roundtrip() {
    let h = Harness::new();
    let j = h
        .api_json("mode=get_config&section=misc&keyword=language")
        .await;
    assert_eq!(j, json!({"config": {"misc": {"language": "en"}}}));
    h.api_json("mode=set_config&section=misc&keyword=language&value=nl")
        .await;
    let j = h
        .api_json("mode=get_config&section=misc&keyword=language")
        .await;
    assert_eq!(j["config"]["misc"]["language"], "nl");
    let j = h.api_json("mode=get_config&section=nonexistent").await;
    assert_eq!(j, json!({"config": {}}));
    // category (special section): name lowercased, shown as a list
    let j = h
        .api_json("mode=set_config&section=categories&name=Movies&dir=m")
        .await;
    assert_eq!(j["config"]["categories"][0]["name"], "movies");
    let cats = h.api_json("mode=get_cats").await;
    assert_eq!(
        cats["categories"],
        json!(["*", "movies", "tv", "audio", "software"])
    );
    // server stats lists configured servers
    h.api_json(
        "mode=set_config&section=servers&name=news.example.com&host=news.example.com&connections=4",
    )
    .await;
    let st = h.api_json("mode=server_stats").await;
    let srv = &st["servers"]["news.example.com"];
    for k in ["total", "month", "week", "day"] {
        assert!(srv[k].is_u64(), "server.{k}");
    }
    for k in ["daily", "articles_tried", "articles_failed"] {
        assert!(srv[k].is_object(), "server.{k}");
    }
    // keys
    let old = h.fake.api_key();
    let j = h.api_json("mode=config&name=set_apikey").await;
    let new = j["apikey"].as_str().unwrap().to_owned();
    assert_eq!(new.len(), 32);
    assert_ne!(new, old);
    // the old key no longer works
    let r = h
        .send(Req::get(format!("/api?mode=queue&apikey={old}")))
        .await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    let r = h
        .send(Req::get(format!("/api?mode=queue&apikey={new}")))
        .await;
    assert_eq!(r.status, StatusCode::OK);
}

#[tokio::test]
async fn request_merging_and_uploads() {
    let h = Harness::new();
    let key = h.fake.api_key();
    // POST form: body wins over query
    let r = h
        .send(Req::post_form(
            format!("/api?mode=version&apikey={key}"),
            "mode=auth&key=nope",
        ))
        .await;
    assert_eq!(r.json(), json!({"auth": "badkey"}));
    // query fills keys the body lacks
    let r = h
        .send(Req::post_form(
            format!("/api?mode=auth&apikey={key}"),
            "key=",
        ))
        .await;
    assert_eq!(r.json(), json!({"auth": "apikey"}));
    // repeated mode collapses to the first
    let r = h
        .send(Req::get(format!(
            "/api?mode=version&mode=auth&apikey={key}"
        )))
        .await;
    assert_eq!(r.json(), json!({"version": "4.5.0"}));
    // multipart addfile via `name` and via `nzbfile`
    for field in ["name", "nzbfile"] {
        let (ct, body) = common::multipart(
            &[("mode", "addfile"), ("cat", "tv")],
            &[(field, "a.nzb", b"<nzb/>")],
        );
        let mut req = Req::get(format!("/api?apikey={key}&output=json"));
        req.method = axum::http::Method::POST;
        req.headers.push(("content-type".into(), ct));
        req.body = body;
        let r = h.send(req).await;
        assert_eq!(
            r.json(),
            json!({"status": true, "nzo_ids": ["SABnzbd_nzo_new00001"]}),
            "{field}"
        );
    }
    let calls = h.fake.calls().join("\n");
    assert!(
        calls.contains("add(file:a.nzb:6,nzbname=None,cat=Some(\"tv\")"),
        "{calls}"
    );
    // multipart without a file
    let (ct, body) = common::multipart(&[("mode", "addfile")], &[]);
    let mut req = Req::get(format!("/api?apikey={key}"));
    req.method = axum::http::Method::POST;
    req.headers.push(("content-type".into(), ct));
    req.body = body;
    let r = h.send(req).await;
    assert_eq!(
        r.json(),
        json!({"status": false, "error": "expects one parameter"})
    );
    // retry with an uploaded nzb
    let (ct, body) = common::multipart(
        &[("mode", "retry"), ("value", "SABnzbd_nzo_failed01")],
        &[("nzbfile", "r.nzb", b"x")],
    );
    let mut req = Req::get(format!("/api?apikey={key}"));
    req.method = axum::http::Method::POST;
    req.headers.push(("content-type".into(), ct));
    req.body = body;
    let r = h.send(req).await;
    assert_eq!(
        r.json(),
        json!({"status": true, "nzo_id": "SABnzbd_nzo_retry001"})
    );
    assert!(
        h.fake
            .calls()
            .iter()
            .any(|c| c == "retry(SABnzbd_nzo_failed01,upload=true)")
    );
    // OPTIONS is not routed
    let mut req = Req::get("/api");
    req.method = axum::http::Method::OPTIONS;
    assert_eq!(h.send(req).await.status, StatusCode::METHOD_NOT_ALLOWED);
}

#[test]
#[should_panic(expected = "open shape leaf")]
fn open_leaves_are_rejected_without_allowlist() {
    check_shape(&json!({"a": "o"}), &json!({"a": {}}), "t", false);
}

#[test]
#[should_panic(expected = "non-empty array")]
fn empty_arrays_are_rejected() {
    check_shape(&json!(["s"]), &json!([]), "t", false);
}

#[test]
fn open_allowlist_is_minimal() {
    // Every allowlisted case really needs it, and nothing else uses an open leaf.
    for c in cases() {
        let text = c.shape.to_string();
        let uses_open = text.contains("\"o\"") || text.contains("\"a\"") || text.contains("\"?\"");
        assert_eq!(uses_open, c.open, "{}/{}", c.mode, c.name);
    }
}

#[tokio::test]
async fn get_config_sections() {
    let h = Harness::new();
    let cfg = h.api_json("mode=get_config").await["config"].clone();
    for section in [
        "misc",
        "logging",
        "servers",
        "categories",
        "rss",
        "sorters",
        "indexers",
    ] {
        assert!(cfg.get(section).is_some(), "missing section {section}");
    }
    assert!(cfg["servers"].is_array() && cfg["categories"].is_array());
    assert!(cfg["misc"]["port"].is_i64());
    assert_eq!(cfg["categories"][0]["name"], "*");
}
