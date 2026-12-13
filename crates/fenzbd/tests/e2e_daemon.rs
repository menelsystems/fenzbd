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
        .args(["-l", "0", "-b", "0"])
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
    // The ini was imported, and -l 0 was stored in fenzbd.toml next to it.
    let settings = ini.with_file_name(fenzbd_config::SETTINGS_FILE);
    let text = std::fs::read_to_string(&settings).unwrap();
    assert!(text.contains("level = \"warning\""), "{text}");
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

/// `-d`: the launching process exits 0 once the forked daemon is listening and has written
/// its pid file (systemd `Type=forking`); output goes to `logs/sabnzbd.error.log`.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn daemon_mode_forks_and_writes_pid_file() {
    let home = tempfile::tempdir().unwrap();
    let ini = home.path().join("sabnzbd.ini");
    std::fs::write(
        &ini,
        format!("__version__ = 19\n[misc]\napi_key = {API_KEY}\nhost = 127.0.0.1\nport = 0\n"),
    )
    .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let pidfile = home.path().join("run").join("fenzbd.pid");
    std::fs::create_dir_all(pidfile.parent().unwrap()).unwrap();
    // A stale pid file from an earlier run must not fool the launcher.
    std::fs::write(&pidfile, "1\n").unwrap();
    let launcher = Command::new(env!("CARGO_BIN_EXE_fenzbd"))
        .arg("-d")
        .arg("-f")
        .arg(&ini)
        .arg("-s")
        .arg(format!("127.0.0.1:{port}"))
        .arg("--pidfile")
        .arg(&pidfile)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(launcher.success(), "launcher exit: {launcher}");
    // When the launcher has exited the daemon is ready.
    let pid: u32 = std::fs::read_to_string(&pidfile)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert_ne!(pid, 1);
    assert!(home.path().join("logs").join("sabnzbd.error.log").exists());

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
    let r: serde_json::Value = http
        .get(&base)
        .query(&[
            ("mode", "shutdown"),
            ("apikey", API_KEY),
            ("output", "json"),
        ])
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(r["status"], serde_json::Value::Bool(true), "{r}");
    let deadline = Instant::now() + Duration::from_secs(20);
    while pidfile.exists() {
        assert!(Instant::now() < deadline, "daemon did not shut down");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // The port is released.
    let deadline = Instant::now() + Duration::from_secs(10);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
        assert!(Instant::now() < deadline, "daemon still listening");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// HTTPS-only (`enable_https` without `https_port`) with an unusable certificate must refuse
/// to start rather than fall back to plain HTTP.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn https_only_with_bad_certificate_fails_startup() {
    let home = tempfile::tempdir().unwrap();
    let ini = home.path().join("sabnzbd.ini");
    std::fs::write(
        &ini,
        format!(
            "__version__ = 19\n[misc]\napi_key = {API_KEY}\nhost = 127.0.0.1\nport = 0\n\
             enable_https = 1\nhttps_cert = bad.cert\nhttps_key = bad.key\n"
        ),
    )
    .unwrap();
    let admin = home.path().join("admin");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("bad.cert"), "not a certificate").unwrap();
    std::fs::write(admin.join("bad.key"), "not a key").unwrap();
    let opts = fenzbd::Options {
        config_file: Some(ini),
        no_logging_setup: true,
        ..fenzbd::Options::default()
    };
    let err = fenzbd::App::start(opts).await.expect_err("must not start");
    assert!(format!("{err:#}").contains("certificate"), "{err:#}");
}

/// Orphan operations accept only a single folder name inside the incomplete folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn orphan_endpoints_reject_traversal() {
    let app = TestApp::builder().start().await.unwrap();
    let victim = app.home().join("victim");
    std::fs::create_dir_all(&victim).unwrap();
    let orphan = app.incomplete_dir().join("Orphan.Job");
    std::fs::create_dir_all(&orphan).unwrap();
    let c = app.client();
    let victim_abs = victim.to_string_lossy().into_owned();
    for bad in [
        "../../victim",
        "../victim",
        victim_abs.as_str(),
        "Orphan.Job/..",
        "..",
    ] {
        let _ = c
            .get("status", &[("name", "delete_orphan"), ("value", bad)])
            .await
            .unwrap();
        assert!(victim.is_dir(), "{bad} deleted the victim");
        assert!(
            app.incomplete_dir().is_dir(),
            "{bad} deleted the incomplete folder"
        );
    }
    let _ = c
        .get(
            "status",
            &[("name", "delete_orphan"), ("value", "Orphan.Job")],
        )
        .await
        .unwrap();
    assert!(!orphan.exists(), "a real orphan is deleted");
}
