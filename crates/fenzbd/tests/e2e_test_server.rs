//! End-to-end: `mode=config&name=test_server` (the server dialog's Test button) against a
//! mock NNTP server that requires a login.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fenzbd_nntp::mock::MockServer;
use fenzbd_testkit::TestApp;
use serde_json::Value;

async fn test_server(app: &TestApp, extra: &[(&str, &str)]) -> (bool, String) {
    let mut params = vec![("name", "test_server"), ("connections", "1"), ("ssl", "0")];
    params.extend_from_slice(extra);
    let v: Value = app.client().get("config", &params).await.unwrap();
    let value = &v["value"];
    (
        value["result"].as_bool().unwrap(),
        value["message"].as_str().unwrap().to_owned(),
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_server_logs_in_with_the_given_details() {
    fenzbd_nntp::install_crypto_provider();
    let nntp = MockServer::builder().auth("user", "secret").build().await;
    let (host, port) = (nntp.addr().ip().to_string(), nntp.addr().port().to_string());
    let app = TestApp::builder().start().await.unwrap();

    // A new server, typed into the dialog.
    let fields = [
        ("server", "astro"),
        ("host", host.as_str()),
        ("port", port.as_str()),
        ("username", "user"),
    ];
    let ok = test_server(&app, &[&fields[..], &[("password", "secret")]].concat()).await;
    assert_eq!(ok, (true, "Connection Successful!".to_owned()));

    let (result, message) =
        test_server(&app, &[&fields[..], &[("password", "wrong")]].concat()).await;
    assert!(!result);
    assert!(message.contains("authentication"), "{message}");

    // Saved servers send their password masked; the stored one is used.
    app.client()
        .get(
            "set_config",
            &[
                ("section", "servers"),
                ("keyword", "astro"),
                ("host", host.as_str()),
                ("port", port.as_str()),
                ("username", "user"),
                ("password", "secret"),
                ("connections", "1"),
                ("ssl", "0"),
            ],
        )
        .await
        .unwrap();
    let masked = test_server(&app, &[&fields[..], &[("password", "**********")]].concat()).await;
    assert_eq!(masked, (true, "Connection Successful!".to_owned()));

    // Nothing listening.
    drop(nntp);
    let (result, _) = test_server(&app, &[&fields[..], &[("password", "secret")]].concat()).await;
    assert!(!result);
}
