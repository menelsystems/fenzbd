//! Email: template rendering, message preparation and the SMTP dialogue.

use std::borrow::Cow;
use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use lettre::address::Envelope;
use lettre::transport::smtp::authentication::Credentials;
use lettre::transport::smtp::client::{Tls, TlsParametersBuilder};
use lettre::{Address, AsyncSmtpTransport, AsyncTransport, Tokio1Executor};

use super::template::{self, Vars};

/// Connection and sender settings for one send.
#[derive(Debug, Clone)]
pub(crate) struct Smtp {
    pub server: String,
    pub from: String,
    pub account: String,
    pub password: String,
    /// Test hook: allow AUTH over an unencrypted connection.
    pub allow_plaintext_auth: bool,
}

/// `host[:port]`, also `[v6]:port`; default port 25.
pub(crate) fn split_host(s: &str) -> (String, u16) {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('[')
        && let Some((host, tail)) = rest.split_once(']')
    {
        let port = tail
            .strip_prefix(':')
            .and_then(|p| p.parse().ok())
            .unwrap_or(25);
        return (host.to_owned(), port);
    }
    match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => (h.to_owned(), p.parse().unwrap_or(25)),
        _ => (s.to_owned(), 25),
    }
}

/// Encode a header value for transport. Pure ASCII is kept; otherwise RFC 2047 base64. For
/// `Name <addr>` only the display name is encoded and the address stays readable.
fn encode_header_value(v: &str) -> Cow<'_, str> {
    if v.is_ascii() {
        return Cow::Borrowed(v);
    }
    let enc = |s: &str| {
        format!(
            "=?utf-8?b?{}?=",
            base64::engine::general_purpose::STANDARD.encode(s.as_bytes())
        )
    };
    if let Some((name, addr)) = v.rsplit_once('<')
        && addr.ends_with('>')
        && addr.is_ascii()
        && !name.trim().is_empty()
    {
        return Cow::Owned(format!("{} <{addr}", enc(name.trim())));
    }
    Cow::Owned(enc(v))
}

/// Line breaks inside variable values must never reach the header block (CRLF injection).
/// Values are masked with a private-use character before rendering; afterwards the mask is a
/// space in the headers and a newline again in the body.
const NL_MASK: char = '\u{E000}';

fn mask(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace(['\r', '\n'], &NL_MASK.to_string())
}

fn mask_newlines(vars: &Vars) -> Vars {
    use template::Value;
    vars.iter()
        .map(|(k, v)| {
            let v = match v {
                Value::Str(s) => Value::Str(mask(s)),
                Value::List(l) => Value::List(l.iter().map(|s| mask(s)).collect()),
                Value::Map(m) => Value::Map(
                    m.iter()
                        .map(|(k, l)| (mask(k), l.iter().map(|s| mask(s)).collect()))
                        .collect(),
                ),
                other => other.clone(),
            };
            (k.clone(), v)
        })
        .collect()
}

fn restore_newlines(rendered: &str) -> String {
    let (head, body) = match rendered.split_once("\n\n") {
        Some((h, b)) => (h, Some(b)),
        None => (rendered, None),
    };
    let head = head.replace(NL_MASK, " ");
    match body {
        Some(b) => format!("{head}\n\n{}", b.replace(NL_MASK, "\n")),
        None => head,
    }
}

/// Turn a rendered template (header block, blank line, body) into an RFC 5322 message with
/// CRLF line endings. Header lines are `Key: value`; the first empty line starts the body.
pub(crate) fn prepare_message(text: &str) -> Vec<u8> {
    let mut headers: Vec<(String, String)> = Vec::new();
    let mut body: Vec<&str> = Vec::new();
    let mut in_body = false;
    let mut seen_header = false;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if seen_header && line.is_empty() {
            in_body = true;
        }
        if in_body {
            body.push(line);
        } else if let Some((k, v)) = line.split_once(':') {
            seen_header = true;
            headers.push((k.trim().to_owned(), v.trim().to_owned()));
        }
    }
    // The empty separator line itself is not part of the body.
    let body_text = body.get(1..).unwrap_or_default().join("\n");
    let ascii = body_text.is_ascii();

    let mut out = String::new();
    for (k, v) in &headers {
        out.push_str(k);
        out.push_str(": ");
        out.push_str(&encode_header_value(v));
        out.push_str("\r\n");
    }
    out.push_str("MIME-Version: 1.0\r\nContent-Type: text/plain; charset=\"utf-8\"\r\n");
    if ascii {
        out.push_str("Content-Transfer-Encoding: 7bit\r\n\r\n");
        for l in body_text.split('\n') {
            // Dot-stuffing is done by the SMTP client.
            out.push_str(l);
            out.push_str("\r\n");
        }
    } else {
        out.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
        let b64 = base64::engine::general_purpose::STANDARD.encode(body_text.replace('\n', "\r\n"));
        for chunk in b64.as_bytes().chunks(76) {
            out.push_str(&String::from_utf8_lossy(chunk));
            out.push_str("\r\n");
        }
    }
    out.into_bytes()
}

/// Send one prepared message to `recipient`. `Ok` carries sabnzbd's "Email succeeded".
pub(crate) async fn send_email(
    smtp: &Smtp,
    recipient: &str,
    message: &str,
) -> Result<String, String> {
    if message.trim_matches(['\n', '\r', '\t', ' ']).is_empty() {
        return Ok("Skipped empty message".to_owned());
    }
    if smtp.server.is_empty() || recipient.is_empty() || smtp.from.is_empty() {
        return Err("Cannot send, missing required data".to_owned());
    }
    let raw = prepare_message(message);
    let (host, port) = split_host(&smtp.server);
    tracing::debug!("Connecting to server {host}:{port}");

    let from: Address = smtp
        .from
        .parse()
        .map_err(|_| "Cannot send, missing required data".to_owned())?;
    let to: Address = recipient
        .parse()
        .map_err(|_| "Cannot send, missing required data".to_owned())?;
    let envelope = Envelope::new(Some(from), vec![to])
        .map_err(|_| "Cannot send, missing required data".to_owned())?;

    // Certificates are verified (webpki roots). With credentials STARTTLS (or implicit TLS on
    // port 465) is mandatory, so a password never crosses the wire in clear text.
    let has_creds = !smtp.account.is_empty() && !smtp.password.is_empty();
    let tls = TlsParametersBuilder::new(host.clone())
        .build_rustls()
        .map_err(|_| "Failed to initiate TLS connection".to_owned())?;
    let mut builder = AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(&host)
        .port(port)
        .timeout(Some(Duration::from_secs(30)));
    builder = builder.tls(if port == 465 {
        Tls::Wrapper(tls)
    } else if has_creds && !smtp.allow_plaintext_auth {
        Tls::Required(tls)
    } else {
        Tls::Opportunistic(tls)
    });
    if !smtp.account.is_empty() && !smtp.password.is_empty() {
        builder = builder.credentials(Credentials::new(
            smtp.account.clone(),
            smtp.password.clone(),
        ));
    }
    let transport = builder.build();

    match transport.send_raw(&envelope, &raw).await {
        Ok(_) => {
            tracing::info!("Notification e-mail successfully sent");
            Ok("Email succeeded".to_owned())
        }
        Err(e) => {
            tracing::info!("SMTP error: {e:?}");
            let code = e.status().map(|c| c.to_string());
            Err(if e.is_tls() || format!("{e}").contains("STARTTLS") {
                "Failed to initiate TLS connection".to_owned()
            } else if matches!(code.as_deref(), Some("535" | "534" | "538" | "530")) {
                "Failed to authenticate to mail server".to_owned()
            } else if e.is_response() || e.is_permanent() || e.is_transient() {
                "Failed to send e-mail".to_owned()
            } else if e.is_client() {
                "No suitable authentication method was found".to_owned()
            } else {
                "Failed to connect to mail server".to_owned()
            })
        }
    }
}

/// Where templates come from.
#[derive(Debug, Clone)]
pub(crate) enum Templates<'a> {
    /// Custom directory (`email_dir`): every `<prefix>-*.tmpl` in it.
    Dir(&'a Path),
    /// The shipped English templates.
    Builtin,
}

fn builtin(prefix: &str) -> Option<&'static str> {
    Some(match prefix {
        "email" => include_str!("../../templates/email-en.tmpl"),
        "rss" => include_str!("../../templates/rss-en.tmpl"),
        "badfetch" => include_str!("../../templates/badfetch-en.tmpl"),
        _ => return None,
    })
}

/// Render the templates for `prefix` once per recipient and send them. Returns the last
/// result like sabnzbd does.
pub(crate) async fn send_with_template(
    prefix: &str,
    mut vars: Vars,
    templates: &Templates<'_>,
    smtp: &Smtp,
    recipients: &[String],
    now_utc: chrono::DateTime<chrono::Utc>,
) -> Result<String, String> {
    vars.insert("from".into(), smtp.from.clone().into());
    vars.insert(
        "date".into(),
        now_utc
            .format("%a, %-d %b %Y %H:%M:%S +0000")
            .to_string()
            .into(),
    );

    let mut sources: Vec<String> = Vec::new();
    match templates {
        Templates::Dir(dir) => {
            let pattern_prefix = format!("{prefix}-");
            let mut files: Vec<_> = std::fs::read_dir(dir)
                .map_err(|_| format!("Cannot find email templates in {}", dir.display()))?
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with(&pattern_prefix) && n.ends_with(".tmpl"))
                })
                .collect();
            files.sort();
            for f in files {
                sources.push(
                    std::fs::read_to_string(&f)
                        .map_err(|_| format!("Cannot read {}", f.display()))?,
                );
            }
        }
        Templates::Builtin => sources.extend(builtin(prefix).map(str::to_owned)),
    }

    let mut result = None;
    for src in &sources {
        if recipients.is_empty() {
            return Err("No recipients given, no email sent".to_owned());
        }
        for r in recipients {
            vars.insert("to".into(), r.clone().into());
            let message = restore_newlines(&template::render(src, &mask_newlines(&vars)));
            result = Some(send_email(smtp, r, &message).await);
        }
    }
    result.unwrap_or_else(|| Err("No email templates found".to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_split() {
        assert_eq!(
            split_host("mail.example.com"),
            ("mail.example.com".into(), 25)
        );
        assert_eq!(
            split_host("mail.example.com:587"),
            ("mail.example.com".into(), 587)
        );
        assert_eq!(split_host(" [::1]:2525 "), ("::1".into(), 2525));
        assert_eq!(split_host("::1"), ("::1".into(), 25));
        assert_eq!(split_host("host:bad"), ("host".into(), 25));
    }

    #[test]
    fn message_preparation() {
        let msg = "To: a@b\nFrom: c@d\nSubject: Hi there\nX-priority: 5\n\nBody line 1\nLine 2\n";
        let out = String::from_utf8(prepare_message(msg)).unwrap();
        assert!(out.starts_with("To: a@b\r\nFrom: c@d\r\nSubject: Hi there\r\nX-priority: 5\r\n"));
        assert!(out.contains("\r\n\r\nBody line 1\r\nLine 2\r\n"));
        assert!(out.contains("Content-Transfer-Encoding: 7bit"));
        assert!(!out.contains("\r\r"));
    }

    #[test]
    fn display_name_is_encoded_but_not_the_address() {
        let v = encode_header_value("Jos\u{e9} <jose@example.com>");
        assert!(
            v.starts_with("=?utf-8?b?") && v.ends_with("?= <jose@example.com>"),
            "{v}"
        );
        assert_eq!(encode_header_value("plain <a@b>"), "plain <a@b>");
    }

    #[test]
    fn masking_keeps_breaks_out_of_headers_only() {
        let mut vars = Vars::new();
        vars.insert("x".into(), "a\r\nb".into());
        let out = template::render("Subject: $x\n\nBody $x\n", &mask_newlines(&vars));
        assert_eq!(restore_newlines(&out), "Subject: a b\n\nBody a\nb\n");
    }

    #[test]
    fn non_ascii_is_encoded() {
        let msg = "To: a@b\nSubject: d\u{e9}j\u{e0} vu\n\nCaf\u{e9}\n";
        let out = String::from_utf8(prepare_message(msg)).unwrap();
        assert!(out.contains("Subject: =?utf-8?b?"));
        assert!(out.contains("Content-Transfer-Encoding: base64"));
        assert!(out.is_ascii());
    }
}
