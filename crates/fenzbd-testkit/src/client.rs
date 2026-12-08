//! Minimal sabnzbd `/api` client for tests.

use std::future::Future;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use serde_json::Value;

/// `/api` client bound to one app instance.
#[derive(Debug, Clone)]
pub struct ApiClient {
    base: String,
    apikey: String,
    http: reqwest::Client,
}

impl ApiClient {
    /// A client for `http://<addr>/api` using `apikey`.
    ///
    /// # Errors
    /// When the HTTP client cannot be built.
    pub fn new(base: impl Into<String>, apikey: impl Into<String>) -> Result<Self> {
        fenzbd_nntp::install_crypto_provider();
        Ok(Self {
            base: base.into(),
            apikey: apikey.into(),
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(30))
                .build()?,
        })
    }

    /// Base URL (`http://127.0.0.1:port`).
    #[must_use]
    pub fn base(&self) -> &str {
        &self.base
    }

    /// The API key.
    #[must_use]
    pub fn apikey(&self) -> &str {
        &self.apikey
    }

    fn url(&self) -> String {
        format!("{}/api", self.base)
    }

    fn query<'a>(
        &'a self,
        mode: &'a str,
        params: &[(&'a str, &'a str)],
    ) -> Vec<(&'a str, &'a str)> {
        let mut q = vec![
            ("mode", mode),
            ("output", "json"),
            ("apikey", self.apikey.as_str()),
        ];
        q.extend_from_slice(params);
        q
    }

    /// `GET /api?mode=<mode>&output=json&apikey=..&<params>` → JSON.
    ///
    /// # Errors
    /// HTTP errors or a non-JSON body.
    pub async fn get(&self, mode: &str, params: &[(&str, &str)]) -> Result<Value> {
        let resp = self
            .http
            .get(self.url())
            .query(&self.query(mode, params))
            .send()
            .await
            .with_context(|| format!("mode={mode}"))?;
        let status = resp.status();
        let text = resp.text().await?;
        if !status.is_success() {
            bail!("mode={mode}: HTTP {status}: {text}");
        }
        serde_json::from_str(&text).with_context(|| format!("mode={mode}: not JSON: {text}"))
    }

    /// `GET` returning the raw body (for `output=text` / `xml`).
    ///
    /// # Errors
    /// HTTP errors.
    pub async fn get_raw(&self, params: &[(&str, &str)]) -> Result<String> {
        let mut q = vec![("apikey", self.apikey.as_str())];
        q.extend_from_slice(params);
        Ok(self
            .http
            .get(self.url())
            .query(&q)
            .send()
            .await?
            .text()
            .await?)
    }

    /// `POST mode=addfile` with a multipart `name` field holding the NZB.
    ///
    /// # Errors
    /// HTTP errors or a non-JSON body.
    pub async fn addfile(
        &self,
        filename: &str,
        nzb: Vec<u8>,
        params: &[(&str, &str)],
    ) -> Result<Value> {
        let part = reqwest::multipart::Part::bytes(nzb)
            .file_name(filename.to_owned())
            .mime_str("application/x-nzb")?;
        let form = reqwest::multipart::Form::new().part("name", part);
        let resp = self
            .http
            .post(self.url())
            .query(&self.query("addfile", params))
            .multipart(form)
            .send()
            .await?;
        let text = resp.text().await?;
        serde_json::from_str(&text).with_context(|| format!("addfile: not JSON: {text}"))
    }

    /// Adds an NZB and returns its single job id.
    ///
    /// # Errors
    /// When the API reports failure or no id.
    pub async fn add_nzb(
        &self,
        filename: &str,
        nzb: Vec<u8>,
        params: &[(&str, &str)],
    ) -> Result<String> {
        let v = self.addfile(filename, nzb, params).await?;
        if v["status"] != Value::Bool(true) {
            bail!("addfile failed: {v}");
        }
        v["nzo_ids"][0]
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("no nzo_id in {v}"))
    }

    /// The queue slot of `nzo_id`, if it is in the queue.
    ///
    /// # Errors
    /// HTTP errors.
    pub async fn queue_slot(&self, nzo_id: &str) -> Result<Option<Value>> {
        let q = self.get("queue", &[]).await?;
        Ok(q["queue"]["slots"]
            .as_array()
            .and_then(|s| s.iter().find(|s| s["nzo_id"] == nzo_id).cloned()))
    }

    /// The history slot of `nzo_id`, if present.
    ///
    /// # Errors
    /// HTTP errors.
    pub async fn history_slot(
        &self,
        nzo_id: &str,
        params: &[(&str, &str)],
    ) -> Result<Option<Value>> {
        let h = self.get("history", params).await?;
        Ok(h["history"]["slots"]
            .as_array()
            .and_then(|s| s.iter().find(|s| s["nzo_id"] == nzo_id).cloned()))
    }

    /// Polls history until `nzo_id` reaches `Completed` or `Failed`; returns the slot.
    ///
    /// # Errors
    /// On timeout (with the last queue/history state in the message).
    pub async fn wait_finished(&self, nzo_id: &str, timeout: Duration) -> Result<Value> {
        let id = nzo_id.to_owned();
        poll(timeout, Duration::from_millis(200), || {
            let id = id.clone();
            async move {
                let slot = self.history_slot(&id, &[]).await?;
                Ok(slot.filter(|s| matches!(s["status"].as_str(), Some("Completed" | "Failed"))))
            }
        })
        .await
        .with_context(|| format!("job {nzo_id} did not finish"))
    }
}

/// Calls `f` every `every` until it returns `Some`, or fails after `timeout`.
///
/// # Errors
/// `f`'s error, or a timeout.
pub async fn poll<T, F, Fut>(timeout: Duration, every: Duration, mut f: F) -> Result<T>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<Option<T>>>,
{
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(v) = f().await? {
            return Ok(v);
        }
        if Instant::now() >= deadline {
            bail!("timed out after {timeout:?}");
        }
        tokio::time::sleep(every).await;
    }
}
