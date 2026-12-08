//! Shared test helpers: a scriptable local HTTP server and small config builders.
#![allow(dead_code, unreachable_pub, clippy::unwrap_used, clippy::expect_used)]

use std::collections::{HashMap, VecDeque};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub mod smtp;

use axum::Router;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode};
use axum::response::Response;
use fenzbd_config::{Category, Config, PostProc, Priority as CfgPriority, RssFeed};

/// A canned response.
#[derive(Debug, Clone)]
pub struct Resp {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn ok(body: impl Into<Vec<u8>>) -> Self {
        Self {
            status: 200,
            headers: Vec::new(),
            body: body.into(),
        }
    }
    pub fn status(code: u16) -> Self {
        Self {
            status: code,
            headers: Vec::new(),
            body: Vec::new(),
        }
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.to_owned(), v.to_owned()));
        self
    }
}

/// One request the server saw.
#[derive(Debug, Clone)]
pub struct Hit {
    pub method: String,
    pub body: Vec<u8>,
    pub path: String,
    pub headers: HashMap<String, String>,
}

#[derive(Default)]
struct Shared {
    routes: HashMap<String, VecDeque<Resp>>,
    hits: Vec<Hit>,
}

/// Local HTTP server. Routes can be changed while it runs; a route with several queued
/// responses serves them in order and then repeats the last one.
#[derive(Clone)]
pub struct TestServer {
    pub addr: SocketAddr,
    shared: Arc<Mutex<Shared>>,
}

async fn handle(State(shared): State<Arc<Mutex<Shared>>>, req: Request) -> Response {
    let path = req
        .uri()
        .path_and_query()
        .map_or_else(|| "/".to_owned(), ToString::to_string);
    let headers: HashMap<String, String> = req
        .headers()
        .iter()
        .map(|(k, v)| {
            (
                k.as_str().to_owned(),
                v.to_str().unwrap_or_default().to_owned(),
            )
        })
        .collect();
    let method = req.method().to_string();
    let body = axum::body::to_bytes(req.into_body(), 10 * 1024 * 1024)
        .await
        .map(|b| b.to_vec())
        .unwrap_or_default();
    let resp = {
        let mut s = shared.lock().unwrap();
        s.hits.push(Hit {
            method,
            body,
            path: path.clone(),
            headers,
        });
        let key = path.split('?').next().unwrap_or("").to_owned();
        let k = if s.routes.contains_key(&path) {
            path.clone()
        } else {
            key
        };
        let q = s.routes.get_mut(&k);
        match q {
            Some(q) if q.len() > 1 => q.pop_front(),
            Some(q) => q.front().cloned(),
            None => None,
        }
    };
    match resp {
        None => Response::builder()
            .status(StatusCode::NOT_FOUND)
            .body(Body::empty())
            .unwrap(),
        Some(r) => {
            let mut b = Response::builder().status(r.status);
            for (k, v) in &r.headers {
                b = b.header(
                    HeaderName::from_bytes(k.as_bytes()).unwrap(),
                    HeaderValue::from_str(v).unwrap(),
                );
            }
            b.body(Body::from(r.body)).unwrap()
        }
    }
}

impl TestServer {
    pub async fn start() -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let app = Router::new()
            .fallback(handle)
            .with_state(Arc::clone(&shared));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        Self { addr, shared }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.addr)
    }

    /// Replace the responses of a route.
    pub fn set(&self, path: &str, resp: Resp) {
        self.shared
            .lock()
            .unwrap()
            .routes
            .insert(path.to_owned(), VecDeque::from([resp]));
    }

    /// Queue several responses for a route.
    pub fn set_seq(&self, path: &str, resp: Vec<Resp>) {
        self.shared
            .lock()
            .unwrap()
            .routes
            .insert(path.to_owned(), resp.into());
    }

    pub fn hits(&self) -> Vec<Hit> {
        self.shared.lock().unwrap().hits.clone()
    }

    pub fn hits_for(&self, path: &str) -> Vec<Hit> {
        self.hits().into_iter().filter(|h| h.path == path).collect()
    }
}

/// An RSS document around some `<item>` XML.
pub fn rss_doc(items: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:newznab="http://www.newznab.com/DTD/2010/feeds/attributes/">
<channel><title>RSS feed</title><description>d</description><link>https://example.com/</link>
{items}
</channel></rss>"#
    )
}

/// One item with a link, optional category, and size attribute.
pub fn item(title: &str, link: &str, category: Option<&str>, size: u64) -> String {
    let cat = category.map_or_else(String::new, |c| format!("<category>{c}</category>"));
    format!(
        r#"<item><title>{title}</title><link>{link}</link><guid isPermaLink="false">id-{title}</guid>
<pubDate>Tue, 20 May 2025 18:21:01 +0000</pubDate>{cat}
<enclosure url="{link}" length="{size}" type="application/x-nzb"/></item>"#
    )
}

/// A config with categories `tv` (newznab tag `TV > *`, pp 3, script tv.sh, priority High),
/// `movies` (tag `Movies > *`), and one enabled feed named `feed` pointing at `uri`.
pub fn rss_config(uri: &str) -> Config {
    let mut cfg = Config::default();
    cfg.categories.push(Category {
        name: "tv".into(),
        newzbin: vec!["TV > *".into()],
        pp: PostProc::Delete,
        script: "tv.sh".into(),
        priority: CfgPriority::High,
        order: 1,
        ..Category::default()
    });
    cfg.categories.push(Category {
        name: "movies".into(),
        newzbin: vec!["Movies > *".into()],
        order: 2,
        ..Category::default()
    });
    cfg.rss.push(RssFeed {
        name: "feed".into(),
        uri: vec![uri.to_owned()],
        enable: true,
        filters: vec![fenzbd_config::RssFilter::default()],
        ..RssFeed::default()
    });
    cfg
}

/// Poll `f` until it returns `Some`, up to five seconds of real time.
pub async fn wait_for<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "timed out waiting"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
