//! Test doubles for embedding crates (the daemon's integration tests reuse them).

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use async_trait::async_trait;
use bytes::Bytes;
use fenzbd_core::{NzoId, Priority};

use crate::control::{
    AddRequest, ControlError, FetchedNzb, HistoryRemoval, Housekeeping, JobOptions, PendingUrl,
    QueueControl, UrlJobState,
};

/// One recorded [`QueueControl`] call.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Call {
    /// `add_nzb`.
    AddNzb(Bytes, AddRequest),
    /// `add_url_placeholder`.
    AddUrl(String, JobOptions),
    /// `fulfil_url_job`.
    Fulfil(NzoId, FetchedNzb),
    /// `fail_url_job`.
    FailUrl(NzoId, String),
    /// `pause`.
    Pause,
    /// `pause_all`.
    PauseAll,
    /// `resume`.
    Resume,
    /// `pause_post`.
    PausePost,
    /// `resume_post`.
    ResumePost,
    /// `pause_priority`.
    PausePriority(Priority),
    /// `resume_priority`.
    ResumePriority(Priority),
    /// `pause_category`.
    PauseCategory(String),
    /// `resume_category`.
    ResumeCategory(String),
    /// `set_speed_limit`.
    SpeedLimit(String),
    /// `set_server_enabled`.
    Server(String, bool),
    /// `set_quota_enabled`.
    Quota(bool),
    /// `scan_folder`.
    ScanFolder,
    /// `rss_now`.
    RssNow,
    /// `create_backup`.
    Backup,
    /// `remove_history`.
    RemoveHistory(HistoryRemoval),
    /// `housekeeping`.
    Housekeeping(Housekeeping),
    /// `shutdown`.
    Shutdown,
    /// `restart`.
    Restart,
}

#[derive(Debug, Default)]
struct Inner {
    calls: Vec<Call>,
    next_id: u32,
    add_results: VecDeque<Result<Vec<NzoId>, ControlError>>,
    fulfil_results: VecDeque<Result<Vec<NzoId>, ControlError>>,
    url_states: HashMap<NzoId, UrlJobState>,
    pending: Vec<PendingUrl>,
    paused_all: bool,
}

/// A [`QueueControl`] that records every call and answers from scripted results.
#[derive(Debug, Default)]
pub struct RecordingControl {
    inner: Mutex<Inner>,
}

impl RecordingControl {
    /// A fresh recorder; `add_nzb` succeeds with generated ids unless scripted otherwise.
    pub fn new() -> Self {
        Self::default()
    }

    fn with<R>(&self, f: impl FnOnce(&mut Inner) -> R) -> R {
        let mut g = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        f(&mut g)
    }

    fn record(&self, call: Call) {
        self.with(|i| i.calls.push(call));
    }

    /// All calls so far.
    pub fn calls(&self) -> Vec<Call> {
        self.with(|i| i.calls.clone())
    }

    /// Take and clear the recorded calls.
    pub fn take_calls(&self) -> Vec<Call> {
        self.with(|i| std::mem::take(&mut i.calls))
    }

    /// Queue the result of the next `add_nzb` call.
    pub fn push_add_result(&self, r: Result<Vec<NzoId>, ControlError>) {
        self.with(|i| i.add_results.push_back(r));
    }

    /// Queue the result of the next `fulfil_url_job` call.
    pub fn push_fulfil_result(&self, r: Result<Vec<NzoId>, ControlError>) {
        self.with(|i| i.fulfil_results.push_back(r));
    }

    /// Set what `url_job_state` returns for `id` (default `Active`).
    pub fn set_url_state(&self, id: &NzoId, state: UrlJobState) {
        self.with(|i| {
            i.url_states.insert(id.clone(), state);
        });
    }

    /// Set the placeholder jobs `pending_url_jobs` returns.
    pub fn set_pending(&self, pending: Vec<PendingUrl>) {
        self.with(|i| i.pending = pending);
    }

    /// Set the value `is_paused_all` returns.
    pub fn set_paused_all(&self, v: bool) {
        self.with(|i| i.paused_all = v);
    }

    fn fresh_id(i: &mut Inner) -> NzoId {
        i.next_id += 1;
        NzoId::new(format!("SABnzbd_nzo_test{:04}", i.next_id))
    }
}

#[async_trait]
impl QueueControl for RecordingControl {
    async fn add_nzb(&self, data: Bytes, req: AddRequest) -> Result<Vec<NzoId>, ControlError> {
        self.with(|i| {
            i.calls.push(Call::AddNzb(data, req));
            i.add_results
                .pop_front()
                .unwrap_or_else(|| Ok(vec![Self::fresh_id(i)]))
        })
    }

    async fn add_url_placeholder(
        &self,
        url: &str,
        options: JobOptions,
    ) -> Result<NzoId, ControlError> {
        self.with(|i| {
            i.calls.push(Call::AddUrl(url.to_owned(), options));
            Ok(Self::fresh_id(i))
        })
    }

    async fn pending_url_jobs(&self) -> Vec<PendingUrl> {
        self.with(|i| i.pending.clone())
    }

    async fn url_job_state(&self, id: &NzoId) -> UrlJobState {
        self.with(|i| i.url_states.get(id).copied().unwrap_or(UrlJobState::Active))
    }

    async fn fulfil_url_job(
        &self,
        id: &NzoId,
        nzb: FetchedNzb,
    ) -> Result<Vec<NzoId>, ControlError> {
        self.with(|i| {
            i.calls.push(Call::Fulfil(id.clone(), nzb));
            i.fulfil_results
                .pop_front()
                .unwrap_or_else(|| Ok(vec![id.clone()]))
        })
    }

    async fn fail_url_job(&self, id: &NzoId, reason: &str) {
        self.record(Call::FailUrl(id.clone(), reason.to_owned()));
    }

    async fn pause(&self) {
        self.record(Call::Pause);
    }
    async fn pause_all(&self) {
        self.record(Call::PauseAll);
    }
    async fn resume(&self) {
        self.record(Call::Resume);
    }
    async fn is_paused_all(&self) -> bool {
        self.with(|i| i.paused_all)
    }
    async fn pause_post(&self) {
        self.record(Call::PausePost);
    }
    async fn resume_post(&self) {
        self.record(Call::ResumePost);
    }
    async fn pause_priority(&self, priority: Priority) {
        self.record(Call::PausePriority(priority));
    }
    async fn resume_priority(&self, priority: Priority) {
        self.record(Call::ResumePriority(priority));
    }
    async fn pause_category(&self, category: &str) {
        self.record(Call::PauseCategory(category.to_owned()));
    }
    async fn resume_category(&self, category: &str) {
        self.record(Call::ResumeCategory(category.to_owned()));
    }
    async fn set_speed_limit(&self, value: &str) {
        self.record(Call::SpeedLimit(value.to_owned()));
    }
    async fn set_server_enabled(&self, name: &str, enabled: bool) {
        self.record(Call::Server(name.to_owned(), enabled));
    }
    async fn set_quota_enabled(&self, enabled: bool) {
        self.record(Call::Quota(enabled));
    }
    async fn scan_folder(&self) {
        self.record(Call::ScanFolder);
    }
    async fn rss_now(&self) {
        self.record(Call::RssNow);
    }
    async fn create_backup(&self) {
        self.record(Call::Backup);
    }
    async fn remove_history(&self, which: HistoryRemoval) {
        self.record(Call::RemoveHistory(which));
    }
    async fn housekeeping(&self, task: Housekeeping) {
        self.record(Call::Housekeeping(task));
    }
    async fn shutdown(&self) {
        self.record(Call::Shutdown);
    }
    async fn restart(&self) {
        self.record(Call::Restart);
    }
}
