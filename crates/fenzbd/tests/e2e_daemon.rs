//! The real binary: service-file flags, pid file, API shutdown; plus HTTPS with a generated
//! self-signed certificate.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use fenzbd_testkit::{API_KEY, TestApp};

fn wait_for(path: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if path.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn binary_starts_writes_pid_and_shuts_down_via_api() {
    let home = tempfile::tempdir().unwrap();
    let ini = home.path().join("sabnzbd.ini");
    std::fs::write(
        &ini,
        format!("__version__ = 19\n[misc]\napi_key = {API_KEY}\nhost = 127.0.0.1\nport = 0\n"),
    )
    .unwrap();
    // Find a free port for -s.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let pidfile = home.path().join("fenzbd.pid");
    let mut child = Command::new(env!("CARGO_BIN_EXE_fenzbd"))
        .arg("-f")
        .arg(&ini)
        .arg("-s")
        .arg(format!("127.0.0.1:{port}"))
        .arg("--pidfile")
        .arg(&pidfile)
        .args(["-l", "0", "-b", "0", "-d"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    assert!(wait_for(&pidfile, Duration::from_secs(20)), "no pid file");
    let pid: u32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_eq!(pid, child.id());

    fenzbd::tls::install_crypto_provider();
    let http = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{port}/api");
    let v: serde_json::Value = http
        .get(&base)
        .query(&[("mode", "version"), ("output", "json")])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(v["version"].is_string(), "{v}");
    // -l 0 was stored in the ini.
    let text = std::fs::read_to_string(&ini).unwrap();
    assert!(text.contains("log_level = 0"), "{text}");
    assert!(home.path().join("logs").join("sabnzbd.log").exists());

    let _ = http
        .get(&base)
        .query(&[
            ("mode", "shutdown"),
            ("apikey", API_KEY),
            ("output", "json"),
        ])
        .send()
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    let status = loop {
        if let Some(s) = child.try_wait().unwrap() {
            break s;
        }
        assert!(
            Instant::now() < deadline,
            "binary did not exit after mode=shutdown"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert!(status.success(), "{status}");
    assert!(!pidfile.exists(), "pid file not removed");
}

#[test]
fn binary_version_flag() {
    let out = Command::new(env!("CARGO_BIN_EXE_fenzbd"))
        .arg("--version")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).starts_with("fenzbd "));
    let bad = Command::new(env!("CARGO_BIN_EXE_fenzbd"))
        .arg("--no-such-flag")
        .output()
        .unwrap();
    assert_eq!(bad.status.code(), Some(2));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn https_with_generated_certificate() {
    let app = TestApp::builder()
        .misc("enable_https", "1")
        .misc("https_port", "0")
        .start()
        .await
        .unwrap();
    let addr = app.handle().unwrap().https_addr().expect("https listener");
    assert!(app.home().join("admin").join("server.cert").is_file());
    assert!(app.home().join("admin").join("server.key").is_file());
    let http = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .build()
        .unwrap();
    let body = http
        .get(format!("https://127.0.0.1:{}/api", addr.port()))
        .query(&[("mode", "version"), ("output", "json")])
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let v: serde_json::Value =
        serde_json::from_str(&body).unwrap_or_else(|e| panic!("{e}: {body}"));
    assert!(v["version"].is_string(), "{v}");
    // Plain HTTP keeps working on the main port.
    let v = app.client().get("version", &[]).await.unwrap();
    assert!(v["version"].is_string());
}
