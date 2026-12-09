//! The embedded web UI: the static SPA from `web/dist/client` (see `build.rs`).
//!
//! Every client route (`/`, `/queue`, `/config/servers`, ...) gets the prerendered shell with
//! the server's placeholders substituted: `{{APIKEY}}`, `{{CSRF}}`, `{{URLBASE}}`, `{{LOGIN}}`
//! and `{{MESSAGE}}`. The shell carries two small inline scripts from TanStack Start; their
//! SHA-256 hashes go into the page's `script-src`, so the CSP stays free of `'unsafe-inline'`.
//! Hashed files under `assets/` are served as immutable.

use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine as _;
use sha2::{Digest, Sha256};

// `build.rs` writes `#[derive(RustEmbed)] #[folder = "<absolute path>"] struct UiAssets;`, so
// the folder can be chosen at build time without rust-embed's env interpolation (which pulls
// in `dirs`, MPL-2.0).
include!(concat!(env!("OUT_DIR"), "/ui_assets.rs"));

/// The prerendered SPA shell.
const SHELL: &str = "_shell.html";

/// Base policy for every UI response (assets are same-origin; the favicon is a data URI).
pub(super) const CSP: &str = "default-src 'self'; img-src 'self' data:; frame-ancestors 'self'";

/// Values substituted into the shell.
pub(super) struct ShellVars<'a> {
    pub(super) apikey: &'a str,
    pub(super) csrf: &'a str,
    pub(super) base: &'a str,
    pub(super) login: bool,
    pub(super) message: &'a str,
}

fn shell_source() -> Option<String> {
    UiAssets::get(SHELL).map(|f| String::from_utf8_lossy(&f.data).into_owned())
}

/// True when the embedded UI is the real SPA (it renders its own login form), not the
/// placeholder written by `build.rs`.
pub(super) fn has_login_page() -> bool {
    shell_source().is_some_and(|s| s.contains("{{LOGIN}}"))
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// The shell with every placeholder filled in and asset URLs moved under `url_base`.
pub(super) fn render_shell(vars: &ShellVars<'_>) -> String {
    let html = shell_source().unwrap_or_default();
    let html = html
        .replace("{{APIKEY}}", &escape(vars.apikey))
        .replace("{{CSRF}}", &escape(vars.csrf))
        .replace("{{URLBASE}}", &escape(vars.base))
        .replace("{{LOGIN}}", if vars.login { "1" } else { "" })
        .replace("{{MESSAGE}}", &escape(vars.message));
    if vars.base.is_empty() {
        html
    } else {
        // Asset URLs are absolute (`/assets/...`) in attributes and in the router manifest.
        html.replace("\"/assets/", &format!("\"{}/assets/", escape(vars.base)))
    }
}

/// Bodies of the inline (`src`-less) `<script>` elements of `html`.
fn inline_scripts(html: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<script") {
        let after = &rest[start..];
        let Some(open_end) = after.find('>') else {
            break;
        };
        let tag = &after[..open_end];
        let body_start = open_end + 1;
        let Some(close) = after[body_start..].find("</script>") else {
            break;
        };
        if !tag.contains(" src=") {
            out.push(&after[body_start..body_start + close]);
        }
        rest = &after[body_start + close..];
    }
    out
}

/// [`CSP`] plus a `script-src` that allows exactly the inline scripts in `html`.
pub(super) fn csp_for(html: &str) -> String {
    let hashes: Vec<String> = inline_scripts(html)
        .into_iter()
        .map(|body| {
            let digest = Sha256::digest(body.as_bytes());
            format!(
                "'sha256-{}'",
                base64::engine::general_purpose::STANDARD.encode(digest)
            )
        })
        .collect();
    format!("{CSP}; script-src 'self' {}", hashes.join(" "))
        .trim_end()
        .to_owned()
}

/// An HTML page from the shell with a matching CSP; never cached (it carries the api key).
pub(super) fn shell_page(status: StatusCode, vars: &ShellVars<'_>) -> Response {
    let html = render_shell(vars);
    let csp = csp_for(&html);
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8".to_owned()),
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::CONTENT_SECURITY_POLICY, csp),
        ],
        html,
    )
        .into_response()
}

/// Paths the client router owns: anything that is not a file (no extension in the last
/// segment) and not another server namespace. They all get the shell so deep links work.
pub(super) fn is_client_route(rel: &str) -> bool {
    if rel.is_empty() || rel == "index.html" || rel == SHELL {
        return true;
    }
    if rel.starts_with("assets/") || is_server_namespace(rel) {
        return false;
    }
    !rel.rsplit('/').next().unwrap_or(rel).contains('.')
}

/// `/api/...` and `/fenzbd/...`: server endpoints, 404 when unknown, never the shell.
pub(super) fn is_server_namespace(rel: &str) -> bool {
    rel == "api" || rel.starts_with("api/") || rel == "fenzbd" || rel.starts_with("fenzbd/")
}

/// A static file from the build, or `None`.
pub(super) fn asset(rel: &str) -> Option<Response> {
    let file = UiAssets::get(rel)?;
    let mime = mime_guess::from_path(rel).first_or_octet_stream();
    let mime = if mime.type_() == "application" && mime.subtype() == "javascript" {
        "text/javascript".to_owned()
    } else {
        mime.to_string()
    };
    let content_type = if mime.starts_with("text/") {
        format!("{mime}; charset=utf-8")
    } else {
        mime
    };
    // Vite names everything under assets/ by content hash.
    let cache = if rel.starts_with("assets/") {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    Some(
        (
            [
                (header::CONTENT_TYPE, content_type),
                (header::CACHE_CONTROL, cache.to_owned()),
                (header::CONTENT_SECURITY_POLICY, CSP.to_owned()),
            ],
            file.data.into_owned(),
        )
            .into_response(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_inline_scripts_only() {
        let html = "<script src=\"/a.js\"></script><script data-x=\"\">one()</script><p></p><script>two()</script>";
        assert_eq!(inline_scripts(html), vec!["one()", "two()"]);
        let csp = csp_for(html);
        assert!(csp.starts_with(CSP), "{csp}");
        assert_eq!(csp.matches("'sha256-").count(), 2);
    }

    #[test]
    fn client_routes() {
        for p in [
            "",
            "queue",
            "config/servers",
            "history",
            "login",
            "_shell.html",
        ] {
            assert!(is_client_route(p), "{p}");
        }
        for p in [
            "assets/index-abc.js",
            "favicon.ico",
            "fenzbd/v1/nope",
            "fenzbd",
            "api",
            "api/whatever",
            "a/b.css",
        ] {
            assert!(!is_client_route(p), "{p}");
        }
    }

    #[test]
    fn rewrites_assets_under_url_base() {
        let vars = ShellVars {
            apikey: "k\"<",
            csrf: "c",
            base: "/sab",
            login: true,
            message: "",
        };
        let html = render_shell(&vars);
        assert!(!html.contains("{{"), "{html}");
        if html.contains("/assets/") {
            assert!(!html.contains("\"/assets/"));
            assert!(html.contains("\"/sab/assets/"));
        }
    }
}
