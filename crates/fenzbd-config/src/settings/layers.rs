//! Layering settings: defaults, then the file, then the environment, as JSON trees.
//!
//! Working on trees keeps layering independent of the schema: a layer holds only what it
//! sets, merging is a deep merge of objects, and the paths the environment sets are exactly
//! the leaves of its tree (which is what locks them).

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use super::model::{Category, Feed, Indexer, Schedule, Server, Settings, Sorter};

/// The environment variable prefix.
pub const PREFIX: &str = "FENZBD_";

/// A setting's path, e.g. `["servers", "eweka", "host"]`.
pub type SettingPath = Vec<String>;

/// The variable for `path`: `FENZBD_SERVERS__EWEKA__HOST`.
#[must_use]
pub fn env_name(path: &[String]) -> String {
    format!("{PREFIX}{}", path.join("__").to_uppercase())
}

/// Deep merge: objects merge key by key; anything else in `over` replaces `base`. Open maps
/// (per-event settings) are values: a layer's map replaces the one below, so an event left
/// out stays off.
pub fn merge(base: &mut Value, over: &Value) {
    merge_at(base, over, &mut Vec::new());
}

fn merge_at(base: &mut Value, over: &Value, at: &mut SettingPath) {
    match (base, over) {
        (Value::Object(b), Value::Object(o)) if !is_open_map(at) => {
            for (k, v) in o {
                at.push(k.clone());
                match b.get_mut(k) {
                    Some(slot) => merge_at(slot, v, at),
                    None => {
                        b.insert(k.clone(), v.clone());
                    }
                }
                at.pop();
            }
        }
        (b, o) => *b = o.clone(),
    }
}

/// The default tree of an item in a named collection, so a partial item (from the
/// environment) is complete before it is merged.
fn item_default(collection: &str) -> Option<Value> {
    let v = match collection {
        "servers" => serde_json::to_value(Server::default()),
        "categories" => serde_json::to_value(Category::default()),
        "feeds" => serde_json::to_value(Feed::default()),
        "schedules" => serde_json::to_value(Schedule::default()),
        "sorters" => serde_json::to_value(Sorter::default()),
        "indexers" => serde_json::to_value(Indexer::default()),
        _ => return None,
    };
    v.ok()
}

/// Gives every item a layer adds to a named collection its defaults first.
pub fn complete_items(layer: &mut Value) {
    let Value::Object(top) = layer else { return };
    for (collection, items) in top.iter_mut() {
        let (Some(default), Value::Object(items)) = (item_default(collection), items) else {
            continue;
        };
        for item in items.values_mut() {
            let mut full = default.clone();
            merge(&mut full, item);
            *item = full;
        }
    }
}

/// Every leaf path of `tree` (arrays are leaves).
#[must_use]
pub fn leaves(tree: &Value) -> Vec<SettingPath> {
    fn walk(v: &Value, at: &mut SettingPath, out: &mut Vec<SettingPath>) {
        match v {
            Value::Object(m) if !m.is_empty() => {
                for (k, child) in m {
                    at.push(k.clone());
                    walk(child, at, out);
                    at.pop();
                }
            }
            _ => out.push(at.clone()),
        }
    }
    let mut out = Vec::new();
    walk(tree, &mut Vec::new(), &mut out);
    out
}

/// Whether `a` and `b` overlap: one is a prefix of the other.
#[must_use]
pub fn overlaps(a: &[String], b: &[String]) -> bool {
    a.iter().zip(b).all(|(x, y)| x == y)
}

/// The value at `path`, if any.
#[must_use]
pub fn get<'a>(tree: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(tree, |v, k| v.get(k))
}

/// Sets `path` to `value` (creating objects on the way), or removes it with `None`.
pub fn set(tree: &mut Value, path: &[String], value: Option<Value>) {
    let Some((last, parents)) = path.split_last() else {
        if let Some(v) = value {
            *tree = v;
        }
        return;
    };
    let mut cur = tree;
    for k in parents {
        if !cur.is_object() {
            *cur = Value::Object(Map::new());
        }
        let Value::Object(m) = cur else { return };
        cur = m
            .entry(k.clone())
            .or_insert_with(|| Value::Object(Map::new()));
    }
    if !cur.is_object() {
        *cur = Value::Object(Map::new());
    }
    let Value::Object(m) = cur else { return };
    match value {
        Some(v) => {
            m.insert(last.clone(), v);
        }
        None => {
            m.remove(last);
        }
    }
}

/// The paths where `old` and `new` differ, with the new value (`None`: removed). Objects
/// are compared key by key; an object added or removed whole is one change.
#[must_use]
pub fn diff(old: &Value, new: &Value) -> Vec<(SettingPath, Option<Value>)> {
    fn walk(
        o: &Value,
        n: &Value,
        at: &mut SettingPath,
        out: &mut Vec<(SettingPath, Option<Value>)>,
    ) {
        match (o, n) {
            (Value::Object(a), Value::Object(b)) if !is_open_map(at) => {
                for (k, bv) in b {
                    at.push(k.clone());
                    match a.get(k) {
                        Some(av) => walk(av, bv, at, out),
                        None => out.push((at.clone(), Some(bv.clone()))),
                    }
                    at.pop();
                }
                for k in a.keys().filter(|k| !b.contains_key(*k)) {
                    at.push(k.clone());
                    out.push((at.clone(), None));
                    at.pop();
                }
            }
            _ if o == n => {}
            _ => out.push((at.clone(), Some(n.clone()))),
        }
    }
    let mut out = Vec::new();
    walk(old, new, &mut Vec::new(), &mut out);
    out
}

/// Drops from `layer` whatever equals `defaults`, so the file holds only real choices.
pub fn prune(layer: &mut Value, defaults: &Value) {
    prune_at(layer, defaults, &mut Vec::new());
}

fn prune_at(layer: &mut Value, defaults: &Value, at: &mut SettingPath) {
    let Value::Object(m) = layer else { return };
    let keys: Vec<String> = m.keys().cloned().collect();
    for k in keys {
        // Named collections are only at the top.
        let collection = if at.is_empty() {
            item_default(&k)
        } else {
            None
        };
        let Some(d) = defaults.get(&k).cloned().or_else(|| {
            // Items of a named collection: compare with the item's defaults.
            collection.as_ref().map(|item| {
                let mut all = Map::new();
                if let Some(Value::Object(items)) = m.get(&k) {
                    for name in items.keys() {
                        all.insert(name.clone(), item.clone());
                    }
                }
                Value::Object(all)
            })
        }) else {
            continue;
        };
        let Some(v) = m.get_mut(&k) else { continue };
        if *v == d {
            m.remove(&k);
            continue;
        }
        at.push(k.clone());
        if let (Value::Object(items), Some(item)) = (&mut *v, &collection) {
            // Keep every item (its presence is the choice), but only its non-default fields.
            for value in items.values_mut() {
                prune_at(value, item, at);
            }
        } else if v.is_object() && !is_open_map(at) {
            prune_at(v, &d, at);
            if v.as_object().is_some_and(Map::is_empty) {
                m.remove(&k);
            }
        }
        at.pop();
    }
}

/// An environment variable that isn't a setting, or whose value doesn't fit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvError {
    /// The variable.
    pub var: String,
    /// What is wrong.
    pub reason: String,
}

/// The environment layer from `vars`, and the variables it was built from by path.
///
/// # Errors
/// The first variable with the prefix that names no setting, or whose `_FILE` can't be read.
pub fn env_layer(
    vars: impl IntoIterator<Item = (String, String)>,
) -> Result<(Value, BTreeMap<SettingPath, String>), EnvError> {
    let defaults = serde_json::to_value(Settings::default()).unwrap_or_default();
    let mut layer = Value::Object(Map::new());
    let mut sources = BTreeMap::new();
    let mut vars: Vec<(String, String)> = vars
        .into_iter()
        // Every setting is in a section, so its variable has a `__`; prefixed variables
        // without one belong to tooling (`FENZBD_CONFIG`, `FENZBD_LOG`).
        .filter(|(k, _)| k.starts_with(PREFIX) && k.contains("__"))
        .collect();
    vars.sort();
    for (var, raw) in vars {
        let rest = &var[PREFIX.len()..];
        let (path, value) = match resolve(&defaults, rest) {
            Some((path, shape)) => (path, typed(&raw, shape.as_ref())),
            None => {
                let Some((path, shape)) = rest
                    .strip_suffix("_FILE")
                    .and_then(|r| resolve(&defaults, r))
                else {
                    return Err(EnvError {
                        var,
                        reason: "not a setting".to_owned(),
                    });
                };
                let text =
                    std::fs::read_to_string(Path::new(raw.trim())).map_err(|e| EnvError {
                        var: var.clone(),
                        reason: format!("can't read {}: {e}", raw.trim()),
                    })?;
                let text = text.strip_suffix('\n').unwrap_or(&text);
                let text = text.strip_suffix('\r').unwrap_or(text);
                (path, typed(text, shape.as_ref()))
            }
        };
        set(&mut layer, &path, Some(value));
        sources.insert(path, var);
    }
    Ok((layer, sources))
}

/// The setting `rest` (after the prefix) names, with the default value that gives its type.
fn resolve(defaults: &Value, rest: &str) -> Option<(SettingPath, Option<Value>)> {
    let parts: Vec<String> = rest.split("__").map(str::to_lowercase).collect();
    if parts.iter().any(String::is_empty) {
        return None;
    }
    let mut node = defaults.clone();
    let mut path = Vec::new();
    let mut parts = parts.into_iter().peekable();
    while let Some(part) = parts.next() {
        // A named collection: the next part is an item's name.
        if let Some(item) = path.len().eq(&0).then(|| item_default(&part)).flatten() {
            let name = parts.next()?;
            path.push(part);
            path.push(name);
            node = item;
            continue;
        }
        match node.get(&part) {
            Some(child) => {
                path.push(part);
                node = child.clone();
            }
            // A map without a fixed set of keys (per-event priorities): any key, untyped.
            None if node.is_object() && is_open_map(&path) => {
                // Per-event URLs are lists; priorities are numbers.
                let shape = (path.last().is_some_and(|p| p == "event_urls"))
                    .then(|| Value::Array(vec![Value::String(String::new())]));
                path.push(part);
                return parts.peek().is_none().then_some((path, shape));
            }
            None => return None,
        }
    }
    // Only leaves can be set from a variable, except open maps and items as JSON.
    Some((path, Some(node)))
}

/// Per-event maps: any event as key, and replaced whole when layered.
pub(crate) fn is_open_map(path: &[String]) -> bool {
    path.first().is_some_and(|p| p == "notifications")
        && matches!(
            path.last().map(String::as_str),
            Some("events" | "event_urls")
        )
}

/// `raw` as the JSON type of `shape` (the default value there).
fn typed(raw: &str, shape: Option<&Value>) -> Value {
    let t = raw.trim();
    // JSON objects and arrays work anywhere (e.g. feed filters).
    if (t.starts_with('[') || t.starts_with('{'))
        && let Ok(v) = serde_json::from_str::<Value>(t)
    {
        return v;
    }
    match shape {
        Some(Value::Bool(_)) => match t.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Value::Bool(true),
            "0" | "false" | "no" | "off" | "" => Value::Bool(false),
            _ => Value::String(raw.to_owned()),
        },
        Some(Value::Array(items)) => Value::Array(
            t.split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| typed(s, items.first()))
                .collect(),
        ),
        Some(Value::String(_)) => Value::String(raw.to_owned()),
        // Numbers (and sizes, which also take strings), optional values, open maps.
        _ => serde_json::from_str::<serde_json::Number>(t).map_or_else(
            |_| {
                if t.is_empty() {
                    Value::Null
                } else {
                    Value::String(t.to_owned())
                }
            },
            Value::Number,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(vars: &[(&str, &str)]) -> Result<(Value, BTreeMap<SettingPath, String>), EnvError> {
        env_layer(vars.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())))
    }

    #[test]
    fn env_vars_become_a_typed_layer() {
        let (l, src) = layer(&[
            ("FENZBD_WEB__PORT", "8080"),
            ("FENZBD_WEB__TLS__ENABLED", "yes"),
            ("FENZBD_WEB__LOCAL_RANGES", "10.0.0.0/8, 192.168.0.0/16"),
            ("FENZBD_DOWNLOADS__LINE_SPEED_BPS", "100M"),
            ("FENZBD_SERVERS__EWEKA__HOST", "news.eweka.nl"),
            ("FENZBD_SERVERS__EWEKA__CONNECTIONS", "50"),
            ("FENZBD_NOTIFICATIONS__PROWL__EVENTS__COMPLETE", "1"),
            ("FENZBD_LOG", "debug"),
        ])
        .unwrap();
        assert_eq!(l["web"]["port"], 8080);
        assert_eq!(l["web"]["tls"]["enabled"], true);
        assert_eq!(l["web"]["local_ranges"][1], "192.168.0.0/16");
        assert_eq!(l["downloads"]["line_speed_bps"], "100M");
        assert_eq!(l["servers"]["eweka"]["host"], "news.eweka.nl");
        assert_eq!(l["servers"]["eweka"]["connections"], 50);
        assert_eq!(l["notifications"]["prowl"]["events"]["complete"], 1);
        let (urls, _) = layer(&[(
            "FENZBD_NOTIFICATIONS__WEBHOOK__EVENT_URLS__FAILED",
            "json://a,json://b",
        )])
        .unwrap();
        assert_eq!(
            urls["notifications"]["webhook"]["event_urls"]["failed"][1],
            "json://b"
        );
        assert_eq!(src.len(), 7);
        assert!(src.contains_key(&vec![
            "servers".to_owned(),
            "eweka".to_owned(),
            "host".to_owned()
        ]));
        let s: Settings = {
            let mut t = serde_json::to_value(Settings::default()).unwrap();
            merge(&mut t, &l);
            complete_items(&mut t);
            serde_json::from_value(t).unwrap()
        };
        assert_eq!(s.downloads.line_speed_bps.0, 100 << 20);
    }

    #[test]
    fn unknown_variables_are_errors() {
        let e = layer(&[("FENZBD_WEB__PROT", "1")]).unwrap_err();
        assert_eq!(e.var, "FENZBD_WEB__PROT");
    }

    #[test]
    fn secrets_from_files() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("key");
        std::fs::write(&f, "s3cret\n").unwrap();
        let (l, _) = layer(&[("FENZBD_WEB__API_KEY_FILE", f.to_str().unwrap())]).unwrap();
        assert_eq!(l["web"]["api_key"], "s3cret");
    }

    #[test]
    fn diff_and_prune() {
        let a =
            serde_json::json!({"web": {"port": 1, "host": "a"}, "servers": {"x": {"host": "h"}}});
        let b = serde_json::json!({"web": {"port": 2, "host": "a"}, "servers": {}});
        let d = diff(&a, &b);
        assert_eq!(d.len(), 2);
        assert!(d.contains(&(vec!["web".into(), "port".into()], Some(2.into()))));
        assert!(d.contains(&(vec!["servers".into(), "x".into()], None)));

        let defaults = serde_json::to_value(Settings::default()).unwrap();
        let mut file = defaults.clone();
        file["web"]["port"] = 9999.into();
        prune(&mut file, &defaults);
        assert_eq!(file, serde_json::json!({"web": {"port": 9999}}));
    }
}

#[cfg(test)]
mod open_maps {
    use super::*;

    /// An event left out of a layer's map stays off, even when the defaults have it.
    #[test]
    fn per_event_maps_replace_lower_layers() {
        let mut base = serde_json::json!({"notifications": {"prowl": {"events": {"complete": 0, "failed": 1}}}});
        let over = serde_json::json!({"notifications": {"prowl": {"events": {"failed": 2}}}});
        merge(&mut base, &over);
        assert_eq!(
            base["notifications"]["prowl"]["events"],
            serde_json::json!({"failed": 2})
        );
        let d = diff(
            &base,
            &serde_json::json!({"notifications": {"prowl": {"events": {}}}}),
        );
        assert_eq!(
            d,
            vec![(
                vec!["notifications".into(), "prowl".into(), "events".into()],
                Some(serde_json::json!({}))
            )]
        );

        // Pruning keeps a changed map whole.
        let defaults = serde_json::to_value(Settings::default()).unwrap();
        let mut file = serde_json::json!({"notifications": {"prowl": {"events": {"complete": 0, "failed": 2}}}});
        prune(&mut file, &defaults);
        assert_eq!(
            file["notifications"]["prowl"]["events"],
            serde_json::json!({"complete": 0, "failed": 2})
        );
    }
}
