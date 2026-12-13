//! `/api/v1/settings`: the settings, field metadata for forms, and changes.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use fenzbd_config::settings::fields::{self, Group, NAME};
use fenzbd_config::settings::{Settings, layers};
use serde::Serialize;
use serde_json::Value;
use utoipa::ToSchema;

use super::{ErrorBody, RestError};
use crate::server::Shared;

/// What a secret that is set reads as. Sending it back leaves the secret unchanged.
pub(super) const MASK: &str = "********";

/// The settings, and which of them the environment sets.
#[derive(Debug, Serialize, ToSchema)]
pub(super) struct SettingsView {
    /// The effective settings. Passwords and keys that are set read `********`, except the
    /// API and NZB keys, which the UI shows.
    pub values: Settings,
    /// Settings set by environment variables, by dotted path, with the variable. They can't
    /// be changed here.
    pub locked: BTreeMap<String, String>,
    /// The settings file.
    pub file: String,
}

/// Secret paths, as patterns (`servers.{name}.password`), except the keys the UI shows.
fn secret_patterns() -> Vec<Vec<String>> {
    fields::fields()
        .into_iter()
        .filter(|f| f.secret && f.path != "web.api_key" && f.path != "web.nzb_key")
        .map(|f| f.path.split('.').map(str::to_owned).collect())
        .collect()
}

fn matches(pattern: &[String], path: &[String]) -> bool {
    pattern.len() == path.len() && pattern.iter().zip(path).all(|(p, s)| p == NAME || p == s)
}

/// Applies `f` to every string leaf of `tree` at a secret path.
fn each_secret(tree: &mut Value, f: &mut impl FnMut(&mut Value)) {
    fn walk(
        v: &mut Value,
        at: &mut Vec<String>,
        pats: &[Vec<String>],
        f: &mut impl FnMut(&mut Value),
    ) {
        match v {
            Value::Object(m) => {
                for (k, child) in m.iter_mut() {
                    at.push(k.clone());
                    walk(child, at, pats, f);
                    at.pop();
                }
            }
            Value::String(_) if pats.iter().any(|p| matches(p, at)) => f(v),
            _ => {}
        }
    }
    walk(tree, &mut Vec::new(), &secret_patterns(), f);
}

fn view(st: &Shared) -> Result<SettingsView, RestError> {
    let store = st.backend.config();
    let mut tree = serde_json::to_value(&*store.settings()).map_err(internal)?;
    each_secret(&mut tree, &mut |v| {
        if v.as_str().is_some_and(|s| !s.is_empty()) {
            *v = Value::String(MASK.to_owned());
        }
    });
    Ok(SettingsView {
        values: serde_json::from_value(tree).map_err(internal)?,
        locked: store
            .env_vars()
            .into_iter()
            .map(|(path, var)| (path.join("."), var))
            .collect(),
        file: store.path().to_string_lossy().into_owned(),
    })
}

#[allow(clippy::needless_pass_by_value)]
fn internal(e: impl std::fmt::Display) -> RestError {
    RestError::new(StatusCode::INTERNAL_SERVER_ERROR, "internal", e.to_string())
}

/// The settings.
#[utoipa::path(operation_id = "settings_get", get, path = "", tag = "settings",
    responses((status = 200, body = SettingsView)))]
pub(super) async fn get_settings(
    State(st): State<Shared>,
) -> Result<Json<SettingsView>, RestError> {
    view(&st).map(Json)
}

/// RFC 7386 merge patch: objects merge, `null` removes. Per-event maps are values: the map
/// sent replaces the current one, so an event left out is off.
fn merge_patch(target: &mut Value, patch: &Value) {
    merge_patch_at(target, patch, &mut Vec::new());
}

fn merge_patch_at(target: &mut Value, patch: &Value, at: &mut Vec<String>) {
    match (target, patch) {
        (Value::Object(t), Value::Object(p)) if !layers::is_open_map(at) => {
            for (k, v) in p {
                if v.is_null() {
                    t.remove(k);
                } else {
                    at.push(k.clone());
                    merge_patch_at(t.entry(k.clone()).or_insert(Value::Null), v, at);
                    at.pop();
                }
            }
        }
        (t, p) => *t = p.clone(),
    }
}

/// Changes settings with a JSON merge patch of [`Settings`]: only the fields sent change.
/// `null` removes an item (a server, a category…) or resets a field to its default. A
/// secret sent as `********` stays as it is.
#[utoipa::path(operation_id = "settings_update", patch, path = "", tag = "settings",
    request_body(content = Object, content_type = "application/merge-patch+json",
        description = "Part of `Settings`, as a JSON merge patch (RFC 7386)."),
    responses((status = 200, body = SettingsView),
        (status = 409, body = ErrorBody, description = "An environment variable sets one of the settings (`set_by_environment`)."),
        (status = 422, body = ErrorBody, description = "A value doesn't fit (`invalid`).")))]
pub(super) async fn update_settings(
    State(st): State<Shared>,
    Json(patch): Json<Value>,
) -> Result<Json<SettingsView>, RestError> {
    if !patch.is_object() {
        return Err(RestError::new(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid",
            "the body must be an object",
        ));
    }
    let store = st.backend.config();
    let result = tokio::task::spawn_blocking(move || {
        store.update_settings(|s| {
            let mut tree = serde_json::to_value(&*s)
                .map_err(|e| fenzbd_config::Error::Settings(e.to_string()))?;
            let mut patch = patch;
            // A masked secret sent back means "unchanged": take it out of the patch.
            let current = tree.clone();
            let mut masked: Vec<Vec<String>> = Vec::new();
            collect_masked(&patch, &mut Vec::new(), &mut masked);
            for path in masked {
                layers::set(&mut patch, &path, layers::get(&current, &path).cloned());
            }
            merge_patch(&mut tree, &patch);
            layers::complete_items(&mut tree);
            *s = serde_json::from_value(tree)
                .map_err(|e| fenzbd_config::Error::Settings(e.to_string()))?;
            Ok(())
        })
    })
    .await
    .map_err(internal)?;
    match result {
        Ok(()) => view(&st).map(Json),
        Err(fenzbd_config::Error::SetByEnvironment(var)) => Err(RestError::new(
            StatusCode::CONFLICT,
            "set_by_environment",
            format!("{var} sets this"),
        )),
        Err(fenzbd_config::Error::Locked) => Err(RestError::new(
            StatusCode::CONFLICT,
            "locked",
            "settings are locked (config_lock)",
        )),
        Err(e @ (fenzbd_config::Error::Settings(_) | fenzbd_config::Error::Invalid(_))) => Err(
            RestError::new(StatusCode::UNPROCESSABLE_ENTITY, "invalid", e.to_string()),
        ),
        Err(e) => Err(internal(e)),
    }
}

fn collect_masked(v: &Value, at: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    match v {
        Value::Object(m) => {
            for (k, child) in m {
                at.push(k.clone());
                collect_masked(child, at, out);
                at.pop();
            }
        }
        Value::String(s) if s == MASK => out.push(at.clone()),
        _ => {}
    }
}

/// Every setting's label, note, kind, unit, limits, choices, default and environment
/// variable, grouped as the forms show them.
#[utoipa::path(operation_id = "settings_fields", get, path = "/fields", tag = "settings",
    responses((status = 200, body = Vec<Group>)))]
pub(super) async fn settings_fields() -> Json<Vec<Group>> {
    Json(fields::groups())
}
