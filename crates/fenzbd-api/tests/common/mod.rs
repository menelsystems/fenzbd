//! Shared test harness: drives the router in-process against `FakeBackend`.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used, clippy::expect_used)]

use std::net::SocketAddr;
use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderMap, Method, Request, StatusCode};
use fenzbd_api::testing::FakeBackend;
use http_body_util::BodyExt;
use tower::ServiceExt;

pub struct Resp {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
}

impl Resp {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).unwrap_or_else(|e| panic!("not json ({e}): {}", self.body))
    }
    pub fn header(&self, k: &str) -> &str {
        self.headers
            .get(k)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    }
}

pub struct Req {
    pub method: Method,
    pub uri: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub peer: Option<SocketAddr>,
}

impl Req {
    pub fn get(uri: impl Into<String>) -> Self {
        Self {
            method: Method::GET,
            uri: uri.into(),
            headers: vec![("host".into(), "localhost:8080".into())],
            body: Vec::new(),
            peer: Some("127.0.0.1:50000".parse().unwrap()),
        }
    }
    pub fn post_form(uri: impl Into<String>, form: &str) -> Self {
        let mut r = Self::get(uri);
        r.method = Method::POST;
        r.headers.push((
            "content-type".into(),
            "application/x-www-form-urlencoded".into(),
        ));
        r.body = form.as_bytes().to_vec();
        r
    }
    /// A request with a JSON body.
    pub fn json(method: &str, uri: impl Into<String>, body: &serde_json::Value) -> Self {
        let mut r = Self::get(uri);
        r.method = method.parse().unwrap();
        r.headers
            .push(("content-type".into(), "application/json".into()));
        r.body = body.to_string().into_bytes();
        r
    }
    /// A request without a body.
    pub fn method(method: &str, uri: impl Into<String>) -> Self {
        let mut r = Self::get(uri);
        r.method = method.parse().unwrap();
        r
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.retain(|(hk, _)| !hk.eq_ignore_ascii_case(k));
        self.headers.push((k.into(), v.into()));
        self
    }
    pub fn peer(mut self, addr: &str) -> Self {
        self.peer = Some(format!("{addr}:50000").parse().unwrap());
        self
    }
    /// Simulates a router served without `ConnectInfo`.
    pub fn no_peer(mut self) -> Self {
        self.peer = None;
        self
    }
}

/// Builds a multipart body with text fields and file parts.
pub fn multipart(fields: &[(&str, &str)], files: &[(&str, &str, &[u8])]) -> (String, Vec<u8>) {
    let b = "XBOUNDARY";
    let mut out = Vec::new();
    for (k, v) in fields {
        out.extend(
            format!("--{b}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")
                .as_bytes(),
        );
    }
    for (k, fname, data) in files {
        out.extend(
            format!(
                "--{b}\r\nContent-Disposition: form-data; name=\"{k}\"; filename=\"{fname}\"\r\n\
                 Content-Type: application/x-nzb\r\n\r\n"
            )
            .as_bytes(),
        );
        out.extend(*data);
        out.extend(b"\r\n");
    }
    out.extend(format!("--{b}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={b}"), out)
}

pub struct Harness {
    pub fake: Arc<FakeBackend>,
    pub app: Router,
    pub tmp: tempfile::TempDir,
}

impl Harness {
    pub fn new() -> Self {
        Self::with(|_| {})
    }

    /// Configures the fake before the router is built (url_base is read at build time).
    pub fn with(f: impl FnOnce(&FakeBackend)) -> Self {
        let fake = Arc::new(FakeBackend::new());
        f(&fake);
        let app = fenzbd_api::router(fake.clone());
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("job.nzb"), b"<nzb/>").unwrap();
        std::fs::create_dir(tmp.path().join("movies")).unwrap();
        Self { fake, app, tmp }
    }

    pub async fn send(&self, r: Req) -> Resp {
        let mut b = Request::builder().method(r.method).uri(r.uri);
        for (k, v) in r.headers {
            b = b.header(k, v);
        }
        let mut req = b.body(Body::from(r.body)).unwrap();
        if let Some(p) = r.peer {
            req.extensions_mut().insert(ConnectInfo(p));
        }
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        Resp {
            status,
            headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    /// Sends `r` and reads a streaming body until `until` returns true on the text so far (or
    /// 10 s pass). For server-sent events.
    pub async fn stream_until(
        &self,
        r: Req,
        until: impl Fn(&str) -> bool,
    ) -> (StatusCode, HeaderMap, String) {
        let mut b = Request::builder().method(r.method).uri(r.uri);
        for (k, v) in r.headers {
            b = b.header(k, v);
        }
        let mut req = b.body(Body::from(r.body)).unwrap();
        if let Some(p) = r.peer {
            req.extensions_mut().insert(ConnectInfo(p));
        }
        let resp = self.app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (resp.status(), resp.headers().clone());
        let mut body = resp.into_body();
        let mut text = String::new();
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
        while !until(&text) {
            let Ok(Some(Ok(frame))) = tokio::time::timeout_at(deadline, body.frame()).await else {
                break;
            };
            if let Some(data) = frame.data_ref() {
                text.push_str(&String::from_utf8_lossy(data));
            }
        }
        (status, headers, text)
    }

    /// GET `/api?{query}&apikey=<key>`; `{TMP}` and `{NZB}` are substituted.
    pub async fn api(&self, query: &str) -> Resp {
        let q = query
            .replace("{TMP}", &self.tmp.path().to_string_lossy())
            .replace("{NZB}", &self.tmp.path().join("job.nzb").to_string_lossy());
        self.send(Req::get(format!("/api?{q}&apikey={}", self.fake.api_key())))
            .await
    }

    pub async fn api_json(&self, query: &str) -> serde_json::Value {
        let r = self.api(&format!("{query}&output=json")).await;
        assert_eq!(r.status, StatusCode::OK, "{query}: {}", r.body);
        r.json()
    }
}
