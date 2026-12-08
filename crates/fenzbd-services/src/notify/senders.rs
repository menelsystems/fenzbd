//! Push services (Prowl, Pushover, Pushbullet), Apprise-compatible webhooks and the
//! notification script.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use serde_json::json;
use tokio::io::AsyncReadExt;

use super::NotifyKind;

/// URLs of the push services (overridable so tests talk to a local server).
#[derive(Debug, Clone)]
pub struct Endpoints {
    /// Prowl `add` call.
    pub prowl: String,
    /// Pushover messages API.
    pub pushover: String,
    /// Pushbullet pushes API.
    pub pushbullet: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            prowl: "https://api.prowlapp.com/publicapi/add".to_owned(),
            pushover: "https://api.pushover.net/1/messages.json".to_owned(),
            pushbullet: "https://api.pushbullet.com/v2/pushes".to_owned(),
        }
    }
}

fn form(fields: &[(&str, String)]) -> String {
    let mut s = url::form_urlencoded::Serializer::new(String::new());
    for (k, v) in fields {
        s.append_pair(k, v);
    }
    s.finish()
}

/// `GET https://api.prowlapp.com/publicapi/add?apikey=..&application=SABnzbd&event=..`
pub(crate) async fn prowl(
    http: &reqwest::Client,
    endpoint: &str,
    apikey: &str,
    kind: NotifyKind,
    msg: &str,
    priority: i64,
) -> Result<(), String> {
    let q = form(&[
        ("apikey", apikey.to_owned()),
        ("application", "SABnzbd".to_owned()),
        ("event", kind.label().to_owned()),
        ("description", msg.to_owned()),
        ("priority", priority.to_string()),
    ]);
    let url = format!("{endpoint}?{q}");
    match http.get(url).send().await {
        Ok(r) if r.status().is_success() => Ok(()),
        Ok(r) => {
            tracing::warn!("Bad response from Prowl ({})", r.status());
            Err("Failed to send Prowl message".to_owned())
        }
        Err(e) => {
            tracing::warn!("Failed to send Prowl message");
            tracing::info!("{e:?}");
            Err("Failed to send Prowl message".to_owned())
        }
    }
}

/// Pushover settings for one message.
#[derive(Debug, Clone)]
pub(crate) struct PushoverMsg<'a> {
    pub token: &'a str,
    pub user: &'a str,
    pub device: &'a str,
    pub priority: i64,
    pub retry: i64,
    pub expire: i64,
}

pub(crate) async fn pushover(
    http: &reqwest::Client,
    endpoint: &str,
    p: &PushoverMsg<'_>,
    kind: NotifyKind,
    msg: &str,
) -> Result<(), String> {
    let mut fields = vec![
        ("token", p.token.to_owned()),
        ("user", p.user.to_owned()),
        ("device", p.device.to_owned()),
        ("title", kind.label().to_owned()),
        ("message", msg.to_owned()),
        ("priority", p.priority.to_string()),
    ];
    if p.priority == 2 {
        fields.push(("retry", p.retry.to_string()));
        fields.push(("expire", p.expire.to_string()));
    }
    let res = http
        .post(endpoint)
        .header(
            reqwest::header::CONTENT_TYPE,
            "application/x-www-form-urlencoded",
        )
        .body(form(&fields))
        .send()
        .await;
    match res {
        Ok(r) if r.status().as_u16() == 200 => Ok(()),
        Ok(r) => {
            tracing::error!("Bad response from Pushover ({})", r.status());
            Err("Failed to send pushover message".to_owned())
        }
        Err(e) => {
            tracing::warn!("Failed to send pushover message: {e}");
            Err("Failed to send pushover message".to_owned())
        }
    }
}

pub(crate) async fn pushbullet(
    http: &reqwest::Client,
    endpoint: &str,
    apikey: &str,
    device: &str,
    kind: NotifyKind,
    msg: &str,
) -> Result<(), String> {
    let body = json!({
        "type": "note",
        "device": device,
        "title": format!("SABnzbd: {}", kind.label()),
        "body": msg,
    });
    let res = http
        .post(endpoint)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {apikey}"))
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body.to_string())
        .send()
        .await;
    match res {
        Ok(r) if r.status().as_u16() == 200 => {
            tracing::info!("Successfully sent to Pushbullet");
            Ok(())
        }
        Ok(r) => {
            tracing::error!("Bad response from Pushbullet ({})", r.status());
            Err("Failed to send pushbullet message".to_owned())
        }
        Err(e) => {
            tracing::warn!("Failed to send pushbullet message: {e}");
            Err("Failed to send pushbullet message".to_owned())
        }
    }
}

// ---- Apprise-compatible targets --------------------------------------------------------

/// Apprise notification type.
fn apprise_type(kind: NotifyKind) -> &'static str {
    match kind {
        NotifyKind::Complete => "success",
        NotifyKind::Failed | NotifyKind::Error => "failure",
        NotifyKind::Warning | NotifyKind::DiskFull | NotifyKind::Quota => "warning",
        _ => "info",
    }
}

/// Split a URL list (newlines, commas, spaces).
pub(crate) fn split_urls(s: &str) -> Vec<String> {
    s.split(|c: char| c == ',' || c.is_whitespace())
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_owned)
        .collect()
}

/// What one configured URL turns into.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Target {
    /// POST `{title, body, type, format}` to an Apprise API server's `/notify/<token>`.
    AppriseApi(String),
    /// POST `{version, title, message, type}` (Apprise's `json://` plugin format).
    Json(String),
}

/// Translate a configured Apprise URL. Supported: `apprise(s)://host/[path/]token`,
/// `json(s)://host/path`, and plain `http(s)://` (an Apprise API URL used as is).
pub(crate) fn parse_target(raw: &str) -> Result<Target, String> {
    let bad = || format!("Unsupported Apprise URL {raw:?}");
    let (scheme, rest) = raw.split_once("://").ok_or_else(bad)?;
    match scheme.to_ascii_lowercase().as_str() {
        s @ ("apprise" | "apprises") => {
            let http = if s == "apprises" { "https" } else { "http" };
            let u = url::Url::parse(&format!("{http}://{rest}")).map_err(|_| bad())?;
            let segs: Vec<&str> = u
                .path()
                .trim_matches('/')
                .split('/')
                .filter(|s| !s.is_empty())
                .collect();
            let (token, prefix) = segs.split_last().ok_or_else(bad)?;
            let mut base = u.clone();
            let mut path = prefix.join("/");
            if !path.is_empty() {
                path.insert(0, '/');
            }
            base.set_path(&format!("{path}/notify/{token}"));
            Ok(Target::AppriseApi(base.to_string()))
        }
        "json" => Ok(Target::Json(format!("http://{rest}"))),
        "jsons" => Ok(Target::Json(format!("https://{rest}"))),
        "http" | "https" => Ok(Target::AppriseApi(raw.to_owned())),
        _ => Err(format!(
            "Unsupported Apprise URL scheme {scheme:?} (fenzbd supports apprise(s)://, json(s):// and http(s)://)"
        )),
    }
}

async fn post_json(
    http: &reqwest::Client,
    url: &str,
    body: &serde_json::Value,
) -> Result<(), String> {
    // Basic credentials in the URL are sent as an Authorization header.
    let (clean, auth) = match url::Url::parse(url) {
        Ok(mut u) if !u.username().is_empty() => {
            let a = format!("{}:{}", u.username(), u.password().unwrap_or_default());
            let _ = u.set_username("");
            let _ = u.set_password(None);
            (u.to_string(), Some(a))
        }
        _ => (url.to_owned(), None),
    };
    let mut req = http
        .post(clean)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(body.to_string());
    if let Some(a) = auth {
        use base64::Engine as _;
        req = req.header(
            reqwest::header::AUTHORIZATION,
            format!(
                "Basic {}",
                base64::engine::general_purpose::STANDARD.encode(a)
            ),
        );
    }
    match req.send().await {
        Ok(r) if r.status().is_success() => Ok(()),
        Ok(r) => Err(format!("HTTP {}", r.status())),
        Err(e) => Err(e.to_string()),
    }
}

/// Send to every URL; `Err` when any of them failed.
pub(crate) async fn apprise(
    http: &reqwest::Client,
    urls: &[String],
    kind: NotifyKind,
    title: &str,
    msg: &str,
) -> Result<(), String> {
    let mut failed = false;
    for raw in urls {
        let res = match parse_target(raw) {
            Ok(Target::AppriseApi(url)) => {
                post_json(
                    http,
                    &url,
                    &json!({"title": title, "body": msg, "type": apprise_type(kind), "format": "text"}),
                )
                .await
            }
            Ok(Target::Json(url)) => {
                post_json(
                    http,
                    &url,
                    &json!({"version": "1.0", "title": title, "message": msg, "type": apprise_type(kind)}),
                )
                .await
            }
            Err(e) => Err(e),
        };
        if let Err(e) = res {
            tracing::warn!("Apprise target failed: {e}");
            failed = true;
        }
    }
    if failed {
        Err("Failed to send one or more Apprise Notifications".to_owned())
    } else {
        Ok(())
    }
}

// ---- notification script -------------------------------------------------------------------

/// Keep at most this much script output.
const MAX_SCRIPT_OUTPUT: u64 = 64 * 1024;

/// Read up to [`MAX_SCRIPT_OUTPUT`] bytes, then keep draining so the child never blocks.
async fn read_capped<R: tokio::io::AsyncRead + Unpin>(r: Option<R>) -> String {
    let Some(mut r) = r else {
        return String::new();
    };
    let mut buf = Vec::new();
    let _ = (&mut r).take(MAX_SCRIPT_OUTPUT).read_to_end(&mut buf).await;
    let _ = tokio::io::copy(&mut r, &mut tokio::io::sink()).await;
    String::from_utf8_lossy(&buf).into_owned()
}

/// Run the notification script (`nscript_script` inside `script_dir`) with the notification in
/// `SAB_NOTIFICATION_*` environment variables.
pub(crate) async fn nscript(
    script_dir: &Path,
    script: &str,
    extra_env: BTreeMap<String, String>,
) -> Result<(), String> {
    if script.is_empty() {
        return Err("Cannot send, missing required data".to_owned());
    }
    if script.contains(['/', '\\']) || script == ".." || script == "." {
        return Err(format!("Notification script \"{script}\" does not exist"));
    }
    // Confine the script to script_dir (symlinks resolved).
    let missing = || format!("Notification script \"{script}\" does not exist");
    let dir = script_dir.canonicalize().map_err(|_| missing())?;
    let path = dir.join(script).canonicalize().map_err(|_| missing())?;
    if !path.starts_with(&dir) || !path.is_file() {
        return Err(missing());
    }
    let mut cmd = tokio::process::Command::new(&path);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in extra_env {
        cmd.env(format!("SAB_{}", k.to_uppercase()), v);
    }
    let run = async {
        let mut child = cmd.spawn().map_err(|e| e.to_string())?;
        let (out, err) = tokio::join!(
            read_capped(child.stdout.take()),
            read_capped(child.stderr.take())
        );
        let status = child.wait().await.map_err(|e| e.to_string())?;
        Ok::<_, String>((status.code().unwrap_or(-1), out + &err))
    };
    match tokio::time::timeout(Duration::from_secs(300), run).await {
        Ok(Ok((0, output))) => {
            tracing::info!(
                "Successfully executed notification script {}",
                path.display()
            );
            tracing::debug!("Script output: {output}");
            Ok(())
        }
        Ok(Ok((code, output))) => {
            let msg = format!("Script returned exit code {code} and output \"{output}\"");
            tracing::error!("{msg}");
            Err(msg)
        }
        Ok(Err(e)) => {
            tracing::info!("Failed to run script {script}: {e}");
            Err(format!("Script returned exit code -1 and output \"{e}\""))
        }
        Err(_) => Err("Script returned exit code -1 and output \"timed out\"".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_lists() {
        assert_eq!(
            split_urls("json://a/x,\n xml://b\tjsons://c"),
            ["json://a/x", "xml://b", "jsons://c"]
        );
        assert!(split_urls("  \n ").is_empty());
    }

    #[test]
    fn targets() {
        assert_eq!(
            parse_target("apprise://host:8000/mytoken").unwrap(),
            Target::AppriseApi("http://host:8000/notify/mytoken".into())
        );
        assert_eq!(
            parse_target("apprises://host/base/path/tok").unwrap(),
            Target::AppriseApi("https://host/base/path/notify/tok".into())
        );
        assert_eq!(
            parse_target("json://localhost/hook").unwrap(),
            Target::Json("http://localhost/hook".into())
        );
        assert_eq!(
            parse_target("jsons://user:pw@h/p").unwrap(),
            Target::Json("https://user:pw@h/p".into())
        );
        assert_eq!(
            parse_target("https://api.example/notify/key").unwrap(),
            Target::AppriseApi("https://api.example/notify/key".into())
        );
        assert!(parse_target("pbul://credentials").is_err());
        assert!(parse_target("apprise://host").is_err(), "token missing");
        assert!(parse_target("nonsense").is_err());
    }
}
