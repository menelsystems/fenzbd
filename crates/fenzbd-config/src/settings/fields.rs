//! Field metadata, read from the schema: what the UI renders forms from, and what
//! `docs/configuration.md` is generated from. Nothing here is written by hand per field.

use serde::Serialize;
use serde_json::Value;
use utoipa::{OpenApi, ToSchema};

use super::layers::env_name;
use super::model::{Category, Feed, Indexer, Schedule, Server, Settings, Sorter};

#[derive(OpenApi)]
#[openapi(components(schemas(Settings)))]
struct Doc;

/// The placeholder for an item's name in the paths of named collections.
pub const NAME: &str = "{name}";

/// How a field is edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum FieldKind {
    Bool,
    Integer,
    Number,
    Text,
    /// One of `choices`.
    Choice,
    /// A list of text (comma-separated in the environment).
    List,
    /// A list of `choices`.
    MultiChoice,
    /// A map, e.g. per-event priorities (JSON in the environment).
    Map,
}

/// One setting.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct Field {
    /// Dotted path; items of named collections have `{name}` in place of their name.
    pub path: String,
    /// The environment variable (with `{NAME}` for items).
    pub env: String,
    /// Label.
    pub label: String,
    /// What it does, when that isn't obvious from the label.
    #[schema(required = true)]
    pub note: Option<String>,
    pub kind: FieldKind,
    /// `bytes`, `bps`, `secs`, `mins`, `days` or `percent`, from the name.
    #[schema(required = true)]
    pub unit: Option<String>,
    /// Allowed values for `choice` and `multi_choice`; the keys of a `map`.
    pub choices: Vec<String>,
    #[schema(required = true)]
    pub minimum: Option<f64>,
    #[schema(required = true)]
    pub maximum: Option<f64>,
    /// Holds a password or key.
    pub secret: bool,
    /// The default, as JSON.
    pub default: Value,
}

/// One labelled group of fields (a section, or a named collection's item).
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct Group {
    /// Dotted path of the group, e.g. `downloads.duplicates` or `servers.{name}`.
    pub path: String,
    pub label: String,
    #[schema(required = true)]
    pub note: Option<String>,
    pub fields: Vec<Field>,
}

fn components() -> Value {
    serde_json::to_value(Doc::openapi())
        .ok()
        .and_then(|d| d.pointer("/components/schemas").cloned())
        .unwrap_or_default()
}

/// The schema `s` refers to, if it is a reference (directly or as the only `allOf`).
fn deref<'a>(s: &'a Value, comps: &'a Value) -> &'a Value {
    let r = s
        .get("$ref")
        .or_else(|| s.get("allOf")?.get(0)?.get("$ref"))
        .and_then(Value::as_str);
    match r
        .and_then(|r| r.rsplit('/').next())
        .and_then(|n| comps.get(n))
    {
        Some(target) => deref(target, comps),
        None => s,
    }
}

fn types(s: &Value) -> Vec<&str> {
    match s.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    }
}

fn unit(name: &str) -> Option<String> {
    ["bytes", "bps", "secs", "mins", "days", "percent"]
        .into_iter()
        .find(|u| name.ends_with(&format!("_{u}")))
        .map(str::to_owned)
}

fn secret(name: &str) -> bool {
    ["password", "api_key", "nzb_key", "token", "user_key"]
        .iter()
        .any(|s| name.ends_with(s))
}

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

/// A field's label and note: the first line of its doc comment, and what follows a blank line.
fn label_note(s: &Value) -> (Option<String>, Option<String>) {
    let Some(d) = s.get("description").and_then(Value::as_str) else {
        return (None, None);
    };
    let (label, note) = d
        .split_once("\n\n")
        .map_or((d, None), |(l, n)| (l, Some(n)));
    let note = note
        .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|n| !n.is_empty());
    (Some(label.trim().to_owned()), note)
}

/// Every group of settings, in schema order.
#[must_use]
pub fn groups() -> Vec<Group> {
    let comps = components();
    let root = comps.get("Settings").cloned().unwrap_or_default();
    let defaults = serde_json::to_value(Settings::default()).unwrap_or_default();
    let mut out = Vec::new();
    walk(&root, &root, &comps, &mut Vec::new(), &defaults, &mut out);
    out.retain(|g| !g.fields.is_empty());
    out
}

/// Every setting.
#[must_use]
pub fn fields() -> Vec<Field> {
    groups().into_iter().flat_map(|g| g.fields).collect()
}

fn walk(
    field_schema: &Value,
    schema: &Value,
    comps: &Value,
    path: &mut Vec<String>,
    defaults: &Value,
    out: &mut Vec<Group>,
) {
    let schema = deref(schema, comps);
    let Some(props) = schema.get("properties").and_then(Value::as_object) else {
        return;
    };
    let group_index = out.len();
    let (label, note) = label_note(field_schema);
    out.push(Group {
        path: path.join("."),
        label: label.unwrap_or_default(),
        note,
        fields: Vec::new(),
    });
    for (name, prop) in props {
        path.push(name.clone());
        let target = deref(prop, comps);
        let default = defaults.get(name).cloned().unwrap_or(Value::Null);
        let is_map =
            types(target).contains(&"object") && target.get("additionalProperties").is_some();
        if target.get("properties").is_some() {
            walk(prop, target, comps, path, &default, out);
        } else if is_map && item_default(name).is_some() && path.len() == 1 {
            // A named collection: describe one item.
            let item = deref(&target["additionalProperties"], comps);
            path.push(NAME.to_owned());
            let item_defaults = item_default(name).unwrap_or_default();
            walk(prop, item, comps, path, &item_defaults, out);
            path.pop();
        } else if let Some(g) = out.get_mut(group_index) {
            g.fields
                .push(field(name, prop, target, comps, path, default));
        }
        path.pop();
    }
}

fn field(
    name: &str,
    prop: &Value,
    target: &Value,
    comps: &Value,
    path: &[String],
    default: Value,
) -> Field {
    let t = types(target);
    let choices_of = |s: &Value| -> Vec<String> {
        deref(s, comps)
            .get("enum")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut choices = choices_of(target);
    let kind = if !choices.is_empty() {
        FieldKind::Choice
    } else if t.contains(&"boolean") {
        FieldKind::Bool
    } else if t.contains(&"integer") {
        FieldKind::Integer
    } else if t.contains(&"number") {
        FieldKind::Number
    } else if t.contains(&"array") {
        choices = target.get("items").map(choices_of).unwrap_or_default();
        if choices.is_empty() {
            FieldKind::List
        } else {
            FieldKind::MultiChoice
        }
    } else if t.contains(&"object") {
        // Per-event maps: the events are the keys.
        choices = super::model::NotifyEvent::ALL
            .iter()
            .filter_map(|e| serde_json::to_value(e).ok())
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        FieldKind::Map
    } else {
        FieldKind::Text
    };
    let num = |k: &str| {
        prop.get(k)
            .or_else(|| target.get(k))
            .and_then(Value::as_f64)
    };
    let (label, note) = label_note(prop);
    Field {
        path: path.join("."),
        env: env_name(path),
        label: label.unwrap_or_else(|| name.replace('_', " ")),
        note,
        kind,
        unit: unit(name),
        choices,
        minimum: num("minimum"),
        maximum: num("maximum"),
        secret: secret(name),
        default,
    }
}

/// `docs/configuration.md`.
#[must_use]
pub fn reference() -> String {
    use std::fmt::Write as _;
    let mut md = String::from(
        "# Configuration reference\n\n\
         Generated from the settings schema (`crates/fenzbd-config/src/settings/model.rs`); \
         don't edit by hand. Run `FENZBD_UPDATE_DOCS=1 cargo test -p fenzbd-config --test \
         reference` after changing settings.\n\n\
         Each setting can be in `fenzbd.toml` under its path, or in the environment under its \
         variable. See [the design](design/settings.md) for how the two combine. In variables, \
         `{NAME}` is an item's name in upper case.\n",
    );
    for g in groups() {
        let title = if g.path.is_empty() {
            "General".to_owned()
        } else {
            format!("{} (`{}`)", g.label, g.path)
        };
        let _ = write!(md, "\n## {title}\n\n");
        if let Some(n) = &g.note {
            let _ = write!(md, "{n}\n\n");
        }
        md.push_str("| Setting | Variable | Default | |\n|---|---|---|---|\n");
        for f in &g.fields {
            let key = f.path.rsplit('.').next().unwrap_or_default();
            let default = match &f.default {
                Value::String(s) if s.is_empty() => String::new(),
                Value::Array(a) if a.is_empty() => String::new(),
                Value::Object(o) if o.is_empty() => String::new(),
                Value::Null => String::new(),
                _ if f.secret => String::new(),
                // Path defaults use the platform's separator; document one form.
                Value::String(s) => format!("`{:?}`", s.replace('\\', "/")),
                v => format!("`{v}`"),
            };
            let mut about = vec![f.label.clone()];
            about.extend(f.note.clone());
            if !f.choices.is_empty() {
                about.push(format!("One of `{}`.", f.choices.join("`, `")));
            }
            let about = about
                .iter()
                .map(|s| {
                    if s.ends_with('.') {
                        s.clone()
                    } else {
                        format!("{s}.")
                    }
                })
                .collect::<Vec<_>>()
                .join(" ");
            let _ = writeln!(
                md,
                "| `{key}` | `{}` | {default} | {} |",
                f.env,
                about.replace('|', "\\|"),
            );
        }
    }
    md
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_come_from_the_schema() {
        let all = fields();
        let port = all.iter().find(|f| f.path == "web.port").unwrap();
        assert_eq!(
            (port.label.as_str(), port.kind, port.env.as_str()),
            ("Port", FieldKind::Integer, "FENZBD_WEB__PORT")
        );
        let speed = all
            .iter()
            .find(|f| f.path == "downloads.line_speed_bps")
            .unwrap();
        assert_eq!(speed.unit.as_deref(), Some("bps"));
        assert!(speed.note.is_some());
        let host = all
            .iter()
            .find(|f| f.path == "servers.{name}.host")
            .unwrap();
        assert_eq!(host.env, "FENZBD_SERVERS__{NAME}__HOST");
        let access = all
            .iter()
            .find(|f| f.path == "web.external_access")
            .unwrap();
        assert_eq!(access.kind, FieldKind::Choice);
        assert!(access.choices.contains(&"web_no_login".to_owned()));
        assert!(
            all.iter()
                .find(|f| f.path == "web.password")
                .unwrap()
                .secret
        );
        // Every field has a label (from its doc comment), capitalised except command names.
        let unlabelled: Vec<&str> = all
            .iter()
            .filter(|f| !f.label.chars().next().is_some_and(char::is_uppercase))
            .map(|f| f.path.as_str())
            .filter(|p| !p.ends_with("nice"))
            .collect();
        assert!(unlabelled.is_empty(), "{unlabelled:?}");
        // Labels are short; notes carry the rest.
        assert!(
            all.iter().all(|f| f.label.len() <= 30),
            "a label is too long"
        );
    }
}
