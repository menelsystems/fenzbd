//! A tiny ESMTP server for tests: optional AUTH, records the messages it receives.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

/// A message received by [`SmtpSink`].
#[derive(Debug, Clone)]
pub struct Mail {
    pub from: String,
    pub rcpt: Vec<String>,
    /// Everything between `DATA` and the final dot (CRLF line endings, dots unstuffed).
    pub data: String,
    pub auth: Option<(String, String)>,
}

impl Mail {
    pub fn header(&self, name: &str) -> Option<String> {
        let prefix = format!("{}:", name.to_lowercase());
        self.data
            .split("\r\n")
            .take_while(|l| !l.is_empty())
            .find(|l| l.to_lowercase().starts_with(&prefix))
            .map(|l| l[prefix.len()..].trim().to_owned())
    }

    /// The decoded body (handles 7bit and base64).
    pub fn body(&self) -> String {
        let (head, body) = self.data.split_once("\r\n\r\n").unwrap_or((&self.data, ""));
        if head
            .to_lowercase()
            .contains("content-transfer-encoding: base64")
        {
            let raw: String = body.split("\r\n").collect();
            String::from_utf8(
                base64::engine::general_purpose::STANDARD
                    .decode(raw)
                    .unwrap(),
            )
            .unwrap()
        } else {
            body.to_owned()
        }
    }
}

/// Handle to a running sink.
#[derive(Clone)]
pub struct SmtpSink {
    pub addr: SocketAddr,
    pub mails: Arc<Mutex<Vec<Mail>>>,
}

impl SmtpSink {
    /// `host:port` as written in `email_server`.
    pub fn server(&self) -> String {
        self.addr.to_string()
    }

    pub fn mails(&self) -> Vec<Mail> {
        self.mails.lock().unwrap().clone()
    }
}

fn dec(s: &str) -> String {
    String::from_utf8(
        base64::engine::general_purpose::STANDARD
            .decode(s.trim())
            .unwrap_or_default(),
    )
    .unwrap_or_default()
}

/// Start a sink. With `require_auth`, `AUTH PLAIN`/`LOGIN` are advertised and checked.
pub async fn smtp_sink(require_auth: Option<(&str, &str)>) -> SmtpSink {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let mails: Arc<Mutex<Vec<Mail>>> = Arc::default();
    let store = Arc::clone(&mails);
    let creds = require_auth.map(|(u, p)| (u.to_owned(), p.to_owned()));
    tokio::spawn(async move {
        loop {
            let Ok((sock, _)) = listener.accept().await else {
                return;
            };
            let store = Arc::clone(&store);
            let creds = creds.clone();
            tokio::spawn(async move {
                let (rd, mut wr) = sock.into_split();
                let mut rd = BufReader::new(rd);
                wr.write_all(b"220 sink ESMTP ready\r\n").await.unwrap();
                let mut cur = Mail {
                    from: String::new(),
                    rcpt: Vec::new(),
                    data: String::new(),
                    auth: None,
                };
                let mut line = String::new();
                loop {
                    line.clear();
                    if rd.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let cmd = line.trim_end().to_owned();
                    let up = cmd.to_uppercase();
                    if up.starts_with("EHLO") || up.starts_with("HELO") {
                        let mut r = String::from("250-sink greets you\r\n");
                        if creds.is_some() {
                            r.push_str("250-AUTH PLAIN LOGIN\r\n");
                        }
                        r.push_str("250 8BITMIME\r\n");
                        wr.write_all(r.as_bytes()).await.unwrap();
                    } else if up.starts_with("AUTH PLAIN") {
                        let mut arg = cmd[10..].trim().to_owned();
                        if arg.is_empty() {
                            wr.write_all(b"334 \r\n").await.unwrap();
                            line.clear();
                            rd.read_line(&mut line).await.unwrap();
                            arg = line.trim().to_owned();
                        }
                        let text = dec(&arg);
                        let parts: Vec<&str> = text.split('\0').collect();
                        let ok = parts.len() == 3
                            && creds
                                .as_ref()
                                .is_some_and(|(u, p)| parts[1] == u && parts[2] == p);
                        if ok {
                            cur.auth = Some((parts[1].to_owned(), parts[2].to_owned()));
                            wr.write_all(b"235 2.7.0 ok\r\n").await.unwrap();
                        } else {
                            wr.write_all(b"535 5.7.8 bad credentials\r\n")
                                .await
                                .unwrap();
                        }
                    } else if up.starts_with("AUTH LOGIN") {
                        wr.write_all(b"334 VXNlcm5hbWU6\r\n").await.unwrap();
                        line.clear();
                        rd.read_line(&mut line).await.unwrap();
                        let user = dec(&line);
                        wr.write_all(b"334 UGFzc3dvcmQ6\r\n").await.unwrap();
                        line.clear();
                        rd.read_line(&mut line).await.unwrap();
                        let pass = dec(&line);
                        if creds
                            .as_ref()
                            .is_some_and(|(u, p)| *u == user && *p == pass)
                        {
                            cur.auth = Some((user, pass));
                            wr.write_all(b"235 2.7.0 ok\r\n").await.unwrap();
                        } else {
                            wr.write_all(b"535 5.7.8 bad credentials\r\n")
                                .await
                                .unwrap();
                        }
                    } else if up.starts_with("MAIL FROM:") {
                        cur.from = cmd[10..]
                            .split_whitespace()
                            .next()
                            .unwrap_or("")
                            .trim_matches(['<', '>'])
                            .to_owned();
                        cur.rcpt.clear();
                        wr.write_all(b"250 ok\r\n").await.unwrap();
                    } else if up.starts_with("RCPT TO:") {
                        cur.rcpt.push(
                            cmd[8..]
                                .split_whitespace()
                                .next()
                                .unwrap_or("")
                                .trim_matches(['<', '>'])
                                .to_owned(),
                        );
                        wr.write_all(b"250 ok\r\n").await.unwrap();
                    } else if up == "DATA" {
                        wr.write_all(b"354 end with <CRLF>.<CRLF>\r\n")
                            .await
                            .unwrap();
                        let mut data = String::new();
                        loop {
                            line.clear();
                            if rd.read_line(&mut line).await.unwrap_or(0) == 0 {
                                return;
                            }
                            if line == ".\r\n" {
                                break;
                            }
                            data.push_str(if line.starts_with("..") {
                                &line[1..]
                            } else {
                                &line
                            });
                        }
                        cur.data = data;
                        store.lock().unwrap().push(cur.clone());
                        wr.write_all(b"250 2.0.0 queued\r\n").await.unwrap();
                    } else if up == "QUIT" {
                        wr.write_all(b"221 bye\r\n").await.unwrap();
                        return;
                    } else {
                        wr.write_all(b"250 ok\r\n").await.unwrap();
                    }
                }
            });
        }
    });
    SmtpSink { addr, mails }
}
