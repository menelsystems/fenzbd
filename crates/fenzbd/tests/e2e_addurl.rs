//! End-to-end: `mode=addurl` (how indexers and the UI's URL field add jobs) fetches the NZB
//! over HTTP, turns the placeholder into a real job and downloads it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::time::Duration;

use fenzbd_testkit::{Packing, poll};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

const TIMEOUT: Duration = Duration::from_secs(60);

/// Serves `body` as an NZB attachment to every request, like an indexer's `t=get`.
async fn serve_nzb(body: Vec<u8>, filename: String) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let (body, filename) = (body.clone(), filename.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/x-nzb\r\n\
                     Content-Disposition: attachment; filename=\"{filename}\"\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = sock.write_all(head.as_bytes()).await;
                let _ = sock.write_all(&body).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    format!("http://{addr}/api?t=get&id=1")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn addurl_fetches_and_downloads() {
    let release = common::show_release(Packing::None, 33);
    let servers = common::servers(&release, 0).await;
    let app = common::app(&servers).await;
    let c = app.client();
    let url = serve_nzb(release.nzb().into_bytes(), release.nzb_filename()).await;

    let v = c
        .get("addurl", &[("name", url.as_str()), ("cat", "tv")])
        .await
        .unwrap();
    let id = v["nzo_ids"][0].as_str().unwrap().to_owned();

    let slot = poll(TIMEOUT, Duration::from_millis(200), || async {
        let s = c.history_slot(&id, &[]).await?;
        Ok(s.filter(|s| matches!(s["status"].as_str(), Some("Completed" | "Failed"))))
    })
    .await
    .expect("the URL job never finished (stuck in Grabbing?)");
    assert_eq!(slot["status"], "Completed", "{slot:#}");
    assert_eq!(slot["category"], "tv");
}
